//! The program's starts under the mark of the boot, each start through the program's own admission and its guarded start over scripted stages, in a process of its own: which marks refuse a start ahead of its records, its counts and its stages, which mark a start removes, and where a start that came through lays, keeps and lifts its own.
//!
//! The cases read the mark as a file of the mappings' directory, by the name and the bytes written out here, and the stages a start called from the script's own count of them.

use std::cell::RefCell;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::{Arc, Mutex, mpsc};
use std::time::Duration;

use super::super::bringup::{ReleaseStage, Stage};
use super::super::bringup_tests::{
    Hooks, Plant, Process, hosted_native, hosted_started, process_latch, run_in_scratch,
};
use super::super::dataplane_tests::{
    BOOT, COVERS, MOUNTS, OTHER_BOOT, host, host_at, host_in, mappings,
};
use super::super::ena::PortError;
use super::super::hosted::runtime::HELD_IN_REACH;
use super::super::hosted::{Given, HEARD, HELD_CONTAINED, Kind, Start, Streams};
use super::{
    Client, DEADLINE, Kept, Scene, credential, files, held, kept_files, lines_of, reader, record,
    scripted, served_counts, staged_record, value,
};
use crate::bind::record_step::{RecordStep, SCRIPT, Script, Scripted as Outcome};
use crate::bind::{Host, OwnerLock};
#[cfg(all(debug_assertions, not(loom)))]
use {
    super::super::bringup_tests::Steps,
    super::super::env::EnvError,
    super::LIVE,
    std::sync::OnceLock,
    std::sync::atomic::{AtomicUsize, Ordering},
};

/// The libtest IDs of the cases, under which a child process runs each body: a start under its guard holds SIGTERM, and one that came through keeps its locks to its process's end.
const CURRENT: &str = "native::hosted_tests::boot_mark::a_start_in_a_boot_its_mappings_directory_is_marked_for_is_refused_ahead_of_its_records_counts_and_stages";
const MALFORMED: &str =
    "native::hosted_tests::boot_mark::a_start_is_refused_by_a_mark_that_holds_no_boot_s_id";
const UNBOOTED: &str = "native::hosted_tests::boot_mark::a_start_is_refused_by_a_mark_where_its_host_s_boot_id_is_malformed_or_does_not_read";
const SECOND: &str = "native::hosted_tests::boot_mark::a_start_under_a_second_state_directory_is_refused_by_the_mark_of_the_same_mappings_directory";
const STALE: &str = "native::hosted_tests::boot_mark::a_start_removes_another_boot_s_mark_and_lays_and_lifts_its_own";
const LIFTED: &str = "native::hosted_tests::boot_mark::a_start_whose_stop_is_proved_lifts_its_mark_and_the_next_start_is_admitted";
const HELD: &str = "native::hosted_tests::boot_mark::a_start_whose_release_holds_at_its_receive_pool_keeps_its_mark";
const CONTAINED: &str = "native::hosted_tests::boot_mark::a_start_contained_at_its_port_s_refused_stop_parks_with_its_mark_and_no_end_record";
const PARKED: &str = "native::hosted_tests::boot_mark::a_start_that_parks_with_its_function_in_reach_keeps_its_mark_behind_a_release_that_ran_to_its_end";
const SECOND_START: &str = "native::hosted_tests::boot_mark::a_start_behind_the_end_of_a_contained_start_s_process_is_held_off_by_the_mark_of_its_mappings_and_its_boot_alone";
/// The variable under which a process of the case [`SECOND_START`] is a child of that case, with the child's part as its value: `contained` for the process of the contained start, and `marks` for the one that marks its roots.
const CONTAINED_PROCESS: &str = "KESTRIKE_CONTAINED_START";
/// The variables under which the parent of such a child names the two roots it made for it.
const CLIENT_ROOT: &str = "KESTRIKE_CONTAINED_CLIENT";
const HOST_ROOT: &str = "KESTRIKE_CONTAINED_HOST";
const PARKED_HELD: &str = "native::hosted_tests::boot_mark::a_start_that_parks_with_its_function_in_reach_behind_a_held_unmap_shows_no_arena_given_back";
#[cfg(all(debug_assertions, not(loom)))]
const REFUSED: &str = "native::hosted_tests::boot_mark::a_failed_start_over_a_live_function_parks_both_its_threads_with_every_allocation_refused";
#[cfg(all(debug_assertions, not(loom)))]
const REFUSED_ATTACH: &str = "native::hosted_tests::boot_mark::a_refused_attach_over_a_live_function_parks_both_its_threads_with_every_allocation_refused";
#[cfg(all(debug_assertions, not(loom)))]
const SWEPT: &str = "native::hosted_tests::boot_mark::a_case_whose_start_parks_leaves_no_directory_in_its_parent_s_scratch_base";
const UNLIFTED: &str = "native::hosted_tests::boot_mark::a_start_whose_mark_is_not_lifted_ends_at_one_and_names_the_reboot";

/// The mark's name in the mappings' directory.
const MARK: &str = "cell-unstopped";

/// The bytes of the entry `mark`, and `None` where none stands.
fn held_at(mark: &Path) -> Option<Vec<u8>> {
    match std::fs::read(mark) {
        Ok(held) => Some(held),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => None,
        Err(error) => panic!("the mark {mark:?}: {error}"),
    }
}

/// The mark as a start that runs in the fixtures' boot lays it.
fn laid() -> Option<Vec<u8>> {
    Some(BOOT.as_bytes().to_vec())
}

/// One client's two directories, with its inventory written and the two records an earlier start left, on a scratch host that shows the fixtures' boot.
struct Site {
    client: Client,
    host: Host,
    /// The root of the scratch host.
    root: PathBuf,
}

impl Site {
    fn new() -> Self {
        let client = Client::new("start-fail", false);
        let inventory = mappings(false).write(&client.bound.join("mappings"));
        inventory.expect("the case writes its own inventory");
        let (host, root) = host();
        Self { client, host, root }
    }

    /// [`Self::new`] within two fresh directories that the caller made and owns: the client's two directories under `client`, and the scratch host's files under `host`.
    fn within(client: PathBuf, host: PathBuf) -> Self {
        let client = Client::within(client, "start-fail", false);
        let inventory = mappings(false).write(&client.bound.join("mappings"));
        inventory.expect("the case writes its own inventory");
        Self {
            client,
            host: host_in(&host),
            root: host,
        }
    }

    /// The site a start of another process left: its client's two directories under `client`, with what stands in them, on the scratch host whose files stand under `host`. Nothing is made or written there.
    fn over(client: PathBuf, host: PathBuf) -> Self {
        Self {
            client: Client::over(client, "start-fail"),
            host: host_at(&host),
            root: host,
        }
    }

    /// The mark's entry in the mappings' directory.
    fn entry(&self) -> PathBuf {
        self.client.bound.join(MARK)
    }

    /// Puts a mark that holds `held` in the mappings' directory.
    fn marked(&self, held: &str) {
        std::fs::write(self.entry(), held).expect("the case's own directory");
    }

    /// Shows `id` as the scratch host's boot ID, and no boot ID for `None`.
    fn boots(&self, id: Option<&str>) {
        let shown = self.root.join("proc/sys/kernel/random/boot_id");
        let set = match id {
            Some(id) => std::fs::write(shown, format!("{id}\n")),
            None => std::fs::remove_file(shown),
        };
        set.expect("the case's own host");
    }
}

impl Drop for Site {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.root);
    }
}

/// What one start of the program showed.
struct Exited {
    status: u8,
    /// Each line it wrote on the error stream ahead of its guard.
    heard: Vec<String>,
    /// Each line it wrote on the error stream behind its end record.
    said: Vec<String>,
    /// The acquisition and release steps its scripted stages recorded: none where its polling thread built no stage.
    stages: (usize, usize),
    /// The mark at each count the start read, in the order of the reads.
    marks: Vec<Option<Vec<u8>>>,
}

/// The mark at each count a start read, in the order of the reads.
type Marks = Arc<Mutex<Vec<Option<Vec<u8>>>>>;

/// A count reader over the counts of a start that failed at its stations and released, which notes the mark at `entry` at each read.
fn counted(entry: PathBuf) -> (super::Counts, Marks) {
    let marks = Marks::default();
    let (noted, mut next) = (Arc::clone(&marks), scripted(&served_counts()));
    let read = reader(move || {
        noted.lock().unwrap().push(held_at(&entry));
        next()
    });
    (read, marks)
}

/// What the polling thread of a case's start does ahead of its stages: its stage `fail` refuses, it meets `fault` as the script plants it, its scripted network function reads as `scene` gives it, and its record steps take `outcomes`.
fn scripting(
    scene: &Arc<Scene>,
    (fail, fault): (Stage, Option<Plant>),
    outcomes: Vec<(RecordStep, Outcome)>,
) -> impl FnOnce(&Process) -> Hooks + Send + 'static {
    let scene = Arc::clone(scene);
    move |process: &Process| {
        process.script.fail.set(Some(fail));
        process.script.plant.set(fault);
        process.script.function.set(scene.function);
        scene.keep(process);
        SCRIPT.set(Some(Script {
            outcomes,
            reached: Vec::new(),
            observe: Box::new(|_| {}),
        }));
        Hooks::default()
    }
}

/// One `start-fail` of `words` on `site`'s host, through the program's own admission and its guarded start, over fresh scripted stages whose stations stage refuses and whose release meets `fault`, as [`scripting`] scripts them.
fn started(
    site: &Site,
    words: &Start,
    fault: Option<Plant>,
    outcomes: Vec<(RecordStep, Outcome)>,
) -> Exited {
    let script = (Stage::Stations, fault);
    started_over(site, words, Scene::default(), script, outcomes)
}

/// [`started`] over `scene` as what the case gives the scripted process, with `script` as the stage that refuses and what the script plants.
fn started_over(
    site: &Site,
    words: &Start,
    scene: Scene,
    script: (Stage, Option<Plant>),
    outcomes: Vec<(RecordStep, Outcome)>,
) -> Exited {
    let heard = Rc::new(RefCell::new(Vec::new()));
    let listener = Rc::clone(&heard);
    HEARD.set(Some(Box::new(move |line: &str| {
        listener.borrow_mut().push(line.to_owned());
    })));
    let ((out, _), (err, said)) = (Kept::over(&words.state), Kept::over(&words.state));
    let scene = Arc::new(scene);
    let (counts, marks) = counted(site.entry());
    let prepare = scripting(&scene, script, outcomes);
    let start = (Kind::StartFail, words);
    let swept = Box::new(std::io::sink());
    let streams = Streams { out, err, swept };
    let status = hosted_native(
        &site.host,
        start,
        process_latch(),
        prepare,
        &counts,
        streams,
    );
    HEARD.set(None);
    let said = lines_of(&said).into_iter().map(|(line, _)| line);
    Exited {
        status,
        heard: heard.borrow().clone(),
        said: said.collect(),
        stages: scene.steps(),
        marks: std::mem::take(&mut *marks.lock().unwrap()),
    }
}

/// Asserts that the start `ran` of `words` was refused by the mark of `site`'s mappings' directory with `line`, ahead of the sweep, the removal of the earlier run's records, the first count and every stage: it ended at 1 with that one line, read no count and called no stage, the state directory holds the records that `stood` in it, the mark holds `mark`, and both locks are free again.
fn refused(
    site: &Site,
    words: &Start,
    ran: &Exited,
    stood: &[(String, Vec<u8>)],
    mark: &str,
    line: &str,
) {
    assert_eq!((ran.status, &ran.heard), (1, &vec![line.to_owned()]));
    assert_eq!(ran.said, [""; 0], "no line behind an end record");
    assert_eq!(ran.marks, [], "no count is read");
    assert_eq!(ran.stages, (0, 0), "no stage is called");
    let kept = kept_files(&words.state);
    assert_eq!(kept, stood, "the state directory's records");
    let held = Some(mark.as_bytes().to_vec());
    assert_eq!(held_at(&site.entry()), held, "the mark stands");
    for directory in [&site.client.bound, &words.state] {
        let free = OwnerLock::acquire(directory).map(drop);
        assert!(free.is_ok(), "the lock of {directory:?}: {free:?}");
    }
}

/// The line of a start that a mark of the running boot refuses.
const CURRENT_LINE: &str = "the mappings' directory: cell-unstopped holds this boot's id: a process may have taken this state directory's device in this boot, and no stop of it was proven; reboot the host before the next start";
/// The line of a start that a mark with no boot's ID refuses.
const MALFORMED_LINE: &str = "the mappings' directory: cell-unstopped holds no boot's id; reboot the host before the next start and remove the file";
/// The line of a start that a mark refuses on a host whose boot ID is no boot's ID.
const UNBOOTED_LINE: &str = "the mappings' directory: cell-unstopped stands and the host's boot id is malformed; reboot the host before the next start";
/// The line of a start that a mark refuses on a host whose boot ID does not read.
const UNREAD_LINE: &str = "the mappings' directory: cell-unstopped stands and the host's boot id cannot be read; reboot the host before the next start";

/// A start in a boot that its mappings' directory is marked for is refused under both its locks and ahead of its sweep, its removal of the earlier run's records, its first count and every stage: it ends at 1 with the line that names the reboot, removes no record of the earlier run and no staged record, reads no count, calls no stage, keeps the mark and gives both locks back.
///
/// The case rejects a start that reads no mark, one that reads it behind the sweep of staged records, behind the removal of the earlier run's records or behind its first count, and one that lifts a mark of the running boot.
#[cfg_attr(
    miri,
    ignore = "the packet layout comes from a native size computation"
)]
#[test]
fn a_start_in_a_boot_its_mappings_directory_is_marked_for_is_refused_ahead_of_its_records_counts_and_stages()
 {
    crate::exact_child::run(CURRENT, DEADLINE, || {
        let site = Site::new();
        site.marked(BOOT);
        staged_record(&site.client.state.join("end.tmp"), b"");
        let stood = files(&site.client.state);
        assert_eq!(stood.len(), 3, "the premise: an earlier start's records");
        let ran = started(&site, &site.client.start, None, Vec::new());
        refused(&site, &site.client.start, &ran, &stood, BOOT, CURRENT_LINE);
    });
}

/// A mark that holds no boot's ID refuses a start as a mark of the running boot does: no later boot can tell such a mark stale, so the start does not take it for one.
///
/// The case rejects a start that removes a mark it cannot read as a boot's ID, and one that goes on beside it.
#[cfg_attr(
    miri,
    ignore = "the packet layout comes from a native size computation"
)]
#[test]
fn a_start_is_refused_by_a_mark_that_holds_no_boot_s_id() {
    crate::exact_child::run(MALFORMED, DEADLINE, || {
        let (site, held) = (Site::new(), "no boot's id");
        site.marked(held);
        let stood = files(&site.client.state);
        let ran = started(&site, &site.client.start, None, Vec::new());
        refused(
            &site,
            &site.client.start,
            &ran,
            &stood,
            held,
            MALFORMED_LINE,
        );
    });
}

/// A mark of another boot is stale only beside a running boot's ID that reads and is a boot's ID. On a host whose boot ID is no boot's ID, on one whose boot ID does not read, and on one whose boot ID stands under a mount, where the file still holds a well-formed ID, a start is refused by the mark of another boot, which stands.
///
/// The case rejects a start that removes a mark it cannot hold against the running boot, one that takes an unread boot ID for another boot's, and one whose admission reads the host's boot ID by the plain read, which takes the ID a mount shows for another boot's and removes the mark as stale.
#[cfg_attr(
    miri,
    ignore = "the packet layout comes from a native size computation"
)]
#[test]
fn a_start_is_refused_by_a_mark_where_its_host_s_boot_id_is_malformed_or_does_not_read() {
    crate::exact_child::run(UNBOOTED, DEADLINE, || {
        let site = Site::new();
        site.marked(OTHER_BOOT);
        let stood = files(&site.client.state);
        for (shown, line) in [(Some("boot"), UNBOOTED_LINE), (None, UNREAD_LINE)] {
            site.boots(shown);
            let ran = started(&site, &site.client.start, None, Vec::new());
            refused(&site, &site.client.start, &ran, &stood, OTHER_BOOT, line);
        }
        // A boot ID under a mount: the file holds the fixtures' well-formed ID, which the plain read still gives, and the host's mount table covers the file, so the admission's read takes no ID from it.
        site.boots(Some(BOOT));
        let (file, cover) = COVERS[1];
        let table = site.root.join("proc/thread-self/mountinfo");
        std::fs::write(table, format!("{MOUNTS}{cover}")).expect("the case's own host");
        let plain = site.host.instance_and_boot().map(|(_, boot)| boot);
        assert_eq!(plain.as_deref(), Some(BOOT), "the premise: {file}");
        let ran = started(&site, &site.client.start, None, Vec::new());
        refused(
            &site,
            &site.client.start,
            &ran,
            &stood,
            OTHER_BOOT,
            UNREAD_LINE,
        );
    });
}

/// The mark stands in the mappings' directory, so it refuses every start that names that directory, whatever state directory the start names: a start under a second state directory is refused as the first is, with the first state directory's records as they stood.
///
/// The case rejects a mark kept in the state directory, which a start under another one never reads.
#[cfg_attr(
    miri,
    ignore = "the packet layout comes from a native size computation"
)]
#[test]
fn a_start_under_a_second_state_directory_is_refused_by_the_mark_of_the_same_mappings_directory() {
    crate::exact_child::run(SECOND, DEADLINE, || {
        let site = Site::new();
        site.marked(BOOT);
        let stood = files(&site.client.state);
        let second = site.client.root.join("second");
        let mut private = std::fs::DirBuilder::new();
        std::os::unix::fs::DirBuilderExt::mode(&mut private, 0o700);
        private.create(&second).expect("the case's own directory");
        let words = Start {
            state: second,
            ..site.client.start.clone()
        };
        let ran = started(&site, &words, None, Vec::new());
        refused(&site, &words, &ran, &[], BOOT, CURRENT_LINE);
        assert_eq!(
            files(&site.client.state),
            stood,
            "the first state directory"
        );
    });
}

/// The mark at each count of a start that failed at its stations and released: none at its first count, which the starter reads ahead of the polling thread's lay; the start's own behind the arena's and the environment's stage, where the release begins and ahead of the arena's release, where every release step but that one has run; and none at its third, behind a release that ran to its end.
fn lifted() -> [Option<Vec<u8>>; 6] {
    [None, laid(), laid(), laid(), laid(), None]
}

/// A mark that holds the well-formed ID of another boot is stale: the reboot it asked for has come. The start removes it under its locks, ahead of its first count, goes on, lays its own mark ahead of its arena and lifts it behind its release, and ends at 0.
///
/// The case rejects a start that another boot's mark refuses, one that leaves that mark standing beside its own run, and one that reads the stale mark as its own and lays none.
#[cfg_attr(
    miri,
    ignore = "the packet layout comes from a native size computation"
)]
#[test]
fn a_start_removes_another_boot_s_mark_and_lays_and_lifts_its_own() {
    crate::exact_child::run(STALE, DEADLINE, || {
        let site = Site::new();
        site.marked(OTHER_BOOT);
        let ran = started(&site, &site.client.start, None, Vec::new());
        assert_eq!(ran.status, 0, "{:?} {:?}", ran.heard, ran.said);
        assert!(ran.stages.0 > 0, "the start called its stages");
        assert_eq!(ran.marks, lifted(), "the mark at each count");
        assert_eq!(held_at(&site.entry()), None, "no mark behind the start");
    });
}

/// A start whose release ran to its end with no function in reach lifts the mark it laid, and the next start over the same directories is admitted. The first start runs the program's admission and its start with its locks given back where it ends, as the end of its process gives them back; the next runs as the program composes it. The first's end record reads `held=none`.
///
/// The case rejects a start that lays no mark ahead of its arena, one that keeps its mark behind a proved stop, and one whose own lifted mark refuses the start behind it.
#[cfg_attr(
    miri,
    ignore = "the packet layout comes from a native size computation"
)]
#[test]
fn a_start_whose_stop_is_proved_lifts_its_mark_and_the_next_start_is_admitted() {
    crate::exact_child::run(LIFTED, DEADLINE, || {
        let site = Site::new();
        let words = &site.client.start;
        let admitted =
            super::super::hosted::admitted_on(&site.host, words, Duration::ZERO, &mut Vec::new());
        let ((lock, own), inventory, run) = admitted.expect("an unmarked directory admits");
        let (counts, marks) = counted(site.entry());
        let scene = Arc::new(Scene::default());
        let given = Given {
            kind: Kind::StartFail,
            words,
            credential: &credential(),
            run: run.trim(),
            state: &held(&site.client.state),
            mappings: &inventory,
        };
        let prepare = scripting(&scene, (Stage::Stations, None), Vec::new());
        let ran = hosted_started(given, lock, prepare, &counts, |_, _| Ok(()));
        drop(own);
        let ran = ran.expect("the start returned its release");
        assert!(ran.ok, "{:?}", ran.unsaid);
        let end = record(&site.client.state, "end");
        assert_eq!(value(&end, "held"), "none", "the release ran to its end");
        let marks = std::mem::take(&mut *marks.lock().unwrap());
        assert_eq!(marks, lifted(), "the mark at each count");
        assert_eq!(held_at(&site.entry()), None, "a proved stop lifts the mark");

        let next = started(&site, words, None, Vec::new());
        assert_eq!(next.status, 0, "{:?} {:?}", next.heard, next.said);
        assert!(next.stages.0 > 0, "the next start called its stages");
        assert_eq!(next.marks, lifted(), "the next start's mark");
    });
}

/// A start whose release holds keeps its mark: a release that the receive pool's release refuses, behind the port's proven stop, ends the start at 1 with `held=ReceivePool` in its end record, and the mark stands at its last count and behind it. That stage asks no supervisor, so the start returns its held release.
///
/// The case rejects a start that lifts its mark wherever its release returned.
#[cfg_attr(
    miri,
    ignore = "the packet layout comes from a native size computation"
)]
#[test]
fn a_start_whose_release_holds_at_its_receive_pool_keeps_its_mark() {
    crate::exact_child::run(HELD, DEADLINE, || {
        let site = Site::new();
        let pool = Plant::Refuse(ReleaseStage::ReceivePool);
        let ran = started(&site, &site.client.start, Some(pool), Vec::new());
        assert_eq!(ran.status, 1, "{:?} {:?}", ran.heard, ran.said);
        let end = record(&site.client.state, "end");
        assert_eq!(value(&end, "held"), "ReceivePool", "the release held");
        let kept = [None, laid(), laid(), laid(), laid()];
        assert_eq!(ran.marks, kept, "the mark at each count");
        assert_eq!(held_at(&site.entry()), laid(), "the mark stands");
    });
}

/// A start whose port's stop refuses is contained, and it keeps its mark: the port asks its supervisor, the start returns on the containment's notice, and its starter parks with the contained notice, the mark standing and the state directory holding no `end` record.
///
/// The case rejects a start that lifts its mark where the containment is told. It reads the mark at the starter's park alone, which can stand ahead of the polling thread's end: a start that lifts its mark where its release returns is the case of the receive pool's.
#[cfg_attr(
    miri,
    ignore = "the packet layout comes from a native size computation"
)]
#[test]
fn a_start_contained_at_its_port_s_refused_stop_parks_with_its_mark_and_no_end_record() {
    crate::exact_child::run(CONTAINED, DEADLINE, || {
        let site = Arc::new(Site::new());
        let (told, parked) = mpsc::channel();
        let given = Arc::clone(&site);
        // The start's thread parks for good, so its handle is kept and never joined.
        let start = std::thread::spawn(move || {
            let entry = given.entry();
            crate::storage::device::connect::HELD.set(Some(Box::new(move |why: &str| {
                let _ = told.send((why.to_owned(), held_at(&entry)));
            })));
            let stop = Plant::Refuse(ReleaseStage::PortStop);
            started(&given, &given.client.start, Some(stop), Vec::new());
        });
        let (notice, mark) = parked.recv_timeout(DEADLINE).expect("the start parks");
        assert_eq!(notice, HELD_CONTAINED, "the park is the starter's own");
        assert_eq!(mark, laid(), "the mark at the park");
        let end = site.client.state.join("end");
        assert!(!end.exists(), "a contained start has no end record");
        assert!(!start.is_finished(), "the start ended behind its park");
        std::mem::forget(start);
        // The parked thread keeps the case's site to the end of its process, so the site's directories are removed here.
        for kept in [&site.client.root, &site.root] {
            let _ = std::fs::remove_dir_all(kept);
        }
    });
}

/// The thread of a start that a park's witness stands on.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Thread {
    Polling,
    Starter,
}

/// What one thread of a start showed where it parked: the park's notice, and the mark there.
type Park = (String, Option<Vec<u8>>);

/// One `start-fail` on `site` that is contained with its network function in reach, with `script` as the stage that refuses and what the script plants. The function reads `function` where the case gives a value; where it gives none, no port of the start's environment holds the function, which reads bus mastering on. Each thread's park is told by a witness that names its thread. The parked threads keep the site to the end of their process. Returns the polling thread's park and the starter's, and the arenas the start's release had given back where the function answered the start's asking, by the stages' count of the releases whose unmap was taken. Asserts that the state directory holds no `end` record behind both parks.
fn parked_in_reach(
    site: Site,
    script: (Stage, Option<Plant>),
    function: Option<u16>,
) -> ([Park; 2], usize) {
    use crate::storage::device::connect::HELD as PARK;
    let site = Arc::new(site);
    let (told, parked) = mpsc::channel();
    let (answered, at_answer) = mpsc::channel();
    let given = Arc::clone(&site);
    // The start's thread parks for good, so its handle is kept and never joined.
    let start = std::thread::spawn(move || {
        let witness = |thread: Thread, told: mpsc::Sender<(Thread, Park)>, entry: PathBuf| {
            Box::new(move |why: &str| {
                let _ = told.send((thread, (why.to_owned(), held_at(&entry))));
            })
        };
        let polling = witness(Thread::Polling, told.clone(), given.entry());
        PARK.set(Some(witness(Thread::Starter, told, given.entry())));
        let built = move |process: &Process| {
            PARK.set(Some(polling));
            process.script.unheld.set(function.is_none());
            let steps = Arc::clone(&process.script.counted);
            let at_answer = Box::new(move || {
                let _ = answered.send(steps.given_back());
            });
            process.script.at_answer.replace(Some(at_answer));
        };
        let unshown = Scene {
            function,
            built: Mutex::new(Some(Box::new(built))),
            ..Scene::default()
        };
        started_over(&given, &given.client.start, unshown, script, Vec::new());
    });
    let parks = [(); 2].map(|()| parked.recv_timeout(DEADLINE).expect("a thread parks"));
    let of = |thread: Thread| {
        let mut told = parks.iter().filter(|(at, _)| *at == thread);
        let (_, park) = told.next().expect("each thread parks");
        assert!(told.next().is_none(), "{thread:?} parks once");
        park.clone()
    };
    let parks = [of(Thread::Polling), of(Thread::Starter)];
    let given_back = at_answer.recv_timeout(DEADLINE);
    let given_back = given_back.expect("the function answered the start's asking");
    let end = site.client.state.join("end");
    assert!(
        !end.exists(),
        "a start that did not come up has no end record"
    );
    assert!(!start.is_finished(), "the start ended behind its park");
    std::mem::forget(start);
    (parks, given_back)
}

/// The polling thread's park and the starter's of a start that is contained with its function in reach, each with the mark as the fixtures' boot lays it.
fn parked_with_the_mark() -> [Park; 2] {
    [
        (HELD_IN_REACH.to_owned(), laid()),
        (HELD_CONTAINED.to_owned(), laid()),
    ]
}

/// A start that ends with its network function in reach keeps its mark, also behind a release that ran to its end: the environment's initialization fails, the function's clear is not shown, the release runs whole, and the start, which did not come up, is contained. Its polling thread parks with the notice of a function in reach and its starter with the contained notice, each told by its own thread's witness, the mark stands at each park, and the state directory holds no `end` record. That the release ran to its end is read where the function answered the asking: the stages had by then given the start's arena back, its unmap taken.
///
/// The case rejects a start that lifts its mark wherever its release ran to its end: the process a service manager's stop timeout then ends would leave no mark, and the boot's next start would map its arena. It rejects a start that publishes an end record for a start that did not come up, and one whose starter parks with the polling thread's notice in place of the containment's. The case below is the control of its reading of the release.
#[cfg_attr(
    miri,
    ignore = "the packet layout comes from a native size computation"
)]
#[test]
fn a_start_that_parks_with_its_function_in_reach_keeps_its_mark_behind_a_release_that_ran_to_its_end()
 {
    run_in_scratch(PARKED, DEADLINE, || {
        let failed = (Stage::Environment, None);
        let (parks, given_back) = parked_in_reach(Site::new(), failed, Some(0));
        assert_eq!(
            parks,
            parked_with_the_mark(),
            "the polling thread's park and the starter's"
        );
        assert_eq!(
            given_back, 1,
            "the arena's unmap ahead of the asking's answer"
        );
    });
}

/// The control of the case above: a start whose arena's unmap is refused parks as that one does, and its arena stands mapped. The environment's initialization fails over the same function, and the release is held at the arena. Each thread parks with the notice the case above reads, the mark stands at each park, and the state directory holds no `end` record; where the function answered the asking, the stages had given no arena back.
///
/// The case rejects a reading of a release that ran to its end by what a held release gives as well: the two notices, the two marks and the absent record. Each of them stands here beside an arena that was not given back.
#[cfg_attr(
    miri,
    ignore = "the packet layout comes from a native size computation"
)]
#[test]
fn a_start_that_parks_with_its_function_in_reach_behind_a_held_unmap_shows_no_arena_given_back() {
    run_in_scratch(PARKED_HELD, DEADLINE, || {
        let unmappable = (Stage::Environment, Some(Plant::Unmappable));
        let (parks, given_back) = parked_in_reach(Site::new(), unmappable, Some(0));
        assert_eq!(
            parks,
            parked_with_the_mark(),
            "it parks as a start does whose release ran to its end"
        );
        assert_eq!(given_back, 0, "a held unmap gives no arena back");
    });
}

/// The two roots that the parent of a contained start's process made and owns, as that process reads them from its environment: the client's root and the scratch host's.
fn given_roots() -> [PathBuf; 2] {
    [CLIENT_ROOT, HOST_ROOT].map(|name| {
        let root = std::env::var_os(name).expect("the parent names both roots");
        PathBuf::from(root)
    })
}

/// The word a child of the case reports once it has done its part in the roots it was given. It names no path: the parent reads the roots by its own values alone.
const READY: &str = "ready";

/// The process of a contained start, for the case of a start behind its end. It builds its site within the two roots its parent made and named in its environment. Its `start-fail` is refused at its port's attach, over a function that no port of the start holds and that reads bus mastering on: the release asks the function inside its port's stop stage and is held there, so the start gives no arena back, is contained and parks both its threads. The process then reports that it is ready and stays until its parent ends it by a signal, as a service manager's stop timeout ends a parked client.
fn contained_until_ended() {
    let [client, host] = given_roots();
    let identity = Some(Plant::Attach(PortError::Identity));
    let refused = (Stage::PortAttach, identity);
    let (parks, given_back) = parked_in_reach(Site::within(client, host), refused, None);
    assert_eq!(parks, parked_with_the_mark(), "the start is contained");
    assert_eq!(given_back, 0, "the release is held at the port's stop");
    crate::exact_child::report(READY);
    loop {
        std::thread::park();
    }
}

/// The process of the case's row of a root whose name holds a line feed: it writes one file into each of the two roots it was given and reports that it is ready.
fn marks_its_roots() {
    for root in given_roots() {
        std::fs::write(root.join(SEEN), b"seen").expect("a file in a root the parent made");
    }
    crate::exact_child::report(READY);
}

/// The file [`marks_its_roots`] writes into each root.
const SEEN: &str = "seen";

/// Two fresh directories of this process's own for a child of the case: a client's root under the private parent a start admits its directories under, and a scratch host's root under the checked scratch base. `under` names a directory to make both under, in the checked scratch base, where the row gives one.
fn own_roots(under: Option<&str>) -> [PathBuf; 2] {
    match under {
        None => {
            let base = crate::bind::fixture::temp_base();
            let host = crate::scratch::own_dir(&base, "dataplane-host", 0o700);
            [super::private_scratch("lock"), host]
        }
        Some(name) => {
            let base = crate::bind::fixture::temp_base().join(name);
            let mut private = std::fs::DirBuilder::new();
            std::os::unix::fs::DirBuilderExt::mode(&mut private, 0o700);
            private.create(&base).expect("the case's own directory");
            ["client", "host"].map(|prefix| crate::scratch::own_dir(&base, prefix, 0o700))
        }
    }
}

/// Runs a child of the case over `roots`, which this process made and owns, in the part `part` names, until the child reports that it is ready, and ends it by `SIGKILL` where `kill` says so; else waits for its own end. The child is given the roots in its environment, byte for byte, and reports no path.
fn child_over(roots: &[PathBuf; 2], part: &str, kill: bool) {
    use crate::exact_child::{ExactChild, Outcome};
    let [client, host] = roots;
    let given = [
        (CONTAINED_PROCESS, std::ffi::OsStr::new(part)),
        (CLIENT_ROOT, client.as_os_str()),
        (HOST_ROOT, host.as_os_str()),
    ];
    let child = ExactChild::spawn(SECOND_START, &given);
    let mut child = child.expect("the case's child starts");
    let until = std::time::Instant::now() + DEADLINE;
    loop {
        let report = child.next_report(until);
        let report = report.expect("the child reports that it is ready");
        if report == READY {
            break;
        }
    }
    let ended = match kill {
        true => child.kill(),
        false => child.finish(until),
    };
    let as_asked = match &ended {
        Outcome::Crashed { signal, .. } => kill && *signal == libc::SIGKILL,
        Outcome::Completed { .. } => !kill,
        _ => false,
    };
    assert!(as_asked, "the child's end: {ended:?}");
}

/// The site a contained start left behind the end of its process. This process makes the site's two roots, a child of the case runs [`contained_until_ended`] within them and is ended by `SIGKILL` once it is ready, and the site is read over this process's own two values. Asserts what such a start leaves: the mark of the boot in its mappings' directory, and a state directory that holds no record.
fn left_by_a_contained_start() -> Site {
    let roots = own_roots(None);
    child_over(&roots, "contained", true);
    let [client, host] = roots;
    let site = Site::over(client, host);
    assert_eq!(
        held_at(&site.entry()),
        laid(),
        "premise: the mark stands behind the process's end"
    );
    let records = kept_files(&site.client.state);
    assert_eq!(records, [], "premise: the state directory holds no record");
    site
}

/// Behind the end of a contained start's process, the mark of the boot alone holds a later start off, and only over the same mappings' directory in the same boot. A start that did not come up and whose function is not shown stopped is contained and publishes no `end` record, so once its process is gone, by a signal or by its unit's timeouts, nothing in its state directory refuses a start. The first start of each row is one whose port's attach is refused and whose release is held at its port's stop, the stage `PortStop`: the stage its `end` record would name as held, were one published. Each row makes the two roots of that start's site, runs the start within them in a process of its own, which is ended by `SIGKILL` behind both parks, and then runs a second `start-fail` through the program's own admission:
///
/// - over the same mappings' directory in the same boot, the second start is refused by the mark, ahead of its sweep, of the removal of the earlier records, of its counts and of its stages;
/// - over the same state directory and another mappings' directory in the same boot, it is admitted: it calls its stages and ends at 0, with the first start's mark standing in the first directory throughout;
/// - over the same two directories in a later boot, under the inventory the first boot wrote, its admission removes the first start's mark as stale, and its claim then refuses the inventory, which names another boot than the host shows: it calls no stage and lays no mark. This row is the control of the next: in a later boot the files of the first do not start a client;
/// - over the same two directories in a later boot, under an inventory of that boot, as a bind there writes it, it is admitted: it calls its stages, lays a mark that holds the later boot's ID, lifts it and ends at 0.
///
/// In both rows of a later boot, the host the admission reads and the host the stages claim over show the same boot ID.
///
/// THE TWO ADMISSIONS ARE A KNOWN LOSS. The first start's network function was not shown stopped, and no stop of it was proven since. In the same boot it can still write the memory it was given, and the second admitted start takes memory on that host. A later boot that a platform reset began finds the device reset, and loses only the record's word of the run and the stage; a later boot that a kexec began resets no device, and the mark reads stale there all the same. An `end` record that names `PortStop` as held would refuse both rows, whichever boot wrote it. That bar is owed: a writer of the record that asks the allocator for nothing publishes it where the start is contained. It turns these two rows to refusals, and with them two premises here: the state directory then holds that record behind the first start's end, and the first row's start is refused by the record, which the admission reads ahead of the mark. Until the writer lands, the operator's rule of the bind runbook stands alone in the bar's place: nothing is started on a host whose client parked, whatever the program admits.
///
/// The roots are this case's own. The parent makes each row's two roots, hands them to its child in the child's environment and reads the site over its own two values; the child reports that it is ready and no path. A first row shows the handoff keeps a root byte for byte: a child is given two roots under a directory whose name holds a line feed and writes a file into each, which the parent finds in its own directories.
///
/// The case rejects an admission that ignores the mark, whose first row is admitted. Its two admitted rows pin the loss as it is: a change that turns either without the record's bar, as a mark read across mappings' directories or across boots would, changes what the mark promises and is to be ruled first. It rejects a removal that is armed on a path a child reported, which a line feed in the base's name would cut short.
#[cfg_attr(
    miri,
    ignore = "the packet layout comes from a native size computation"
)]
#[test]
fn a_start_behind_the_end_of_a_contained_start_s_process_is_held_off_by_the_mark_of_its_mappings_and_its_boot_alone()
 {
    if let Some(part) = std::env::var_os(CONTAINED_PROCESS) {
        let part = match part.to_str() {
            Some("contained") => contained_until_ended,
            Some("marks") => marks_its_roots,
            other => panic!("no part of the case's child is {other:?}"),
        };
        return run_in_scratch(SECOND_START, DEADLINE, part);
    }
    run_in_scratch(SECOND_START, 6 * DEADLINE, || {
        // A root under a directory whose name holds a line feed reaches the child byte for byte: the child's files stand in this process's own two directories, and no path comes back.
        let roots = own_roots(Some("line\nfeed"));
        child_over(&roots, "marks", false);
        for root in &roots {
            let seen = std::fs::read(root.join(SEEN));
            assert_eq!(seen.ok().as_deref(), Some(&b"seen"[..]), "{root:?}");
        }
        let base = roots[0].parent().expect("the roots' own directory");
        std::fs::remove_dir_all(base).expect("the case's own directory");

        let site = left_by_a_contained_start();
        let ran = started(&site, &site.client.start, None, Vec::new());
        refused(&site, &site.client.start, &ran, &[], BOOT, CURRENT_LINE);
        drop(site);

        let site = left_by_a_contained_start();
        let other = site.client.root.join("other");
        let mut private = std::fs::DirBuilder::new();
        std::os::unix::fs::DirBuilderExt::mode(&mut private, 0o700);
        private.create(&other).expect("the case's own directory");
        let inventory = mappings(false).write(&other.join("mappings"));
        inventory.expect("the case writes its own inventory");
        let words = Start {
            mappings: other.join("mappings"),
            ..site.client.start.clone()
        };
        let ran = started(&site, &words, None, Vec::new());
        let row = "the same state directory over another mappings' directory";
        assert_eq!(ran.status, 0, "{row}: {:?} {:?}", ran.heard, ran.said);
        assert!(ran.stages.0 > 0, "{row}: the start called its stages");
        let stood = [(); 6].map(|()| laid());
        assert_eq!(
            ran.marks, stood,
            "{row}: the first start's mark at each count"
        );
        assert_eq!(
            held_at(&other.join(MARK)),
            None,
            "{row}: its own mark is lifted"
        );
        drop(site);

        // A later boot: the admission's host and the host the stages claim over show the same boot ID, another than the one the first start ran in.
        let later = |site: &Site| {
            site.boots(Some(OTHER_BOOT));
            let scene = Scene {
                built: Mutex::new(Some(Box::new(|process: &Process| {
                    process.boots(OTHER_BOOT)
                }))),
                ..Scene::default()
            };
            let script = (Stage::Stations, None);
            started_over(site, &site.client.start, scene, script, Vec::new())
        };
        let site = left_by_a_contained_start();
        let ran = later(&site);
        let row = "the same directories behind another boot's ID, under the first boot's inventory";
        assert_eq!(ran.status, 1, "{row}: {:?} {:?}", ran.heard, ran.said);
        let stale = "the boot identity the record names differs from the one this host reads now";
        let refused = ran.said.iter().any(|line| line.contains(stale));
        assert!(refused, "{row}: the claim's refusal: {:?}", ran.said);
        assert_eq!(ran.stages, (0, 0), "{row}: no stage is called");
        let gone = ran.marks.iter().all(Option::is_none);
        assert!(gone, "{row}: the stale mark is removed: {:?}", ran.marks);
        assert_eq!(held_at(&site.entry()), None, "{row}: no mark behind it");
        drop(site);

        let site = left_by_a_contained_start();
        let inventory = site.client.bound.join("mappings");
        std::fs::remove_file(&inventory).expect("the earlier boot's inventory");
        let current = crate::bind::Mappings {
            boot: OTHER_BOOT.into(),
            ..mappings(false)
        };
        current
            .write(&inventory)
            .expect("the later boot's inventory");
        let ran = later(&site);
        let row = "the same directories behind another boot's ID, under that boot's inventory";
        assert_eq!(ran.status, 0, "{row}: {:?} {:?}", ran.heard, ran.said);
        assert!(ran.stages.0 > 0, "{row}: the start called its stages");
        let own = || Some(OTHER_BOOT.as_bytes().to_vec());
        let marks = [None, own(), own(), own(), own(), None];
        assert_eq!(ran.marks, marks, "{row}: the mark at each count");
        assert_eq!(held_at(&site.entry()), None, "{row}: no mark behind it");
    });
}

/// What the two threads of a start that parks under a refusal leave where they park, each in a word, so that a thread under the refusal writes it with nothing asked of the allocator.
#[cfg(all(debug_assertions, not(loom)))]
#[derive(Default)]
struct Parks {
    /// The polling thread's count of allocation calls where the refusal was set, where its asking returned, and where it parked.
    refused_at: AtomicUsize,
    answered: AtomicUsize,
    polled: AtomicUsize,
    /// The notice of each thread's park, by [`notice`]; zero until the thread parks.
    polling: AtomicUsize,
    starter: AtomicUsize,
    /// The starter's requests of the allocator that were refused, at its park.
    refused: AtomicUsize,
    /// The scripted stages' counts.
    steps: OnceLock<Arc<Steps>>,
}

/// A park's notice as a number: 1 for a function in reach, 2 for a containment, 3 for another.
#[cfg(all(debug_assertions, not(loom)))]
fn notice(why: &str) -> usize {
    match why {
        HELD_IN_REACH => 1,
        HELD_CONTAINED => 2,
        _ => 3,
    }
}

/// Runs a `start-fail` through the program's own admission and its guarded start, over a function that no port of the start holds and whose register reads bus mastering on, with `script` as the stage that refuses and what the script plants. `armed` runs on the polling thread where it has built its scripted process, and sets the place at which the case refuses every allocation of the process; the refusal then stands until both threads have parked. The start's function answers that it is not shown stopped, so the start is contained. Asserts what the claim of such a start is: the polling thread parks with the notice of a function in reach and the starter with the contained notice; the polling thread's count of allocation calls is the same where the refusal was set, where its asking returned and where it parked; none of the starter's requests was refused, and each one it made under the refusal would have been; the function was asked once and reads as it stood; the mark stands; and no `end` record does. `whole` says what the release gave back by then, read from the stages' record of their release steps and from the platform of the start's arena: with it, the release ran to its end ahead of the asking, the arena given back and no range of it left mapped; without it, the release is held at its port's stop, with no release step of the stages recorded, so no finish of the environment, no arena given back, no unmap taken, and the arena mapped.
#[cfg(all(debug_assertions, not(loom)))]
fn parks_under_a_refusal(
    script: (Stage, Option<Plant>),
    armed: impl FnOnce(&Process, Box<dyn FnMut()>) + Send + 'static,
    whole: bool,
) {
    use crate::instrument::{allocations, refusals, refuse_behind, refuse_every};
    use crate::storage::device::connect::HELD as PARK;
    use crate::storage::test_platform::Op;
    const ORDER: Ordering = Ordering::SeqCst;
    let site = Arc::new(Site::new());
    let parks = Arc::new(Parks::default());
    let (given, left) = (Arc::clone(&site), Arc::clone(&parks));
    // The start's thread parks for good, so its handle is kept and never joined.
    let start = std::thread::spawn(move || {
        let starter = Arc::clone(&left);
        PARK.set(Some(Box::new(move |why: &str| {
            starter.refused.store(refusals(), ORDER);
            starter.starter.store(notice(why), ORDER);
        })));
        let built = move |process: &Process| {
            let _ = left.steps.set(Arc::clone(&process.script.counted));
            // No port of the start's environment stands at the recorded address, at each reading: the start is shown to control no function, and its register reads as the probe left it, with bus mastering on.
            process.script.unheld.set(true);
            let set = Arc::clone(&left);
            let refuse = Box::new(move || {
                refuse_behind(0);
                set.refused_at.store(allocations(), ORDER);
            });
            armed(process, refuse);
            let asked = Arc::clone(&left);
            let at_answer = Box::new(move || asked.answered.store(allocations(), ORDER));
            process.script.at_answer.replace(Some(at_answer));
            PARK.set(Some(Box::new(move |why: &str| {
                left.polled.store(allocations(), ORDER);
                left.polling.store(notice(why), ORDER);
            })));
        };
        let live = Scene {
            built: Mutex::new(Some(Box::new(built))),
            ..Scene::default()
        };
        started_over(&given, &given.client.start, live, script, Vec::new());
    });
    let parked = |thread: &AtomicUsize| thread.load(ORDER) != 0;
    let both = super::reaches(|| parked(&parks.polling) && parked(&parks.starter));
    // The refusal as it stands behind both parks: a growth that may fail is refused here, on this thread.
    let stands = Vec::<u8>::new().try_reserve_exact(1).is_err();
    refuse_every(false);
    assert!(both, "both threads of the start park");
    assert!(stands, "the premise: the refusal stands behind both parks");
    assert_eq!(parks.polling.load(ORDER), 1, "the polling thread's notice");
    assert_eq!(parks.starter.load(ORDER), 2, "the starter's notice");
    let refused_at = parks.refused_at.load(ORDER);
    assert_ne!(refused_at, 0, "the premise: the refusal was set");
    assert_eq!(
        parks.answered.load(ORDER),
        refused_at,
        "the polling thread's allocation calls from the refusal to its function's answer"
    );
    assert_eq!(
        parks.polled.load(ORDER),
        refused_at,
        "the polling thread's allocation calls from the refusal to its park"
    );
    assert_eq!(
        parks.refused.load(ORDER),
        0,
        "the starter's requests of the allocator under the refusal"
    );
    let steps = parks.steps.get().expect("the start reached its stages");
    assert_eq!(steps.clears(), 1, "the function is asked once");
    assert_eq!(
        steps.behind_asking(),
        Some(LIVE),
        "nothing is written to the function"
    );
    // What the release gave back: the release steps the stages recorded, the arenas they gave back, the unmaps the arena's platform took and the ranges of the arena that stand mapped.
    let memory = steps.memory();
    let (downs, given_back) = (steps.read().1, steps.given_back());
    let (unmaps, live) = (memory.calls(Op::Unmap).len(), memory.live());
    if whole {
        assert_eq!(
            steps.asked_at(),
            Some(downs),
            "the release ran to its end ahead of the asking"
        );
        assert_eq!((given_back, live), (1, 0), "the arena is given back");
    } else {
        assert_eq!(
            (downs, given_back, unmaps),
            (0, 0, 0),
            "the release is held at the port's stop: no finish and no unmap"
        );
        assert_ne!(live, 0, "the arena stands mapped");
    }
    assert_eq!(held_at(&site.entry()), laid(), "the mark stands");
    let end = site.client.state.join("end");
    assert!(
        !end.exists(),
        "a start that did not come up has no end record"
    );
    assert!(!start.is_finished(), "the start ended behind its park");
    std::mem::forget(start);
}

/// A failed start whose network function is not shown stopped parks both its threads with nothing asked of the allocator, and publishes no end record. The function is in reach of memory from the environment's native initialization on, so an allocation that fails ends the process over a device that can still write the memory the process hands back. In a child process of the case's own, a `start-fail` runs as [`parks_under_a_refusal`] runs it. The scripted environment's stage has the test allocator refuse every allocation of the process and refuses the start as a failed initialization. The polling thread releases, asks its function once, is answered that the function is not shown stopped, tells the containment and parks; the starter returns on the containment's notice and parks. The release ran to its end ahead of the asking: the arena was given back and no range of it stands mapped.
///
/// The case rejects a polling thread that arms its starter's hold for such a start: it then boxes its refusal and copies the release's list, and the starter publishes an end record, each of which meets the refusal and ends the child. It rejects a reservation on either thread that is tried and whose failure is ignored, which the counts read.
#[cfg(all(debug_assertions, not(loom)))]
#[cfg_attr(
    miri,
    ignore = "the packet layout comes from a native size computation"
)]
#[test]
fn a_failed_start_over_a_live_function_parks_both_its_threads_with_every_allocation_refused() {
    run_in_scratch(REFUSED, DEADLINE, || {
        let armed = |process: &Process, mut refuse: Box<dyn FnMut()>| {
            let initialization = Box::new(move |_: &_| {
                refuse();
                EnvError::Init(-libc::EIO)
            });
            process.script.initialization.replace(Some(initialization));
        };
        parks_under_a_refusal((Stage::Environment, None), armed, true);
    });
}

/// A start whose port's attach is refused over a function that is not shown stopped parks both its threads with nothing asked of the allocator from the attach's refusal on. Behind a refused attach the release's first stage is the caller's own stop, which stands ahead of the stop of the function, and the client program's observer reads its second count where it is told that the release begins: the hugepage count's directory names, a map's inserts and a copy, each asked of the allocator with the function in reach. In a child process of the case's own, a `start-fail` runs as [`parks_under_a_refusal`] runs it, with the setup granted: the scripted attach has the test allocator refuse every allocation of the process where it refuses, for a port whose identity the environment does not show. The release asks the function once, inside its port's stop stage, is answered that the function is not shown stopped and is held there, with the refusal standing through both parks: the polling thread tells the containment and parks, and the starter parks. Nothing is given back under a function in reach: the stages record no release step, so the environment is not finished, and the arena's platform took no unmap and holds the arena mapped.
///
/// The case rejects a caller's stage that tells its observer of the release ahead of the port's stop for a start that did not come up: the second count meets the refusal and ends the child with the function in reach and nothing parked. It rejects a port's stop stage that forms its claim's refusal on the heap, which ends the child the same way, and a release that goes on to the environment's finish or the arena's unmap behind a stop that is not shown.
#[cfg(all(debug_assertions, not(loom)))]
#[cfg_attr(
    miri,
    ignore = "the packet layout comes from a native size computation"
)]
#[test]
fn a_refused_attach_over_a_live_function_parks_both_its_threads_with_every_allocation_refused() {
    run_in_scratch(REFUSED_ATTACH, DEADLINE, || {
        let armed = |process: &Process, refuse: Box<dyn FnMut()>| {
            process.script.at_refused_attach.replace(Some(refuse));
        };
        let identity = Some(Plant::Attach(PortError::Identity));
        parks_under_a_refusal((Stage::PortAttach, identity), armed, false);
    });
}

/// A case whose start parks leaves no directory in its parent's scratch base or in its parent's home. A parked thread never drops what it holds: the scripted process's function and host directories, which its case cannot name, stay where the child made them, under its scratch base, and so do the client's directories, which stand under its home. So each such case runs its start in a child whose scratch base and whose home are directories of that child's own, which the case's parent removes once it has reaped the child ([`run_in_scratch`]). In a child process of this case's own, whose two bases hold nothing else, each of those cases runs as its parent's side, on a thread that bears its name: it makes its child's directory under this scratch base, runs its child there and removes the directory. Behind each of them both bases hold what they held.
///
/// The case rejects a parked case that runs its child over its parent's own scratch base, as a plain child of one case does, and a child that is given a scratch base of its own and its parent's home: the directories of the parked threads then outlive that child in one base or the other.
#[cfg(all(debug_assertions, not(loom)))]
#[cfg_attr(
    miri,
    ignore = "the packet layout comes from a native size computation"
)]
#[test]
fn a_case_whose_start_parks_leaves_no_directory_in_its_parent_s_scratch_base() {
    run_in_scratch(SWEPT, 8 * DEADLINE, || {
        let home = std::env::var_os("HOME").expect("the case's own home");
        let bases = [crate::bind::fixture::temp_base(), PathBuf::from(home)];
        // Every entry under the two bases, at any depth: the client's directories stand some levels under the home.
        let stands = || {
            let mut found = Vec::new();
            let mut left = bases.to_vec();
            while let Some(directory) = left.pop() {
                let entries = std::fs::read_dir(&directory).expect("a directory under a base");
                for entry in entries {
                    let entry = entry.expect("an entry under a base");
                    if entry.file_type().is_ok_and(|kind| kind.is_dir()) {
                        left.push(entry.path());
                    }
                    found.push(entry.path());
                }
            }
            found.sort();
            found
        };
        let stood = stands();
        let cases: [(&str, fn()); 7] = [
            (
                SECOND_START,
                a_start_behind_the_end_of_a_contained_start_s_process_is_held_off_by_the_mark_of_its_mappings_and_its_boot_alone,
            ),
            (
                PARKED,
                a_start_that_parks_with_its_function_in_reach_keeps_its_mark_behind_a_release_that_ran_to_its_end,
            ),
            (
                PARKED_HELD,
                a_start_that_parks_with_its_function_in_reach_behind_a_held_unmap_shows_no_arena_given_back,
            ),
            (
                REFUSED,
                a_failed_start_over_a_live_function_parks_both_its_threads_with_every_allocation_refused,
            ),
            (
                REFUSED_ATTACH,
                a_refused_attach_over_a_live_function_parks_both_its_threads_with_every_allocation_refused,
            ),
            (
                super::UNSHOWN,
                super::a_start_whose_function_s_clear_cannot_be_shown_is_contained_and_parks_with_no_end_record,
            ),
            (
                super::UNARMED,
                super::a_start_that_did_not_come_up_ignores_the_terminal_s_signals_ahead_of_its_containment_s_notice,
            ),
        ];
        for (id, case) in cases {
            let named = std::thread::Builder::new().name(id.to_owned());
            let ran = named.spawn(case).expect("a thread of the case's name");
            assert!(ran.join().is_ok(), "{id}: the case over these bases");
            assert_eq!(
                stands(),
                stood,
                "{id}: what its child left under the two bases"
            );
        }
    });
}

/// A lift that fails can leave the mark, and the start ends at 1 with a line that names the reboot, behind an end record that reads a release that ran to its end: the polling thread's rename of the mark's entry fails, the mark stands at its name, and the next start in this boot reads it.
///
/// The case rejects a start that ends at 0 beside a mark it could not lift, one that says nothing of it, and one that writes the failed lift into its end record's verdict, which `stop` and `check` read.
#[cfg_attr(
    miri,
    ignore = "the packet layout comes from a native size computation"
)]
#[test]
fn a_start_whose_mark_is_not_lifted_ends_at_one_and_names_the_reboot() {
    crate::exact_child::run(UNLIFTED, DEADLINE, || {
        let site = Site::new();
        let failing = vec![(RecordStep::Rename, Outcome::Errno(libc::EIO))];
        let ran = started(&site, &site.client.start, None, failing);
        assert_eq!(ran.status, 1, "{:?} {:?}", ran.heard, ran.said);
        let end = record(&site.client.state, "end");
        assert_eq!(value(&end, "held"), "none", "the release ran to its end");
        assert_eq!(value(&end, "ok"), "true", "no word of the mark");
        let named = |line: &String| {
            line.contains(MARK) && line.contains("reboot the host before the next start")
        };
        assert_eq!(ran.said.iter().filter(|line| named(line)).count(), 1);
        assert_eq!(held_at(&site.entry()), laid(), "the mark stands");
    });
}
