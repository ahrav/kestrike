//! The program's steps over scripted stages and a scripted count reader:
//! the words, the three counts and the reading ahead of the arena's
//! release with the place each is read at, the
//! status each step ends at, the arena's backing pages the count behind the
//! arena's stage is held to, the two records, the check's line, and, each
//! in a process of its own, the service manager's ready and stop reaching a
//! served start and a served start whose output streams take no byte. Two
//! cases run a start through the process's own admission,
//! over directories with no mappings file, for its wait for the state
//! directory's lock.

use std::collections::VecDeque;
use std::ffi::OsString;
use std::fs::{File, Permissions};
use std::io::{BufRead, Write};
use std::net::Ipv4Addr;
use std::os::fd::{AsRawFd, FromRawFd, OwnedFd};
use std::os::linux::net::SocketAddrExt;
use std::os::unix::fs::{DirBuilderExt, MetadataExt, OpenOptionsExt, PermissionsExt};
use std::os::unix::net::{SocketAddr, UnixDatagram};
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::atomic::{AtomicBool, AtomicI32, AtomicU64, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, OnceLock, mpsc};
use std::time::{Duration, Instant};

use super::bringup::{Native, ReleaseStage, Stage, Stages};
use super::bringup_tests::{
    self, Hooks, Plant, Process, Seen, Steps, also_under_a_refused_temporary_directory,
    hosted_guarded, hosted_started, run_in_scratch,
};
use super::dataplane_tests::{COVERS, MOUNTS, REFUSED_VALUES, SHARED_ID, mappings, written_with};
use super::ena::PortError;
use super::hosted::runtime::HELD_IN_REACH;
use super::hosted::{
    ACCEPTS, Counts, Credential, Failure, Free, Given, HANDOFF, HELD_CONTAINED, HELPERS,
    KeyFunction, Kind, Locked, PrincipalKey, START_WORDS, Slot, Start, StartError, Step, Stream,
    Streams, Supervision, UNBLOCKED, Unserved, answered, check, credential as credential_of,
    free_hugepages, native, native_stages, notified, parse, printed, run_client, served_run,
    within,
};
use crate::bind::fixture::{Live, StandInOverflow};
use crate::bind::record_step::{RecordStep, SCRIPT, Script, Scripted as Outcome};
use crate::bind::{HeldDirectory, Host, Mappings, OwnerLock, Trusted};
use crate::net::serving::Serving;
use crate::net::{Caps, ClientConfig, FetchConfig, UploadConfig};
use crate::storage::{CpuSet, HugepageSize, LinuxPlatform, PoolKind};

mod boot_mark;
mod host_counts;
mod identity;
mod interrupted_notify;
mod judged_directory;
mod kept_log;
mod level;
mod lock_fixture;
mod proc_rule;
mod record_bound;
mod two_mounts;
mod unlocked_check;
mod unread_causes;

/// The libtest IDs of the cases that take SIGTERM, under which a child process runs each body.
const SERVED: &str =
    "native::hosted_tests::the_service_manager_s_ready_and_stop_reach_a_served_start";
const INTERRUPTED: &str = "native::hosted_tests::a_sigint_behind_ready_stops_a_served_start_as_the_service_manager_s_stop_does";
const HUNG_UP: &str = "native::hosted_tests::a_sighup_behind_ready_stops_a_served_start_as_the_service_manager_s_stop_does";
const EARLY: &str = "native::hosted_tests::a_stop_asked_for_ahead_of_ready_ends_a_served_start_behind_its_ready_line";
const UNTOLD: &str = "native::hosted_tests::a_served_start_that_cannot_tell_the_service_manager_releases_and_ends_at_one";
const FAULTED: &str = "native::hosted_tests::a_served_start_whose_listener_fails_behind_ready_stops_releases_and_ends_at_one";
const UNGUARDED: &str =
    "native::hosted_tests::a_start_the_signal_guard_refuses_gives_its_locks_back";
const SECOND: &str = "native::hosted_tests::a_second_start_in_one_process_is_refused_at_once_and_leaves_the_first_start_s_handler";
const STALLED: &str = "native::hosted_tests::a_ready_line_its_stream_does_not_take_leaves_ready_unreported_and_the_start_releases";
const UNFLUSHED: &str = "native::hosted_tests::a_ready_line_whose_flush_does_not_return_leaves_ready_unreported_and_the_start_releases";
const CUT: &str = "native::hosted_tests::a_ready_line_cut_short_of_its_line_feed_leaves_ready_unreported_and_the_start_releases";
const UNSAID: &str =
    "native::hosted_tests::an_untold_start_ends_and_exits_while_its_error_stream_takes_no_line";
const UNPUBLISHED: &str = "native::hosted_tests::an_unpublished_ready_ends_and_exits_while_the_error_stream_takes_no_line";
const UNENDED: &str =
    "native::hosted_tests::a_served_start_ends_at_zero_though_its_stream_takes_no_end_line";
const DRAINED: &str = "native::hosted_tests::a_served_start_over_a_pipe_that_is_read_prints_both_lines_and_ends_at_zero";
const LOGGED: &str =
    "native::hosted_tests::the_environment_s_native_log_goes_out_behind_the_end_record";
const SWEPT: &str = "native::hosted_tests::an_admitted_start_runs_its_stages_while_the_stream_of_its_sweep_s_lines_takes_no_byte";
const MASKED: &str =
    "native::hosted_tests::a_served_start_writes_each_line_with_the_write_signals_blocked";
/// The libtest ID of the case that reads the list of the lines' helpers' handles, under which a child process runs its body, so the list holds that case's helpers alone.
const KEPT_HELPERS: &str = "native::hosted_tests::a_lines_helper_s_handle_is_kept_from_its_start_and_no_call_joins_a_helper_inside_its_write";
/// The libtest IDs of the cases with a start that parks its thread for good, or that a wrong form of the rule parks, under which a child process runs each body, so a parked thread ends with that process.
const HELD_SERVE: &str =
    "native::hosted_tests::a_serve_whose_counts_do_not_return_or_whose_release_holds_ends_at_one";
const HELD_CHECK: &str =
    "native::hosted_tests::check_prints_ok_only_for_an_equal_count_and_a_complete_release";
const HELD_REFUSED: &str = "native::hosted_tests::a_refused_start_whose_release_holds_ends_at_one_where_its_function_reads_stopped";
const HELD_UNREAD: &str = "native::hosted_tests::a_start_whose_release_holds_at_the_finish_or_ahead_of_it_publishes_no_view_reading";
const UNSHOWN: &str = "native::hosted_tests::a_start_whose_function_s_clear_cannot_be_shown_is_contained_and_parks_behind_its_end_record";
const UNARMED: &str = "native::hosted_tests::a_start_that_did_not_come_up_ignores_the_terminal_s_signals_ahead_of_its_containment_s_notice";
const UNSHOWN_SERVE: &str = "native::hosted_tests::a_served_start_that_stopped_behind_a_held_pool_and_an_unshown_clear_parks_behind_its_end_record";
const UNSTOPPED_RETURNS: &str = "native::hosted_tests::a_failed_start_that_stopped_no_port_clears_its_function_s_bus_mastering_once_and_returns";
const STOPPED: &str = "native::hosted_tests::a_start_that_proved_its_port_s_stop_or_probed_no_function_makes_no_clear_and_returns";
const UNWOUND_COUNT: &str = "native::hosted_tests::a_start_in_reach_whose_starter_unwinds_at_its_last_count_still_parks_with_the_notice";
const UNWOUND_READY: &str = "native::hosted_tests::a_served_start_in_reach_whose_ready_step_unwinds_its_starter_still_parks_with_the_notice";
const UNWOUND_CONTAINED: &str = "native::hosted_tests::a_served_start_whose_ready_step_unwinds_behind_a_contained_stop_still_parks";
const ARMED: &str = "native::hosted_tests::a_start_in_reach_ignores_sigint_sighup_and_sigquit_from_its_end_record_s_attempt_on";
const CONTAINED: &str = "native::hosted_tests::a_start_whose_port_s_driver_stop_fails_returns_contained_and_leaves_its_polling_thread_held";
const TURN_UNWOUND: &str = "native::hosted_tests::a_served_start_whose_turn_unwinds_ignores_the_terminal_s_signals_ahead_of_its_containment_and_releases";
const CONTAINED_GUARD: &str =
    "native::hosted_tests::a_guarded_start_that_is_contained_parks_its_starter";
const DEADLINE: Duration = Duration::from_secs(60);

/// The time inside which a start that returned would have told its return, for a case that holds that none came behind a park.
const UNRETURNED: Duration = Duration::from_millis(200);

/// The scripted network function's command register as the fixture makes it, which is how the environment's probe leaves a function: memory decoding, bus-master enable and interrupt disable.
pub(super) const LIVE: u16 = 0x0406;
/// Bus-master enable in the command register.
const BUS_MASTER: u16 = 0x0004;
/// [`LIVE`] with bus mastering off.
pub(super) const QUIET: u16 = LIVE & !BUS_MASTER;

/// A peer the fixture's inventory records a next hop for, and one it records none for.
const ROUTED: &str = "10.0.2.7:9000";
const UNROUTED: &str = "10.0.3.3:9000";
/// A second owner of the cases' shard: its peer, for which the fixture's inventory records no next hop, and its endpoint identifier.
const STANDBY: &str = "10.0.2.8:9000";
const STANDBY_ENDPOINT: &str = "14745602";
/// The identity the scripted starts carry in their records.
const RUN: &str = "7c9e6679-7425-40de-944b-e07fc1f90ae7";

/// The acquisition and release steps the scripted stages record for a
/// start that came up and stopped; the runtime's own stage records none.
/// The runtime takes its port out of the transport itself where its body
/// ends, so the release records no step for that.
const UPS: usize = 14;
const DOWNS: usize = 9;

/// A fresh directory of this user's own, mode 0700, as an entry of the
/// crate's checked scratch base.
fn scratch(name: &str) -> PathBuf {
    let base = crate::bind::fixture::temp_base();
    crate::scratch::own_dir(&base, &format!("hosted-{name}"), 0o700)
}

const BASED: &str =
    "native::hosted_tests::a_case_s_state_directory_is_an_entry_of_the_checked_scratch_base";

/// A case's state directory grants group and others nothing and is an
/// entry of the checked scratch base, so no other user can rename it, or a
/// directory on the path to it, under a case that reads its records.
#[test]
fn a_case_s_state_directory_is_an_entry_of_the_checked_scratch_base() {
    also_under_a_refused_temporary_directory(BASED, || {
        let state = scratch("base");
        let base = crate::bind::fixture::temp_base();
        assert_eq!(state.parent(), Some(base.as_path()), "the cases' base");
        let mode = std::fs::metadata(&state).unwrap().mode();
        assert_eq!(mode & 0o077, 0, "the state directory: {mode:o}");
        let _ = std::fs::remove_dir_all(&state);
    });
}

/// The pools of the bring-up cases' configuration, which back the arena
/// with one page of 2 MiB.
const POOLS: [&str; 3] = [
    "read-response:8x16384",
    "packet-receive:34x16384",
    "packet-header:8x4096",
];
const NINE_PAGES: [&str; 3] = [
    "read-response:1024x16384",
    "packet-receive:34x16384",
    "packet-header:8x4096",
];
/// [`POOLS`] for a start of two owners: under the words' one request slot each owner's client asks 32 fetch boxes, and the load holds the two together to the receive pool's count less the reserve of 2, so the pool holds 66.
const POOLS_OF_TWO: [&str; 3] = [POOLS[0], "packet-receive:66x16384", POOLS[2]];
/// The receive pool's count and the reserve that [`words`] state: the 34 buffers of [`POOLS`], of which `--reserve` keeps 2. The scripted stages of a start of those words hold what they are given to this pair. It is written here as numbers and not read from the start's words, which the code under test reads: a reader that loses one of the two words gives the stages another pair than this one.
const SIZES: (u32, u32) = (34, 2);
/// [`SIZES`] for the words of [`start_of_two`]: the 66 buffers of [`POOLS_OF_TWO`], of which `--reserve` keeps 2.
const SIZES_OF_TWO: (u32, u32) = (66, 2);
const UNIT_BUDGET: (&str, &str) = ("--engine-bytes", "67108864");

/// A mappings' directory of a case's own: a fresh entry of the checked
/// scratch base, which goes when this value drops.
struct Bound(PathBuf);

impl Bound {
    /// The directory with its lock, which a scripted start is given and
    /// lays and lifts its mark of the boot under.
    fn locked() -> (Self, OwnerLock) {
        let directory = scratch("bound");
        let lock = OwnerLock::acquire(&directory).unwrap();
        (Self(directory), lock)
    }
}

impl Drop for Bound {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// The words of `step` for the client `state` addresses and `peer`, with
/// the size words of the bring-up cases' configuration.
fn words(step: &str, state: &Path, peer: &str) -> Vec<OsString> {
    words_over(step, state, peer, &POOLS)
}

/// [`words`] with `pools` as the arena's pools.
fn words_over(step: &str, state: &Path, peer: &str, pools: &[&str]) -> Vec<OsString> {
    let state = state.to_str().unwrap();
    let head = [
        step,
        "--state",
        state,
        "--mappings",
        "/var/lib/kestrike/client/mappings",
        "--peer",
        peer,
        "--shard",
        "7",
        "--principal",
        "3089",
        "--endpoint",
        "14745601",
        "--key-file",
        "/var/lib/kestrike/client/principal.key",
        "--slots",
        "1",
        "--idle-sleep-us",
        "50000",
    ];
    let sizes = [
        "--page",
        "2M",
        "--node",
        "0",
        "--reserve",
        "2",
        "--descriptors",
        "6",
        "--batch",
        "4",
        "--port",
        "7000",
        "--hugepage-dir",
        "/dev/hugepages",
        "--engine-bytes",
        "16777216",
        "--recovery-ms",
        "60000",
        "--teardown-ms",
        "45000",
        "--no-iommu",
        "refused",
    ];
    let pools = pools.iter().flat_map(|pool| ["--pool", *pool]);
    let words = head.into_iter().chain(pools).chain(sizes);
    words.map(OsString::from).collect()
}

fn start_of(step: &str, state: &Path, peer: &str) -> (Kind, Start) {
    start_with(step, state, peer, &[])
}

/// The start that `words` name with the words `more` behind them.
fn start_behind(mut words: Vec<OsString>, more: &[&str]) -> (Kind, Start) {
    words.extend(more.iter().map(OsString::from));
    match parse(words) {
        Ok(Step::Start(kind, start)) => (kind, start),
        other => panic!("the words name a start: {other:?}"),
    }
}

/// The start that [`words`] name for `owner` with a second owner behind it, over [`POOLS_OF_TWO`]: `standby` as a further `--peer`, and [`STANDBY_ENDPOINT`] as a further `--endpoint`.
fn start_of_two(step: &str, state: &Path, owner: &str, standby: &str) -> (Kind, Start) {
    let second = ["--peer", standby, "--endpoint", STANDBY_ENDPOINT];
    start_behind(words_over(step, state, owner, &POOLS_OF_TWO), &second)
}

/// The fixture's inventory with a next hop for [`STANDBY`]'s address beside the one it records. Both addresses stand outside the inventory's subnet, so each hop is the subnet's router, under the one MAC the fixture records for it: the strict read of a mappings file refuses a second MAC for one hop address.
fn mappings_of_two() -> Mappings {
    let mut inventory = mappings(false);
    let eni = inventory.eni.as_mut().expect("the fixture binds an ENI");
    let (_, router) = eni.next_hops[0];
    eni.next_hops.push((Ipv4Addr::new(10, 0, 2, 8), router));
    inventory
}

/// [`start_of`] with the value of each word of `changed` replaced.
fn start_with(step: &str, state: &Path, peer: &str, changed: &[(&str, &str)]) -> (Kind, Start) {
    start_over(step, state, peer, &POOLS, changed)
}

/// [`start_with`] with `pools` as the arena's pools.
fn start_over(
    step: &str,
    state: &Path,
    peer: &str,
    pools: &[&str],
    changed: &[(&str, &str)],
) -> (Kind, Start) {
    let mut words = words_over(step, state, peer, pools);
    for (name, value) in changed {
        let at = words.iter().position(|word| word == name).unwrap();
        words[at + 1] = value.into();
    }
    match parse(words) {
        Ok(Step::Start(kind, start)) => (kind, start),
        other => panic!("the words name a start: {other:?}"),
    }
}

fn held(state: &Path) -> HeldDirectory {
    HeldDirectory::open(state).unwrap()
}

/// The credential the cases start under: a key no owner holds, at the key file's epoch.
fn credential() -> Credential {
    Credential {
        key: PrincipalKey::from_bytes([0x6B; 32]),
        epoch: crate::host::keys::EPOCH,
    }
}

/// This process's user.
fn user() -> u32 {
    std::fs::metadata("/proc/self").unwrap().uid()
}

/// The rule of trust a step of this process's user reads on this host.
fn trusted() -> Trusted {
    Trusted::read(user()).unwrap()
}

/// A count of `pages` free 2 MiB pages and no free 1 GiB page.
fn free(pages: u64) -> Option<Free> {
    Some(Free::from([(2048, pages), (1_048_576, 0)]))
}

/// The counts of a start whose arena's stage takes the one page the cases'
/// arena backs and whose environment's stage takes none, around `first`,
/// `second` and `third`, for a start whose release reaches its arena: the
/// reading ahead of the arena's release finds that one page still out.
fn no_share(first: Option<Free>, second: Option<Free>, third: Option<Free>) -> Vec<Option<Free>> {
    vec![first, free(9), free(9), second, free(9), third]
}

/// [`no_share`] without the reading ahead of the arena's release: the five counts of a start whose release holds ahead of its arena's release, or stays contained there, and so makes no reading at that place, and the five a helper takes that scripts that reading itself.
fn no_share_five(
    first: Option<Free>,
    second: Option<Free>,
    third: Option<Free>,
) -> [Option<Free>; 5] {
    [first, free(9), free(9), second, third]
}

/// The acquisition and release steps the scripted stages had recorded at each read of a served start: the reading ahead of the arena's release stands where every release step is recorded but the arena's.
const SERVED_READS: [(usize, usize); 6] = [
    (0, 0),
    (1, 0),
    (2, 0),
    (UPS, 0),
    (UPS, DOWNS - 1),
    (UPS, DOWNS),
];

/// The pairs of `state`'s record `name`, in the file's order.
fn record(state: &Path, name: &str) -> Vec<(String, String)> {
    let text = std::fs::read_to_string(state.join(name)).unwrap();
    let pair = |line: &str| {
        let (key, value) = line.split_once('=').unwrap();
        (key.to_owned(), value.to_owned())
    };
    text.lines().map(pair).collect()
}

fn value(record: &[(String, String)], key: &str) -> String {
    let found = record.iter().find(|(name, _)| name == key);
    found.map_or_else(
        || panic!("the record holds {key}"),
        |(_, value)| value.clone(),
    )
}

/// What one scripted start showed.
struct Shown {
    /// Whether the start ended by its rule for 0.
    ok: bool,
    /// Whether its ready step ran.
    reported: bool,
    /// The acquisition and release steps the scripted stages had recorded when the ready step ran.
    ready_at: Option<(usize, usize)>,
    /// The acquisition and release steps the scripted stages had recorded at each count read, in order.
    reads: Vec<(usize, usize)>,
    /// The lines the start returned for the error stream, in order.
    said: Vec<String>,
    /// Whether the scripted process, and with it any mock its stages made over the start's arena, outlived the start.
    kept: bool,
    /// How often the start asked its stages to show the scripted network function stopped, its bus mastering off and no request of its own pending.
    clears: usize,
    /// The release steps the scripted stages had recorded where the start first asked that; `None` where it asked nothing.
    asked: Option<usize>,
    /// The scripted function's command register as the start's stages left it.
    function: Option<u16>,
    /// The containments the start asked its supervisor for.
    contained: u32,
    ran_contained: bool,
}

/// What a case keeps of the scripted process its start's polling thread builds: the count of the steps its script records, and its supervisor; and what it gives that process: the command register its scripted network function reads from the environment's stage on, where the case sets one, whether that function's command register refuses its open where the start claims it, whether it has no `reset` entry by then, and whether the scripted environment holds no port at the recorded address; whether the access the start claims to that register takes no write, and whether the scripted host stands in the physical-address posture, which the start's words then admit; and whether the case's own ready step panics where a start that came up reports ready.
#[derive(Default)]
struct Scene {
    steps: OnceLock<Arc<Steps>>,
    supervisor: OnceLock<Arc<super::registration_tests::Recorder>>,
    function: Option<u16>,
    unopenable: bool,
    resetless: bool,
    unheld: bool,
    late: bool,
    foreign: bool,
    seen: Option<[Seen; 3]>,
    ready_panics: bool,
    /// Whether the start's ready step was entered: set there, ahead of what the step then does.
    readied: std::sync::atomic::AtomicBool,
    unwritable: bool,
    physical: bool,
    /// Both roads on which the kernel moves a huge page stand open on the scripted host.
    movable: bool,
    /// The mount table the scripted host shows the start: `Some(Some(text))` writes `text` as its table, and `Some(None)` removes the table.
    table: Option<Option<String>>,
    /// The receive pool's count and the reserve the scripted stages are to be given, where the case's words state another pair than [`SIZES`]: [`SIZES_OF_TWO`] for a start of two owners.
    sized: Option<(u32, u32)>,
    /// What the case does on the polling thread where that thread has built its scripted process, once: the place where a case gives that thread its park's witness, or scripts what the process's stages run.
    built: Mutex<Option<Built>>,
    /// The outcomes the case scripts for the steps of the records its starter writes, each taken by the next occurrence of its step: the ready record's steps stand ahead of the end record's.
    records: Vec<(RecordStep, Outcome)>,
}

/// A case's act on its start's polling thread, over the scripted process that thread built ([`Scene::built`]).
type Built = Box<dyn FnOnce(&Process) + Send>;

impl Scene {
    /// Takes what the case keeps of `process`, on the polling thread that built it.
    fn keep(&self, process: &Process) {
        let _ = self.steps.set(Arc::clone(&process.script.counted));
        let _ = self.supervisor.set(Arc::clone(&process.supervisor));
        let built = self.built.lock().unwrap().take();
        if let Some(built) = built {
            built(process);
        }
    }

    /// The acquisition and release steps the scripted stages have recorded; none ahead of the polling thread's first stage.
    fn steps(&self) -> (usize, usize) {
        self.steps.get().map_or((0, 0), |steps| steps.read())
    }

    /// Whether the scripted process outlived its start: the script, which its stages and its caller's stage hold, still holds the count the case keeps.
    fn kept(&self) -> bool {
        self.steps
            .get()
            .is_some_and(|steps| Arc::strong_count(steps) > 1)
    }

    /// The containments the start asked its supervisor for.
    fn contained(&self) -> u32 {
        self.supervisor
            .get()
            .map_or(0, |supervisor| supervisor.requests())
    }

    /// How often the start asked its stages to show the scripted network function stopped, its bus mastering off and no request of its own pending.
    fn clears(&self) -> usize {
        self.steps.get().map_or(0, |steps| steps.clears())
    }

    /// The release steps the scripted stages had recorded where the start first asked that; `None` where it asked nothing.
    fn asked(&self) -> Option<usize> {
        self.steps.get().and_then(|steps| steps.asked_at())
    }

    /// The scripted function's command register as the start's stages left it where they dropped.
    fn left(&self) -> Option<u16> {
        self.steps.get().and_then(|steps| steps.function())
    }

    /// The scripted function's command register as it read behind the last asking that returned, for a start whose polling thread parks with its stages standing.
    fn behind_asking(&self) -> Option<u16> {
        self.steps.get().and_then(|steps| steps.behind_asking())
    }
}

/// A count reader for a start's two threads over `read`, the case's own reader.
fn reader(read: impl FnMut() -> Option<Free> + Send + 'static) -> Counts {
    Arc::new(Mutex::new(read))
}

/// One start of `step` over fresh scripted stages with `fail` and `plant`,
/// reading `counts` in order. `ready` is what its ready step answers.
fn run_start(
    step: &str,
    state: &Path,
    peer: &str,
    script: (Option<Stage>, Option<Plant>),
    counts: &[Option<Free>],
    ready: bool,
) -> Shown {
    run_given(Scene::default(), step, state, peer, script, counts, ready)
}

/// [`run_start`] with `scene` as what the case gives the scripted process.
fn run_given(
    scene: Scene,
    step: &str,
    state: &Path,
    peer: &str,
    script: (Option<Stage>, Option<Plant>),
    counts: &[Option<Free>],
    ready: bool,
) -> Shown {
    let (kind, start) = start_of(step, state, peer);
    let (scene, state) = (Arc::new(scene), held(state));
    let inventory = mappings(false);
    run_scene(
        &scene,
        (kind, &start),
        &state,
        &inventory,
        script,
        counts,
        ready,
    )
}

/// [`run_start`] for the start `kind` of `start`'s words, with `state` as
/// the state directory it holds open, over the fixture's inventory.
fn run_in(
    kind: Kind,
    start: &Start,
    state: &HeldDirectory,
    script: (Option<Stage>, Option<Plant>),
    counts: &[Option<Free>],
    ready: bool,
) -> Shown {
    run_over(kind, start, state, &mappings(false), script, counts, ready)
}

/// [`run_in`] over `inventory` as the mappings the start is given.
fn run_over(
    kind: Kind,
    start: &Start,
    state: &HeldDirectory,
    inventory: &Mappings,
    script: (Option<Stage>, Option<Plant>),
    counts: &[Option<Free>],
    ready: bool,
) -> Shown {
    let scene = Arc::new(Scene::default());
    run_scene(
        &scene,
        (kind, start),
        state,
        inventory,
        script,
        counts,
        ready,
    )
}

/// [`run_over`] for `start`, a start's kind and words, with `scene` as what the case gives the scripted process and keeps of it.
fn run_scene(
    scene: &Arc<Scene>,
    (kind, start): (Kind, &Start),
    state: &HeldDirectory,
    inventory: &Mappings,
    (fail, plant): (Option<Stage>, Option<Plant>),
    counts: &[Option<Free>],
    ready: bool,
) -> Shown {
    let scene = Arc::clone(scene);
    // The scripted counts and, for each read, the steps the stages had recorded: the two threads of the start read in one order.
    let script = Arc::new(Mutex::new((VecDeque::from(counts.to_vec()), Vec::new())));
    let read = {
        let (scene, script) = (Arc::clone(&scene), Arc::clone(&script));
        reader(move || {
            let mut script = script.lock().unwrap();
            script.1.push(scene.steps());
            script.0.pop_front().expect("a count the case scripted")
        })
    };
    let prepare = {
        let scene = Arc::clone(&scene);
        // The scripted stages hold the receive ring's bound and the reserve they are given to the pair the case's fixture states, `SIZES` where the scene names none.
        let sizes = scene.sized.unwrap_or(SIZES);
        move |process: &Process| {
            process.script.sized.set(Some(sizes));
            process.script.fail.set(fail);
            process.script.plant.set(plant);
            process.script.function.set(scene.function);
            process.script.unopenable.set(scene.unopenable);
            process.script.resetless.set(scene.resetless);
            process.script.unheld.set(scene.unheld);
            process.script.late.set(scene.late);
            process.script.foreign.set(scene.foreign);
            process.script.seen.set(scene.seen);
            process.script.unwritable.set(scene.unwritable);
            process.script.physical.set(scene.physical);
            process.script.movable.set(scene.movable);
            process.script.table.replace(scene.table.clone());
            scene.keep(process);
            Hooks::default()
        }
    };
    let mut ready_at = None;
    let given = Given {
        kind,
        words: start,
        credential: &credential(),
        run: RUN,
        state,
        mappings: inventory,
    };
    let (_bound, lock) = Bound::locked();
    let ran = hosted_started(given, lock, prepare, &read, |_, _| {
        ready_at = Some(scene.steps());
        scene.readied.store(true, Ordering::SeqCst);
        assert!(!scene.ready_panics, "the case's ready step panics");
        ready
            .then_some(())
            .ok_or_else(|| Unserved::Unready("the case's ready step reports none".to_owned()))
    });
    let (unread, reads) = std::mem::take(&mut *script.lock().unwrap());
    assert!(unread.is_empty(), "the start read every scripted count");
    let ran_contained = ran.is_none();
    Shown {
        ok: ran.as_ref().is_some_and(|ran| ran.ok),
        reported: ready_at.is_some(),
        ready_at,
        reads,
        said: ran.map(|ran| ran.unsaid).unwrap_or_default(),
        kept: scene.kept(),
        clears: scene.clears(),
        asked: scene.asked(),
        function: scene.left(),
        contained: scene.contained(),
        ran_contained,
    }
}

/// A start's words give every field of the bring-up cases' configuration,
/// and each step refuses a missing, repeated, unknown or malformed word, a
/// deadline word of zero and a state directory or mappings file that is no
/// absolute path. The words of one owner give a configuration whose every
/// member this case writes out: the program's one client, in a slot that
/// lists it alone, over the bring-up cases' dataplane.
/// The words of two owners give the peers in the words' order, a client
/// for each under the identifier given for its peer and alike in every
/// other value, and a slot that lists both from 0: a start that gives both
/// clients the first identifier, that swaps the two, or whose slot lists
/// the first client alone fails here. A third `--endpoint` is refused.
#[test]
fn a_start_s_words_give_the_configuration_and_each_malformed_word_is_refused() {
    let state = Path::new("/var/lib/kestrike/client/state");
    let (kind, start) = start_of("serve", state, ROUTED);
    assert_eq!(kind, Kind::Serve);
    assert_eq!(start.config(), bringup_tests::config());
    assert_eq!(start.state, state);
    assert_eq!(start.budget, 1 << 24);
    // The word's number is the one slot's declared shard, over the program's one client.
    assert_eq!(start.shard, 7);
    let slots = start.hosted(&credential()).slots;
    assert_eq!(
        slots,
        [Slot {
            shard: 7,
            endpoints: vec![0]
        }]
    );
    // The one client of one owner's words: the words' identity and one slot, a window of 32 fragments with 32 boxes for the slot, the engine's fetch ladder of 30 resends 3 ms apart, 20 upload resends 3 ms apart, four bootstrap resends 5 ms apart, and the words' batch of 4 held to their reserve of 2.
    let client = ClientConfig {
        endpoint: 14_745_601,
        principal: 3_089,
        caps: Caps {
            slots: 1,
            window: 32,
        },
        fetch: FetchConfig {
            retry_us: 3_000,
            attempts: 30,
            window: 32,
            boxes: 32,
        },
        upload: UploadConfig {
            retry_us: 3_000,
            attempts: 20,
        },
        bootstrap_retry_us: 5_000,
        bootstrap_attempts: 4,
        batch: 2,
    };
    let one = start.hosted(&credential());
    assert_eq!(one.clients, [client]);
    assert_eq!(one.dataplane.peers, [(Ipv4Addr::new(10, 0, 2, 7), 9000)]);
    // Every other member of one owner's configuration: the bring-up cases' dataplane under the words' budget, the words' mappings, principal and idle sleep, the cases' key at the key file's epoch, and the program's own table, session policy, key function and supervisor.
    assert_eq!(one.dataplane.config(), bringup_tests::config());
    assert_eq!(one.dataplane.engine_bytes, 1 << 24);
    let mappings = Path::new("/var/lib/kestrike/client/mappings");
    assert_eq!((one.mappings.as_path(), one.principal), (mappings, 3_089));
    assert_eq!((one.key.bytes(), one.key_epoch), (&[0x6B; 32], 1));
    let table = (one.entries, one.metadata_cap, one.body_cap);
    assert_eq!(table, (8, 48, 262_144));
    let policy = (
        one.idle_sleep_us,
        one.backoff_ceiling_us,
        one.silence_floor_us,
    );
    assert_eq!(policy, (50_000, 100_000, 150_000));
    assert_eq!(one.key_function, KeyFunction::KeyNumber);
    assert!(matches!(one.supervisor, Supervision::Parking));
    // Two owners, the unrouted address first: the words' order is the peers' order, whatever the addresses, and the identifier given first is the first peer's, with the size words between the two.
    let (kind, pair) = start_of_two("serve", state, UNROUTED, ROUTED);
    assert_eq!(kind, Kind::Serve);
    let two = pair.hosted(&credential());
    let peers = [[10, 0, 3, 3], [10, 0, 2, 7]].map(|address| (Ipv4Addr::from(address), 9000));
    assert_eq!(two.dataplane.peers, peers);
    let standby = ClientConfig {
        endpoint: 14_745_602,
        ..client
    };
    assert_eq!(two.clients, [client, standby]);
    assert_eq!(
        two.slots,
        [Slot {
            shard: 7,
            endpoints: vec![0, 1]
        }]
    );
    assert_eq!(start_of("start-fail", state, UNROUTED).0, Kind::StartFail);

    let good = words("serve", state, ROUTED);
    // Every word a start admits stands in the line, so the loop below shows each one read: a word the parser admitted and never read would be given with no effect.
    for word in START_WORDS {
        assert!(good.iter().any(|given| given == word), "{word}");
    }
    let name_of = |at: usize| good[at].to_str().unwrap().to_owned();
    // Each option of a start, taken out with its value, and given a second time.
    for at in (1..good.len()).step_by(2) {
        let mut without = good.clone();
        without.drain(at..at + 2);
        let repeats = good[1..]
            .chunks(2)
            .filter(|pair| pair[0] == good[at])
            .count();
        assert_eq!(
            parse(without).is_err(),
            repeats == 1,
            "without {}",
            name_of(at)
        );
        let mut twice = good.clone();
        twice.extend_from_slice(&good[at..at + 2]);
        let many = ["--peer", "--endpoint", "--pool"].contains(&name_of(at).as_str());
        assert_eq!(parse(twice).is_ok(), many, "a second {}", name_of(at));
    }
    // An owner and its standby at the most: a third identifier is refused by the words' reader, with its own sentence.
    let mut third = good.clone();
    for identifier in [STANDBY_ENDPOINT, "14745603"] {
        third.extend(["--endpoint", identifier].map(OsString::from));
    }
    let refused = "--endpoint is given once for each --peer, twice at the most";
    assert_eq!(parse(third), Err(refused.to_owned()));
    let with = |name: &str, value: &str| {
        let mut words = good.clone();
        let at = words.iter().position(|word| word == name).unwrap();
        words[at + 1] = value.into();
        parse(words)
    };
    for (name, value) in [
        ("--state", "state"),
        ("--state", ""),
        ("--mappings", "mappings"),
        ("--mappings", "/var/lib/kestrike/client/other"),
        ("--mappings", "/var/lib/kestrike/client/mappings/"),
        ("--peer", "10.0.2.7"),
        ("--peer", "10.0.2:9000"),
        ("--shard", "seven"),
        ("--shard", "-1"),
        // One more than a shard number holds.
        ("--shard", "4294967296"),
        ("--pool", "packets:8x16384"),
        ("--pool", "read-response:8"),
        ("--page", "4K"),
        ("--node", "100000"),
        ("--reserve", "-1"),
        ("--batch", "four"),
        // One more than a burst of the port carries.
        ("--batch", "65536"),
        ("--engine-bytes", "-1"),
        ("--engine-bytes", "16M"),
        ("--port", "70000"),
        ("--recovery-ms", "1s"),
        // A watched deadline of zero, which each of the two words refuses as the hosted configuration refuses its field.
        ("--recovery-ms", "0"),
        ("--teardown-ms", "0"),
        ("--no-iommu", "maybe"),
    ] {
        let refused = with(name, value).expect_err("a word outside its grammar");
        assert!(refused.starts_with(name), "{name} {value}: {refused}");
    }
    let named = with("--pool", "packets:8x16384").unwrap_err();
    assert_eq!(named, "--pool does not take \"packets:8x16384\"");
    let line = |words: &[&str]| parse(words.iter().map(OsString::from));
    for refused in [
        &[][..],
        &["run"],
        &["run", "--state", "/s"],
        &["serve", "--state"],
        &["serve", "--verbose", "1"],
        &["stop", "--state", "/s"],
        &["stop", "--state", "/s", "--"],
        &["stop", "--state", "s", "--", "true"],
        &["stop", "--", "true"],
        &["check"],
        &["check", "--state", "s"],
        &["check", "--state", "/s", "--", "true"],
        &["check", "--state", "/s", "--state", "/t"],
    ] {
        assert!(line(refused).is_err(), "{refused:?}");
    }
    let mut behind = good.clone();
    behind.extend(["--", "true"].map(OsString::from));
    assert!(parse(behind).is_err(), "a start takes no words behind --");
    let stop = line(&["stop", "--state", "/s", "--", "systemctl", "stop", "unit"]);
    let stopped = Step::Stop {
        state: PathBuf::from("/s"),
        program: "systemctl".into(),
        arguments: ["stop", "unit"].map(OsString::from).to_vec(),
    };
    assert_eq!(stop, Ok(stopped));
    let state = PathBuf::from("/s");
    assert_eq!(line(&["check", "--state", "/s"]), Ok(Step::Check { state }));
}

fn parsed_with(name: &str, value: &str) -> Result<Step, String> {
    let mut words = words("serve", Path::new("/var/lib/kestrike/client/state"), ROUTED);
    let at = words.iter().position(|word| word == name).unwrap();
    words[at + 1] = value.into();
    parse(words)
}

#[test]
fn each_deadline_word_takes_one_second_to_one_day_and_refuses_a_value_outside_that_range() {
    type Field = fn(&Start) -> Duration;
    let fields: [(&str, Field); 2] = [
        ("--recovery-ms", |start| start.recovery),
        ("--teardown-ms", |start| start.teardown),
    ];
    for (name, field) in fields {
        for outside in ["0", "1", "999", "86400001", "18446744073709551615"] {
            assert_eq!(
                parsed_with(name, outside),
                Err(format!("{name} does not take \"{outside}\""))
            );
        }
        for (inside, millis) in [("1000", 1_000), ("86400000", 86_400_000)] {
            let Ok(Step::Start(Kind::Serve, start)) = parsed_with(name, inside) else {
                panic!("{name} takes {inside}");
            };
            assert_eq!(
                field(&start),
                Duration::from_millis(millis),
                "{name} {inside}"
            );
        }
    }
}

#[test]
fn each_number_of_the_client_s_words_is_read_in_its_one_decimal_spelling() {
    let numbers = [
        ("--shard", "7"),
        ("--principal", "3089"),
        ("--endpoint", "14745601"),
        ("--slots", "1"),
        ("--idle-sleep-us", "50000"),
        ("--node", "0"),
        ("--reserve", "2"),
        ("--descriptors", "6"),
        ("--batch", "4"),
        ("--port", "7000"),
        ("--engine-bytes", "16777216"),
        ("--recovery-ms", "60000"),
        ("--teardown-ms", "45000"),
    ];
    for (name, canonical) in numbers {
        assert!(parsed_with(name, canonical).is_ok(), "{name} {canonical}");
        for other in [format!("+{canonical}"), format!("0{canonical}")] {
            assert_eq!(
                parsed_with(name, &other),
                Err(format!("{name} does not take \"{other}\""))
            );
        }
    }
    let Ok(Step::Start(_, start)) = parsed_with("--idle-sleep-us", "0") else {
        panic!("--idle-sleep-us takes 0");
    };
    assert_eq!(start.idle_sleep_us, 0);
    let parts = [
        ("--pool", "read-response:+8x16384"),
        ("--pool", "read-response:8x+16384"),
        ("--pool", "read-response:08x16384"),
        ("--pool", "read-response:8x016384"),
        ("--peer", "10.0.2.7:+9000"),
        ("--peer", "10.0.2.7:09000"),
        ("--peer", "+10.0.2.7:9000"),
        ("--peer", "010.0.2.7:9000"),
    ];
    for (name, other) in parts {
        assert_eq!(
            parsed_with(name, other),
            Err(format!("{name} does not take \"{other}\""))
        );
    }
    let request = |seed: &str, limit: &str| {
        let words = ["fill", "--state", "/s", "--seed", seed, "--limit-ms", limit];
        parse(words.map(OsString::from))
    };
    assert!(matches!(request("7", "1000"), Ok(Step::Ask { .. })));
    for (seed, limit, named) in [
        ("+7", "1000", "--seed does not take \"+7\""),
        ("07", "1000", "--seed does not take \"07\""),
        ("7", "+1000", "--limit-ms does not take \"+1000\""),
        ("7", "01000", "--limit-ms does not take \"01000\""),
    ] {
        assert_eq!(request(seed, limit), Err(named.to_owned()));
    }
}

#[test]
fn each_admitted_value_of_a_word_gives_its_own_field() {
    let state = Path::new("/var/lib/kestrike/client/state");
    let changed = [
        ("--batch", "65535"),
        ("--page", "1G"),
        ("--no-iommu", "allowed"),
        ("--recovery-ms", "1000"),
        ("--teardown-ms", "1000"),
    ];
    let (_, start) = start_with("serve", state, ROUTED, &changed);
    assert_eq!(start.batch, 65535);
    assert_eq!(start.page, HugepageSize::OneGiB);
    assert!(start.dma.allow_no_iommu);
    assert!(!start_of("serve", state, ROUTED).1.dma.allow_no_iommu);
    assert_eq!(start.recovery, Duration::from_millis(1000));
    assert_eq!(start.teardown, Duration::from_millis(1000));
    // The configuration a start launches with holds both deadlines as the words gave them.
    let dataplane = start.hosted(&credential()).dataplane;
    assert_eq!(dataplane.recovery, Duration::from_millis(1000));
    assert_eq!(dataplane.teardown, Duration::from_millis(1000));

    let good = words("serve", state, ROUTED);
    let pools_at = good.iter().position(|word| word == "--pool").unwrap();
    let peer_at = good.iter().position(|word| word == "--peer").unwrap();
    let with_pools = |pools: &[&str], peers: &[&str]| {
        let mut words = good.clone();
        // The fixture's three pools and its one peer leave; the case's own take their place.
        words.drain(pools_at..pools_at + 6);
        words.drain(peer_at..peer_at + 2);
        for (name, values) in [("--pool", pools), ("--peer", peers)] {
            for value in values {
                words.extend([name, value].map(OsString::from));
            }
        }
        match parse(words) {
            Ok(Step::Start(_, start)) => start,
            other => panic!("the words name a start: {other:?}"),
        }
    };
    let pools = [
        "receive-write:3x4096",
        "maintenance:4x4096",
        "packet-receive:5x16384",
        "reservation:6x4096",
        "packet-header:7x4096",
        "read-response:9x16384",
    ];
    let start = with_pools(&pools, &[UNROUTED, ROUTED]);
    let kinds: Vec<_> = start.pools.iter().map(|pool| pool.kind).collect();
    let expected = [
        PoolKind::ReceiveWrite,
        PoolKind::Maintenance,
        PoolKind::PacketReceive,
        PoolKind::Reservation,
        PoolKind::PacketHeader,
        PoolKind::ReadResponse,
    ];
    assert_eq!(kinds, expected);
    let counts: Vec<_> = start.pools.iter().map(|pool| pool.count).collect();
    assert_eq!(counts, [3, 4, 5, 6, 7, 9]);
    assert_eq!(start.config().receive, 5, "the packet receive pool's count");
    let peers = [
        ("10.0.3.3".parse().unwrap(), 9000),
        ("10.0.2.7".parse().unwrap(), 9000),
    ];
    assert_eq!(start.peers, peers, "the peers in the order given");
    assert_eq!(start.config().peers, peers);
    let none = with_pools(&["read-response:9x16384"], &[ROUTED]);
    assert_eq!(none.config().receive, 0, "no packet receive pool");
}

/// The names of the bring-up's stages and of its release stages are part
/// of the records' format: `failed`, `held` and the `us.` keys spell them,
/// and a step reads the end record by them. A stage that takes another
/// name changes format 1, so each name is held here by its letters.
#[test]
fn the_records_spell_each_stage_by_the_name_format_one_holds() {
    let up = bringup_tests::UP.map(|stage| format!("{stage:?}"));
    let expected = [
        "Arena",
        "Environment",
        "Registration",
        "CallerAttach",
        "PortAttach",
        "Map",
        "Verify",
        "CallerCheck",
        "View",
        "HeaderPool",
        "PayloadPool",
        "ReceivePool",
        "PortStart",
        "Stations",
        "Wire",
        "Burst",
    ];
    assert_eq!(up, expected);
    let down = [
        ReleaseStage::PortBack,
        ReleaseStage::CallerStop,
        ReleaseStage::PortStop,
        ReleaseStage::ReceivePool,
        ReleaseStage::HeaderPool,
        ReleaseStage::PayloadPool,
        ReleaseStage::Undo,
        ReleaseStage::PortClose,
        ReleaseStage::CallerDetach,
        ReleaseStage::EnvironmentFinish,
        ReleaseStage::ViewDrop,
        ReleaseStage::ArenaRelease,
    ]
    .map(|stage| format!("{stage:?}"));
    let expected = [
        "PortBack",
        "CallerStop",
        "PortStop",
        "ReceivePool",
        "HeaderPool",
        "PayloadPool",
        "Undo",
        "PortClose",
        "CallerDetach",
        "EnvironmentFinish",
        "ViewDrop",
        "ArenaRelease",
    ];
    assert_eq!(down, expected);
}

/// A `serve` that comes up and is stopped reads its first count ahead of
/// its first stage, its second at ready with no release step run, and its
/// third behind the release. It publishes the ready record with each
/// stage's time and the end record, and ends by its rule for 0: the second
/// count lower, the third equal to the first.
#[cfg_attr(
    miri,
    ignore = "the packet layout comes from a native size computation"
)]
#[test]
fn a_serve_that_comes_up_and_stops_records_its_counts_and_ends_at_zero() {
    let state = scratch("serve");
    let counts = no_share(free(10), free(6), free(10));
    let shown = run_start("serve", &state, ROUTED, (None, None), &counts, true);
    assert!(shown.ok && shown.reported);
    assert_eq!(shown.reads, SERVED_READS);
    assert_eq!(shown.ready_at, Some((UPS, 0)), "no release step at ready");
    let ready = record(&state, "ready");
    let keys: Vec<_> = ready.iter().map(|(key, _)| key.as_str()).collect();
    let stages: Vec<_> = bringup_tests::UP
        .map(|stage| format!("us.{stage:?}"))
        .to_vec();
    let head = ["format", "word", "run", "first", "second", "start_us"];
    let expected: Vec<_> = head
        .into_iter()
        .chain(stages.iter().map(String::as_str))
        .collect();
    assert_eq!(
        keys, expected,
        "the ready record names each stage, in order"
    );
    assert_eq!(value(&ready, "run"), RUN);
    assert_eq!(value(&ready, "first"), "2048kB:10,1048576kB:0");
    assert_eq!(value(&ready, "second"), "2048kB:6,1048576kB:0");
    let times: Vec<u64> = ready[5..]
        .iter()
        .map(|(_, value)| value.parse().expect("a count of microseconds"))
        .collect();
    // Each stage's time is the time since the stage before it, so the stages' times together stay within the start's: a record of running totals passes it.
    let stages: u64 = times[1..].iter().sum();
    assert!(stages <= times[0], "{ready:?}");
    let end = record(&state, "end");
    let keys: Vec<_> = end.iter().map(|(key, _)| key.as_str()).collect();
    let head = [
        "format",
        "word",
        "run",
        "ready",
        "failed",
        "held",
        "page",
        "backing",
        "first",
        "arena",
        "environment",
        "share",
        "second",
        "view",
        "third",
        "stayed",
    ];
    let timed: Vec<_> = bringup_tests::UP
        .map(|stage| format!("us.{stage:?}"))
        .to_vec();
    // The verdict is the record's last pair, behind the stages' times.
    let expected: Vec<_> = head
        .into_iter()
        .chain(timed.iter().map(String::as_str))
        .chain(["ok"])
        .collect();
    assert_eq!(keys, expected, "the end record's keys, in order");
    let read = |key| value(&end, key);
    let facts = [
        "format", "word", "run", "ready", "failed", "held", "third", "ok",
    ]
    .map(read);
    let expected = [
        "1",
        "serve",
        RUN,
        "true",
        "none",
        "none",
        "2048kB:10,1048576kB:0",
        "true",
    ];
    assert_eq!(facts, expected);
    assert_eq!(read("first"), value(&ready, "first"));
    assert_eq!(read("second"), value(&ready, "second"));
    let around = ["arena", "environment", "share", "stayed"].map(read);
    let nine = "2048kB:9,1048576kB:0";
    let none = "2048kB:0,1048576kB:0";
    assert_eq!(around, [nine, nine, none, none]);
    // The cases' pools back the arena with one page of the words' size, which the arena's stage took.
    assert_eq!(["page", "backing"].map(read), ["2048kB", "1"]);
    let _ = std::fs::remove_dir_all(&state);
}

/// A `serve` that comes up and stops under `plant`: it reads the five
/// standing counts and one more between its second and its third, where
/// the scripted stages have recorded every release step but the arena's,
/// so behind the view's drop and ahead of the unmap. Its end record holds
/// that count as `view` between `second` and `third`, and its status and
/// every other count read as they do for the same start without it.
fn reads_one_count_between_the_view_s_drop_and_the_arena_s_release(plant: Option<Plant>) {
    let state = scratch("view");
    let counts = [free(10), free(9), free(9), free(6), free(8), free(10)];
    let shown = run_start("serve", &state, ROUTED, (None, plant), &counts, true);
    let end = record(&state, "end");
    let _ = std::fs::remove_dir_all(&state);
    assert_eq!(
        shown.reads, SERVED_READS,
        "the reading stands where every release step is recorded but the arena's"
    );
    assert!(shown.ok && shown.reported);
    let keys: Vec<_> = end.iter().map(|(key, _)| key.as_str()).collect();
    let at = keys.iter().position(|key| *key == "view");
    let at = at.expect("the end record holds the reading as view");
    assert_eq!(keys[at - 1..=at + 1], ["second", "view", "third"]);
    assert!(!keys.contains(&"noview"), "the start made a view: {keys:?}");
    let facts = [
        "format",
        "ready",
        "failed",
        "held",
        "first",
        "arena",
        "environment",
        "share",
        "second",
        "view",
        "third",
        "stayed",
        "ok",
    ]
    .map(|key| value(&end, key));
    let (nine, none) = ("2048kB:9,1048576kB:0", "2048kB:0,1048576kB:0");
    let expected = [
        "1",
        "true",
        "none",
        "none",
        "2048kB:10,1048576kB:0",
        nine,
        nine,
        none,
        "2048kB:6,1048576kB:0",
        "2048kB:8,1048576kB:0",
        "2048kB:10,1048576kB:0",
        none,
        "true",
    ];
    assert_eq!(facts, expected);
}

/// A `serve` that comes up and stops reads the host's free hugepages once
/// between its view's drop and its arena's release, and its end record
/// holds the reading as `view` between `second` and `third`.
///
/// The case rejects a start that makes no such read, one that makes it
/// ahead of the view's drop or behind the arena's release, and a record
/// that holds the reading elsewhere or under another key.
#[cfg_attr(
    miri,
    ignore = "the packet layout comes from a native size computation"
)]
#[test]
fn a_serve_that_stops_reads_one_count_between_its_view_s_drop_and_its_arena_s_release() {
    reads_one_count_between_the_view_s_drop_and_the_arena_s_release(None);
}

/// The control of the reading's place: under scripted stages that record
/// the arena's release ahead of the view's drop, the reading stands behind
/// the recorded unmap, and the same check fails at its comparison of the
/// reads' places, with the record's key as it was.
#[cfg_attr(
    miri,
    ignore = "the packet layout comes from a native size computation"
)]
#[test]
#[should_panic(
    expected = "the reading stands where every release step is recorded but the arena's"
)]
fn negative_control_a_reading_behind_the_recorded_unmap_fails_the_reading_s_place() {
    reads_one_count_between_the_view_s_drop_and_the_arena_s_release(Some(Plant::EarlyArena));
}

/// A start whose release holds at the environment's finish, or ahead of
/// it, publishes no reading: it reads the counts the case scripts and no
/// other, and its end record holds `view` as `unasked` and no `noview`.
///
/// The case rejects a start that reads the count wherever its release
/// ended, behind a hold among them.
#[cfg_attr(
    miri,
    ignore = "the packet layout comes from a native size computation"
)]
#[test]
fn a_start_whose_release_holds_at_the_finish_or_ahead_of_it_publishes_no_view_reading() {
    crate::exact_child::run(HELD_UNREAD, DEADLINE, || {
        // The finish holds for want of its watchdog behind a refused registration, which asks for no second count.
        let unwatched = (Some(Stage::Registration), Some(Plant::NoWatchdog));
        let unattached = [free(10), free(9), free(9), free(10)];
        // A pool holds, ahead of the finish, behind a start refused at its stations.
        let pool = (None, Some(Plant::Refuse(ReleaseStage::HeaderPool)));
        let attached = [free(10), free(9), free(9), free(6), free(10)];
        let rows = [
            (unwatched, &unattached[..], "EnvironmentFinish"),
            (pool, &attached[..], "HeaderPool"),
        ];
        for (script, counts, held) in rows {
            let state = scratch("view-held");
            // A wrong form of the function's rule parks this start, which the child's deadline then ends.
            let shown = run_start("start-fail", &state, UNROUTED, script, counts, true);
            let end = record(&state, "end");
            let _ = std::fs::remove_dir_all(&state);
            assert!(!shown.ok, "{held}");
            assert_eq!(value(&end, "held"), held);
            assert_eq!(shown.reads.len(), counts.len(), "{held}: no further read");
            assert_eq!(value(&end, "view"), "unasked", "{held}");
            let keys: Vec<_> = end.iter().map(|(key, _)| key.as_str()).collect();
            assert!(!keys.contains(&"noview"), "{held}: {keys:?}");
        }
    });
}

/// A start that made no view reads the count ahead of its arena's release
/// all the same, and its end record holds the reading as `noview`, in the
/// reading's place between `second` and `third`: a start refused ahead of
/// its view's stage, one refused at that stage, and one whose environment's
/// stage refused its configuration, ahead of its native initialization's
/// call, behind which no finish runs. The reading stands one
/// release step, the arena's, ahead of the third count. A start refused at
/// its arena's stage maps nothing and makes no reading: its record holds
/// `view` as `unasked`. Neither does a start whose environment's
/// initialization failed: its network function is in reach of memory until
/// the start has asked it to show itself stopped, and the reading, which
/// lists a directory and so asks the allocator for memory, would stand
/// ahead of that asking. Its record holds `view` as `unasked` as well, and
/// its three counts are the first, the one behind its arena's stage and
/// the third.
///
/// The case rejects a start that reads only where it dropped a view, one
/// that writes the reading of a start with no view as `view`, one
/// that reads behind a refused arena, one that reads behind a failed
/// initialization, ahead of its asking, and one that reads behind no
/// refusal of its environment's stage at all.
#[cfg_attr(
    miri,
    ignore = "the packet layout comes from a native size computation"
)]
#[test]
fn a_start_that_made_no_view_records_its_reading_as_noview() {
    let attached = [free(10), free(9), free(9), free(6), free(8), free(10)];
    // The environment's stage refused its configuration: no environment count, and no second count ahead of the caller's attach.
    let unattached = [free(10), free(9), free(8), free(10)];
    let rows = [
        (Stage::Verify, None, &attached[..], "2048kB:6,1048576kB:0"),
        (Stage::View, None, &attached[..], "2048kB:6,1048576kB:0"),
        (
            Stage::Environment,
            Some(Plant::Unconfigured),
            &unattached[..],
            "unasked",
        ),
    ];
    for (fail, plant, counts, second) in rows {
        let state = scratch("noview");
        let script = (Some(fail), plant);
        let shown = run_start("start-fail", &state, UNROUTED, script, counts, true);
        let end = record(&state, "end");
        // The reader takes the record: `check` judges the start by its rule, as it does a start whose record holds `view`.
        let judged = check(Ok((&held(&state), trusted())), &mut || free(10)).0;
        let _ = std::fs::remove_dir_all(&state);
        assert!(!shown.ok, "{fail:?}");
        let unmet = "\"reason_code\": \"check:start\"";
        assert!(judged.contains(unmet), "{fail:?}: {judged}");
        let [.., reading, third] = shown.reads[..] else {
            panic!("{fail:?}: the start read its counts: {:?}", shown.reads);
        };
        assert_eq!(
            (reading.0, reading.1 + 1),
            third,
            "{fail:?}: the reading stands one release step ahead of the third count"
        );
        let keys: Vec<_> = end.iter().map(|(key, _)| key.as_str()).collect();
        let at = keys.iter().position(|key| *key == "noview");
        let at = at.unwrap_or_else(|| panic!("{fail:?}: the end record holds noview: {keys:?}"));
        assert_eq!(keys[at - 1..=at + 1], ["second", "noview", "third"]);
        assert!(!keys.contains(&"view"), "{fail:?}: {keys:?}");
        let facts = ["failed", "held", "second", "noview", "third"].map(|key| value(&end, key));
        let expected = [
            &format!("{fail:?}"),
            "none",
            second,
            "2048kB:8,1048576kB:0",
            "2048kB:10,1048576kB:0",
        ];
        assert_eq!(facts, expected, "{fail:?}");
    }
    // A start refused at its arena's stage: nothing is mapped, and no reading is made. A start whose environment's initialization failed: its function is asked behind its arena's release, and no reading is made ahead of that asking. It holds no port of its function, so it returns only over a function that reads bus mastering off.
    let two = [free(10), free(10)];
    let three = [free(10), free(9), free(10)];
    let unread = [
        (Stage::Arena, Some(Plant::ShortMap), &two[..], None),
        (Stage::Environment, None, &three[..], Some(QUIET)),
    ];
    for (fail, plant, counts, function) in unread {
        let state = scratch("noview-unread");
        let scene = Scene {
            function,
            ..Scene::default()
        };
        let script = (Some(fail), plant);
        let shown = run_given(scene, "start-fail", &state, UNROUTED, script, counts, true);
        let end = record(&state, "end");
        let _ = std::fs::remove_dir_all(&state);
        assert!(!shown.ok, "{fail:?}");
        let read = shown.reads.len();
        assert_eq!(read, counts.len(), "{fail:?}: no reading beside its counts");
        let keys: Vec<_> = end.iter().map(|(key, _)| key.as_str()).collect();
        assert!(!keys.contains(&"noview"), "{fail:?}: {keys:?}");
        let facts = ["failed", "view"].map(|key| value(&end, key));
        assert_eq!(facts, [&format!("{fail:?}"), "unasked"], "{fail:?}");
    }
}

/// A reading changes no verdict, whatever it holds. A `serve` whose count
/// between its view's drop and its arena's release is unreadable ends by
/// its rule for 0, its end record holds `view` as `unread`, and `check`
/// reads that record as it reads one that holds a count. So does a `serve`
/// whose reading stands above the count behind its arena's stage, which
/// the rule refuses of the second count: its record holds the reading as
/// it was read.
///
/// The case rejects a rule that counts the reading among the counts a
/// start must have read, a reader that refuses an unread reading, and a
/// rule that holds the reading to a bound.
#[cfg_attr(
    miri,
    ignore = "the packet layout comes from a native size computation"
)]
#[test]
fn a_reading_the_host_did_not_give_changes_no_verdict() {
    let rows = [
        (None, "unread"),
        // One page above the count behind the arena's stage, and as high as the first.
        (free(10), "2048kB:10,1048576kB:0"),
    ];
    for (reading, view) in rows {
        let state = scratch("view-unread");
        let counts = [free(10), free(9), free(9), free(6), reading, free(10)];
        let shown = run_start("serve", &state, ROUTED, (None, None), &counts, true);
        let end = record(&state, "end");
        let judged = check(Ok((&held(&state), trusted())), &mut || free(10)).0;
        let _ = std::fs::remove_dir_all(&state);
        assert!(shown.ok && shown.reported, "{view}: {:?}", shown.said);
        let facts = ["arena", "view", "ok"].map(|key| value(&end, key));
        assert_eq!(facts, ["2048kB:9,1048576kB:0", view, "true"]);
        assert!(judged.contains("\"ok\": true"), "{view}: {judged}");
    }
}

/// A reader takes the reading only as the writer writes it: the end record
/// of a served start with `noview` beside its `view`, with `noview` as
/// `unasked` in its place, or with a reading spelled another way, is no
/// record to `check`. The control: the record as the start wrote it.
///
/// The case rejects a reader that takes a record with both keys, and one
/// that takes a reading the writer cannot have written.
#[cfg_attr(
    miri,
    ignore = "the packet layout comes from a native size computation"
)]
#[test]
fn an_end_record_holds_its_reading_only_as_the_writer_writes_it() {
    let state = scratch("view-unmade");
    let counts = no_share(free(10), free(6), free(10));
    assert!(run_start("serve", &state, ROUTED, (None, None), &counts, true).ok);
    let whole = std::fs::read_to_string(state.join("end")).unwrap();
    let judged = |text: &str| {
        std::fs::write(state.join("end"), text).unwrap();
        check(Ok((&held(&state), trusted())), &mut || free(10)).0
    };
    let view = "view=2048kB:9,1048576kB:0\n";
    let rows = [
        ("both keys", format!("{view}noview=2048kB:9,1048576kB:0\n")),
        ("noview as unasked", "noview=unasked\n".to_owned()),
        ("a reading that is no count", "view=some\n".to_owned()),
    ];
    let lines = rows.map(|(what, pair)| {
        let changed = whole.replacen(view, &pair, 1);
        assert_ne!(changed, whole, "{what}");
        (what, judged(&changed))
    });
    let control = judged(&whole);
    let _ = std::fs::remove_dir_all(&state);
    assert!(control.contains("\"ok\": true"), "{control}");
    for (what, line) in lines {
        let unmade = "\"reason_code\": \"check:record\"";
        assert!(line.contains(unmade), "{what}: {line}");
    }
}

/// The ready record names its run to a `stop` only as the `serve` published it. The record of a scripted
/// `serve` that came up names the start's run; its last pair is the time of the bring-up's last stage. The
/// same record cut at the end of any of its pairs but the last, and cut inside its last pair, by its last
/// line feed alone or by one byte more, names no run.
#[cfg_attr(
    miri,
    ignore = "the packet layout comes from a native size computation"
)]
#[test]
fn a_ready_record_names_its_run_only_whole_as_the_serve_published_it() {
    let state = scratch("ready-whole");
    let counts = no_share(free(10), free(6), free(10));
    let shown = run_start("serve", &state, ROUTED, (None, None), &counts, true);
    assert!(shown.ok && shown.reported);
    let whole = std::fs::read_to_string(state.join("ready")).unwrap();
    let named = |text: &str| {
        std::fs::write(state.join("ready"), text).unwrap();
        served_run(&held(&state), trusted())
    };
    let published = named(&whole);
    let pairs: Vec<&str> = whole.lines().collect();
    let ends = (0..pairs.len()).map(|kept| pairs[..kept].join("\n") + "\n");
    let ends: Vec<_> = ends.map(|cut| named(&cut)).collect();
    let inside = [1, 2].map(|bytes| named(&whole[..whole.len() - bytes]));
    let _ = std::fs::remove_dir_all(&state);
    assert_eq!(published.as_deref(), Some(RUN), "the record as published");
    let last = pairs.last().expect("the record holds pairs");
    assert!(
        last.starts_with("us.Burst="),
        "the last stage's time: {last}"
    );
    for (kept, named) in ends.into_iter().enumerate() {
        let cut = format!("cut behind {kept} of its {} pairs", pairs.len());
        assert_eq!(named, None, "a ready record {cut}");
    }
    assert_eq!(inside, [None, None], "cut inside its last pair");
}

/// What a start showed at the moment it parked.
struct Parked {
    /// Whether its end record stood.
    stood: bool,
    /// How often it had asked its stages to show the scripted network function stopped, its bus mastering off and no request of its own pending.
    clears: usize,
    /// The release steps the scripted stages had recorded.
    released: usize,
    /// The scripted function's command register as the start's stages left it where they dropped, ahead of the park: the polling thread ends, and its stages with it, before the starter parks.
    command: Option<u16>,
    /// The notice the parking thread was given.
    notice: String,
    /// How many create steps of a record's writer the parking thread had reached: one for each attempt at a record.
    creates: usize,
    /// Whether the start's ready step had been entered.
    readied: bool,
    /// Whether SIGINT, SIGHUP and SIGQUIT each read ignored at the parking thread's last create step.
    ignored: Option<bool>,
}

/// How a start ended that a rule may park.
enum Ended {
    /// Its starter parked, with what the start showed there.
    Parked(Parked),
    /// It returned, and its polling thread parked nowhere.
    Returned(Shown),
    /// Its polling thread told the containment and parked, with what the start showed there, and its starter returned on that notice with what it showed. The park's count of create steps is the starter's, read where it returned.
    Contained(Parked, Shown),
}

/// A start of `step` over `state` and `peer` under `script`, on a thread
/// of its own, reading `counts`, over the scripted network function
/// `given` gives: its command register from the environment's stage on,
/// where the case gives one, and what else the scene scripts.
/// Where `gone`, the state directory is removed once the start holds it
/// open, so it takes no record.
/// A start that came up and ends with its network function in reach makes
/// its attempt at its end record and then parks its starter for good, so
/// this returns once that thread has parked, with what the start showed at
/// that moment, or once the start has returned, with what it showed. A
/// start that did not come up and ends with its function in reach is
/// contained: its polling thread parks and its starter returns on the
/// containment's notice, and this returns what each showed. A parked
/// thread stays parked to the end of its process, so each case that calls
/// this runs its body in a process of its own; a parked starter's handle
/// is never dropped, so nothing detaches it.
fn started_over(
    mut given: Scene,
    gone: bool,
    step: &'static str,
    state: &Path,
    peer: &'static str,
    script: (Option<Stage>, Option<Plant>),
    counts: &[Option<Free>],
) -> Ended {
    let (told, ended) = mpsc::channel();
    let (polling, polled) = mpsc::channel();
    let creates = Arc::new(AtomicUsize::new(0));
    let attempts = Arc::clone(&creates);
    let (served, counts) = (state.to_owned(), counts.to_vec());
    let start = std::thread::spawn(move || {
        let end = served.join("end");
        // A start over a host in the physical-address posture says so in its words, which admit it.
        let posture: &[(&str, &str)] = if given.physical {
            &[("--no-iommu", "allowed")]
        } else {
            &[]
        };
        let (kind, words) = start_with(step, &served, peer, posture);
        let state = held(&served);
        if gone {
            std::fs::remove_dir(&served).unwrap();
        }
        let outcomes = std::mem::take(&mut given.records);
        let scene = Arc::new(given);
        // The polling thread's park: that thread is given its witness where it has built its process, and the witness reads the scene only while the case's start still holds it.
        let (seen, stands) = (Arc::downgrade(&scene), end.clone());
        let park = move |why: &str| {
            let Some(seen) = seen.upgrade() else {
                return;
            };
            let _ = polling.send(Parked {
                stood: stands.exists(),
                clears: seen.clears(),
                released: seen.steps().1,
                command: seen.behind_asking(),
                notice: why.to_owned(),
                creates: 0,
                readied: seen.readied.load(Ordering::SeqCst),
                ignored: None,
            });
        };
        // A case's own act on that thread runs ahead of the witness's.
        let first = scene.built.lock().unwrap().take();
        *scene.built.lock().unwrap() = Some(Box::new(move |process: &Process| {
            if let Some(first) = first {
                first(process);
            }
            crate::storage::device::connect::HELD.set(Some(Box::new(park)));
        }));
        let (seen, parks) = (Arc::clone(&scene), told.clone());
        // The steps of each record's writer on this thread, the starter's, which makes the attempt at the end record.
        let at_create = Rc::new(std::cell::Cell::new(None));
        let read = Rc::clone(&at_create);
        let steps = Script {
            outcomes,
            reached: Vec::new(),
            observe: Box::new(move |step| {
                if step == RecordStep::Create {
                    let terminal = [libc::SIGINT, libc::SIGHUP, libc::SIGQUIT];
                    let ignored = terminal.map(handler_of) == [libc::SIG_IGN; 3];
                    read.set(Some(ignored));
                }
            }),
        };
        SCRIPT.set(Some(steps));
        crate::storage::device::connect::HELD.set(Some(Box::new(move |why: &str| {
            let create = |(step, _): &(RecordStep, _)| *step == RecordStep::Create;
            let reached = SCRIPT.take().map_or_else(Vec::new, |script| script.reached);
            let _ = parks.send(Ended::Parked(Parked {
                stood: end.exists(),
                clears: seen.clears(),
                released: seen.steps().1,
                command: seen.left(),
                notice: why.to_owned(),
                creates: reached.iter().filter(|step| create(step)).count(),
                readied: seen.readied.load(Ordering::SeqCst),
                ignored: at_create.get(),
            }));
        })));
        let (start, inventory) = ((kind, &words), mappings(false));
        let shown = run_scene(&scene, start, &state, &inventory, script, &counts, true);
        let create = |(step, _): &(RecordStep, _)| *step == RecordStep::Create;
        let reached = SCRIPT.take().map_or_else(Vec::new, |script| script.reached);
        let reached = reached.iter().filter(|step| create(step)).count();
        attempts.store(reached, Ordering::SeqCst);
        let _ = told.send(Ended::Returned(shown));
    });
    let ended = ended.recv_timeout(DEADLINE);
    let ended = ended.expect("the start parks or returns");
    match ended {
        Ended::Parked(parked) => {
            // The park holds the starter's thread: its own half of the hold for a function in reach, or the contained notice, which its straight line pays behind a start or a stop that returned on a containment's notice and its runtime's drop pays in an unwind.
            let known = [HELD_IN_REACH, HELD_CONTAINED];
            assert!(known.contains(&&*parked.notice), "the park's notice");
            assert!(!start.is_finished(), "the start ended behind its park");
            std::mem::forget(start);
            Ended::Parked(parked)
        }
        Ended::Returned(shown) => {
            start.join().expect("the start's thread ends");
            // The polling thread's witness is given once: a thread that parked has given it, and one that ended, or that built no process, has let it go, which ends this wait.
            match polled.recv_timeout(DEADLINE) {
                Ok(mut parked) => {
                    parked.creates = creates.load(Ordering::SeqCst);
                    Ended::Contained(parked, shown)
                }
                Err(_) => Ended::Returned(shown),
            }
        }
        Ended::Contained(..) => unreachable!("a starter tells its park or its return"),
    }
}

/// [`started_over`] for a start that parks, with what it showed where it parked.
fn parked_over(
    function: Option<u16>,
    gone: bool,
    step: &'static str,
    state: &Path,
    peer: &'static str,
    script: (Option<Stage>, Option<Plant>),
    counts: &[Option<Free>],
) -> Parked {
    let given = Scene {
        function,
        ..Scene::default()
    };
    match started_over(given, gone, step, state, peer, script, counts) {
        Ended::Parked(parked) => parked,
        Ended::Returned(_) => panic!("the start ended in place of parking"),
        Ended::Contained(..) => panic!("the start was contained in place of parking its starter"),
    }
}

/// A `serve` ends otherwise than at 0 where a count did not return, rose
/// or was unread, where the second count is no lower on every page size or
/// names other sizes, where ready went unreported and where the release
/// held; the end record says which. Where the release held with the
/// stop's outcome `Contained`, as at a pool behind the port's own stop, the
/// start clears its network function's bus mastering once more, reads the
/// clear back and ends at 1 behind that end record: it does not park.
///
/// The case's last row rejects a start that parks wherever its release
/// held with no proof the registration took, though its function reads
/// stopped.
#[cfg_attr(
    miri,
    ignore = "the packet layout comes from a native size computation"
)]
#[test]
fn a_serve_whose_counts_do_not_return_or_whose_release_holds_ends_at_one() {
    crate::exact_child::run(HELD_SERVE, DEADLINE, || {
        let refused_pool = Some(Plant::Refuse(ReleaseStage::HeaderPool));
        let sizes = |sizes: &[(u64, u64)]| Some(sizes.iter().copied().collect::<Free>());
        let rows = [
            (no_share(free(10), free(6), free(9)), None, true, "none"),
            (no_share(free(10), free(6), free(11)), None, true, "none"),
            (no_share(free(10), free(10), free(10)), None, true, "none"),
            (no_share(free(10), free(11), free(10)), None, true, "none"),
            // One page size lower and the other higher.
            (
                no_share(free(10), sizes(&[(2048, 6), (1_048_576, 1)]), free(10)),
                None,
                true,
                "none",
            ),
            // A page size missing from the second count.
            (
                no_share(free(10), sizes(&[(2048, 6)]), free(10)),
                None,
                true,
                "none",
            ),
            (no_share(free(10), None, free(10)), None, true, "none"),
            (no_share(None, free(6), free(10)), None, true, "none"),
            (no_share(free(10), free(6), None), None, true, "none"),
            (no_share(free(10), free(6), free(10)), None, false, "none"),
            (
                no_share_five(free(10), free(6), free(10)).to_vec(),
                refused_pool,
                true,
                "HeaderPool",
            ),
        ];
        for (counts, plant, ready, holds) in rows {
            let state = scratch("serve-refused");
            let script = (None, plant);
            // A wrong form of the rule parks the start behind the pool that held, which the child's deadline then ends.
            let shown = run_start("serve", &state, ROUTED, script, &counts, ready);
            assert!(!shown.ok && shown.reported, "{counts:?} {plant:?}");
            // The port's own stop cleared bus mastering in every row; behind the pool that held, the start clears the stopped function once more itself.
            assert_eq!(shown.function, Some(QUIET), "{counts:?} {plant:?}");
            assert_eq!(shown.clears, usize::from(plant.is_some()), "{plant:?}");
            let end = record(&state, "end");
            let facts = ["ready", "held", "ok"].map(|key| value(&end, key));
            assert_eq!(facts, [&ready.to_string(), holds, "false"], "{counts:?}");
            let _ = std::fs::remove_dir_all(&state);
        }
        // A state directory that is gone takes no ready record: the start reports no ready and releases.
        let state = scratch("serve-absent");
        let gone = state.join("gone");
        std::fs::create_dir(&gone).unwrap();
        let absent = held(&gone);
        std::fs::remove_dir(&gone).unwrap();
        let counts = no_share(free(10), free(6), free(10));
        let (kind, start) = start_of("serve", &gone, ROUTED);
        let shown = run_in(kind, &start, &absent, (None, None), &counts, true);
        assert!(!shown.ok && !shown.reported);
        assert_eq!(shown.reads, SERVED_READS);
        // A failed start that met its rule and could not publish its end record ends otherwise than at 0.
        let (kind, start) = start_of("start-fail", &gone, UNROUTED);
        let shown = run_in(kind, &start, &absent, (None, None), &counts, true);
        assert!(!shown.ok && !shown.reported);
        let _ = std::fs::remove_dir_all(&state);
    });
}

/// A start refused at or behind the port's attach whose release then holds
/// ends at 1 with its end record naming the stage that refused and the
/// stage that held, wherever its network function reads stopped where it
/// ends: it does not park. A `start-fail` refused at its stations whose
/// release holds at a pool, behind the port's own stop and with no proof
/// the registration took, clears the stopped function itself, reads the
/// clear back and ends with the hold: the pool stays held and the record
/// reads no release that ran to its end. One whose release holds at the
/// port's close, behind the proven stop, makes no clear of its own. One
/// refused at the registration, ahead of the port's attach, whose release
/// holds at the environment's finish for want of a watchdog, stopped no
/// port and makes the one clear.
///
/// The case rejects a program that parks a refused start wherever its
/// release held with no proof the registration took, one that clears
/// behind a proven stop, and one that returns behind a hold with the
/// function as the environment's probe left it.
#[cfg_attr(
    miri,
    ignore = "the packet layout comes from a native size computation"
)]
#[test]
fn a_refused_start_whose_release_holds_ends_at_one_where_its_function_reads_stopped() {
    crate::exact_child::run(HELD_REFUSED, DEADLINE, || {
        let counts = no_share_five(free(10), free(6), free(10));
        // A start refused ahead of the caller's attach reads no second count.
        let unattached = [free(10), free(9), free(9), free(10)];
        let refuse = |stage| (None, Some(Plant::Refuse(stage)));
        let unwatched = (Some(Stage::Registration), Some(Plant::NoWatchdog));
        // Each row's script and counts, the stage its record names as refused and as held, and the clears the start itself makes.
        let rows = [
            (
                refuse(ReleaseStage::HeaderPool),
                &counts[..],
                ["Stations", "HeaderPool"],
                1,
            ),
            (
                refuse(ReleaseStage::PortClose),
                &counts[..],
                ["Stations", "PortClose"],
                0,
            ),
            (
                unwatched,
                &unattached[..],
                ["Registration", "EnvironmentFinish"],
                1,
            ),
        ];
        for (script, counts, [failed, held], clears) in rows {
            let state = scratch("start-fail-held");
            // A wrong form of the rule parks this start, which the child's deadline then ends.
            let shown = run_start("start-fail", &state, UNROUTED, script, counts, true);
            assert!(!shown.ok && !shown.reported, "{failed} {held}");
            assert_eq!(failed_and_held(&state), [failed, held, "false"]);
            assert_eq!(shown.function, Some(QUIET), "{failed} {held}");
            assert_eq!(shown.clears, clears, "{failed} {held}: its own clears");
            assert_eq!(shown.contained, 0, "{failed} {held}: no containment");
            let _ = std::fs::remove_dir_all(&state);
        }
    });
}

/// A start whose port's stop fails under the program's own supervisor returns no release: its caller is told to park, no end record stands, and the polling thread stays parked with its stages. The port asks its supervisor from inside the bring-up, ahead of the start's word that it is ready, and the terminal's three signals, which stand at their default actions where the start begins, read ignored on the polling thread at its entry into the shell's containment: the program's supervisor ignores them only where it is asked, behind the table's walk and the notice.
///
/// The case rejects a containment that a port asks for and that publishes ahead of the ignore: the three signals then read as the case set them where the containment begins.
#[cfg_attr(
    miri,
    ignore = "the packet layout comes from a native size computation"
)]
#[test]
fn a_start_whose_port_s_driver_stop_fails_returns_contained_and_leaves_its_polling_thread_held() {
    run_in_scratch(CONTAINED, DEADLINE, || {
        let signals = signals_at_the_containment_s_entry();
        let state = scratch("contained");
        let (kind, words) = start_of("start-fail", &state, UNROUTED);
        // The program's own supervisor, which parks the thread that asks it to contain; the scripted stages share no slot with it, so it has no log to write.
        let unread: Stream = Box::new(std::io::sink());
        let parking = super::hosted::native_bench(u32::MAX, unread).supervisor;
        let scene = Arc::new(Scene::default());
        let function = Arc::new(OnceLock::new());
        let (told, parked) = mpsc::channel();
        let (returns, returned) = mpsc::channel();
        let prepare = {
            let (scene, function) = (Arc::clone(&scene), Arc::clone(&function));
            let read = Arc::clone(&signals);
            move |process: &Process| {
                let driver_stop = Plant::Refuse(ReleaseStage::PortStop);
                process.script.plant.set(Some(driver_stop));
                read_at_entry(read);
                scene.keep(process);
                let _ = function.set(process.function_dir());
                // This closure runs on the polling thread, where the supervisor's park writes its notice.
                crate::storage::device::connect::HELD.set(Some(Box::new(move |why: &str| {
                    let _ = told.send(why.to_owned());
                })));
                Hooks {
                    supervisor: Some(parking),
                    ..Hooks::default()
                }
            }
        };
        // The script supplies 10 initially and 9 after each of the arena and environment stages. A contained start reads the final count of 6 at release entry.
        let counts = Arc::new(Mutex::new(VecDeque::from([
            free(10),
            free(9),
            free(9),
            free(6),
        ])));
        let read = reader(move || counts.lock().unwrap().pop_front().expect("a count"));
        let served = state.clone();
        let start = std::thread::spawn(move || {
            let (directory, inventory) = (held(&served), mappings(false));
            let given = Given {
                kind,
                words: &words,
                credential: &credential(),
                run: RUN,
                state: &directory,
                mappings: &inventory,
            };
            let (_bound, lock) = Bound::locked();
            let ran = hosted_started(given, lock, prepare, &read, |_, _| Ok(()));
            let _ = returns.send(ran);
        });
        let ran = returned.recv_timeout(DEADLINE);
        let ran = ran.expect("a contained start returns");
        start.join().expect("the start's thread ends");
        assert!(ran.is_none(), "the caller is told to park");
        assert!(!state.join("end").exists(), "a contained start has no end");
        let notice = parked.recv_timeout(DEADLINE);
        let contained = "a stop of the client's dataplane stayed unproven or passed its deadline";
        assert_eq!(notice, Ok(contained.to_owned()), "the supervisor's park");
        assert!(scene.kept(), "the parked polling thread keeps its stages");
        assert_eq!(scene.clears(), 0, "the bring-up's call has not returned");
        assert_eq!(
            signals.load(Ordering::SeqCst),
            1,
            "the three signals where the port's containment begins"
        );
        let function = function.get().expect("the stages stand");
        let command = super::pci_tests::command_at(function);
        assert_eq!(command, Some(QUIET), "the port's own clear read back");
        let unended = check(Ok((&held(&state), trusted())), &mut || free(6)).0;
        let unread = "RESULT {\"ok\": false, \"open\": null, \"reason_code\": \"check:record\", \"format_version\": null, \"first_hit_ms\": null, \"refill_s\": null}\n";
        assert_eq!(unended, unread, "a check behind a contained start");
    });
}

/// A served start of the client program whose turn unwinds ignores the terminal's three signals ahead of the containment that turn's catch publishes, and its release then runs to its end. The start comes up over the scripted stages; behind its ready step the polling thread plants a panic in its next turn, whose catch contains the runtime through the shell with no supervisor asked, ahead of the body's return and so of the port's stop. The three signals stand at their default actions where the start begins and read ignored on the polling thread where the shell publishes that containment, the first of the start. The starter's stop returns on that notice, with no release, and its caller is told to park, and the polling thread goes on: the ordered release makes the port's own stop and runs every stage, and the thread ends with its stages dropped.
///
/// The case rejects a containment of a turn's unwind that publishes with the three signals as the program's start found them: the starter can then read the containment, with no release, while the quit key still ends the process ahead of the port's stop. It rejects as well a catch that asks a parking supervisor there, whose polling thread would keep its stages, and one that releases nothing.
#[cfg_attr(
    miri,
    ignore = "the packet layout comes from a native size computation"
)]
#[test]
fn a_served_start_whose_turn_unwinds_ignores_the_terminal_s_signals_ahead_of_its_containment_and_releases()
 {
    run_in_scratch(TURN_UNWOUND, DEADLINE, || {
        let signals = signals_at_the_containment_s_entry();
        let state = scratch("turn-unwound");
        let (kind, words) = start_of("serve", &state, ROUTED);
        let scene = Arc::new(Scene::default());
        let armed = Arc::new(AtomicBool::new(false));
        let (returns, returned) = mpsc::channel();
        let prepare = {
            let scene = Arc::clone(&scene);
            let (read, armed) = (Arc::clone(&signals), Arc::clone(&armed));
            move |process: &Process| {
                read_at_entry(read);
                scene.keep(process);
                // Between two turns behind the ready step, on the polling thread: the next turn panics.
                let between = move |_: u64| {
                    if armed.load(Ordering::SeqCst) {
                        let turn = super::hosted::runtime::Plant::TurnPanics;
                        super::hosted::runtime::PLANT.set(Some(turn));
                    }
                };
                Hooks {
                    between: Box::new(between),
                    ..Hooks::default()
                }
            }
        };
        // The counts of a serve that comes up; a stop on the containment's notice reads no third.
        let counts = Mutex::new(VecDeque::from(no_share(free(10), free(6), free(10))));
        let read = reader(move || counts.lock().unwrap().pop_front().expect("a count"));
        let (served, entered) = (state.clone(), Arc::clone(&signals));
        let start = std::thread::spawn(move || {
            let (directory, inventory) = (held(&served), mappings(false));
            let given = Given {
                kind,
                words: &words,
                credential: &credential(),
                run: RUN,
                state: &directory,
                mappings: &inventory,
            };
            let (_bound, lock) = Bound::locked();
            // The ready step arms the turn's panic and returns once the shell has begun to publish the containment, so the stop behind it waits on that notice or finds it.
            let ran = hosted_started(given, lock, prepare, &read, |_, _| {
                armed.store(true, Ordering::SeqCst);
                let began = Instant::now();
                while entered.load(Ordering::SeqCst) == 0 && began.elapsed() < DEADLINE {
                    std::thread::yield_now();
                }
                Ok(())
            });
            let _ = returns.send(ran.is_none());
        });
        let told_to_park = returned.recv_timeout(DEADLINE);
        assert_eq!(
            told_to_park,
            Ok(true),
            "the stop returns on the containment's notice, and the caller is told to park"
        );
        start.join().expect("the start's thread ends");
        assert_eq!(
            signals.load(Ordering::SeqCst),
            1,
            "the three signals where the turn's containment is published"
        );
        // The polling thread ends behind its release, which drops its stages.
        let began = Instant::now();
        while scene.kept() {
            assert!(
                began.elapsed() < DEADLINE,
                "the polling thread ends behind its release"
            );
            std::thread::yield_now();
        }
        let released = (scene.clears(), scene.left(), scene.contained());
        assert_eq!(
            released,
            (0, Some(QUIET), 0),
            "the port's own stop was proven, and no supervisor was asked"
        );
        assert_eq!(scene.steps(), (UPS, DOWNS), "every scripted stage ran");
    });
}

/// When the port driver refuses to stop, `serve` reports containment and leaves `ready` as the run's last published record.
#[cfg_attr(
    miri,
    ignore = "the packet layout comes from a native size computation"
)]
#[test]
fn a_served_start_whose_stop_is_contained_publishes_no_end_record() {
    let state = scratch("serve-contained");
    // A contained stop reads no third count: the start publishes no end record to hold one.
    let counts = &no_share(free(10), free(6), None)[..4];
    let driver_stop = (None, Some(Plant::Refuse(ReleaseStage::PortStop)));
    let shown = run_start("serve", &state, ROUTED, driver_stop, counts, true);
    assert!(shown.reported && !shown.ok, "the start came up");
    assert!(shown.ran_contained, "the stop returned on the notice");
    assert_eq!(shown.said, Vec::<String>::new());
    assert_eq!(value(&record(&state, "ready"), "run"), RUN);
    assert!(!state.join("end").exists(), "a contained stop has no end");
    let _ = std::fs::remove_dir_all(&state);
}

/// A guarded start that is contained parks its starter. The start is refused at a stage and its port's stop then refuses, so the port asks the program's supervisor, which parks the polling thread; the runtime tells the containment ahead of that park, the start returns contained with no release, and the starter parks on its straight line with the contained notice. The park's hook reads that notice on the starter's thread, from inside a park that has no return.
///
/// The case rejects a guarded start that returns its status in the place of parking: the starter's thread then sends its return where the notice was to come, and the process would end while its polling thread holds what the start acquired behind an unproven stop.
#[cfg_attr(
    miri,
    ignore = "the packet layout comes from a native size computation"
)]
#[test]
fn a_guarded_start_that_is_contained_parks_its_starter() {
    run_in_scratch(CONTAINED_GUARD, DEADLINE, || {
        let state = scratch("contained-guard");
        let (told, parked) = mpsc::channel();
        let served = state.clone();
        let start = std::thread::spawn(move || {
            let (kind, words) = start_of("start-fail", &served, UNROUTED);
            let locked = Locked {
                kind,
                words: &words,
                credential: &credential(),
                run: RUN,
                mappings: &mappings(false),
                locks: (OwnerLock::acquire(&served).unwrap(), None),
                swept: Vec::new(),
            };
            let unread: Stream = Box::new(std::io::sink());
            let parking = super::hosted::native_bench(u32::MAX, unread).supervisor;
            let starter = told.clone();
            // This closure runs on the starter's thread, where `guarded` parks.
            crate::storage::device::connect::HELD.set(Some(Box::new(move |why: &str| {
                let _ = starter.send(Some(why.to_owned()));
            })));
            let prepare = move |process: &Process| {
                let driver_stop = Plant::Refuse(ReleaseStage::PortStop);
                process.script.plant.set(Some(driver_stop));
                Hooks {
                    supervisor: Some(parking),
                    ..Hooks::default()
                }
            };
            let mut counts = VecDeque::from([free(10), free(9), free(9), free(6), free(6)]);
            let read = reader(move || counts.pop_front().expect("a count"));
            let ((out, _), (err, _)) = (Kept::over(&served), Kept::over(&served));
            let swept = Box::new(std::io::sink());
            let streams = Streams { out, err, swept };
            let _status = hosted_guarded(locked, prepare, &read, None, streams);
            let _ = told.send(None);
        });
        let notice = parked.recv_timeout(DEADLINE);
        let contained = "a stop of the client's dataplane stayed unproven or passed its deadline";
        let contained = Some(contained.to_owned());
        assert_eq!(notice, Ok(contained), "the starter's park");
        assert!(!state.join("end").exists(), "a contained start has no end");
        std::mem::forget(start);
    });
}

/// A failed start that ends behind its environment's probe of the network function and stops no port: what it is, its script, the counts it reads, the stage its end record names as refused and as held, what its line for the error stream names of the refusal, whether its environment holds a port at the recorded address, which shows the start to control its function, and the release steps its script has recorded where the start asks for its function's stop.
type Unstopped = (
    &'static str,
    (Option<Stage>, Option<Plant>),
    Vec<Option<Free>>,
    [&'static str; 2],
    &'static str,
    bool,
    usize,
);

/// The failed starts that end behind the environment's probe with no port stopped, over a network function whose stop is `shown` where the start asks for it, or is not. The script runs no driver, and the two attach histories differ in the port's own error they plant. A qualification's refuses the attach as a whole, ahead of any port. A native step's, behind the driver's configure, comes out of a constructed port: the scripted attach builds its file-backed port and runs the port's own order of its last steps with a configure that refuses, so the port drops with no lease taken and the release's undo, which refuses while a leased device has not proved its stop, runs to its end. A third attach refusal has its release run the registration's undo, with no port to stop, and then hold at the arena, whose unmap the kernel refuses: an undo shows nothing of a port. The registration is refused with its cleanup failed too, so the environment counts it and its finish holds. The environment's own refusal is its initialization's, which does not say whether its probe ran.
///
/// Each start is asked once for its function's stop. One refused at its registration or at its port's attach is asked inside its release, ahead of everything that release gives back, so its script has recorded no release step at the ask. Where the stop is shown the release goes on as its row says. Where it is not, the release is held at the port's stop: the start is contained and publishes no end record, so no case reads the stage a row names as held there; the script records no release step at all; and a start refused at its port's attach reads no second count, which its observer takes behind the port's stop stage, ahead of the pools' release, where the release reaches it. The start whose environment's initialization failed is asked behind its arena's release, the one release step its script records, whatever the stop then shows.
fn unstopped(shown: bool) -> [Unstopped; 5] {
    let behind_configure = PortError::Native("mtu", -libc::EINVAL);
    let unqualified = PortError::Capability("offloads");
    let attach = |refusal| (Some(Stage::PortAttach), Some(Plant::Attach(refusal)));
    // A start refused at the port's attach got behind the caller's attach and reads its second count behind its port's stop stage, ahead of the pools' release, where its function's stop is shown. Its release reaches the place ahead of the arena's release, where it reads a count more, only there as well.
    let attached = if shown {
        no_share(free(10), free(6), free(10))
    } else {
        no_share_five(free(10), free(6), free(10)).to_vec()
    };
    // The stage a row's end record names as held behind a stop that is shown: the row's own. Behind a stop that is not shown the release is held at the port's stop, and the start is contained with no end record.
    let held = |behind_the_stop: &'static str| if shown { behind_the_stop } else { "PortStop" };
    [
        (
            "an attach refused behind the driver's configure",
            attach(behind_configure),
            attached.clone(),
            ["PortAttach", held("none")],
            "Native(\"mtu\", -22)",
            true,
            0,
        ),
        (
            "a start refused at registration whose environment's finish holds",
            (None, Some(Plant::RetainedRegistration)),
            vec![free(10), free(9), free(9), free(10)],
            ["Registration", held("EnvironmentFinish")],
            "Registration(",
            true,
            0,
        ),
        (
            "an attach refused at the port's qualification",
            attach(unqualified),
            attached.clone(),
            ["PortAttach", held("none")],
            "Capability(\"offloads\")",
            true,
            0,
        ),
        (
            "an environment whose initialization failed",
            (Some(Stage::Environment), None),
            vec![free(10), free(9), free(10)],
            ["Environment", "none"],
            "Init(",
            false,
            1,
        ),
        (
            "an attach refused whose release holds at the arena behind the undo",
            (Some(Stage::PortAttach), Some(Plant::Unmappable)),
            attached,
            ["PortAttach", held("ArenaRelease")],
            "PortAttach(",
            true,
            0,
        ),
    ]
}

/// The stage `state`'s end record names as refused and as held, and its verdict.
fn failed_and_held(state: &Path) -> [String; 3] {
    let end = record(state, "end");
    ["failed", "held", "ok"].map(|key| value(&end, key))
}

/// The end record of a `start-fail` of the cases' words that is contained where its port's attach is refused, written out by hand from the record's format, with `N` in the place of each stage's time. The start names the cases' run, is not ready, and names the attach as refused and the port's stop as held. Its words back the arena with one page of 2 MiB. It read ten free pages first, nine behind its arena's stage and nine behind its environment's, so the environment's share is none. It asked for no second count and no reading ahead of the arena's release, and read no third count, so nothing is known to have stayed. Four stages completed ahead of the attach. A start that read no third count does not end by its rule for 0.
const CONTAINED_END: &str = "format=1\nword=start-fail\nrun=7c9e6679-7425-40de-944b-e07fc1f90ae7\nready=false\nfailed=PortAttach\nheld=PortStop\npage=2048kB\nbacking=1\nfirst=2048kB:10,1048576kB:0\narena=2048kB:9,1048576kB:0\nenvironment=2048kB:9,1048576kB:0\nshare=2048kB:0,1048576kB:0\nsecond=unasked\nview=unasked\nthird=unread\nstayed=unread\nus.Arena=N\nus.Environment=N\nus.Registration=N\nus.CallerAttach=N\nok=false\n";

/// `record`, a record's text, with `N` in the place of each stage's time: the digits of each pair whose key begins `us.`. Every other byte stands as it is, a last line with no line feed among them.
fn timeless(record: &str) -> String {
    let timed = |line: &str| {
        let (key, took) = line.strip_suffix('\n')?.split_once('=')?;
        let digits = !took.is_empty() && took.bytes().all(|byte| byte.is_ascii_digit());
        (key.starts_with("us.") && digits).then(|| format!("{key}=N\n"))
    };
    let lines = record.split_inclusive('\n');
    lines
        .map(|line| timed(line).unwrap_or_else(|| line.to_owned()))
        .collect()
}

/// A start that fails at or behind its environment's native initialization with no stop of a port proven has its function shown stopped, its bus mastering off and no request of its own pending, where it returns its refusal, and asks its stages to show that once. Where a port of the start's environment holds the function, the stages clear its bus mastering and the clear reads back: an attach refused behind the driver's configure, inside a constructed port that took no lease, and one refused at the port's qualification, each with a release that ran to its end, its undo among its steps; a start refused at registration whose environment's finish held; and an attach refused whose release ran the registration's undo, with no port to stop, and then held at the arena. An environment whose initialization failed, which leaves unknown whether its probe ran, holds no port: the start writes nothing and returns over a function that reads bus mastering off. A start refused at its registration or at its port's attach is asked inside its release, ahead of everything that release gives back: its script has recorded no release step where it asks. The start whose environment's initialization failed is asked behind its arena's release, the one release step its script records.
///
/// The case rejects a start that returns with the function as the probe left it; a clear made in the attach's own refusal path, which the registration's and the environment's rows have none of; a rule that counts a probe only where the environment's stage completed; a rule that reads the undo of a release as a proven stop of a port; a port that takes its lease ahead of its configure, which leaves the release of a refused configure held, with a lease that no stop proof retired; a start that asks its stages for the function's stop twice, as one does whose release asks at its port's stop stage and whose reading behind the bring-up's return asks wherever no stop of a port is proven, on the row whose environment's finish holds; and a start refused at its registration or at its port's attach that asks behind a step of its release.
#[cfg_attr(
    miri,
    ignore = "the packet layout comes from a native size computation"
)]
#[test]
fn a_failed_start_that_stopped_no_port_clears_its_function_s_bus_mastering_once_and_returns() {
    // A wrong form of the rule parks one of these starts, which the child's deadline then ends.
    crate::exact_child::run(UNSTOPPED_RETURNS, DEADLINE, || {
        for (history, script, counts, [failed, held], named, port, asked) in unstopped(true) {
            let state = scratch("unstopped");
            // A start whose environment holds no port at the address is shown to control no function: it returns only over a function that reads bus mastering off, which this row scripts, and it writes nothing: the access it claimed takes no write here, so a start that wrote the clear back would fail at its write and park.
            let scene = Scene {
                function: (!port).then_some(QUIET),
                unheld: !port,
                unwritable: !port,
                ..Scene::default()
            };
            let shown = run_given(scene, "start-fail", &state, UNROUTED, script, &counts, true);
            assert!(!shown.ok && !shown.reported, "{history}");
            assert_eq!(
                failed_and_held(&state),
                [failed, held, "false"],
                "{history}"
            );
            let refusal = shown.said.iter().any(|line| line.contains(named));
            assert!(refusal, "{history}: {:?}", shown.said);
            assert_eq!(
                shown.function,
                Some(QUIET),
                "{history}: bus mastering is off where the start has returned"
            );
            assert_eq!(shown.clears, 1, "{history}: one clear");
            assert_eq!(
                shown.asked,
                Some(asked),
                "{history}: the release steps recorded where the start asked"
            );
            let _ = std::fs::remove_dir_all(&state);
        }
        // The reading at the environment's stage finds no port. The bring-up's reading ahead of the attach and the attach's own then find the port at the recorded address with its driver's name and the recorded MAC, and the attach refuses at a later step, its read of the queue placement: the start is shown to control the function by those two readings.
        let state = scratch("unstopped-late");
        let late = Scene {
            late: true,
            ..Scene::default()
        };
        let placement = (Some(Stage::PortAttach), Some(Plant::Attach(PortError::Llq)));
        let counts = no_share(free(10), free(6), free(10)).to_vec();
        let shown = run_given(
            late,
            "start-fail",
            &state,
            UNROUTED,
            placement,
            &counts,
            true,
        );
        let history = "an attach refused behind the readings that found its port";
        assert!(!shown.ok && !shown.reported, "{history}");
        assert_eq!(
            failed_and_held(&state),
            ["PortAttach", "none", "false"],
            "{history}"
        );
        assert_eq!(
            shown.function,
            Some(QUIET),
            "{history}: the clear is made and reads back"
        );
        assert_eq!(shown.clears, 1, "{history}: one clear");
        assert_eq!(
            shown.asked,
            Some(0),
            "{history}: asked ahead of the release"
        );
        let _ = std::fs::remove_dir_all(&state);
        let returns = [
            (
                // The reading at the environment's stage shows the recorded port. The reading ahead of the attach fails, and the attach's own fails the same way and refuses with its native error. A reading that fails shows nothing either way, so the control the first reading showed stands.
                "a port read at the environment's stage and at no later reading",
                [Seen::Own, Seen::Failed, Seen::Failed],
                PortError::Native("info", -libc::EIO),
            ),
            (
                // Neither of the bring-up's readings finds a port. The attach's own reading finds the recorded one, and the attach refuses at a later step, its read of the queue placement: the attach's own match shows the start to control the function.
                "a port that the attach's own reading alone finds",
                [Seen::Gone, Seen::Gone, Seen::Own],
                PortError::Llq,
            ),
        ];
        for (history, seen, refusal) in returns {
            let state = scratch("unstopped-read");
            let scene = Scene {
                seen: Some(seen),
                ..Scene::default()
            };
            let script = (Some(Stage::PortAttach), Some(Plant::Attach(refusal)));
            let counts = no_share(free(10), free(6), free(10)).to_vec();
            let shown = run_given(scene, "start-fail", &state, UNROUTED, script, &counts, true);
            assert!(!shown.ok && !shown.reported, "{history}");
            assert_eq!(
                failed_and_held(&state),
                ["PortAttach", "none", "false"],
                "{history}"
            );
            assert_eq!(
                shown.function,
                Some(QUIET),
                "{history}: the clear is made and reads back"
            );
            assert_eq!(shown.clears, 1, "{history}: one clear");
            assert_eq!(
                shown.asked,
                Some(0),
                "{history}: asked ahead of the release"
            );
            let _ = std::fs::remove_dir_all(&state);
        }
    });
}

/// The same failed starts over a network function whose clear cannot be shown do not return their process: each is contained, behind one attempt at the clear. Its polling thread tells the containment, publishes the start's end record and parks there with the notice of a function in reach, so the record stands at that park; its starter returns on that notice with no attempt of its own at the record, and the client program then parks that thread as it does behind every containment. The record names the stage that refused and the stage held as the same start names them where its function's stop is shown, but for the stage held of a release that the unshown stop holds at the port's stop; it names the start's run, reads `ready=false`, `third=unread` and `ok=false`, and holds the time of each stage that completed. The record of the first start is held to its whole text, written out here, with each stage's time as the one value the case does not know. A start refused at its registration or at its port's attach makes the attempt at the clear inside its release, ahead of everything the release gives back, and its release is held there: its script has recorded no release step where its polling thread parks. The start whose environment's initialization failed makes the attempt behind its arena's release, the one release step its script records, and its record names no stage as held. A command register that reads all zeroes refuses the clear ahead of its write. A register whose only set bit is bus-master enable takes a clear that writes zero, whose read-back proves nothing. A function that has lost its `reset` entry alone is the control: its command register still opens, so its clear reads back and the start returns behind its end record. A start whose environment holds no port at the recorded address is shown to control no function and writes nothing: one refused at its port's attach, and one whose initialization failed, each over a function that reads bus mastering on, are contained with the register as it stood. A start whose state directory is gone is contained all the same, and leaves no record: a directory that is gone takes no name. A start refused at its stations behind an attached port, whose own stop cleared a live register and read the clear back, is contained where its release holds at the header pool, ahead of the undo, and its own clear then fails at its write. And the rule is the same in the posture with no IOMMU, which the start's words admit: there a clear that reads back returns, and one that is not shown is contained.
///
/// The case rejects a start that returns its refusal where the clear is not shown; a contained start that publishes no end record, one whose record names another stage, another run or a third count, and one that names a stage as held where the release ran to its end; a starter that attempts an end record for a start that did not come up, which asks the allocator with the function in reach; a polling thread that arms its starter's hold for such a start in place of parking, or that parks ahead of the record; a write taken as the proof with no read-back; a clear that needs more of the function than its command register; a write to a function that no port of the start holds, by its recorded address or by its driver's name; a rule that returns once a port attached, or once the port's own clear read back; a rule that reads the IOMMU's mode; a start refused at its registration or at its port's attach that undoes, finishes or unmaps ahead of its park; and a second attempt at the clear behind a release that is held at the port's stop.
#[cfg_attr(
    miri,
    ignore = "the packet layout comes from a native size computation"
)]
#[test]
fn a_start_whose_function_s_clear_cannot_be_shown_is_contained_and_parks_behind_its_end_record() {
    run_in_scratch(UNSHOWN, DEADLINE, || {
        let start = "start-fail";
        // A contained start reads no count behind its release: its starter returns on the containment's notice, ahead of the count a start that publishes an end record reads last. One whose release is held at the port's stop reads no second count either: its observer is told that the release begins only behind that stage. So such a start reads at the most the three counts ahead of its release, the first, the arena's and the environment's.
        let unread = |counts: &[Option<Free>]| counts[..(counts.len() - 1).min(3)].to_vec();
        // What a contained start showed: its polling thread's park with the notice of a function in reach, its end record at that park, with the stage that refused and the stage held as `named` gives them, the start's run, no ready, no third count and a verdict of false, and no attempt at that record by its starter.
        let contained = |ended: Ended, state: &Path, named: [&str; 2], what: &str| {
            let Ended::Contained(parked, shown) = ended else {
                panic!("{what}: the start was not contained");
            };
            assert_eq!(parked.notice, HELD_IN_REACH, "{what}: the park's notice");
            assert!(parked.stood, "{what}: the end record stands at the park");
            assert!(shown.ran_contained, "{what}: the starter's answer");
            assert_eq!(parked.creates, 0, "{what}: no attempt of the starter's");
            let [failed, held] = named;
            assert_eq!(
                failed_and_held(state),
                [failed, held, "false"],
                "{what}: the record's stages and its verdict"
            );
            let end = record(state, "end");
            assert_eq!(
                ["run", "ready", "third"].map(|key| value(&end, key)),
                [RUN, "false", "unread"],
                "{what}: the record's run, and no ready and no third count"
            );
            assert_eq!(parked.clears, 1, "{what}: one attempt at the clear");
            parked
        };
        let over = |function: Option<u16>| Scene {
            function,
            ..Scene::default()
        };
        let mut whole = None;
        for (history, script, counts, named, _, _, released) in unstopped(false) {
            let state = scratch("unshown");
            let counts = unread(&counts);
            let ended = started_over(
                over(Some(0)),
                false,
                start,
                &state,
                UNROUTED,
                script,
                &counts,
            );
            let parked = contained(ended, &state, named, history);
            assert_eq!(
                parked.released, released,
                "{history}: the release steps recorded at the park"
            );
            assert_eq!(parked.command, Some(0), "{history}: the register");
            // The first start's record, whole: an attach refused behind the driver's configure.
            whole.get_or_insert_with(|| std::fs::read_to_string(state.join("end")).unwrap());
            let _ = std::fs::remove_dir_all(&state);
        }
        let whole = whole.expect("the first start's end record");
        assert_eq!(
            timeless(&whole),
            CONTAINED_END,
            "the record of a refused attach, pair for pair"
        );
        let [(_, script, counts, ..), ..] = unstopped(false);
        let counts = unread(&counts);
        // What the record of a start refused at its port's attach names, written out: the attach, and the port's stop, where the stop that is not shown holds the release.
        let attach = ["PortAttach", "PortStop"];
        // The same attach where its function's stop is shown: the counts its start reads, and the stage its end record names as held.
        let [(_, _, returned, [_, released], ..), ..] = unstopped(true);
        let state = scratch("unshown-zero-write");
        let alone = over(Some(BUS_MASTER));
        let ended = started_over(alone, false, start, &state, UNROUTED, script, &counts);
        let parked = contained(ended, &state, attach, "a clear that writes zero");
        assert_eq!(parked.command, Some(0), "a clear that writes zero");
        let _ = std::fs::remove_dir_all(&state);

        let state = scratch("unshown-unheld");
        let unheld = Scene {
            unheld: true,
            ..Scene::default()
        };
        // The port's attach refuses as it does for a function the environment holds no port of.
        let unidentified = Some(Plant::Attach(PortError::Identity));
        let identity = (Some(Stage::PortAttach), unidentified);
        let ended = started_over(unheld, false, start, &state, UNROUTED, identity, &counts);
        let what = "a function no port of the start holds";
        let parked = contained(ended, &state, attach, what);
        assert_eq!(parked.command, Some(LIVE), "no port, so no write");
        let _ = std::fs::remove_dir_all(&state);

        // A port stands at the recorded address with the ENA driver's name and another MAC than the inventory records, at each of the three readings: it is not the recorded port, and the attach refuses its identity.
        let state = scratch("unshown-foreign");
        let foreign = Scene {
            foreign: true,
            ..Scene::default()
        };
        let ended = started_over(foreign, false, start, &state, UNROUTED, identity, &counts);
        let parked = contained(ended, &state, attach, "a port with another MAC");
        assert_eq!(
            parked.command,
            Some(LIVE),
            "a port with another MAC shows no control, so no write"
        );
        let _ = std::fs::remove_dir_all(&state);

        // The reading at the environment's stage shows the recorded port. The bring-up's reading ahead of the attach finds no port at the address, and neither does the attach's own, which refuses its identity: the port has left the environment.
        let state = scratch("unshown-left");
        let left = Scene {
            seen: Some([Seen::Own, Seen::Gone, Seen::Gone]),
            ..Scene::default()
        };
        let ended = started_over(left, false, start, &state, UNROUTED, identity, &counts);
        let parked = contained(ended, &state, attach, "a port that left the environment");
        assert_eq!(
            parked.command,
            Some(LIVE),
            "a port that left shows no control any more, so no write"
        );
        let _ = std::fs::remove_dir_all(&state);

        let state = scratch("unshown-uninitialized");
        let unheld = Scene {
            unheld: true,
            ..Scene::default()
        };
        let uninitialized = (Some(Stage::Environment), None);
        let two = [free(10), free(9)];
        let ended = started_over(unheld, false, start, &state, UNROUTED, uninitialized, &two);
        // The release of a failed initialization ran to its end ahead of the asking, so its record names no stage as held.
        let what = "a failed initialization over a live function";
        let parked = contained(ended, &state, ["Environment", "none"], what);
        assert_eq!(parked.command, Some(LIVE), "no port, so no write");
        let _ = std::fs::remove_dir_all(&state);

        // The control of the clear's access: it needs the function's command register alone. The port's own open refuses the function for the `reset` it lacks, ahead of any port.
        let state = scratch("shown-resetless");
        let resetless = Scene {
            resetless: true,
            ..Scene::default()
        };
        let unopened = PortError::Pci(std::io::ErrorKind::NotFound);
        let unopened = (Some(Stage::PortAttach), Some(Plant::Attach(unopened)));
        let ended = started_over(
            resetless, false, start, &state, UNROUTED, unopened, &returned,
        );
        let Ended::Returned(shown) = ended else {
            panic!("a function with no `reset`: the start did not return");
        };
        assert_eq!(shown.function, Some(QUIET), "a function with no `reset`");
        assert_eq!(shown.clears, 1, "a function with no `reset`");
        assert_eq!(failed_and_held(&state), [attach[0], released, "false"]);
        let _ = std::fs::remove_dir_all(&state);

        let state = scratch("unshown-unrecorded");
        let ended = started_over(
            over(Some(0)),
            true,
            start,
            &state,
            UNROUTED,
            script,
            &counts,
        );
        let Ended::Contained(parked, shown) = ended else {
            panic!("a state directory that is gone: the start was not contained");
        };
        assert_eq!(
            parked.notice, HELD_IN_REACH,
            "a state directory that is gone"
        );
        assert!(shown.ran_contained, "a state directory that is gone");
        assert!(
            !parked.stood,
            "a state directory that is gone takes no record"
        );
        assert_eq!(parked.creates, 0, "a state directory that is gone");
        assert_eq!(parked.clears, 1, "a state directory that is gone");

        // Behind an attached port whose own stop cleared a live register and read the clear back: the release holds at the header pool, ahead of the undo, so no stop of the port is proven, and the start's own clear fails at its write.
        let state = scratch("unshown-attached");
        let unwritable = Scene {
            unwritable: true,
            ..Scene::default()
        };
        let held_pool = (None, Some(Plant::Refuse(ReleaseStage::HeaderPool)));
        let four = [free(10), free(9), free(9), free(6)];
        let ended = started_over(unwritable, false, start, &state, UNROUTED, held_pool, &four);
        let named = ["Stations", "HeaderPool"];
        let parked = contained(ended, &state, named, "behind an attached port");
        assert_eq!(
            value(&record(&state, "end"), "second"),
            "2048kB:6,1048576kB:0",
            "behind an attached port: the second count, read where the release began"
        );
        assert_eq!(parked.command, Some(QUIET), "the port's own clear");
        let _ = std::fs::remove_dir_all(&state);

        // The posture with no IOMMU, which the start's words admit, under the attach refused behind the driver's configure: the rule is the same there. A clear that reads back returns, and one that is not shown is contained.
        let state = scratch("shown-physical");
        let physical = Scene {
            physical: true,
            ..Scene::default()
        };
        let ended = started_over(physical, false, start, &state, UNROUTED, script, &returned);
        let Ended::Returned(shown) = ended else {
            panic!("a clear that read back with no IOMMU: the start did not return");
        };
        assert_eq!(shown.function, Some(QUIET), "with no IOMMU");
        assert_eq!(shown.clears, 1, "with no IOMMU");
        assert_eq!(failed_and_held(&state), [attach[0], released, "false"]);
        let _ = std::fs::remove_dir_all(&state);
        let state = scratch("unshown-physical");
        let physical = Scene {
            function: Some(0),
            physical: true,
            ..Scene::default()
        };
        let ended = started_over(physical, false, start, &state, UNROUTED, script, &counts);
        contained(ended, &state, attach, "with no IOMMU");
        let _ = std::fs::remove_dir_all(&state);
    });
}

/// A served start that came up and stopped parks as a refused one does where its function is in reach. The `serve` comes up over a live function and is stopped; the port's own stop clears bus mastering and reads the clear back; the release then holds at the header pool, ahead of the undo, so no stop of the port is proven; and the start's own clear fails at its write. The ready record stands, the end record names no stage that refused and the header pool as held, the start made one attempt at its clear, and the starter parks with the runtime's notice behind that record.
///
/// A second start is the control of a publication that fails. It is the same start, and the create step of its end record alone fails, behind a ready record that stands. The starter made its attempt at the end record, no end record is published, and the starter parks with the same notice: the hold is owed whatever the attempt gave.
///
/// The case rejects a park that is decided for a refused start alone, and a rule that takes the port's own clear for the proof where the release held ahead of the undo. The second start rejects a starter that pays its hold only behind an end record that was published, which returns here over a function in reach.
#[cfg_attr(
    miri,
    ignore = "the packet layout comes from a native size computation"
)]
#[test]
fn a_served_start_that_stopped_behind_a_held_pool_and_an_unshown_clear_parks_behind_its_end_record()
{
    crate::exact_child::run(UNSHOWN_SERVE, DEADLINE, || {
        let state = scratch("unshown-serve");
        let unwritable = Scene {
            unwritable: true,
            ..Scene::default()
        };
        let held_pool = (None, Some(Plant::Refuse(ReleaseStage::HeaderPool)));
        let counts = no_share_five(free(10), free(6), free(10));
        let ended = started_over(
            unwritable, false, "serve", &state, ROUTED, held_pool, &counts,
        );
        let Ended::Parked(parked) = ended else {
            panic!("a served start in reach: the start ended in place of parking");
        };
        assert!(state.join("ready").exists(), "the start came up");
        assert!(parked.stood, "the end record stands at the park");
        assert_eq!(
            parked.creates, 2,
            "the ready record's attempt and the end's"
        );
        assert_eq!(parked.clears, 1, "one attempt at the clear");
        assert_eq!(parked.command, Some(QUIET), "the port's own clear");
        assert_eq!(failed_and_held(&state), ["none", "HeaderPool", "false"]);
        let _ = std::fs::remove_dir_all(&state);

        // The control of a publication that fails: the same start, whose end record's create alone fails, behind a ready record that stands. The hold is owed whatever the attempt gave.
        let state = scratch("unshown-serve-unpublished");
        let unpublished = Scene {
            unwritable: true,
            records: vec![
                (RecordStep::Create, Outcome::Pass),
                (RecordStep::Create, Outcome::Errno(libc::EIO)),
            ],
            ..Scene::default()
        };
        let ended = started_over(
            unpublished,
            false,
            "serve",
            &state,
            ROUTED,
            held_pool,
            &counts,
        );
        let Ended::Parked(parked) = ended else {
            panic!("a served start whose end record fails: the start ended in place of parking");
        };
        assert!(state.join("ready").exists(), "the start came up");
        assert_eq!(parked.notice, HELD_IN_REACH, "the starter's own park");
        assert_eq!(
            parked.creates, 2,
            "the ready record's attempt and the end's"
        );
        assert!(!parked.stood, "no end record is published");
        assert!(!state.join("end").exists(), "no end record is published");
        assert_eq!(parked.clears, 1, "one attempt at the clear");
        let _ = std::fs::remove_dir_all(&state);
    });
}

/// A start that ended with its network function in reach holds its process also where its starter unwinds behind the start's return. The start comes up over a live function and is stopped; the port's own stop clears bus mastering and reads the clear back, the release then holds at the header pool, and the start's own clear fails at its write, so the polling thread arms its starter's half of the hold; the starter then panics at its last count, the one it reads behind the stop's return and ahead of its end record. The starter's thread parks with the runtime's notice and does not end; the unwind passes the end record's attempt by, so no end record stands, and the one record's attempt the starter made is its ready record's.
///
/// The case rejects a hold that is paid only on the starter's straight line behind its end record: the unwind passes that line by, the thread ends, and the process goes on to hand back memory the function may still reach.
///
/// A second row unwinds the starter out of the start itself. The registration's stage panics on the polling thread over a register the start's claim cannot write, so the one clear that thread then owes fails at its write; the thread arms its starter's half of the hold and resumes the panic on the starter, which parks with the same notice where that half drops, with no attempt at an end record. The row rejects a polling thread that resumes its panic at once with nothing armed: the starter's thread then ends with the panic and nothing holds the process.
#[cfg_attr(
    miri,
    ignore = "the packet layout comes from a native size computation"
)]
#[test]
fn a_start_in_reach_whose_starter_unwinds_at_its_last_count_still_parks_with_the_notice() {
    crate::exact_child::run(UNWOUND_COUNT, DEADLINE, || {
        let state = scratch("unwound-count");
        // The starter's last count is left out of the script, so the scripted reader panics there, on the starter's thread.
        let counts = no_share_five(free(10), free(6), free(10));
        let counts = &counts[..counts.len() - 1];
        let unshown = Scene {
            unwritable: true,
            ..Scene::default()
        };
        let held_pool = (None, Some(Plant::Refuse(ReleaseStage::HeaderPool)));
        let ended = started_over(unshown, false, "serve", &state, ROUTED, held_pool, counts);
        let Ended::Parked(parked) = ended else {
            panic!("a starter that unwinds at its last count: the start returned");
        };
        assert!(state.join("ready").exists(), "the start came up");
        assert_eq!(parked.notice, HELD_IN_REACH);
        assert_eq!(parked.clears, 1, "one attempt at the clear");
        assert_eq!(parked.command, Some(QUIET), "the port's own clear");
        assert!(!parked.stood, "the unwind passes the end record by");
        assert_eq!(parked.creates, 1, "the ready record's attempt alone");
        let _ = std::fs::remove_dir_all(&state);

        // The start's own unwind: its polling thread panics inside the bring-up, arms the hold behind a clear that fails at its write, and resumes the panic on the starter.
        let state = scratch("unwound-start");
        let [(_, _, counts, _, _, _, _), ..] = unstopped(true);
        let unshown = Scene {
            unwritable: true,
            ..Scene::default()
        };
        let unwinds = (None, Some(Plant::Unwinds(Stage::Registration)));
        let ended = started_over(
            unshown,
            false,
            "start-fail",
            &state,
            UNROUTED,
            unwinds,
            &counts,
        );
        let Ended::Parked(parked) = ended else {
            panic!("a polling thread that unwinds in reach: the start returned");
        };
        assert_eq!(parked.notice, HELD_IN_REACH);
        assert_eq!(parked.clears, 1, "one attempt at the clear");
        assert_eq!(parked.command, Some(LIVE), "the register as it stood");
        assert!(!parked.stood, "the unwind passes the end record by");
        assert_eq!(parked.creates, 0, "the unwind passes the end record by");
        let _ = std::fs::remove_dir_all(&state);
    });
}

/// A served start that ends with its network function in reach holds its process also where its starter unwinds out of its ready step. The start comes up over a live function; its ready step is entered and panics, and the unwind drops the runtime, whose polling thread runs the release: the port's own stop clears bus mastering and reads the clear back, the release holds at the header pool, and the clear the start then owes fails at its write. The starter's thread parks with the runtime's notice, behind the runtime's stop, and does not end. The release is one that returns under the parking supervisor, so the park is the starter's hold and no containment's.
///
/// The case rejects a hold that is paid only on the starter's straight line: an unwind out of the ready step never reaches it. It also rejects a start that does not enter its ready step: such a start stops on its straight line and parks behind an end record, with no entry witnessed.
#[cfg_attr(
    miri,
    ignore = "the packet layout comes from a native size computation"
)]
#[test]
fn a_served_start_in_reach_whose_ready_step_unwinds_its_starter_still_parks_with_the_notice() {
    crate::exact_child::run(UNWOUND_READY, DEADLINE, || {
        let state = scratch("unwound-ready");
        // The start comes up over a live function, and its ready step panics once it is entered. The unwind stops the start: the port's own stop clears bus mastering and reads the clear back, the release then holds at the header pool, and the clear the start owes behind that hold fails at its write. A count stands ready for each read of a start that came up and stopped, so a start that did not enter its ready step fails for no missing count.
        let counts = no_share_five(free(10), free(6), free(10));
        let unshown = Scene {
            unwritable: true,
            ready_panics: true,
            ..Scene::default()
        };
        let held_pool = (None, Some(Plant::Refuse(ReleaseStage::HeaderPool)));
        let ended = started_over(unshown, false, "serve", &state, ROUTED, held_pool, &counts);
        let Ended::Parked(parked) = ended else {
            panic!("a ready step that unwinds: the start returned");
        };
        assert!(parked.readied, "the ready step was entered");
        assert_eq!(parked.notice, HELD_IN_REACH);
        assert_eq!(parked.clears, 1, "one attempt at the clear");
        assert_eq!(parked.command, Some(QUIET), "the port's own clear");
        assert!(!parked.stood, "the unwind passes the end record by");
        let _ = std::fs::remove_dir_all(&state);
    });
}

/// A served start whose stop is contained holds its process also where its starter unwinds out of its ready step. The start comes up; its ready step is entered and panics, and the unwind drops the runtime, whose release leaves the port's stop unproven: the port asks the supervisor, the runtime tells the containment, and the supervisor parks the polling thread. The runtime's drop joins nothing on that notice and parks the starter there, with the contained notice and no end record.
///
/// The case rejects a drop that returns on the containment's notice, on the program's path: the starter's thread then ends with its unwind, and the process goes on to hand back memory behind an unproven stop.
#[cfg_attr(
    miri,
    ignore = "the packet layout comes from a native size computation"
)]
#[test]
fn a_served_start_whose_ready_step_unwinds_behind_a_contained_stop_still_parks() {
    crate::exact_child::run(UNWOUND_CONTAINED, DEADLINE, || {
        let state = scratch("unwound-contained");
        let counts = no_share(free(10), free(6), free(10));
        let panics = Scene {
            ready_panics: true,
            ..Scene::default()
        };
        let unproven = (None, Some(Plant::Refuse(ReleaseStage::PortStop)));
        let ended = started_over(panics, false, "serve", &state, ROUTED, unproven, &counts);
        let Ended::Parked(parked) = ended else {
            panic!("a ready step that unwinds behind a contained stop: the start returned");
        };
        assert!(parked.readied, "the ready step was entered");
        assert_eq!(parked.notice, HELD_CONTAINED);
        assert!(!parked.stood, "the unwind passes the end record by");
        let _ = std::fs::remove_dir_all(&state);
    });
}

#[cfg_attr(
    miri,
    ignore = "the packet layout comes from a native size computation"
)]
#[test]
fn a_start_in_reach_ignores_sigint_sighup_and_sigquit_from_its_end_record_s_attempt_on() {
    crate::exact_child::run(ARMED, DEADLINE, || {
        for signal in [libc::SIGINT, libc::SIGHUP, libc::SIGQUIT] {
            crate::exact_child::default_action(signal);
        }
        let state = scratch("armed");
        // A start that came up and whose stop leaves its function in reach: the port's own stop clears the register, the release holds at the header pool, and the start's own clear fails at its write.
        let unshown = Scene {
            unwritable: true,
            ..Scene::default()
        };
        let held_pool = (None, Some(Plant::Refuse(ReleaseStage::HeaderPool)));
        let counts = no_share_five(free(10), free(6), free(10));
        let ended = started_over(unshown, false, "serve", &state, ROUTED, held_pool, &counts);
        let Ended::Parked(parked) = ended else {
            panic!("a served start in reach: the start ended in place of parking");
        };
        assert!(parked.stood, "premise: the starter wrote its end record");
        assert_eq!(
            parked.ignored,
            Some(true),
            "the polling thread set the three signals ignored where it armed the hold, ahead of the \
             starter's attempt at its end record"
        );
        let _ = std::fs::remove_dir_all(&state);
    });
}

/// A start that did not come up and ends with its network function in reach has the terminal's three signals ignored where its containment begins, ahead of either park. Its polling thread walks the table and tells the containment ahead of its own park, and the park ignores the signals itself; a quit key's default action inside that stretch would end the process with the function in reach and no thread parked. In a child process of the case's own the three signals stand at their default actions, a `start-fail` ends over a function whose clear is not shown, and the case reads the three on the polling thread at its entry into the shell's containment, ahead of the table's walk: each reads ignored.
///
/// The case rejects a polling thread that leaves the three signals to its park, and one that ignores them behind the containment's publication: where the containment begins they then read as the case set them.
#[cfg_attr(
    miri,
    ignore = "the packet layout comes from a native size computation"
)]
#[test]
fn a_start_that_did_not_come_up_ignores_the_terminal_s_signals_ahead_of_its_containment_s_notice() {
    run_in_scratch(UNARMED, DEADLINE, || {
        let told = signals_at_the_containment_s_entry();
        let state = scratch("unarmed");
        let [(_, script, counts, ..), ..] = unstopped(false);
        let read = Arc::clone(&told);
        let unshown = Scene {
            function: Some(0),
            built: Mutex::new(Some(Box::new(move |_: &Process| read_at_entry(read)))),
            ..Scene::default()
        };
        let counts = &counts[..3];
        let ended = started_over(
            unshown,
            false,
            "start-fail",
            &state,
            UNROUTED,
            script,
            counts,
        );
        let Ended::Contained(parked, _) = ended else {
            panic!(
                "a start that did not come up over an unshown clear: the start was not contained"
            );
        };
        assert_eq!(parked.notice, HELD_IN_REACH);
        assert_eq!(
            told.load(Ordering::SeqCst),
            1,
            "the three signals where the containment begins"
        );
    });
}

/// The terminal's three signals set to their default actions, as the premise of a case that reads them where a containment begins, and the word that read is kept in: 0 until the read, 1 where each of the three read ignored there, 2 where one did not.
fn signals_at_the_containment_s_entry() -> Arc<AtomicUsize> {
    let terminal = [libc::SIGINT, libc::SIGHUP, libc::SIGQUIT];
    for signal in terminal {
        crate::exact_child::default_action(signal);
    }
    assert_eq!(
        terminal.map(handler_of),
        [libc::SIG_DFL; 3],
        "the premise: the three signals stand at their default actions"
    );
    Arc::new(AtomicUsize::new(0))
}

/// Has the calling thread read the terminal's three signals into `told` at its next entry into the shell's containment, as [`signals_at_the_containment_s_entry`] states the word.
fn read_at_entry(told: Arc<AtomicUsize>) {
    let terminal = [libc::SIGINT, libc::SIGHUP, libc::SIGQUIT];
    super::hosted::runtime::AT_CONTAINMENT.set(Some(Box::new(move || {
        let ignored = terminal.map(handler_of) == [libc::SIG_IGN; 3];
        let order = Ordering::SeqCst;
        let _ = told.compare_exchange(0, if ignored { 1 } else { 2 }, order, order);
    })));
}

/// The controls of the clear a failed start owes. A start that proved its port's stop, a served one that stopped and one refused at its stations behind a release that ran to its end, asks its stages for no stop of the function: its bus mastering is off by the port's own stop. A start whose environment probed nothing, refused with no stage for a core that cannot be read or for a host posture that its words do not admit, at its arena's stage or by an environment that refused its configuration ahead of any native step, asks nothing of its function and leaves its command register as it stood. Each returns.
///
/// The case rejects a start that asks for the function's stop wherever it ends, behind a proven stop among them, and one that writes the command register of a function its environment never probed. Its row of the host posture rejects a start that classes the posture's refusal with the starts that entered native initialization: that start asks for the function's stop, finds bus mastering on and does not return.
#[cfg_attr(
    miri,
    ignore = "the packet layout comes from a native size computation"
)]
#[test]
fn a_start_that_proved_its_port_s_stop_or_probed_no_function_makes_no_clear_and_returns() {
    // A wrong form of the rule parks one of these starts, which the child's deadline then ends.
    crate::exact_child::run(STOPPED, DEADLINE, || {
        let three = no_share(free(10), free(6), free(10));
        for (step, peer) in [("serve", ROUTED), ("start-fail", UNROUTED)] {
            let state = scratch("stopped");
            let shown = run_start(step, &state, peer, (None, None), &three, true);
            assert!(shown.ok, "{step}: {:?}", shown.said);
            assert_eq!(shown.clears, 0, "{step}: no clear behind a proven stop");
            assert_eq!(shown.function, Some(QUIET), "{step}: the port's own stop");
            let _ = std::fs::remove_dir_all(&state);
        }
        let unconfigured = (Some(Stage::Environment), Some(Plant::Unconfigured));
        let rows = [
            // A refusal that belongs to no stage: the core cannot be read.
            (
                false,
                (None, Some(Plant::Coreless)),
                vec![free(10), free(10)],
                "unstarted",
            ),
            // Another refusal that belongs to no stage: the host stands in the physical-address posture, and the start's words do not admit it.
            (true, (None, None), vec![free(10), free(10)], "unstarted"),
            (
                false,
                (Some(Stage::Arena), None),
                vec![free(10), free(10)],
                "Arena",
            ),
            (
                false,
                unconfigured,
                vec![free(10), free(9), free(9), free(10)],
                "Environment",
            ),
        ];
        for (physical, script, counts, failed) in rows {
            let state = scratch("unprobed");
            let scene = Scene {
                physical,
                ..Scene::default()
            };
            let shown = run_given(scene, "start-fail", &state, UNROUTED, script, &counts, true);
            assert!(!shown.ok && !shown.reported, "{failed}");
            assert_eq!(failed_and_held(&state), [failed, "none", "false"]);
            assert_eq!(shown.clears, 0, "{failed}: nothing was probed");
            assert_eq!(shown.function, Some(LIVE), "{failed}: no write");
            let _ = std::fs::remove_dir_all(&state);
        }
    });
}

/// A `start-fail`, a start whose peer has no recorded next hop, fails at
/// the stations stage behind the started port, reads its second count
/// behind its port's stop, the release's first step, with nothing given
/// back, publishes no ready
/// record and ends by its rule for 0. A `start-fail` of two owners whose
/// second peer alone has no recorded next hop fails there too: a start
/// that looked up its first peer alone would pass its stations. A start
/// that fails elsewhere, one
/// that comes up and one whose counts do not return end otherwise, and a
/// start refused ahead of the caller's attach asks for no second count.
#[cfg_attr(
    miri,
    ignore = "the packet layout comes from a native size computation"
)]
#[test]
fn a_start_whose_peer_has_no_next_hop_fails_at_its_stations_and_ends_at_zero() {
    let state = scratch("start-fail");
    let counts = no_share(free(10), free(6), free(10));
    let shown = run_start("start-fail", &state, UNROUTED, (None, None), &counts, true);
    assert!(shown.ok && !shown.reported);
    // Twelve acquisition steps through the stations' refusal; the release
    // records as many steps as that of a start that came up. The second
    // count stands behind the port's stop, the one release step recorded
    // by then: a start that did not come up reads it where its function is
    // stopped, since the read asks the allocator.
    let reads = [
        (0, 0),
        (1, 0),
        (2, 0),
        (12, 1),
        (12, DOWNS - 1),
        (12, DOWNS),
    ];
    assert_eq!(shown.reads, reads);
    assert!(
        !state.join("ready").exists(),
        "a failed start reports no ready"
    );
    let end = record(&state, "end");
    let read = |key| value(&end, key);
    let facts = ["word", "ready", "failed", "held", "second", "ok"].map(read);
    let expected = [
        "start-fail",
        "false",
        "Stations",
        "none",
        "2048kB:6,1048576kB:0",
        "true",
    ];
    assert_eq!(facts, expected);
    let timed = end.iter().filter(|(key, _)| key.starts_with("us.")).count();
    assert_eq!(timed, 13, "the stages ahead of the stations: {end:?}");
    let _ = std::fs::remove_dir_all(&state);

    // Two owners, of which the fixture's inventory records a next hop for the first alone: the refusal names the second peer's address, and not the first's.
    let state = scratch("start-fail-standby");
    let (kind, start) = start_of_two("start-fail", &state, ROUTED, STANDBY);
    let scene = Arc::new(Scene {
        sized: Some(SIZES_OF_TWO),
        ..Scene::default()
    });
    let (directory, inventory) = (held(&state), mappings(false));
    let start = (kind, &start);
    let none = (None, None);
    let shown = run_scene(&scene, start, &directory, &inventory, none, &counts, true);
    assert!(shown.ok && !shown.reported, "{:?}", shown.said);
    let end = record(&state, "end");
    let facts = ["failed", "ok"].map(|key| value(&end, key));
    assert_eq!(facts, ["Stations", "true"], "{:?}", shown.said);
    let named = |peer: &str| shown.said.iter().any(|line| line.contains(peer));
    assert!(
        named("Peer(10.0.2.8)") && !named("Peer(10.0.2.7)"),
        "the peer with no next hop is the second: {:?}",
        shown.said
    );
    let _ = std::fs::remove_dir_all(&state);

    let view = Some(Stage::View);
    let environment = Some(Stage::Environment);
    let three = no_share(free(10), free(6), free(10));
    let rows = [
        // The start comes up: its body returns at once, and no stage failed.
        (ROUTED, None, &three[..], "none", "2048kB:6,1048576kB:0"),
        // The start fails at another stage behind the caller's attach.
        (UNROUTED, view, &three, "View", "2048kB:6,1048576kB:0"),
        // The start fails ahead of the caller's attach.
        (
            UNROUTED,
            environment,
            &[free(10), free(9), free(10)],
            "Environment",
            "unasked",
        ),
        (
            UNROUTED,
            None,
            &no_share(free(10), free(6), free(9)),
            "Stations",
            "2048kB:6,1048576kB:0",
        ),
        (
            UNROUTED,
            None,
            &no_share(free(10), None, free(10)),
            "Stations",
            "unread",
        ),
        // A second count that is read and no lower.
        (
            UNROUTED,
            None,
            &no_share(free(10), free(10), free(10)),
            "Stations",
            "2048kB:10,1048576kB:0",
        ),
    ];
    for (peer, fail, counts, failed, second) in rows {
        let state = scratch("start-fail-refused");
        // A start whose environment's initialization failed holds no port of its function, so it returns only over a function that reads bus mastering off.
        let scene = Scene {
            function: (fail == environment).then_some(QUIET),
            ..Scene::default()
        };
        let script = (fail, None);
        let shown = run_given(scene, "start-fail", &state, peer, script, counts, true);
        assert!(!shown.ok && !shown.reported, "{peer} {fail:?} {counts:?}");
        if peer == ROUTED {
            // A start that came up reads its second count in its body, with the burst standing and no release step run.
            assert_eq!(shown.reads, SERVED_READS);
        }
        let end = record(&state, "end");
        let facts = ["failed", "second", "ok"].map(|key| value(&end, key));
        assert_eq!(facts, [failed, second, "false"], "{peer} {fail:?}");
        if fail == environment {
            let around = ["arena", "environment", "share"].map(|key| value(&end, key));
            let expected = ["2048kB:9,1048576kB:0", "unasked", "unasked"];
            assert_eq!(around, expected, "the arena count alone");
        }
        let _ = std::fs::remove_dir_all(&state);
    }
    // A start that reaches no stage, here for an unreadable core, records `unstarted` and asks for no second count.
    let state = scratch("start-fail-unstarted");
    let coreless = (None, Some(Plant::Coreless));
    let two = [free(10), free(10)];
    let shown = run_start("start-fail", &state, UNROUTED, coreless, &two, true);
    assert!(!shown.ok && !shown.reported);
    assert_eq!(shown.clears, 0, "a refusal with no stage probed nothing");
    assert_eq!(shown.function, Some(LIVE), "a refusal with no stage");
    let end = record(&state, "end");
    let facts = ["failed", "held", "second"].map(|key| value(&end, key));
    assert_eq!(facts, ["unstarted", "none", "unasked"]);
    let _ = std::fs::remove_dir_all(&state);
}

/// A start over an inventory another instance or an earlier boot wrote
/// ends unstarted, for `serve` and `start-fail` alike: no stage is called,
/// so no environment probes a device the inventory names, no stage's time
/// is recorded, no second count is asked for, and the end record names no
/// stage and a release with nothing to run.
#[cfg_attr(
    miri,
    ignore = "the packet layout comes from a native size computation"
)]
#[test]
fn a_start_over_a_stale_inventory_ends_unstarted_with_no_stage_called() {
    let mut other = mappings(false);
    other.instance = "i-0fffffffffffffff0".into();
    let mut earlier = mappings(false);
    earlier.boot = "earlier".into();
    let rows = [
        ("serve", &other, true),
        ("start-fail", &earlier, false),
        ("serve", &earlier, false),
        ("start-fail", &other, true),
    ];
    for (step, stale, instance) in rows {
        let state = scratch("stale");
        let (kind, start) = start_of(step, &state, ROUTED);
        let two = [free(10), free(10)];
        let held = held(&state);
        let shown = run_over(kind, &start, &held, stale, (None, None), &two, true);
        assert!(!shown.ok && !shown.reported, "{step}");
        // The typed refusal carries the hosted start's own sentence of the file, behind the file's path: the binder's sentence behind a file of another instance, and the clause of the program's own line behind one of another boot.
        let typed = match instance {
            true => {
                "the file was written on another instance; `kestrike-bind` writes this file when it binds this host's network device"
            }
            false => {
                "the boot identity the record names differs from the one this host reads now; this line clears no release and no bind: the Entry conditions of docs/runbooks/failover/RB-bind-volume.md say when this host takes them"
            }
        };
        let file = "/var/lib/kestrike/client/mappings";
        let typed = format!("Config(Mappings(\"\\\"{file}\\\": {typed}\"))");
        let failed = match instance {
            true => format!(
                "the start failed: the mappings: \"{file}\": the file was written on another instance; `kestrike-bind` writes this file when it binds this host's network device: {typed}"
            ),
            false => format!(
                "the start failed: the mappings: \"{file}\": the boot identity the record names differs from the one this host reads now; this line clears no release and no bind: the Entry conditions of docs/runbooks/failover/RB-bind-volume.md say when this host takes them: {typed}"
            ),
        };
        let unmet = match step {
            "serve" => "the start ended otherwise than at 0: ready went unreported",
            _ => "the start ended otherwise than at 0: the start did not fail at its stations",
        };
        assert_eq!(shown.said, [failed.as_str(), unmet], "{step}");
        for command in ["--release", "bind again"] {
            let said = shown.said.concat();
            assert!(!said.contains(command), "{step}: {said}");
        }
        assert_eq!(shown.reads, [(0, 0), (0, 0)], "{step}: no stage called");
        assert_eq!(shown.clears, 0, "{step}: nothing was probed");
        assert_eq!(shown.function, Some(LIVE), "{step}: no write");
        assert!(!state.join("ready").exists(), "{step}");
        let end = record(&state, "end");
        let facts = ["ready", "failed", "held", "second", "ok"].map(|key| value(&end, key));
        let expected = ["false", "unstarted", "none", "unasked", "false"];
        assert_eq!(facts, expected, "{step}");
        let timed = end.iter().filter(|(key, _)| key.starts_with("us.")).count();
        assert_eq!(timed, 0, "{step}: no stage's time: {end:?}");
        let _ = std::fs::remove_dir_all(&state);
    }
}

/// A start that its host's check refuses says which readings can have
/// failed, and calls no stage. The line is one line under a mount over
/// either ID's file, under a table whose records all parse and whose
/// check fails ([`SHARED_ID`]), and with no table: it names the two files,
/// and a table that is unreadable beside one that fails its check.
#[cfg_attr(
    miri,
    ignore = "the packet layout comes from a native size computation"
)]
#[test]
fn a_start_that_cannot_read_its_host_s_identities_says_which_reading_failed() {
    let file = "/var/lib/kestrike/client/mappings";
    // The typed refusal carries the hosted start's own sentence of an unread host, behind the file's path.
    let failed = format!(
        "the start failed: the host: its instance and boot identities could not be read as `kestrike-bind` reads them: the board asset tag's file or the boot ID's is unreadable or stands under a mount, or the mount table is unreadable or fails its check; the mappings \"{file}\" were held against no identity: Config(Mappings(\"\\\"{file}\\\": the running host's own instance ID or boot ID cannot be read or stands under a mount, or the mount table cannot be read or fails its check, so the file cannot be held to this host and this boot\"))"
    );
    let unmet = "the start ended otherwise than at 0: ready went unreported";
    let tables = COVERS.map(|(_, cover)| Some(format!("{MOUNTS}{cover}")));
    let unchecked = Some(format!("{MOUNTS}{SHARED_ID}"));
    for table in tables.into_iter().chain([unchecked, None]) {
        let state = scratch("unidentified");
        let (kind, start) = start_of("serve", &state, ROUTED);
        let two = [free(10), free(10)];
        let what = format!("{table:?}");
        let scene = Arc::new(Scene {
            table: Some(table),
            ..Scene::default()
        });
        let planted = (None, None);
        let held = held(&state);
        let shown = run_scene(
            &scene,
            (kind, &start),
            &held,
            &mappings(false),
            planted,
            &two,
            true,
        );
        assert!(!shown.ok && !shown.reported, "{what}");
        assert_eq!(shown.said, [failed.as_str(), unmet], "{what}");
        assert_eq!(shown.reads, [(0, 0), (0, 0)], "{what}: no stage called");
        let _ = std::fs::remove_dir_all(&state);
    }
}

#[cfg_attr(
    miri,
    ignore = "the packet layout comes from a native size computation"
)]
#[test]
fn a_start_over_mappings_of_another_instance_and_boot_keeps_the_instance_s_sentence() {
    let mut other = mappings(false);
    other.instance = "i-0fffffffffffffff0".into();
    other.boot = "earlier".into();
    let state = scratch("stale-both");
    let (kind, start) = start_of("serve", &state, ROUTED);
    let two = [free(10), free(10)];
    let shown = run_over(
        kind,
        &start,
        &held(&state),
        &other,
        (None, None),
        &two,
        true,
    );
    let file = "/var/lib/kestrike/client/mappings";
    let failed = format!(
        "the start failed: the mappings: \"{file}\": the file was written on another instance; `kestrike-bind` writes this file when it binds this host's network device: Config(Mappings(\"\\\"{file}\\\": the file was written on another instance; `kestrike-bind` writes this file when it binds this host's network device\"))"
    );
    assert_eq!(shown.said.first(), Some(&failed));
    let _ = std::fs::remove_dir_all(&state);
}

#[cfg_attr(
    miri,
    ignore = "the packet layout comes from a native size computation"
)]
#[test]
fn a_start_refused_at_its_arena_states_the_pages_its_words_ask_for() {
    let short = std::io::Error::from_raw_os_error(libc::ENOMEM);
    for (pools, asked, free_pages) in [
        (&POOLS[..], "1 hugepage", "1 free 2 MiB page"),
        (&NINE_PAGES[..], "9 hugepages", "9 free 2 MiB pages"),
    ] {
        let state = scratch("arena-short");
        let (kind, start) = start_over("serve", &state, ROUTED, pools, &[UNIT_BUDGET]);
        let two = [free(10), free(10)];
        let script = (Some(Stage::Arena), Some(Plant::ShortMap));
        let shown = run_in(kind, &start, &held(&state), script, &two, true);
        assert!(!shown.ok && !shown.reported, "{asked}");
        let sentence = format!(
            "the start failed: the arena: the Map of {asked} of 2 MiB on node 0 failed: {short}, as it does where the pages run short there or this process's hugetlb control group is at its reservation limit (hugetlb.2MB.rsvd.max); reserve {free_pages} on node 0 beyond the native environment's draw from the same pool, or raise that limit, and run again: Arena(ArenaFailure {{ error: Os {{ phase: Map, "
        );
        let said = shown.said.first().expect("the failed start's line");
        assert!(said.starts_with(&sentence), "{said}");
        assert!(said.ends_with("retained: None })"), "{said}");
        let end = record(&state, "end");
        assert_eq!(value(&end, "failed"), "Arena", "{asked}");
        let _ = std::fs::remove_dir_all(&state);
    }
}

/// The words' engine budget is the start's, and the whole of what the start
/// charges is held against it at load: a budget that holds the completion
/// table's entries and no byte more, so that the arena's stage would make
/// the first charge past it, refuses the start as the configuration's,
/// naming the arena's backing as the first part past the limit. No stage is
/// called, the end record reads `unstarted`, and the start ends otherwise
/// than at 0. The same words with the fixture's budget pass the checks.
#[cfg_attr(
    miri,
    ignore = "the packet layout comes from a native size computation"
)]
#[test]
fn a_words_budget_that_holds_the_entries_alone_is_refused_at_load_with_no_stage_called() {
    let state = scratch("budget");
    // The budget holds the completion table's entries and no byte more, so the arena's stage would make the first charge past it.
    let (_, roomy) = start_with("serve", &state, ROUTED, &[]);
    let checked = roomy.hosted(&credential()).validate();
    let (_, charged) = checked.expect("the fixture's words pass").table();
    let entries = charged.budget.used();
    assert!(
        entries > 0,
        "the entries' fixed bytes and their buffers are charged"
    );
    let (kind, start) = start_with(
        "serve",
        &state,
        ROUTED,
        &[("--engine-bytes", &entries.to_string())],
    );
    assert_eq!(start.budget, entries);
    let two = [free(10), free(10)];
    let shown = run_in(kind, &start, &held(&state), (None, None), &two, true);
    assert!(!shown.ok && !shown.reported);
    assert_eq!(shown.reads, [(0, 0), (0, 0)], "no stage called");
    let end = record(&state, "end");
    let facts =
        ["ready", "failed", "held", "arena", "share", "second", "ok"].map(|key| value(&end, key));
    let expected = [
        "false",
        "unstarted",
        "none",
        "unasked",
        "unasked",
        "unasked",
        "false",
    ];
    assert_eq!(facts, expected);
    let refusal = format!("EngineBudgetExceeded {{ limit: {entries}, used: {entries}, ");
    let named = |line: &String| line.contains(&refusal) && line.contains("part: \"arena backing\"");
    assert!(shown.said.iter().any(named), "{:?}", shown.said);
    let _ = std::fs::remove_dir_all(&state);
}

/// A `serve` whose recovery worker cannot start publishes no ready record:
/// the burst stage's own check refuses the start ahead of its body, so its
/// ready step does not run, the release runs to its end behind the port's
/// proven stop, nothing asks for containment, and the end record names the
/// burst as the stage that failed.
///
/// The case rejects a start that takes a watch with no worker: it comes
/// up, publishes the ready record and runs its ready step.
#[cfg_attr(
    miri,
    ignore = "the packet layout comes from a native size computation"
)]
#[test]
fn a_serve_whose_recovery_worker_cannot_start_publishes_no_ready_and_fails_at_its_burst() {
    let state = scratch("no-recovery-worker");
    let counts = no_share(free(10), free(6), free(10));
    let script = (None, Some(Plant::NoRecoveryWorker));
    let shown = run_start("serve", &state, ROUTED, script, &counts, true);
    assert!(
        !state.join("ready").exists(),
        "a refused start publishes no ready record"
    );
    assert!(!shown.ok && !shown.reported);
    assert_eq!(failed_and_held(&state), ["Burst", "none", "false"]);
    assert_eq!(value(&record(&state, "end"), "ready"), "false");
    let stopped = (shown.function, shown.clears, shown.contained);
    assert_eq!(stopped, (Some(QUIET), 0, 0), "the port's own stop alone");
    let _ = std::fs::remove_dir_all(&state);
}

/// A start run through the scripted process leaves the script nothing
/// cached over its arena: a start that fails between its view stage and
/// its receive pool made a receive mock that no stage took, and behind the
/// start the script holds neither that mock nor a late release's state.
#[cfg_attr(
    miri,
    ignore = "the packet layout comes from a native size computation"
)]
#[test]
fn a_start_through_the_scripted_process_leaves_no_mock_cached_over_its_arena() {
    for fail in [Stage::HeaderPool, Stage::PayloadPool, Stage::ReceivePool] {
        let state = scratch("uncached");
        let counts = no_share(free(10), free(9), free(10));
        let script = (Some(fail), None);
        let shown = run_start("serve", &state, ROUTED, script, &counts, true);
        assert!(!shown.ok && !shown.reported, "{fail:?}");
        let failed = value(&record(&state, "end"), "failed");
        assert_eq!(failed, format!("{fail:?}"));
        assert!(!shown.kept, "{fail:?}");
        let _ = std::fs::remove_dir_all(&state);
    }
}

/// The counts of a start whose arena's stage takes nine pages of 2 MiB and
/// whose environment's stage takes one, which stays out to the process's
/// exit: `third` is that one page below `first`.
const ONE_PAGE_SHARE: [u64; 5] = [1024, 1015, 1014, 1013, 1023];

/// One start of `step` over pools that back nine pages, reading `counts`, with what it said of its rule.
/// The optional reason contains the suffix of the last returned line beginning with `the start ended otherwise than at 0: `.
fn run_heard(step: &str, state: &Path, counts: &[Option<Free>]) -> (Shown, Option<String>) {
    run_heard_over(step, state, &NINE_PAGES, counts)
}

/// [`run_heard`] with `pools` as the arena's pools, under the unit's budget. `counts` are the five the start's rule reads. The start's release reaches its arena, so it reads one count more between the fourth and the fifth, which no rule reads: the helper scripts it as the count behind the environment's stage, with the arena's pages and the environment's share still out.
fn run_heard_over(
    step: &str,
    state: &Path,
    pools: &[&str],
    counts: &[Option<Free>],
) -> (Shown, Option<String>) {
    let peer = if step == "serve" { ROUTED } else { UNROUTED };
    let (kind, start) = start_over(step, state, peer, pools, &[UNIT_BUDGET]);
    let mut counts = counts.to_vec();
    counts.insert(4, counts[2].clone());
    let shown = run_in(kind, &start, &held(state), (None, None), &counts, true);
    let rule = "the start ended otherwise than at 0: ";
    let unmet = shown.said.iter().rev();
    let reason = unmet.filter_map(|line| line.strip_prefix(rule)).next();
    let reason = reason.map(str::to_owned);
    (shown, reason)
}

/// `serve` and `start-fail` end at 0 when `third` equals `first` minus `share`, including when `share` is zero.
/// The pools back the arena with nine pages, which the arena's stage takes, and the end record holds the page size and the nine.
#[cfg_attr(
    miri,
    ignore = "the packet layout comes from a native size computation"
)]
#[test]
fn a_start_that_leaves_only_the_environment_s_share_out_ends_at_zero() {
    let (one, none) = ("2048kB:1,1048576kB:0", "2048kB:0,1048576kB:0");
    let keys = [
        "page",
        "backing",
        "first",
        "arena",
        "environment",
        "share",
        "second",
        "view",
        "third",
        "stayed",
        "ok",
    ];
    for step in ["serve", "start-fail"] {
        let state = scratch("share");
        let (shown, reason) = run_heard(step, &state, &ONE_PAGE_SHARE.map(free));
        assert!(shown.ok, "{step}: {reason:?}");
        assert_eq!(shown.reported, step == "serve", "{step}");
        let end = record(&state, "end");
        let expected = [
            "2048kB",
            "9",
            "2048kB:1024,1048576kB:0",
            "2048kB:1015,1048576kB:0",
            "2048kB:1014,1048576kB:0",
            one,
            "2048kB:1013,1048576kB:0",
            "2048kB:1014,1048576kB:0",
            "2048kB:1023,1048576kB:0",
            one,
            "true",
        ];
        assert_eq!(keys.map(|key| value(&end, key)), expected, "{step}");
        let _ = std::fs::remove_dir_all(&state);

        let state = scratch("share-none");
        let counts = [1024, 1015, 1015, 1015, 1024].map(free);
        let (shown, reason) = run_heard(step, &state, &counts);
        assert!(shown.ok, "{step}: {reason:?}");
        let end = record(&state, "end");
        let facts = ["share", "stayed", "ok"].map(|key| value(&end, key));
        assert_eq!(facts, [none, none, "true"], "{step}");
        let _ = std::fs::remove_dir_all(&state);
    }
}

#[test]
fn a_client_unit_s_size_words_back_the_arena_with_ten_pages_of_two_mebibytes() {
    let state = Path::new("/var/lib/kestrike/client/state");
    let page = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../docs/client-host.md");
    let page = std::fs::read_to_string(&page)
        .unwrap_or_else(|error| panic!("{}: {error}", page.display()));
    let unit = page
        .lines()
        .find_map(|line| line.strip_prefix("ExecStart="));
    let unit = unit.expect("the page's unit starts the program");
    let words = unit.split(' ').skip(1).map(OsString::from);
    let Ok(Step::Start(Kind::Serve, start)) = parse(words) else {
        panic!("the unit's words name a served start: {unit}");
    };
    assert_eq!(start.state, state, "the unit's state directory");
    assert_eq!(start.page, HugepageSize::TwoMiB);
    let pools = start.pools.iter();
    let mut pools: Vec<_> = pools
        .map(|pool| (pool.kind, pool.count, pool.buffer_len))
        .collect();
    pools.sort_by_key(|(_, count, _)| *count);
    let stated = [
        (PoolKind::ReadResponse, 8, 16_384),
        (PoolKind::PacketHeader, 508, 4096),
        (PoolKind::PacketReceive, 1024, 16_384),
    ];
    assert_eq!(pools, stated, "the pools the page's prose gives");
    assert!(!start.dma.allow_no_iommu, "the unit's example refuses");
    let arena = start.config().arena.validate().expect("a valid arena");
    assert_eq!(1_024 * 16_384 + 508 * 4_096 + 8 * 16_384, 18_989_056);
    assert_eq!(arena.backing_len(), 20_971_520);
    assert_eq!(arena.hugepage().bytes(), 2_097_152);
    assert_eq!(start.backing(), Some(10));
    let valid = start.hosted(&credential()).validate();
    assert!(
        valid.is_ok(),
        "the unit's words start a hosted client: {valid:?}"
    );
    let hosted = start.hosted(&credential());
    let client = &hosted.clients[0];
    let windows = (client.caps.window, client.fetch.window);
    assert_eq!(windows, (32, 32), "the session's window and a get's");
    let data = (start.config().receive - start.reserve) as u64;
    let boxes = u64::from(client.fetch.boxes);
    assert_eq!(
        (boxes, data),
        (64, 424),
        "a get's boxes in the data buffers"
    );
    assert_eq!(boxes * 16_384, 1_048_576);
    let fits = |slots: u32| {
        let words = Start {
            slots,
            ..start.clone()
        };
        let hosted = words.hosted(&credential());
        crate::net::driver::boxes_fit(&hosted.clients, data as u32)
    };
    assert!(
        fits(13) && !fits(14),
        "the driver's rule on a client's boxes"
    );
    // The load's own answer to a configuration: none, or its refusal's kind as printed. The load asks the driver's rule with the receive pool's count less the reserve, so boxes past it read `Boxes`.
    let loaded = |hosted: super::hosted::Config| {
        let refused = hosted.validate().map(drop);
        refused.map_err(|refused| format!("{refused:?}"))
    };
    let boxed = || Err("Boxes".to_owned());
    // A row that reads `Boxes` is turned away ahead of the budget's check, the load's last, and shows nothing of the budget. The same record with each client's boxes alone lowered to its one fetch window, where they fit, is judged to that check's end: no part of the start's sum reads the boxes, so the lowered record charges what the row's own does.
    let lowered = |mut hosted: super::hosted::Config| {
        for client in &mut hosted.clients {
            client.fetch.boxes = client.fetch.window;
        }
        loaded(hosted)
    };
    for stated in [
        "bytes and eight response buffers of 16,384 bytes are 18,989,056 bytes, and",
        "receive buffers for each of the `--slots` at once: 64 here, 1,048,576 bytes",
        "leaves, 424 of the 1,024, so these pools take 13 slots at the most, and a",
        "to 45 slots with `--pool packet-receive:2040x16384`. The reserve also holds",
        "largest power of two that is at most half the pool's count: 512 below 2,048",
        "takes a `--reserve` of 1032 under `--batch 8`, and a smaller reserve is",
    ] {
        assert!(page.contains(stated), "the page states: {stated}");
    }
    // The unit with a standby: a second `--peer` and `--endpoint`, and sixteen response buffers, eight for each owner's client. Each owner's client holds 32 receive buffers for each slot, so the 424 take the 384 boxes of 6 slots at both, and not the 448 of 7.
    let pair = unit.replace("read-response:8x16384", "read-response:16x16384");
    let pair = format!("{pair} --peer 10.0.2.8:7000 --endpoint 14745602");
    let Ok(Step::Start(Kind::Serve, pair)) = parse(pair.split(' ').skip(1).map(OsString::from))
    else {
        panic!("the unit's words with a second owner name a served start: {pair}");
    };
    assert_eq!(pair.backing(), Some(10), "sixteen response buffers");
    let of_two = |slots: u32| {
        let words = Start {
            slots,
            ..pair.clone()
        };
        let hosted = words.hosted(&credential());
        assert_eq!(hosted.clients.len(), 2, "a client for each owner");
        let boxes: u32 = hosted.clients.iter().map(|client| client.fetch.boxes).sum();
        (loaded(hosted.clone()), lowered(hosted), boxes)
    };
    assert_eq!(
        [2, 6, 7].map(of_two),
        [
            (Ok(()), Ok(()), 128),
            (Ok(()), Ok(()), 384),
            (boxed(), Ok(()), 448)
        ],
        "the unit's budget holds both clients to 7 slots, and the load takes their boxes to 6 slots"
    );
    for stated in [
        "`--pool read-response:16x16384` in the place of the unit's eight, which the ten",
        "`--slots` at each owner, so these pools take 6 slots at the most for a unit of",
    ] {
        assert!(page.contains(stated), "the page states: {stated}");
    }
    // A client that asks 80 slots of an owner planned under a stated rate. A receive pool of 3,592 less a reserve of
    // 1,032 leaves 2,560 data buffers, 32 for each slot.
    let session = 80_u32;
    let sized = |(slots, reserve): (u32, u32), receive: u32, budget: usize| {
        let mut wide = Start {
            slots,
            reserve,
            budget,
            ..start.clone()
        };
        let pools = wide.pools.iter_mut();
        for pool in pools.filter(|pool| pool.kind == PoolKind::PacketReceive) {
            pool.count = receive;
        }
        wide
    };
    let wide = |slots, receive, budget| sized((slots, 1_032), receive, budget);
    let asked = wide(session, 3_592, 134_217_728);
    let boxes = asked.hosted(&credential()).clients[0].fetch.boxes;
    assert_eq!(boxes, session * 32, "a session's slots times the window");
    let held = |slots: u32, receive: u32| {
        let hosted = wide(slots, receive, 134_217_728).hosted(&credential());
        crate::net::driver::boxes_fit(&hosted.clients, receive - 1_032)
    };
    assert!(
        held(80, 3_592) && !held(81, 3_592) && !held(80, 3_591),
        "a pool of 3,592 receive buffers holds the boxes of 80 slots and no more"
    );
    let ring = |buffers: u32| u32::from(crate::native::ena::rx_ring_for(buffers, u16::MAX));
    assert_eq!([1_024, 2_040, 2_047].map(ring), [512; 3]);
    assert_eq!([2_048, 3_592].map(ring), [1_024; 2]);
    assert_eq!([4_096, 6_664].map(ring), [2_048; 2]);
    let kept = |slots: u32, receive: u32| {
        let hosted = sized((slots, start.reserve), receive, start.budget).hosted(&credential());
        (loaded(hosted.clone()), lowered(hosted))
    };
    assert_eq!(
        [kept(45, 2_040), kept(45, 2_039), kept(46, 2_047)],
        [(Ok(()), Ok(())), (boxed(), Ok(())), (boxed(), Ok(()))],
        "45 slots are the most of a pool whose ring stays at 512, and the unit's budget holds each of the three rows"
    );
    let batch = client.batch;
    assert!(
        ring(1_024) + batch <= start.reserve,
        "the unit's own reserve"
    );
    assert_eq!(
        ring(3_592) + batch,
        1_032,
        "a reserve that stayed at 600 would be refused over the larger pool's ring"
    );
    assert!(asked.hosted(&credential()).validate().is_ok());
    let short = wide(session, 3_592, start.budget).hosted(&credential());
    assert!(
        short.validate().is_err() && start.budget == 67_108_864,
        "the unit's own budget is short of 80 slots and their pool"
    );
    assert_eq!(
        (3_592_u64 * 16_384, 1_024_u64 * 16_384),
        (58_851_328, 16_777_216)
    );
    for stated in [
        "on a driver that keeps 192 commands, 96 of them a client's gets. A client",
        "buffers, whatever the owner offers. So `--slots 80` takes 2,560, which",
        "`--pool packet-receive:3592x16384` holds beside a `--reserve` of 1032, and",
        "not an 81st slot: 58,851,328 bytes of receive buffers where the pools above",
        "hold 16,777,216. Such a start charges more than the `--engine-bytes` of the",
        "unit holds, and 134217728 holds it. A client that keeps `--slots 2` under",
    ] {
        assert!(page.contains(stated), "the page states: {stated}");
    }

    let nine = start_over("serve", state, ROUTED, &NINE_PAGES, &[]).1;
    assert_eq!(nine.backing(), Some(9));
    assert_eq!(start_of("serve", state, ROUTED).1.backing(), Some(1));
    let large = start_with("serve", state, ROUTED, &[("--page", "1G")]).1;
    assert_eq!(large.backing(), Some(1), "one page of 1 GiB");
    // A pool with no buffer is no valid configuration.
    let empty = start_over("serve", state, ROUTED, &["packet-receive:0x16384"], &[]).1;
    assert_eq!(empty.backing(), None);
}

/// The start's own status holds the arena's stage to the pages the words
/// back the arena with, as an equality: a `serve` and a `start-fail` whose
/// arena's stage took no page of the words' size, one page more or one
/// fewer than the backing pages, or a page of another size in their place
/// or beside them, end at 1 and say which fact failed. Every other fact of
/// each row meets the rule, and the same counts with the backing pages'
/// drop end at 0.
#[cfg_attr(
    miri,
    ignore = "the packet layout comes from a native size computation"
)]
#[test]
fn a_start_whose_arena_s_stage_did_not_take_its_backing_pages_ends_at_one() {
    let backing =
        "the count behind the arena's stage is not the first less the arena's backing pages";
    let other = "the count behind the arena's stage differs from the first in a page size the words do not name";
    // A count of free 2 MiB pages and of free 1 GiB pages.
    let both = |small: u64, large: u64| Some(Free::from([(2048, small), (1_048_576, large)]));
    // Each set of pools with the pages of 2 MiB it backs the arena with.
    let (nine, cases) = ((&NINE_PAGES[..], "9"), (&POOLS[..], "1"));
    let met = [
        (nine, ONE_PAGE_SHARE.map(free)),
        (cases, no_share_five(free(10), free(6), free(10))),
        // A page size the words do not name whose count stays where it was.
        (
            nine,
            [
                both(1024, 4),
                both(1015, 4),
                both(1014, 4),
                both(1013, 4),
                both(1023, 4),
            ],
        ),
    ];
    let unmet = [
        // Nine pages backed: none, ten and eight.
        (nine, [1024, 1024, 1023, 1022, 1023].map(free), backing),
        (nine, [1024, 1014, 1013, 1012, 1023].map(free), backing),
        (nine, [1024, 1016, 1015, 1014, 1023].map(free), backing),
        // One page of 1 GiB in the nine pages' place.
        (
            nine,
            [
                both(1024, 4),
                both(1024, 3),
                both(1023, 3),
                both(1022, 3),
                both(1023, 4),
            ],
            backing,
        ),
        // The nine pages, and one page of 1 GiB beside them.
        (
            nine,
            [
                both(1024, 4),
                both(1015, 3),
                both(1014, 3),
                both(1013, 3),
                both(1023, 4),
            ],
            other,
        ),
        // The cases' pools back one page: nine, two and none.
        (cases, ONE_PAGE_SHARE.map(free), backing),
        (
            cases,
            [free(10), free(8), free(8), free(6), free(10)],
            backing,
        ),
        (
            cases,
            [free(10), free(10), free(10), free(6), free(10)],
            backing,
        ),
    ];
    for step in ["serve", "start-fail"] {
        for ((pools, _), counts) in &met {
            let state = scratch("backing-met");
            let (shown, heard) = run_heard_over(step, &state, pools, counts);
            assert!(shown.ok, "{step} {counts:?}: {heard:?}");
            let _ = std::fs::remove_dir_all(&state);
        }
        for ((pools, pages), counts, reason) in &unmet {
            let state = scratch("backing-unmet");
            let (shown, heard) = run_heard_over(step, &state, pools, counts);
            assert!(!shown.ok, "{step} {counts:?}");
            assert_eq!(heard.as_deref(), Some(*reason), "{step} {counts:?}");
            let end = record(&state, "end");
            let facts = ["held", "page", "backing", "ok"].map(|key| value(&end, key));
            let expected = ["none", "2048kB", pages, "false"];
            assert_eq!(facts, expected, "{step} {counts:?}");
            let _ = std::fs::remove_dir_all(&state);
        }
    }
}

/// `serve` and `start-fail` report the specific reason for failure when counts miss the required level, exceed a bound, are unread, or name other page sizes.
#[cfg_attr(
    miri,
    ignore = "the packet layout comes from a native size computation"
)]
#[test]
fn a_start_whose_counts_miss_the_level_or_pass_a_bound_ends_at_one() {
    let (one, two, unread) = ("2048kB:1,1048576kB:0", "2048kB:2,1048576kB:0", "unread");
    let small = Some(Free::from([(2048, 1014)]));
    let rows = [
        (
            [1024, 1015, 1014, 1013, 1022].map(free),
            "the third count is lower than the first less the environment's share",
            [one, two],
        ),
        (
            [1024, 1015, 1014, 1023, 1023].map(free),
            "the second count is not lower than the first less the environment's share",
            [one, one],
        ),
        (
            [1024, 1015, 1014, 1022, 1023].map(free),
            "the second count is above the count behind the arena's stage",
            [one, one],
        ),
        (
            [1024, 1015, 1014, 1013, 1025].map(free),
            "the third count is above the first",
            [one, unread],
        ),
        (
            [1024, 1015, 1016, 1013, 1023].map(free),
            "the count behind the environment's stage is above the count ahead of it",
            [unread, one],
        ),
        (
            [1024, 1025, 1024, 1013, 1023].map(free),
            "the count behind the arena's stage is above the first",
            [one, one],
        ),
        (
            [free(1024), None, free(1014), free(1013), free(1023)],
            "a count is unread",
            [unread, one],
        ),
        (
            [free(1024), free(1015), None, free(1013), free(1023)],
            "a count is unread",
            [unread, one],
        ),
        (
            [free(1024), free(1015), small, free(1013), free(1023)],
            "the counts name other page sizes",
            [unread, one],
        ),
    ];
    for step in ["serve", "start-fail"] {
        for (counts, reason, [share, stayed]) in &rows {
            let state = scratch("share-missed");
            let (shown, heard) = run_heard(step, &state, counts);
            assert!(!shown.ok, "{step}: {reason}");
            assert_eq!(heard.as_deref(), Some(*reason), "{step}");
            let end = record(&state, "end");
            let facts = ["share", "stayed", "ok"].map(|key| value(&end, key));
            assert_eq!(facts, [*share, *stayed, "false"], "{step}: {reason}");
            let _ = std::fs::remove_dir_all(&state);
        }
    }
}

/// `check` prints one line whose `ok` is true only where it read the host's
/// count and the end record, the host's count equals the recorded first
/// count, the record reads a release that ran to its end, and the start
/// met its own rule with the host's count as its third; `reason_code`
/// names the first of these that fails.
#[cfg_attr(
    miri,
    ignore = "the packet layout comes from a native size computation"
)]
#[test]
fn check_prints_ok_only_for_an_equal_count_and_a_complete_release() {
    crate::exact_child::run(HELD_CHECK, DEADLINE, || {
        let line = |state: &Path, host: Option<Free>| {
            let mut count = || host.clone();
            check(Ok((&held(state), trusted())), &mut count).0
        };
        let result = |ok: bool, reason: &str| {
            format!(
                "RESULT {{\"ok\": {ok}, \"open\": null, \"reason_code\": {reason}, \"format_version\": null, \"first_hit_ms\": null, \"refill_s\": null}}\n"
            )
        };
        let empty = scratch("check-empty");
        assert_eq!(line(&empty, free(10)), result(false, "\"check:record\""));
        assert_eq!(line(&empty, None), result(false, "\"check:count\""));
        std::fs::write(empty.join("end"), "format=1\nword=serve\n").unwrap();
        let partial = line(&empty, free(10));
        assert_eq!(
            partial,
            result(false, "\"check:record\""),
            "a partial record"
        );
        let _ = std::fs::remove_dir_all(&empty);
        // A state directory the step could not admit, and one whose lock another holder has.
        for code in ["check:state", "check:running"] {
            let refused = check(Err(code), &mut || free(10)).0;
            assert_eq!(refused, result(false, &format!("\"{code}\"")));
        }

        let three = no_share(free(10), free(6), free(10));
        let start = |name: &str, step: &str, peer: &str, plant, counts: &[Option<Free>], ready| {
            let state = scratch(name);
            run_start(step, &state, peer, (None, plant), counts, ready);
            state
        };
        let served = start("check-served", "serve", ROUTED, None, &three, true);
        assert_eq!(line(&served, free(10)), result(true, "null"));
        assert_eq!(line(&served, free(9)), result(false, "\"check:unequal\""));
        let sizes = Some(Free::from([(2048, 10)]));
        assert_eq!(line(&served, sizes), result(false, "\"check:unequal\""));
        assert_eq!(line(&served, None), result(false, "\"check:count\""));

        // The record is read ahead of the host's count: a start that ends between the two is judged by the count read behind it, never a count read ahead of it. Here the count's reader plants a later start's record, which the check must not pair with that count.
        let whole = std::fs::read_to_string(served.join("end")).unwrap();
        // The later start's counts stand one page below this one's, the count behind its arena's stage among them.
        let later = whole.replace("kB:9,", "kB:8,").replace("kB:10,", "kB:9,");
        assert_ne!(later, whole);
        let mut count = || {
            std::fs::write(served.join("end"), &later).unwrap();
            free(10)
        };
        let paired = check(Ok((&held(&served), trusted())), &mut count).0;
        assert_eq!(
            paired,
            result(true, "null"),
            "the record ahead of the count"
        );
        assert_eq!(
            line(&served, free(9)),
            result(true, "null"),
            "the later start"
        );

        // A reader takes only a record the writer can have made. Each row changes the whole record of the served start in one place.
        let other = |from: &str, to: &str| {
            let changed = whole.replacen(from, to, 1);
            assert_ne!(changed, whole, "{from}");
            changed
        };
        let first = "first=2048kB:10,1048576kB:0";
        let unmade = [
            ("another format", other("format=1", "format=2")),
            ("a key given twice", format!("{whole}ready=true\n")),
            (
                "a page size given twice",
                other(first, "first=2048kB:9,2048kB:10,1048576kB:0"),
            ),
            (
                "a number spelled another way",
                other(first, "first=2048kB:010,1048576kB:0"),
            ),
            (
                "an empty pair",
                other(first, "first=2048kB:10,,1048576kB:0"),
            ),
            ("a count that is no count", other(first, "first=many")),
            ("a verdict against the facts", other("ok=true", "ok=false")),
            ("no verdict", other("ok=true\n", "")),
            ("no run", other(&format!("run={RUN}\n"), "")),
            (
                "a served start that names a refused stage",
                other("failed=none", "failed=Stations"),
            ),
            (
                "a share the arena count and the environment count do not give",
                other("share=2048kB:0,", "share=2048kB:1,"),
            ),
            (
                "a count of the pages that stayed that the first and third counts do not give",
                other("stayed=2048kB:0,", "stayed=2048kB:1,"),
            ),
            ("no share", other("share=2048kB:0,1048576kB:0\n", "")),
            (
                "no count of the pages that stayed",
                other("stayed=2048kB:0,1048576kB:0\n", ""),
            ),
            ("no arena count", other("arena=2048kB:9,1048576kB:0\n", "")),
            (
                "an environment count that is no count",
                other("environment=2048kB:9,", "environment=some,"),
            ),
            // The two pairs of the arena's backing, held against the record's counts: the first count less the arena count is one page of 2 MiB.
            (
                "backing pages the first count and the arena count do not give",
                other("backing=1\n", "backing=2\n"),
            ),
            (
                "a page size the first count and the arena count do not give",
                other("page=2048kB\n", "page=1048576kB\n"),
            ),
            (
                "no backing behind a start that came up",
                other("backing=1\n", "backing=none\n"),
            ),
            ("no page size", other("page=2048kB\n", "")),
            ("no backing pages", other("backing=1\n", "")),
            (
                "a page size the words cannot name",
                other("page=2048kB\n", "page=64kB\n"),
            ),
            (
                "a page size spelled another way",
                other("page=2048kB\n", "page=2M\n"),
            ),
            (
                "backing pages spelled another way",
                other("backing=1\n", "backing=01\n"),
            ),
            // No valid configuration backs an arena with no page. This record's counts stay flat across the arena's stage and the environment's, so its verdict is the one they would give a backing of zero.
            (
                "backing pages of zero behind a count the arena's stage left flat",
                other("backing=1\n", "backing=0\n")
                    .replacen("arena=2048kB:9,", "arena=2048kB:10,", 1)
                    .replacen("environment=2048kB:9,", "environment=2048kB:10,", 1),
            ),
        ];
        for (what, text) in unmade {
            std::fs::write(served.join("end"), text).unwrap();
            let line = line(&served, free(10));
            assert_eq!(line, result(false, "\"check:record\""), "{what}");
        }
        // A record of this format without the reading's key, as a program that makes no such reading writes it: the reader takes it, and the check reads as it does with the key.
        let keyless = other("view=2048kB:9,1048576kB:0\n", "");
        std::fs::write(served.join("end"), keyless).unwrap();
        assert_eq!(line(&served, free(10)), result(true, "null"), "no view");
        let unequal = line(&served, free(9));
        assert_eq!(unequal, result(false, "\"check:unequal\""), "no view");
        // A record cut short reads as no record. The verdict is the writer's last pair, so no cut at a line's end keeps it, a cut inside it leaves no verdict, and a cut of the record's last line feed alone leaves a record that does not end as the writer ends it.
        let pairs: Vec<&str> = whole.lines().collect();
        let last = pairs.last().expect("the record holds pairs");
        assert!(last.starts_with("ok="), "the verdict is the last pair");
        assert!(
            whole.ends_with("ok=true\n"),
            "the writer ends its last pair"
        );
        let cuts = (0..pairs.len()).map(|kept| pairs[..kept].join("\n") + "\n");
        let inside = [2, 1].map(|bytes| whole[..whole.len() - bytes].to_owned());
        for (kept, cut) in cuts.chain(inside).enumerate() {
            std::fs::write(served.join("end"), &cut).unwrap();
            let line = line(&served, free(10));
            let cut = format!(
                "cut {kept} of a record of {} pairs: {:?}",
                pairs.len(),
                cut.lines().last()
            );
            assert_eq!(line, result(false, "\"check:record\""), "{cut}");
        }
        // A reader takes a record that root or this user owns only where no other user can write it.
        let end = served.join("end");
        std::fs::write(&end, &whole).unwrap();
        for (mode, taken) in [
            (0o644, true),
            (0o620, false),
            (0o602, false),
            (0o666, false),
            (0o600, true),
        ] {
            std::fs::set_permissions(&end, Permissions::from_mode(mode)).unwrap();
            let expected = match taken {
                true => result(true, "null"),
                false => result(false, "\"check:record\""),
            };
            assert_eq!(line(&served, free(10)), expected, "mode {mode:o}");
        }
        // The same served start naming a refused stage, with the verdict its facts give: a whole record of a start that did not meet its rule. So is the record whose backing pages or page size its counts do not give, once its verdict says so.
        let refused = other("failed=none", "failed=Stations").replace("ok=true", "ok=false");
        let more = other("backing=1\n", "backing=2\n").replace("ok=true", "ok=false");
        let large = other("page=2048kB\n", "page=1048576kB\n").replace("ok=true", "ok=false");
        for unmet in [refused, more, large] {
            std::fs::write(served.join("end"), &unmet).unwrap();
            let line = line(&served, free(10));
            assert_eq!(line, result(false, "\"check:start\""), "{unmet}");
        }
        let _ = std::fs::remove_dir_all(&served);

        // A start whose third count fell short inside the process, and the host's count equal to the first behind its exit.
        let short = no_share(free(10), free(6), free(9));
        let late = start("check-late", "serve", ROUTED, None, &short, true);
        assert_eq!(line(&late, free(10)), result(true, "null"));
        let _ = std::fs::remove_dir_all(&late);

        let failed = start("check-failed", "start-fail", UNROUTED, None, &three, true);
        assert_eq!(line(&failed, free(10)), result(true, "null"));
        let _ = std::fs::remove_dir_all(&failed);

        // The start's own rule passes with one page of the environment's share allocated; `check` passes only when the host's count equals the first count.
        for (step, peer) in [("serve", ROUTED), ("start-fail", UNROUTED)] {
            // The reading ahead of the arena's release finds the arena's pages and the environment's share still out.
            let mut counts = ONE_PAGE_SHARE.map(free).to_vec();
            counts.insert(4, free(1014));
            let shared = scratch("check-share");
            let (kind, words) = start_over(step, &shared, peer, &NINE_PAGES, &[UNIT_BUDGET]);
            run_in(kind, &words, &held(&shared), (None, None), &counts, true);
            assert_eq!(value(&record(&shared, "end"), "ok"), "true", "{step}");
            assert_eq!(line(&shared, free(1024)), result(true, "null"), "{step}");
            let short = line(&shared, free(1023));
            assert_eq!(short, result(false, "\"check:unequal\""), "{step}");
            let _ = std::fs::remove_dir_all(&shared);
        }

        // A release held at the undo leaves the stop's outcome `Contained`, behind the port's own stop: the start reads its function stopped, publishes its end record and ends at 1.
        let held = scratch("check-held");
        let refused = (None, Some(Plant::Refuse(ReleaseStage::Undo)));
        // A wrong form of the rule parks this start, which the child's deadline then ends.
        let five = no_share_five(free(10), free(6), free(10));
        let shown = run_start("serve", &held, ROUTED, refused, &five, true);
        assert!(!shown.ok && shown.reported, "a release held at the undo");
        assert_eq!(
            (shown.function, shown.clears),
            (Some(QUIET), 1),
            "the stopped function, cleared once more"
        );
        assert_eq!(line(&held, free(10)), result(false, "\"check:release\""));
        let unequal = line(&held, free(9));
        assert_eq!(
            unequal,
            result(false, "\"check:unequal\""),
            "the count first"
        );
        let _ = std::fs::remove_dir_all(&held);

        let unread = no_share(None, free(6), free(10));
        let unread = start("check-unread", "serve", ROUTED, None, &unread, true);
        assert_eq!(line(&unread, free(10)), result(false, "\"check:first\""));
        let _ = std::fs::remove_dir_all(&unread);

        // A release that ran to its end behind a start that did not meet its rule. The last row's arena's stage took no page of the pools' one, which `check` holds through the start's rule and under no code of its own.
        let flat = no_share(free(10), free(10), free(10));
        let untaken = vec![free(10), free(10), free(10), free(6), free(10), free(10)];
        for (step, peer, counts, ready) in [
            ("serve", ROUTED, &three, false),
            ("serve", ROUTED, &flat, true),
            ("start-fail", ROUTED, &three, true),
            ("serve", ROUTED, &untaken, true),
            ("start-fail", UNROUTED, &untaken, true),
        ] {
            let unmet = start("check-unmet", step, peer, None, counts, ready);
            let line = line(&unmet, free(10));
            assert_eq!(line, result(false, "\"check:start\""), "{step} {peer}");
            let _ = std::fs::remove_dir_all(&unmet);
        }
    });
}

/// When `check` judges an end record, its diagnostic pairs the cause with the record's `run`, `word`, and `ok` values.
#[cfg_attr(
    miri,
    ignore = "the packet layout comes from a native size computation"
)]
#[test]
fn check_states_the_cause_of_each_reason_code_it_decides() {
    let said = |state: &Path, host: Option<Free>| {
        let mut count = || host.clone();
        check(Ok((&held(state), trusted())), &mut count).1
    };
    let stated = |state: &Path, host: Option<Free>, cause: &str| {
        assert_eq!(said(state, host).as_deref(), Some(cause));
    };
    let (ten, nine) = ("2048kB:10,1048576kB:0", "2048kB:9,1048576kB:0");
    let unread = "the host's free hugepages under /sys/kernel/mm/hugepages could not be read";
    let equal = format!("the host's count, {ten}, equals its first count");

    let empty = scratch("cause-empty");
    let none = "no end record and no ready record stand";
    stated(&empty, free(10), &format!("check:record: {none}"));
    stated(&empty, None, &format!("check:count: {unread}; {none}"));
    let _ = std::fs::remove_dir_all(&empty);
    for code in ["check:state", "check:running"] {
        assert_eq!(check(Err(code), &mut || free(10)).1, None, "{code}");
    }

    let three = no_share(free(10), free(6), free(10));
    let served = scratch("cause-served");
    run_start("serve", &served, ROUTED, (None, None), &three, true);
    let judged = format!("the end record names run={RUN} word=serve ok=true");
    stated(&served, free(10), &format!("check: ok: {judged}: {equal}"));
    let unequal = format!(
        "check:unequal: {judged}: the host's count reads {nine}, and the record holds first={ten}"
    );
    stated(&served, free(9), &unequal);
    stated(&served, None, &format!("check:count: {unread}; {judged}"));

    let whole = std::fs::read_to_string(served.join("end")).unwrap();
    let other = |from: &str, to: &str| {
        let changed = whole.replacen(from, to, 1);
        assert_ne!(changed, whole, "{from}");
        changed
    };
    let before = whole.lines().rev().nth(1).unwrap().split_once('=').unwrap();
    let wordy = format!("ready={}", "y".repeat(60));
    let unmade = [
        (String::new(), "is empty".to_owned()),
        (
            whole[..whole.len() - 1].to_owned(),
            "does not end with a line feed: it is cut inside its last pair".to_owned(),
        ),
        (
            format!("{whole}ready=true\n"),
            "gives \"ready\" twice".to_owned(),
        ),
        (
            format!("{whole}\n"),
            "holds the line \"\", which is no pair".to_owned(),
        ),
        (
            other("format=1", "format=2"),
            "is of the format \"2\", where this program reads 1".to_owned(),
        ),
        (other("format=1\n", ""), "holds no format".to_owned()),
        (other("page=2048kB\n", ""), "holds no page".to_owned()),
        (
            other("backing=1\n", "backing=0\n"),
            "holds backing=\"0\", a value the writer does not write".to_owned(),
        ),
        (
            other("first=2048kB:10,", "first=2048kB:010,"),
            "holds first=\"2048kB:010,1048576kB:0\", a value the writer does not write".to_owned(),
        ),
        (
            other(&format!("run={RUN}\n"), "run=\n"),
            "names no run".to_owned(),
        ),
        (
            other(
                &format!("run={RUN}"),
                &format!("run={}", RUN.to_uppercase()),
            ),
            format!(
                "holds run={:?}, a value the writer does not write",
                RUN.to_uppercase()
            ),
        ),
        (
            other(
                &format!("run={RUN}"),
                &format!("run={}", RUN.replace('-', "0")),
            ),
            format!(
                "holds run={:?}, a value the writer does not write",
                RUN.replace('-', "0")
            ),
        ),
        (
            other(
                &format!("run={RUN}"),
                &format!("run={}", RUN.replacen('7', "g", 1)),
            ),
            format!(
                "holds run={:?}, a value the writer does not write",
                RUN.replacen('7', "g", 1)
            ),
        ),
        (
            other(&format!("run={RUN}"), &format!("run={RUN}0")),
            format!("holds run=\"{RUN}0\", a value the writer does not write"),
        ),
        (
            other(
                &format!("run={RUN}"),
                &format!("run={}", RUN.replacen('7', "-", 1)),
            ),
            format!(
                "holds run={:?}, a value the writer does not write",
                RUN.replacen('7', "-", 1)
            ),
        ),
        (
            other(&format!("run={RUN}"), &format!("run={}", "r".repeat(60))),
            format!(
                "holds run=\"{}\"..., a value the writer does not write",
                "r".repeat(48)
            ),
        ),
        (
            other("share=2048kB:0,", "share=2048kB:1,"),
            "holds share=\"2048kB:1,1048576kB:0\", where its counts give 2048kB:0,1048576kB:0"
                .to_owned(),
        ),
        (
            format!("{whole}later=5\n"),
            "ends with the pair \"later\", where the writer puts `ok` last".to_owned(),
        ),
        (
            other("ok=true", "ok=false"),
            "holds ok=false, where its other pairs meet the start's rule".to_owned(),
        ),
        (
            other("failed=none", "failed=Stations"),
            "holds ok=true, where its other pairs give: a served start names a stage that refused"
                .to_owned(),
        ),
        (
            other("ready=true", &wordy),
            format!(
                "holds ready=\"{}\"..., a value the writer does not write",
                "y".repeat(48)
            ),
        ),
        (
            other("ok=true\n", ""),
            format!("holds no verdict: its last pair is {:?}", before.0),
        ),
        (
            other(
                &format!("run={RUN}"),
                &format!("run={}", "r".repeat(70_000)),
            ),
            format!(
                "holds {} bytes, above the 65536 a record holds at most",
                whole.len() - RUN.len() + 70_000
            ),
        ),
    ];
    let end = served.join("end");
    for (text, rule) in unmade {
        std::fs::write(&end, text).unwrap();
        let cause = format!("check:record: the end record {rule}");
        stated(&served, free(10), &cause);
    }
    std::fs::write(&end, &whole).unwrap();
    std::fs::set_permissions(&end, Permissions::from_mode(0o620)).unwrap();
    let ruled = format!(
        "check:record: the end record is to be a file that root or this user owns and no other user can write: it is user {}'s, with mode 0620",
        user()
    );
    stated(&served, free(10), &ruled);
    std::fs::remove_file(&end).unwrap();
    std::fs::create_dir(&end).unwrap();
    let special = "check:record: the end record is no regular file";
    stated(&served, free(10), special);
    std::fs::remove_dir(&end).unwrap();

    let unended = "check:record: no end record stands, and the ready record";
    stated(&served, free(10), &format!("{unended} names run={RUN}"));
    let ready = served.join("ready");
    let came_up = std::fs::read_to_string(&ready).unwrap();
    let misspelled = came_up.replacen(RUN, &RUN.to_uppercase(), 1);
    std::fs::write(&ready, misspelled).unwrap();
    let unspelled = format!("{unended} is none a `serve` published whole");
    stated(&served, free(10), &unspelled);
    let cut = came_up.rsplit_once("us.Burst=").unwrap().0;
    std::fs::write(&ready, cut).unwrap();
    let partial = format!("{unended} is none a `serve` published whole");
    stated(&served, free(10), &partial);
    std::fs::write(&ready, came_up.replacen("format=1", "format=2", 1)).unwrap();
    let foreign = "check:record: no end record stands, and the ready record is of the format \"2\", where this program reads 1";
    stated(&served, free(10), foreign);

    let sizes: String = (3..153).map(|size| format!("{size}kB:0,")).collect();
    let many = whole.replace("=2048kB:", &format!("={sizes}2048kB:"));
    std::fs::write(&end, many).unwrap();
    std::fs::set_permissions(&end, Permissions::from_mode(0o600)).unwrap();
    let whole_line = format!(
        "check:unequal: {judged}: the host's count reads {nine}, and the record holds first={sizes}{ten}"
    );
    assert!(
        whole_line.len() > 1024,
        "the premise: a line above the bound"
    );
    stated(&served, free(9), &format!("{}...", &whole_line[..1024]));
    let refused = other("failed=none", "failed=Stations").replace("ok=true", "ok=false");
    std::fs::write(&end, refused).unwrap();
    let unmet = format!(
        "check:start: the end record names run={RUN} word=serve ok=false (a served start names a stage that refused): a served start names a stage that refused, with the host's count, {ten}, as its third count"
    );
    stated(&served, free(10), &unmet);
    let held_back = other("held=none", "held=Undo").replace("ok=true", "ok=false");
    std::fs::write(&end, held_back).unwrap();
    let release = format!(
        "check:release: the end record names run={RUN} word=serve ok=false (the release held): the release held at Undo"
    );
    stated(&served, free(10), &release);
    let stage = format!("{}\t{}", "h".repeat(10), "h".repeat(60));
    let long_held = other("held=none", &format!("held={stage}")).replace("ok=true", "ok=false");
    std::fs::write(&end, long_held).unwrap();
    let clipped = format!(
        "check:release: the end record names run={RUN} word=serve ok=false (the release held): the release held at {}\\t{}...",
        "h".repeat(10),
        "h".repeat(37)
    );
    stated(&served, free(10), &clipped);
    let mut bytes = whole.clone().into_bytes();
    let at = whole.find(RUN).unwrap();
    bytes[at] = 0xff;
    std::fs::write(&end, bytes).unwrap();
    let coded = "check:record: the end record holds bytes that are no UTF-8";
    stated(&served, free(10), coded);
    std::fs::remove_file(&end).unwrap();
    std::os::unix::fs::symlink(served.join("ready"), &end).unwrap();
    let linked = said(&served, free(10)).expect("a line for a record that is a link");
    let unread_link = "check:record: the end record could not be read: ";
    assert!(linked.starts_with(unread_link), "{linked}");
    std::fs::remove_file(&end).unwrap();
    let _ = std::fs::remove_dir_all(&served);

    let uncounted = scratch("cause-unread");
    let counts = no_share(None, free(6), free(10));
    run_start("serve", &uncounted, ROUTED, (None, None), &counts, true);
    let first = format!(
        "check:first: the end record names run={RUN} word=serve ok=false (a count is unread): it holds first=unread, so the host's count has no first count to equal"
    );
    stated(&uncounted, free(10), &first);
    let _ = std::fs::remove_dir_all(&uncounted);

    let late = scratch("cause-late");
    let short = no_share(free(10), free(6), free(9));
    run_start("serve", &late, ROUTED, (None, None), &short, true);
    let returned = format!(
        "check: ok: the end record names run={RUN} word=serve ok=false (the third count is lower than the first less the environment's share): {equal}"
    );
    stated(&late, free(10), &returned);
    let _ = std::fs::remove_dir_all(&late);

    let flat = scratch("cause-flat");
    let unlowered = no_share(free(10), free(10), free(9));
    run_start("serve", &flat, ROUTED, (None, None), &unlowered, true);
    let second = format!(
        "check:start: the end record names run={RUN} word=serve ok=false (the third count is lower than the first less the environment's share): the second count is not lower than the first less the environment's share, with the host's count, {ten}, as its third count"
    );
    stated(&flat, free(10), &second);
    let _ = std::fs::remove_dir_all(&flat);

    let failed = scratch("cause-failed");
    run_start("start-fail", &failed, UNROUTED, (None, None), &three, true);
    let judged = format!("the end record names run={RUN} word=start-fail ok=true");
    stated(&failed, free(10), &format!("check: ok: {judged}: {equal}"));
    let _ = std::fs::remove_dir_all(&failed);
}

#[cfg_attr(
    miri,
    ignore = "the packet layout comes from a native size computation"
)]
#[test]
fn a_check_behind_a_refused_start_names_the_earlier_start_it_judges() {
    let root = private_scratch("check-earlier");
    let state = root.join("state");
    std::fs::DirBuilder::new()
        .mode(0o700)
        .create(&state)
        .unwrap();
    let mappings = root.join("unbound/mappings");
    let changed = [("--mappings", mappings.to_str().unwrap())];
    let (kind, start) = start_with("serve", &state, ROUTED, &changed);
    let three = no_share(free(10), free(6), free(10));
    let earlier = run_in(kind, &start, &held(&state), (None, None), &three, true);
    assert!(earlier.ok, "the earlier start met its rule");
    let stood = files(&state);
    let refused =
        super::hosted::admitted_on(&Host::system(), &start, Duration::ZERO, &mut Vec::new())
            .map(drop);
    let refused = refused.expect_err("the mappings' directory is absent");
    assert!(
        refused.starts_with("the mappings' directory: "),
        "{refused}"
    );
    assert_eq!(files(&state), stood, "the records stand, and no lock");
    let (line, said) = check(Ok((&held(&state), trusted())), &mut || free(10));
    let result = "RESULT {\"ok\": true, \"open\": null, \"reason_code\": null, \"format_version\": null, \"first_hit_ms\": null, \"refill_s\": null}\n";
    assert_eq!(line, result);
    let named = format!(
        "check: ok: the end record names run={RUN} word=serve ok=true: the host's count, 2048kB:10,1048576kB:0, equals its first count"
    );
    assert_eq!(said, Some(named));
    let _ = std::fs::remove_dir_all(&root);
}

/// An end record whose backing passes the largest extent the arena's validator takes is no record. The
/// record names 1 GiB pages, and its counts give its backing, so its verdict agrees with its facts and the
/// host's count equals its first. With 2 to the 33rd pages less one, the largest count whose bytes stay
/// within `isize::MAX`, `check` reads `ok` true; with one page more, 2 to the 63rd bytes, it reads no record.
#[test]
fn an_end_record_whose_backing_passes_the_arena_s_largest_extent_is_no_record() {
    let state = scratch("backing-extent");
    let end = state.join("end");
    let line = |pages: u64| {
        let first = Free::from([(2048, 10), (1_048_576, pages + 1)]);
        let (whole, kept, none) = (
            format!("2048kB:10,1048576kB:{}", pages + 1),
            "2048kB:10,1048576kB:1",
            "2048kB:0,1048576kB:0",
        );
        let text = format!(
            "format=1\nword=serve\nrun={RUN}\nready=true\nfailed=none\nheld=none\npage=1048576kB\nbacking={pages}\nfirst={whole}\narena={kept}\nenvironment={kept}\nshare={none}\nsecond={kept}\nthird={whole}\nstayed={none}\nok=true\n"
        );
        std::fs::write(&end, text).unwrap();
        std::fs::set_permissions(&end, Permissions::from_mode(0o600)).unwrap();
        check(Ok((&held(&state), trusted())), &mut || Some(first.clone())).0
    };
    let largest = (1_u64 << 33) - 1;
    let (fits, passes) = (line(largest), line(largest + 1));
    let _ = std::fs::remove_dir_all(&state);
    let result = |ok: bool, reason: &str| {
        format!(
            "RESULT {{\"ok\": {ok}, \"open\": null, \"reason_code\": {reason}, \"format_version\": null, \"first_hit_ms\": null, \"refill_s\": null}}\n"
        )
    };
    assert_eq!(fits, result(true, "null"), "the control: 2^33 - 1 pages");
    assert_eq!(passes, result(false, "\"check:record\""), "2^33 pages");
}

/// The free hugepages are read for each page size of the kernel's
/// directory; an entry that is no pool, an unreadable count and an absent
/// directory read as no count.
#[test]
fn the_free_hugepages_are_read_for_each_page_size() {
    let root = scratch("hugepages");
    crate::bind::STAND_IN_TYPE.set(Some(host_counts::sysfs));
    let pool = |name: &str, count: &str| {
        std::fs::create_dir(root.join(name)).unwrap();
        std::fs::write(root.join(name).join("free_hugepages"), count).unwrap();
    };
    assert_eq!(free_hugepages(&root), Some(Free::new()));
    pool("hugepages-2048kB", "12\n");
    pool("hugepages-1048576kB", "0\n");
    let expected = Free::from([(2048, 12), (1_048_576, 0)]);
    assert_eq!(free_hugepages(&root), Some(expected));
    pool("hugepages-64kB", "many\n");
    assert_eq!(free_hugepages(&root), None, "a count that is no number");
    std::fs::remove_dir_all(root.join("hugepages-64kB")).unwrap();
    std::fs::create_dir(root.join("hugepages-32768kB")).unwrap();
    assert_eq!(free_hugepages(&root), None, "a pool without its count");
    std::fs::remove_dir_all(root.join("hugepages-32768kB")).unwrap();
    std::fs::create_dir(root.join("other")).unwrap();
    assert_eq!(free_hugepages(&root), None, "an entry that is no pool");
    assert_eq!(free_hugepages(&root.join("absent")), None);
    crate::bind::STAND_IN_TYPE.set(None);
    let _ = std::fs::remove_dir_all(&root);
}

/// The ready datagram reaches a notify socket named by a path and one
/// named in the abstract namespace, by a leading `@`; a name nothing is
/// bound to refuses it.
#[test]
fn the_ready_datagram_reaches_a_path_socket_and_an_abstract_one() {
    let dir = scratch("notify");
    // The socket is bound through the directory's descriptor, so its path fits a socket address whatever the scratch root's length.
    let held = std::fs::File::open(&dir).unwrap();
    let path = PathBuf::from(format!("/proc/self/fd/{}/notify", held.as_raw_fd()));
    let by_path = UnixDatagram::bind(&path).unwrap();
    let name = format!("kestrike-hosted-{}", dir.file_name().unwrap().display());
    let address = SocketAddr::from_abstract_name(&name).unwrap();
    let by_name = UnixDatagram::bind_addr(&address).unwrap();
    notified(path.as_os_str()).unwrap();
    notified(format!("@{name}").as_ref()).unwrap();
    for socket in [by_path, by_name] {
        socket.set_read_timeout(Some(DEADLINE)).unwrap();
        let mut datagram = [0; 64];
        let read = socket.recv(&mut datagram).unwrap();
        assert_eq!(&datagram[..read], b"READY=1");
    }
    assert!(notified(dir.join("absent").as_os_str()).is_err());
    assert!(notified(format!("@{name}-absent").as_ref()).is_err());
    // The service manager names an absolute path or an abstract name: a relative path, which a socket of the working directory could answer, and a name with nothing behind `@` are refused unsent.
    for name in ["relative", "@", ""] {
        let refused = notified(name.as_ref()).expect_err(name);
        assert_eq!(refused.kind(), std::io::ErrorKind::InvalidInput, "{name}");
    }
    let _ = std::fs::remove_dir_all(&dir);
}

/// The ready datagram does not wait for good on a notify socket whose
/// queue is full: the send comes back refused, so the thread that holds
/// the transport goes on to its release. The case fills the queue of a
/// socket nothing reads, until a fresh sender's first datagram is refused.
#[test]
fn the_ready_datagram_gives_up_on_a_notify_socket_that_takes_none() {
    let dir = scratch("full");
    let name = format!(
        "kestrike-hosted-full-{}",
        dir.file_name().unwrap().display()
    );
    let _ = std::fs::remove_dir_all(&dir);
    let address = SocketAddr::from_abstract_name(&name).unwrap();
    let _full = UnixDatagram::bind_addr(&address).unwrap();
    let mut senders = Vec::new();
    let filled = (0..4096).any(|_| {
        let sender = UnixDatagram::unbound().unwrap();
        sender.set_nonblocking(true).unwrap();
        let sent = (0..4096)
            .take_while(|_| sender.send_to_addr(b"READY=1", &address).is_ok())
            .count();
        senders.push(sender);
        sent == 0
    });
    assert!(filled, "the queue of a socket nothing reads fills");
    let (tell, told) = mpsc::channel();
    let socket = format!("@{name}");
    std::thread::spawn(move || tell.send(notified(socket.as_ref()).map_err(|error| error.kind())));
    // The bound is the case's patience, far above the send's own two seconds; a send that waits for good never answers.
    let refused = told.recv_timeout(DEADLINE);
    assert_eq!(refused, Ok(Err(std::io::ErrorKind::WouldBlock)));
}

/// The end record stands ahead of every line a start has for the error
/// stream: the start writes none of them itself and returns them with its
/// end record published, in the order its caller writes them, so a reader
/// that takes no more of that stream keeps no record back.
#[cfg_attr(
    miri,
    ignore = "the packet layout comes from a native size computation"
)]
#[test]
fn the_end_record_stands_ahead_of_the_lines_on_the_error_stream() {
    // Each line the start writes on the error stream itself, with whether the end record stood there.
    let listened = |state: &Path| {
        let end = state.join("end");
        let heard = Rc::new(std::cell::RefCell::new(Vec::new()));
        let listener = Rc::clone(&heard);
        super::hosted::HEARD.set(Some(Box::new(move |line: &str| {
            listener.borrow_mut().push((line.to_owned(), end.exists()));
        })));
        heard
    };
    let state = scratch("said");
    let heard = listened(&state);
    let counts = no_share(free(10), free(6), free(9));
    let shown = run_start("start-fail", &state, UNROUTED, (None, None), &counts, true);
    super::hosted::HEARD.set(None);
    assert!(!shown.ok);
    assert_eq!(*heard.borrow(), [], "the start wrote a line itself");
    assert!(state.join("end").exists(), "the lines come back published");
    assert_eq!(shown.said.len(), 2, "{:?}", shown.said);
    assert!(
        shown.said[0].starts_with("the start failed: "),
        "the failed stage's line: {:?}",
        shown.said
    );
    // A start that ended otherwise than its rule asks says which fact failed.
    let unmet = shown.said[1].strip_prefix("the start ended otherwise than at 0: ");
    let third = "the third count is lower than the first less the environment's share";
    assert_eq!(unmet, Some(third), "the rule's line: {:?}", shown.said);
    let _ = std::fs::remove_dir_all(&state);

    // A served start that cannot publish its ready record says so behind its end record as well: while the dataplane is up it writes no line on the error stream. A directory under the record's name refuses the publication.
    let state = scratch("unsaid");
    std::fs::create_dir(state.join("ready")).unwrap();
    let heard = listened(&state);
    let counts = no_share(free(10), free(6), free(10));
    let shown = run_start("serve", &state, ROUTED, (None, None), &counts, true);
    super::hosted::HEARD.set(None);
    assert!(!shown.ok && !shown.reported, "ready went unpublished");
    assert_eq!(*heard.borrow(), [], "the start wrote a line itself");
    assert!(state.join("end").exists(), "the lines come back published");
    assert_eq!(shown.said.len(), 2, "{:?}", shown.said);
    assert!(
        shown.said[0].starts_with("the ready record: "),
        "the ready record's line comes first: {:?}",
        shown.said
    );
    let unmet = "the start ended otherwise than at 0: ready went unreported";
    assert_eq!(shown.said[1], unmet);
    let _ = std::fs::remove_dir_all(&state);
}

/// A start reaches its records through the state directory it holds open:
/// where that directory's path comes to name another directory, the
/// records stand in the held one and the other stays empty.
#[cfg_attr(
    miri,
    ignore = "the packet layout comes from a native size computation"
)]
#[test]
fn a_start_publishes_into_the_state_directory_it_holds_whatever_its_path_names() {
    let dir = scratch("held");
    let (named, moved) = (dir.join("state"), dir.join("moved"));
    std::fs::create_dir(&named).unwrap();
    let state = held(&named);
    std::fs::rename(&named, &moved).unwrap();
    std::fs::create_dir(&named).unwrap();
    let (kind, start) = start_of("serve", &named, ROUTED);
    let counts = no_share(free(10), free(6), free(10));
    let shown = run_in(kind, &start, &state, (None, None), &counts, true);
    assert!(shown.ok);
    let names = |dir: &Path| {
        let entries = std::fs::read_dir(dir).unwrap();
        let mut names: Vec<_> = entries.map(|entry| entry.unwrap().file_name()).collect();
        names.sort();
        names
    };
    assert_eq!(names(&moved), ["end", "ready"], "the held directory");
    assert!(names(&named).is_empty(), "the directory the path names now");
    let line = check(Ok((&state, trusted())), &mut || free(10)).0;
    assert!(line.contains("\"ok\": true"), "{line}");
    let _ = std::fs::remove_dir_all(&dir);
}

/// The files' rule of owner is the directories': an owner that reads as
/// the kernel's overflow user ID is one an unmapped user may be, so a step
/// whose own user reads as that ID credits no record that user owns. Over
/// the end record of a served start, which this user owns, `check` reads
/// `ok` true under the host's overflow ID and `check:record` under an
/// overflow ID that is this user's own.
#[cfg_attr(
    miri,
    ignore = "the packet layout comes from a native size computation"
)]
#[test]
fn a_record_whose_owner_reads_as_the_overflow_user_is_no_record() {
    let dir = scratch("overflow-owner");
    let served = dir.join("state");
    std::fs::create_dir(&served).unwrap();
    let counts = no_share(free(10), free(6), free(10));
    assert!(run_start("serve", &served, ROUTED, (None, None), &counts, true).ok);
    let owner = std::fs::metadata(served.join("end")).unwrap().uid();
    assert_eq!(owner, user(), "the record is this user's");
    let line = |trusted: Trusted| check(Ok((&held(&served), trusted)), &mut || free(10)).0;
    let mapped = line(trusted());
    assert!(mapped.contains("\"ok\": true"), "{mapped}");
    let unmapped = {
        let _overflow = StandInOverflow::holding(&dir, &format!("{}\n", user()));
        trusted()
    };
    let refused = line(unmapped);
    assert!(
        refused.contains("\"ok\": false, \"open\": null, \"reason_code\": \"check:record\""),
        "{refused}"
    );
    let _ = std::fs::remove_dir_all(&dir);
}

/// A fresh 0700 directory under a private parent of this user's home: a
/// start admits a state directory and a mappings' directory only where no
/// other user can write them or a directory above them, which a shared
/// temporary directory does not give.
pub(super) fn private_scratch(name: &str) -> PathBuf {
    let base = std::env::var_os("HOME")
        .map(PathBuf::from)
        .filter(|home| home.is_absolute())
        .unwrap_or_else(|| PathBuf::from(env!("CARGO_MANIFEST_DIR")))
        .join(".tmp/kestrike-hosted-tests");
    let user = std::fs::metadata("/proc/self").unwrap().uid();
    crate::bind::prepare_state_dir(&base, user).unwrap();
    let base = std::fs::canonicalize(&base).unwrap();
    crate::scratch::own_dir(&base, &format!("hosted-{name}"), 0o700)
}

/// `files` sorts entries by their returned keys. Regular files map `<name>` to file bytes; symlinks map `<name>/link` to target path bytes. Directories, sockets, and remaining entries use the suffixes `/directory`, `/socket`, and `/other`, respectively, and carry empty byte vectors.
fn files(dir: &Path) -> Vec<(String, Vec<u8>)> {
    use std::os::unix::ffi::OsStrExt;
    use std::os::unix::fs::FileTypeExt;
    let entries = std::fs::read_dir(dir).unwrap();
    let mut files: Vec<_> = entries
        .map(|entry| entry.unwrap())
        .map(|entry| {
            let name = entry.file_name().into_string().unwrap();
            let kind = entry.file_type().unwrap();
            if kind.is_file() {
                return (name, std::fs::read(entry.path()).unwrap());
            }
            if kind.is_symlink() {
                let target = std::fs::read_link(entry.path()).unwrap();
                return (
                    format!("{name}/link"),
                    target.as_os_str().as_bytes().to_vec(),
                );
            }
            let kind = match (kind.is_dir(), kind.is_socket()) {
                (true, _) => "directory",
                (_, true) => "socket",
                _ => "other",
            };
            (format!("{name}/{kind}"), Vec::new())
        })
        .collect();
    files.sort();
    files
}

/// A start that acquires the lock leaves its lock file in `dir`. The snapshot filters that file from the [`files`] result.
fn kept_files(dir: &Path) -> Vec<(String, Vec<u8>)> {
    let mut files = files(dir);
    files.retain(|(name, _)| name != "bind.lock");
    files
}

/// [`kept_files`] with each file's bytes as its text, so a failed comparison names the file that went or changed.
fn kept_texts(dir: &Path) -> Vec<(String, String)> {
    let files = kept_files(dir).into_iter();
    files
        .map(|(name, bytes)| (name, String::from_utf8(bytes).unwrap()))
        .collect()
}

fn names(dir: &Path) -> Vec<String> {
    files(dir).into_iter().map(|(name, _)| name).collect()
}

/// One client's two directories under a private root, for a start through
/// [`native`]: the state directory, with the two records an earlier start
/// left, and the mappings' directory, which is the state directory where
/// `one` and holds no mappings file, so a start that took its locks and
/// removed the records ends there, ahead of every stage.
struct Client {
    root: PathBuf,
    state: PathBuf,
    bound: PathBuf,
    kind: Kind,
    start: Start,
    /// A child that another case forks while a lock's file is open here would hold the lock until it executes.
    _live: Live,
}

impl Client {
    fn new(step: &str, one: bool) -> Self {
        Self::within(private_scratch("lock"), step, one)
    }

    /// [`Self::new`] within `root`, a fresh directory its caller made and owns.
    fn within(root: PathBuf, step: &str, one: bool) -> Self {
        let live = Live::enter();
        let state = root.join("state");
        let bound = if one {
            state.clone()
        } else {
            root.join("bound")
        };
        let mut private = std::fs::DirBuilder::new();
        private.recursive(true).mode(0o700);
        for directory in [&state, &bound] {
            private.create(directory).unwrap();
        }
        key_file(&root, &format!("3089={}\n", "6b".repeat(32)));
        let (kind, start) = Self::start_in(&root, step, &state, &bound.join("mappings"));
        let client = Self {
            root,
            state,
            bound,
            kind,
            start,
            _live: live,
        };
        client.plant();
        client
    }

    /// [`key_file`] writes `root/principal.key`.
    /// The client whose two directories stand under `root` as a start of another process left them, with its words for `step`: nothing is made, written or planted there.
    fn over(root: PathBuf, step: &str) -> Self {
        let live = Live::enter();
        let (state, bound) = (root.join("state"), root.join("bound"));
        let (kind, start) = Self::start_in(&root, step, &state, &bound.join("mappings"));
        Self {
            root,
            state,
            bound,
            kind,
            start,
            _live: live,
        }
    }

    fn start_in(root: &Path, step: &str, state: &Path, mappings: &Path) -> (Kind, Start) {
        let key_file = root.join("principal.key");
        let changed = [
            ("--mappings", mappings.to_str().unwrap()),
            ("--key-file", key_file.to_str().unwrap()),
        ];
        start_with(step, state, ROUTED, &changed)
    }

    /// Writes the two records an earlier start left.
    fn plant(&self) {
        for name in ["end", "ready"] {
            let record = format!("format=1\nword=serve\nrun=earlier-{name}\n");
            std::fs::write(self.state.join(name), record).unwrap();
        }
    }

    /// The start, with `wait` as the bound of its wait for the state
    /// directory's lock: its status, each line it wrote on the error stream
    /// and what it printed. It reads no count: each start of these cases
    /// ends ahead of its first.
    fn admit(&self, wait: Duration) -> (u8, Vec<String>, Vec<u8>) {
        let heard = Rc::new(std::cell::RefCell::new(Vec::new()));
        let listener = Rc::clone(&heard);
        super::hosted::HEARD.set(Some(Box::new(move |line: &str| {
            listener.borrow_mut().push(line.to_owned());
        })));
        let ((out, printed), (err, _)) = (Kept::over(&self.state), Kept::over(&self.state));
        let counts = reader(|| -> Option<Free> {
            panic!("a start that ends ahead of its first count reads none")
        });
        let swept = Box::new(std::io::sink());
        let streams = (
            Streams { out, err, swept },
            Box::new(std::io::sink()) as Stream,
        );
        let status = native(self.kind, &self.start, wait, None, &counts, streams);
        super::hosted::HEARD.set(None);
        let heard = heard.borrow().clone();
        let printed = printed.lock().unwrap();
        let out = printed.iter().flat_map(|(bytes, _)| bytes.clone());
        (status, heard, out.collect())
    }

    /// Asserts that the start took its locks, removed the earlier start's
    /// records under them and ended at its mappings, at 1 with nothing
    /// printed: what the same start does where no holder has a lock.
    fn went_on(&self, (status, heard, out): &(u8, Vec<String>, Vec<u8>), what: &str) {
        assert_eq!(*status, 1, "{what}: {heard:?}");
        assert_eq!(heard.len(), 1, "{what}: {heard:?}");
        assert!(heard[0].starts_with("the mappings: "), "{what}: {heard:?}");
        assert!(out.is_empty(), "{what}");
        assert_eq!(names(&self.state), ["bind.lock"], "{what}: the records");
    }
}

impl Drop for Client {
    fn drop(&mut self) {
        let removed = std::fs::remove_dir_all(&self.root);
        if !std::thread::panicking() {
            removed.unwrap_or_else(|error| panic!("remove {}: {error}", self.root.display()));
        }
    }
}

/// A key file of `text` in `directory`, at mode 0600 whatever the umask: `principal.key`.
fn key_file(directory: &Path, text: &str) -> PathBuf {
    let path = directory.join("principal.key");
    let _ = std::fs::remove_file(&path);
    let mut options = std::fs::OpenOptions::new();
    let created = options.write(true).create_new(true).mode(0o600).open(&path);
    created.unwrap().write_all(text.as_bytes()).unwrap();
    path
}

/// The words' credential comes from the key file's one line through the owner's loader, with the words' principal as the loader's one peer: a 0600 file of that principal's line gives its key at epoch 1, the epoch stated here apart from the loader's constant. A file that holds a second principal's line is refused by that principal's number, and one that holds another principal's line alone by that number too; neither refusal shows a digit of a key. A file its group can read and a relative path are refused by the loader's file rules.
#[test]
fn a_key_file_of_the_words_principal_alone_gives_the_credential_and_any_other_is_refused() {
    let client = Client::new("serve", true);
    let digits = |byte: &str| byte.repeat(32);
    let loaded = credential_of(&client.start).expect("the one line loads");
    assert_eq!((loaded.key.bytes(), loaded.epoch), (&[0x6B; 32], 1));
    let two = format!("3089={}\n3090={}\n", digits("6b"), digits("6c"));
    let other = format!("3090={}\n", digits("6c"));
    for text in [two, other] {
        key_file(&client.root, &text);
        let refused = credential_of(&client.start).map(drop).unwrap_err();
        let named = refused.contains("Unknown { principal: 3090 }");
        assert!(refused.starts_with("--key-file: ") && named, "{refused}");
        let shown = refused.contains(&digits("6b")) || refused.contains(&digits("6c"));
        assert!(!shown, "{refused}");
    }
    let open = key_file(&client.root, &format!("3089={}\n", digits("6b")));
    std::fs::set_permissions(&open, Permissions::from_mode(0o640)).unwrap();
    let refused = credential_of(&client.start).map(drop).unwrap_err();
    assert!(refused.contains("Mode"), "{refused}");
    let relative = Start {
        key_file: PathBuf::from("principal.key"),
        ..client.start.clone()
    };
    assert!(credential_of(&relative).is_err());
}

/// A start whose key file holds another principal's line is refused ahead of its locks: it ends at 1 with the loader's refusal as its one line, reads no count, and leaves the records of an earlier start as they stood.
#[test]
fn a_start_whose_key_file_lacks_its_principal_is_refused_ahead_of_its_locks_and_its_first_count() {
    let client = Client::new("serve", true);
    key_file(&client.root, &format!("3090={}\n", "6c".repeat(32)));
    let (status, heard, out) = client.admit(Duration::ZERO);
    assert_eq!(status, 1, "{heard:?}");
    assert_eq!(heard.len(), 1, "{heard:?}");
    assert!(
        heard[0].starts_with("--key-file: Ring(Unknown"),
        "{heard:?}"
    );
    assert!(out.is_empty());
    assert_eq!(
        names(&client.state),
        ["end", "ready"],
        "no record was removed"
    );
}

/// RECORDS: the name `requests` is the start's own only as a socket. A start that finds a regular file under it is refused under its locks, ahead of the removal of the records: it ends at 1 with one line that names the entry, and the file and both records of the earlier start stand. A socket an earlier start left there goes with the records, and the start goes on to its mappings.
///
/// The case rejects a start that unlinks whatever entry bears the name, an operator's own file among them.
#[test]
fn a_start_refuses_an_entry_named_requests_that_is_no_socket_and_removes_an_earlier_socket() {
    // A child another case forks while a lock's file is open here would hold the lock until it executes.
    let _live = Live::enter();
    let client = Client::new("serve", true);
    let entry = client.state.join("requests");
    std::fs::write(&entry, b"an operator's own file").unwrap();
    let stood = kept_files(&client.state);
    let (status, heard, out) = client.admit(Duration::ZERO);
    assert_eq!(status, 1, "{heard:?}");
    assert_eq!(heard.len(), 1, "{heard:?}");
    assert!(
        heard[0].contains("requests") && heard[0].contains("no socket"),
        "{heard:?}"
    );
    assert!(out.is_empty());
    // The file and both records stand, each with its bytes.
    assert_eq!(kept_files(&client.state), stood);
    let kept = names(&client.state);
    assert!(
        ["end", "ready", "requests"]
            .iter()
            .all(|name| kept.iter().any(|kept| kept == name)),
        "no record was removed: {kept:?}"
    );
    std::fs::remove_file(&entry).unwrap();
    // The socket is bound through the directory's descriptor, so its path fits a socket address whatever the scratch root's length.
    let held = std::fs::File::open(&client.state).unwrap();
    let through = format!("/proc/self/fd/{}/requests", held.as_raw_fd());
    drop(std::os::unix::net::UnixListener::bind(through).unwrap());
    let bound = std::fs::symlink_metadata(&entry).unwrap().file_type();
    assert!(std::os::unix::fs::FileTypeExt::is_socket(&bound));
    client.went_on(
        &client.admit(Duration::ZERO),
        "a socket an earlier start left",
    );
    let gone = std::fs::symlink_metadata(&entry).map_err(|error| error.kind());
    assert_eq!(
        gone.err(),
        Some(std::io::ErrorKind::NotFound),
        "the socket went"
    );
}

/// RECORDS: the staging name of the requests' socket is the start's own only as what an earlier start left of its bind. A link there to a directory that holds an entry `requests`, a regular file there, and a directory there that holds a regular file each refuse the start under its locks, with one line that names the entry, and every entry and both records stand with their bytes. A directory there that holds a socket alone is an earlier start's: it goes, and the start goes on.
///
/// The case rejects a start that removes `requests.new/requests` by its path, which through a link unlinks an entry of another directory, and one that removes whatever directory bears the staging name.
#[test]
fn a_start_refuses_a_staging_entry_it_did_not_leave_and_removes_an_earlier_start_s() {
    // A child another case forks while a lock's file is open here would hold the lock until it executes.
    let _live = Live::enter();
    let client = Client::new("serve", true);
    let staging = client.state.join("requests.new");
    let elsewhere = client.root.join("elsewhere");
    std::fs::create_dir(&elsewhere).unwrap();
    std::fs::write(elsewhere.join("requests"), b"another's entry").unwrap();
    let refused = |what: &str| {
        let stood = (kept_files(&client.state), files(&elsewhere));
        let (status, heard, out) = client.admit(Duration::ZERO);
        assert_eq!(status, 1, "{what}: {heard:?}");
        assert_eq!(heard.len(), 1, "{what}: {heard:?}");
        assert!(heard[0].contains("requests.new"), "{what}: {heard:?}");
        assert!(out.is_empty(), "{what}");
        assert_eq!(
            (kept_files(&client.state), files(&elsewhere)),
            stood,
            "{what}"
        );
    };
    std::os::unix::fs::symlink(&elsewhere, &staging).unwrap();
    refused("a link to another directory");
    let link = std::fs::symlink_metadata(&staging).unwrap();
    assert!(link.file_type().is_symlink(), "the link stands");
    std::fs::remove_file(&staging).unwrap();
    std::fs::write(&staging, b"a file").unwrap();
    refused("a regular file");
    std::fs::remove_file(&staging).unwrap();
    let mut private = std::fs::DirBuilder::new();
    std::os::unix::fs::DirBuilderExt::mode(&mut private, 0o700);
    private.create(&staging).unwrap();
    std::fs::write(staging.join("requests"), b"a file").unwrap();
    refused("a directory that holds a regular file");
    assert_eq!(
        files(&staging),
        [("requests".to_owned(), b"a file".to_vec())]
    );
    std::fs::remove_file(staging.join("requests")).unwrap();
    client.went_on(
        &client.admit(Duration::ZERO),
        "a staging directory that holds nothing",
    );
    assert!(!staging.exists(), "the empty staging directory went");
    private.create(&staging).unwrap();
    let held = std::fs::File::open(&staging).unwrap();
    let through = format!("/proc/self/fd/{}/requests", held.as_raw_fd());
    drop(std::os::unix::net::UnixListener::bind(through).unwrap());
    std::fs::write(staging.join("other"), b"an entry more").unwrap();
    refused("a directory that holds a socket and one entry more");
    let socket = std::fs::symlink_metadata(staging.join("requests")).unwrap();
    let stands = std::os::unix::fs::FileTypeExt::is_socket(&socket.file_type());
    assert!(stands, "the socket stands");
    assert_eq!(
        std::fs::read(staging.join("other")).unwrap(),
        b"an entry more"
    );
    std::fs::remove_file(staging.join("other")).unwrap();
    client.went_on(
        &client.admit(Duration::ZERO),
        "a staging directory an earlier start left",
    );
    let gone = std::fs::symlink_metadata(&staging).map_err(|error| error.kind());
    assert_eq!(
        gone.err(),
        Some(std::io::ErrorKind::NotFound),
        "the staging directory went"
    );
}

/// The four starts the lock's cases run: each step, with a mappings'
/// directory of its own and with the state directory as the mappings' own.
const LOCKED: [(&str, bool); 4] = [
    ("serve", false),
    ("serve", true),
    ("start-fail", false),
    ("start-fail", true),
];

/// A start that finds the state directory's lock in another holder's hands
/// waits for it. While the holder has the lock the start does not come
/// back and the records stand; once the holder lets go, inside the bound,
/// the start takes the lock and goes on as the same start does with no
/// holder: it removes the records an earlier start left and ends at the
/// same place with the same line. The same holds where the state directory
/// is the mappings' own and the one lock is the held one, and for `serve`
/// and `start-fail` alike. The bound here is the case's patience: no start
/// of the case waits it out.
#[test]
fn a_start_takes_the_state_directory_s_lock_once_its_holder_lets_go_inside_the_bound() {
    // A child another case forks while a lock's file is open here would hold the lock until it executes.
    let _live = Live::enter();
    for (step, one) in LOCKED {
        let what = format!("{step}, one directory: {one}");
        // The control: no holder has the lock.
        let client = Client::new(step, one);
        let free = client.admit(DEADLINE);
        client.went_on(&free, &what);

        client.plant();
        let holder = OwnerLock::acquire(&client.state).unwrap();
        let let_go = std::sync::atomic::AtomicBool::new(false);
        let order = std::sync::atomic::Ordering::SeqCst;
        let (waited, behind) = std::thread::scope(|scope| {
            let waiting = scope.spawn(|| {
                let ended = client.admit(DEADLINE);
                (ended, let_go.load(order))
            });
            std::thread::sleep(Duration::from_millis(150));
            assert!(
                !waiting.is_finished(),
                "{what}: the start waits while the holder has the lock"
            );
            let stood = names(&client.state);
            assert_eq!(stood, ["bind.lock", "end", "ready"], "{what}");
            let_go.store(true, order);
            drop(holder);
            waiting.join().expect("the waiting start")
        });
        assert!(behind, "{what}: the start came back behind the release");
        client.went_on(&waited, &what);
        assert_eq!(waited, free, "{what}: as the start with no holder");
    }
}

/// A start is refused once another holder has kept the state directory's
/// lock for the whole bound, and not ahead of it: it ends at 1 with the
/// lock's line, prints nothing, reads no count, leaves the records an
/// earlier start left byte for byte and, where the mappings' directory is
/// another directory, gives that directory's lock back. The same start
/// with the lock free is not refused. A mappings' directory's own lock is
/// not waited for: a start that finds it held is refused at once, whatever
/// the bound.
#[test]
fn a_start_is_refused_where_a_holder_keeps_the_state_directory_s_lock_past_the_bound() {
    const BOUND: Duration = Duration::from_millis(100);
    // A child another case forks while a lock's file is open here would hold the lock until it executes.
    let _live = Live::enter();
    for (step, one) in LOCKED {
        let what = format!("{step}, one directory: {one}");
        let client = Client::new(step, one);
        let holder = OwnerLock::acquire(&client.state).unwrap();
        let stood = files(&client.state);
        let began = Instant::now();
        let (status, heard, out) = client.admit(BOUND);
        let waited = began.elapsed();
        assert_eq!(status, 1, "{what}");
        let held = if one {
            "the mappings' directory"
        } else {
            "the state directory"
        };
        let line = format!("another holder has the lock of {held}");
        assert_eq!(heard, [line], "{what}");
        assert!(waited >= BOUND, "{what}: refused behind {waited:?}");
        assert!(out.is_empty(), "{what}");
        assert_eq!(files(&client.state), stood, "{what}: the records stand");
        if !one {
            let back = OwnerLock::acquire(&client.bound).map(drop);
            assert!(back.is_ok(), "{what}: the mappings' lock is given back");
        }
        drop(holder);
        // The control: the same start, with the same bound, where no holder has the lock.
        client.went_on(&client.admit(BOUND), &what);
        if one {
            continue;
        }
        // The lock of a mappings' directory that is another directory, with the case's patience as the bound.
        client.plant();
        let stood = files(&client.state);
        let holder = OwnerLock::acquire(&client.bound).unwrap();
        let began = Instant::now();
        let (status, heard, out) = client.admit(DEADLINE);
        assert!(began.elapsed() < DEADLINE, "{what}: no wait for this lock");
        drop(holder);
        assert_eq!(status, 1, "{what}");
        let line = "another holder has the lock of the mappings' directory";
        assert_eq!(heard, [line], "{what}");
        assert!(out.is_empty(), "{what}");
        assert_eq!(files(&client.state), stood, "{what}: the records stand");
    }
}

/// A stand-in file system type of `0x6969` makes `admitted_on` refuse the state directory.
#[test]
fn a_start_refuses_a_state_directory_on_a_file_system_type_that_is_not_local() {
    fn served(_: std::os::fd::BorrowedFd<'_>) -> std::io::Result<libc::c_long> {
        Ok(0x6969)
    }
    let client = Client::new("serve", false);
    let admit = || {
        super::hosted::admitted_on(
            &Host::system(),
            &client.start,
            Duration::ZERO,
            &mut Vec::new(),
        )
    };
    let stood = files(&client.state);
    crate::bind::STAND_IN_TYPE.set(Some(served));
    let refused = admit().map(drop);
    crate::bind::STAND_IN_TYPE.set(None);
    let rule = "is to stand on a local file system type: its file system's type reads 0x6969";
    assert_eq!(refused, Err(format!("--state: {:?} {rule}", client.state)));
    assert_eq!(files(&client.state), stood, "the records stand");
    assert_eq!(names(&client.bound), [""; 0], "no lock");
    fn untyped(_: std::os::fd::BorrowedFd<'_>) -> std::io::Result<libc::c_long> {
        Err(std::io::Error::from_raw_os_error(libc::EIO))
    }
    crate::bind::STAND_IN_TYPE.set(Some(untyped));
    let refused = admit().map(drop);
    crate::bind::STAND_IN_TYPE.set(None);
    let rule = "is to stand: it could not be opened, or its file system's type, owner and mode could not be read";
    let unread = std::io::Error::from_raw_os_error(libc::EIO);
    let line = format!("--state: {:?} {rule}: {unread}", client.state);
    assert_eq!(refused, Err(line));
    assert_eq!(names(&client.bound), [""; 0], "no lock");
    fn vanished(_: std::os::fd::BorrowedFd<'_>) -> std::io::Result<libc::c_long> {
        Err(std::io::Error::from_raw_os_error(libc::ENOENT))
    }
    crate::bind::STAND_IN_TYPE.set(Some(vanished));
    let refused = admit().map(drop);
    crate::bind::STAND_IN_TYPE.set(None);
    let absent = std::io::Error::from_raw_os_error(libc::ENOENT);
    let line = format!(
        "--state: {:?} {rule}: fstatfs of / behind its open: {absent}",
        client.state
    );
    assert_eq!(
        refused,
        Err(line),
        "a read behind the open that answers ENOENT is a failed read of a standing entry, and the walk reads the root first"
    );
    let admitted = admit().map(drop);
    let went_on = admitted
        .as_ref()
        .is_err_and(|said| said.starts_with("the mappings: "));
    assert!(went_on, "{admitted:?}");
}

#[test]
fn a_start_refuses_a_state_directory_whose_owner_reads_as_the_overflow_user() {
    let client = Client::new("serve", false);
    let stood = files(&client.state);
    let refused = {
        let _overflow = StandInOverflow::holding(&client.root, &format!("{}\n", user()));
        super::hosted::admitted_on(
            &Host::system(),
            &client.start,
            Duration::ZERO,
            &mut Vec::new(),
        )
        .map(drop)
    };
    let rule = format!(
        "is to be owned by root or this user: its owner reads user {}, the kernel's overflow user ID, which an unmapped user shows",
        user()
    );
    assert_eq!(refused, Err(format!("--state: {:?} {rule}", client.state)));
    assert_eq!(files(&client.state), stood, "the records stand");
    assert_eq!(names(&client.bound), [""; 0], "no lock");
}

/// The mappings file's rule of owner and mode judges the file whose bytes
/// a start decodes. The case's witness gets the metadata the rule judges
/// and, at that moment, renames over the `mappings` entry another
/// inventory, one that every user can write. The rule judges one file, the
/// one that stood at the entry, and the start is given that file's
/// inventory, not the one the entry names behind the rule.
#[test]
fn the_mappings_file_s_rule_judges_the_file_whose_bytes_a_start_decodes() {
    let client = Client::new("serve", false);
    let entry = client.bound.join("mappings");
    let stood = mappings(false);
    stood.write(&entry).unwrap();
    let mut planted = mappings(false);
    planted.instance = "i-0fffffffffffffff0".into();
    let other = client.bound.join("planted");
    planted.write(&other).unwrap();
    std::fs::set_permissions(&other, Permissions::from_mode(0o666)).unwrap();
    let file = |path: &Path| {
        let found = std::fs::metadata(path).unwrap();
        (found.ino(), found.mode() & 0o777)
    };
    let (first, second) = (file(&entry), file(&other));
    let judged = Rc::new(std::cell::RefCell::new(Vec::new()));
    let witness = Rc::clone(&judged);
    let (from, to) = (other.clone(), entry.clone());
    super::hosted::JUDGED.set(Some(Box::new(move |found: &std::fs::Metadata| {
        witness
            .borrow_mut()
            .push((found.ino(), found.mode() & 0o777));
        // The entry names the other inventory from here on.
        let _ = std::fs::rename(&from, &to);
    })));
    let admitted = super::hosted::admitted_on(
        &Host::system(),
        &client.start,
        Duration::ZERO,
        &mut Vec::new(),
    );
    super::hosted::JUDGED.set(None);
    assert_eq!(
        *judged.borrow(),
        [first],
        "the rule judged the file that stood"
    );
    assert_eq!(file(&entry), second, "the entry names the other inventory");
    let (_locks, given, _) = admitted.expect("the judged file is one the rule admits");
    assert_eq!(given, stood, "the start decodes the file the rule judged");
}

/// A client's inventory records its network interface and no storage
/// controller, and a start holds the mappings it decoded to that rule. An
/// owner's inventory, a controller beside the interface, is refused by the
/// controller's line, and a controller's alone by that line and the
/// interface's. A file that records neither device is no mappings to the
/// reader, whose own line refuses it ahead of the rule. So is a client's
/// inventory that is whole but for one well-formed value the mappings read
/// refuses, the ENI's address outside its subnet, the ENI's address that
/// none of the record's saved addresses holds, or a group MAC as the
/// ENI's or as a next hop's: the reader's line names the field. Each
/// refused start
/// gives its locks back, so with a wait of no time the client's own
/// inventory, written at the same entry, is admitted behind them in the
/// same directories, and is the inventory the start is given.
///
/// The case rejects a rule that stands in the linked start alone, one that
/// reads the controller alone, one that refuses every inventory, and a
/// start whose read takes those values by structure alone.
#[test]
fn a_start_refuses_an_inventory_that_is_not_a_client_s_and_admits_the_client_s_behind_it() {
    // A child another case forks while a lock's file is open here would hold the lock until it executes.
    let _live = Live::enter();
    let client = Client::new("serve", false);
    let entry = client.bound.join("mappings");
    let admit = || {
        super::hosted::admitted_on(
            &Host::system(),
            &client.start,
            Duration::ZERO,
            &mut Vec::new(),
        )
    };
    let controller = "the inventory records a storage controller, so it is an owner's: a client binds its network interface alone";
    let interface = "the inventory records no network interface";
    let alone = Mappings {
        eni: None,
        ..mappings(true)
    };
    let rows = [
        (
            "a controller beside the interface",
            mappings(true),
            format!("the mappings: {entry:?}: {controller}"),
        ),
        (
            "a controller alone",
            alone,
            format!("the mappings: {entry:?}: {controller}; {interface}"),
        ),
    ];
    for (what, inventory, line) in rows {
        inventory.write(&entry).unwrap();
        assert_eq!(admit().map(drop), Err(line), "{what}");
    }
    mappings(false).write(&entry).unwrap();
    let text = std::fs::read_to_string(&entry).unwrap();
    let kept = text.lines().filter(|line| !line.starts_with("eni."));
    let neither: String = kept.map(|line| format!("{line}\n")).collect();
    std::fs::write(&entry, neither).unwrap();
    let read = format!(
        "the mappings: {entry:?}: the file's `device` is missing, repeated, unknown or malformed, or holds a value this read refuses"
    );
    assert_eq!(admit().map(drop), Err(read), "neither device");
    for (from, to, field) in REFUSED_VALUES {
        written_with(&entry, from, to);
        let read = format!(
            "the mappings: {entry:?}: the file's `{field}` is missing, repeated, unknown or malformed, or holds a value this read refuses"
        );
        assert_eq!(admit().map(drop), Err(read), "{field}");
    }
    mappings(false).write(&entry).unwrap();
    let (_locks, given, _) = admit().expect("the client's inventory, behind the refused starts");
    assert_eq!(given, mappings(false), "the start is given its inventory");
}

#[test]
fn a_start_refuses_the_record_of_an_owner_s_interface_below_a_shared_drive_s_record() {
    let _live = Live::enter();
    let client = Client::new("serve", false);
    let owner = client.bound.join("owner.0");
    std::fs::DirBuilder::new()
        .mode(0o700)
        .create(&owner)
        .unwrap();
    let entry = owner.join("mappings");
    mappings(false).write(&entry).unwrap();
    let (_, start) = Client::start_in(&client.root, "serve", &client.state, &entry);
    let admit = || {
        super::hosted::admitted_on(&Host::system(), &start, Duration::ZERO, &mut Vec::new())
            .map(drop)
    };
    let drive = Mappings {
        eni: None,
        ..mappings(true)
    };
    let above = client.bound.join("mappings");
    drive.write(&above).unwrap();
    let line = format!(
        "the mappings: {entry:?}: the record stands in an owner's directory of the drive that the record in {:?} names: a client binds a network interface of its own",
        client.bound.canonicalize().unwrap()
    );
    assert_eq!(admit(), Err(line));
    std::fs::write(&above, "no record\n").unwrap();
    let unread = admit().unwrap_err();
    assert!(
        unread.contains("the record above its directory did not read"),
        "{unread}"
    );
    mappings(false).write(&above).unwrap();
    assert_eq!(admit(), Ok(()), "the record above names no controller");
}

/// What a case's stream took: the bytes of each write, with whether the
/// start's end record stood where the write was made.
type Taken = Arc<Mutex<Vec<(Vec<u8>, bool)>>>;

/// A stream of a guarded start that keeps what it is written. At the end
/// line it raises SIGTERM on the writing thread. Where that write is made
/// inside the bound of the start's last lines the guard stands, and the
/// signal sets the stop's flag again and ends no process; a later write
/// can find the signal's default action, so a case whose end line can be
/// late gives its start another output stream ([`fails_over`]).
struct Kept {
    taken: Taken,
    /// The end record of the start the stream is given to.
    end: PathBuf,
}

impl Kept {
    /// A stream for the start over `state`, with what it will have taken.
    fn over(state: &Path) -> (Stream, Taken) {
        let taken = Taken::default();
        (Self::beside(&taken, state), taken)
    }

    /// A second handle of the stream that fills `taken`, for the start
    /// over `state`: what the program's supervisor holds of the error
    /// stream beside the start's own handle.
    fn beside(taken: &Taken, state: &Path) -> Stream {
        let kept = Self {
            taken: Arc::clone(taken),
            end: state.join("end"),
        };
        Box::new(kept)
    }
}

impl std::io::Write for Kept {
    fn write(&mut self, bytes: &[u8]) -> std::io::Result<usize> {
        if bytes.starts_with(b"END ") {
            // SAFETY: `raise` takes a valid signal number and reads no memory.
            assert_eq!(unsafe { libc::raise(libc::SIGTERM) }, 0);
        }
        let write = (bytes.to_vec(), self.end.exists());
        self.taken.lock().unwrap().push(write);
        Ok(bytes.len())
    }

    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

/// The lines `taken` holds, each with whether the end record stood where
/// it was written. Each write a start makes is one whole line.
fn lines_of(taken: &Taken) -> Vec<(String, bool)> {
    let taken = taken.lock().unwrap();
    let line = |(bytes, stood): &(Vec<u8>, bool)| {
        let line = std::str::from_utf8(bytes).expect("a line of text");
        let line = line.strip_suffix('\n').expect("a whole line");
        assert!(!line.contains('\n'), "one line a write: {line:?}");
        (line.to_owned(), *stood)
    };
    taken.iter().map(line).collect()
}

/// A served start under its guard over fresh scripted stages, with `read`
/// as its count reader, `notify` as its notify socket and `streams` as its
/// output: its status. Each caller runs in a process of its own.
fn serve_over(
    state: &Path,
    read: impl FnMut() -> Option<Free> + Send + 'static,
    notify: Option<&str>,
    streams: Streams,
) -> u8 {
    let scene = Arc::new(Scene::default());
    let (kind, start) = start_of("serve", state, ROUTED);
    let locked = Locked {
        kind,
        words: &start,
        credential: &credential(),
        run: RUN,
        mappings: &mappings(false),
        locks: (OwnerLock::acquire(state).unwrap(), None),
        swept: Vec::new(),
    };
    let prepare = {
        let scene = Arc::clone(&scene);
        move |process: &Process| {
            scene.keep(process);
            Hooks::default()
        }
    };
    let notify = notify.map(AsRef::as_ref);
    let status = hosted_guarded(locked, prepare, &reader(read), notify, streams);
    assert_eq!(scene.contained(), 0);
    assert!(!scene.kept(), "the scripted process ended with its start");
    status
}

/// A `start-fail` under its guard over fresh scripted stages that `prepare`
/// scripts, in the state directory `state`, with `err` as its error
/// stream: its status. The start fails at its stations and releases. Its
/// output stream takes every line and raises no signal: the helper of the
/// start's last lines can write the end line behind the end of the start's
/// guard, as where the error stream ahead of it takes its lines late, and a
/// stream that raised the stop's signal at that line would then end the
/// process. The sweep of its locks reported no line. Each caller runs in a
/// process of its own.
fn fails_over(
    state: &Path,
    prepare: impl FnOnce(&Process) -> Hooks + Send + 'static,
    err: Stream,
) -> u8 {
    let unswept = (Vec::new(), Box::new(std::io::sink()) as Stream);
    fails_behind_a_sweep(state, prepare, err, unswept)
}

/// [`fails_over`] for a start whose locks' sweep reported `lines`, which
/// the start writes on `swept`, the stream of its sweep's lines.
fn fails_behind_a_sweep(
    state: &Path,
    prepare: impl FnOnce(&Process) -> Hooks + Send + 'static,
    err: Stream,
    (lines, swept): (Vec<String>, Stream),
) -> u8 {
    let (kind, start) = start_of("start-fail", state, UNROUTED);
    let locked = Locked {
        kind,
        words: &start,
        credential: &credential(),
        run: RUN,
        mappings: &mappings(false),
        locks: (OwnerLock::acquire(state).unwrap(), None),
        swept: lines,
    };
    let read = reader(scripted(&served_counts()));
    let out: Stream = Box::new(std::io::sink());
    hosted_guarded(locked, prepare, &read, None, Streams { out, err, swept })
}

/// What a guarded start over streams that keep their lines showed.
struct Served {
    status: u8,
    /// The lines it printed.
    lines: Vec<String>,
    /// Its lines on the error stream, each with whether the end record stood where it was written.
    said: Vec<(String, bool)>,
}

/// [`serve_over`] with streams that keep what the start writes.
fn serve_guarded(
    state: &Path,
    read: impl FnMut() -> Option<Free> + Send + 'static,
    notify: Option<&str>,
) -> Served {
    let ((out, printed), (err, said)) = (Kept::over(state), Kept::over(state));
    let swept = Box::new(std::io::sink());
    let status = serve_over(state, read, notify, Streams { out, err, swept });
    let lines = lines_of(&printed).into_iter().map(|(line, _)| line);
    Served {
        status,
        lines: lines.collect(),
        said: lines_of(&said),
    }
}

/// Sends this process the SIGTERM the service manager's stop sends its unit.
fn stop_the_unit() {
    // SAFETY: `kill` takes this process's own id and a valid signal number, and reads no memory.
    assert_eq!(unsafe { libc::kill(libc::getpid(), libc::SIGTERM) }, 0);
}

/// In a process of its own, a served start under its SIGTERM guard tells
/// the service manager's notify socket `READY=1` once its ready line is
/// printed, waits for the stop, and ends at 0 behind the SIGTERM the
/// manager's stop sends, with its release run and its end line printed.
/// The case binds the socket in the abstract namespace; a second thread
/// waits for the datagram, sees that the start has read no third count
/// while no stop was asked for, and sends the signal.
#[cfg_attr(
    miri,
    ignore = "the packet layout comes from a native size computation"
)]
#[test]
fn the_service_manager_s_ready_and_stop_reach_a_served_start() {
    crate::exact_child::run(SERVED, DEADLINE, || served_until("served", stop_the_unit));
}

fn served_until(scratch_name: &str, stop_the_unit: fn()) {
    let state = scratch(scratch_name);
    let name = format!("kestrike-hosted-{}", state.file_name().unwrap().display());
    let address = SocketAddr::from_abstract_name(&name).unwrap();
    let manager = UnixDatagram::bind_addr(&address).unwrap();
    manager.set_read_timeout(Some(DEADLINE / 2)).unwrap();
    let (released, release) = mpsc::channel();
    let stop = std::thread::spawn(move || {
        let mut datagram = [0; 64];
        let read = manager.recv(&mut datagram).expect("the unit reports ready");
        assert_eq!(&datagram[..read], b"READY=1");
        let early = release.recv_timeout(Duration::from_millis(400));
        assert!(early.is_err(), "the start waits for the stop");
        stop_the_unit();
    });
    let mut counts = VecDeque::from(no_share(free(10), free(6), free(10)));
    let read = move || {
        if counts.len() == 1 {
            // The third read stands behind the release.
            let _ = released.send(());
        }
        counts.pop_front().expect("a count the case scripted")
    };
    let served = serve_guarded(&state, read, Some(&format!("@{name}")));
    stop.join()
        .expect("the manager's thread saw ready, the wait and sent the stop");
    let lines = served.lines;
    assert_eq!(served.status, 0);
    assert_eq!(served.said, [], "a start that met its rule says nothing");
    assert_eq!(lines.len(), 2, "{lines:?}");
    let ready = format!("READY format=1 word=serve run={RUN} first=");
    assert!(lines[0].starts_with(&ready), "{lines:?}");
    let end = format!("END format=1 word=serve run={RUN} ready=true failed=none held=none");
    assert!(lines[1].starts_with(&end), "{lines:?}");
    assert!(lines[1].contains(" ok=true"), "{lines:?}");
    assert_eq!(value(&record(&state, "end"), "ok"), "true");
    let _ = std::fs::remove_dir_all(&state);
}

fn sent_to_the_process(signal: libc::c_int) {
    // SAFETY: `kill` takes this process's own id and a valid signal number, and reads no memory.
    assert_eq!(unsafe { libc::kill(libc::getpid(), signal) }, 0);
}

#[cfg_attr(
    miri,
    ignore = "the packet layout comes from a native size computation"
)]
#[test]
fn a_sigint_behind_ready_stops_a_served_start_as_the_service_manager_s_stop_does() {
    crate::exact_child::run(INTERRUPTED, DEADLINE, || {
        crate::exact_child::default_action(libc::SIGINT);
        served_until("interrupted", || sent_to_the_process(libc::SIGINT));
    });
}

#[cfg_attr(
    miri,
    ignore = "the packet layout comes from a native size computation"
)]
#[test]
fn a_sighup_behind_ready_stops_a_served_start_as_the_service_manager_s_stop_does() {
    crate::exact_child::run(HUNG_UP, DEADLINE, || {
        crate::exact_child::default_action(libc::SIGHUP);
        served_until("hung-up", || sent_to_the_process(libc::SIGHUP));
    });
}

/// In a process of its own, a stop asked for ahead of ready, under the
/// guard and ahead of the first stage, is kept: a served start with no
/// notify socket prints its ready line, finds the stop asked for, releases
/// and ends at 0.
#[cfg_attr(
    miri,
    ignore = "the packet layout comes from a native size computation"
)]
#[test]
fn a_stop_asked_for_ahead_of_ready_ends_a_served_start_behind_its_ready_line() {
    crate::exact_child::run(EARLY, DEADLINE, || {
        let state = scratch("early");
        let mut counts = VecDeque::from(no_share(free(10), free(6), free(10)));
        let read = move || {
            // The first read stands under the guard, ahead of the first stage, and the start then waits for the stop's flag. The third stands behind the release, where the guard still holds the signal: it is raised on this thread, so that its handler has run before the guard ends.
            match counts.len() {
                6 => stop_the_unit(),
                // SAFETY: `raise` takes a valid signal number and reads no memory; the guard's handler stands.
                1 => assert_eq!(unsafe { libc::raise(libc::SIGTERM) }, 0),
                _ => {}
            }
            counts.pop_front().expect("a count the case scripted")
        };
        let Served { status, lines, .. } = serve_guarded(&state, read, None);
        assert_eq!(status, 0);
        assert_eq!(lines.len(), 2, "{lines:?}");
        assert!(
            lines[0].starts_with("READY format=1 word=serve"),
            "{lines:?}"
        );
        assert!(lines[1].contains(" ready=true ") && lines[1].contains(" ok=true"));
        let _ = std::fs::remove_dir_all(&state);
    });
}

/// In a process of its own, a served start whose notify socket takes no
/// datagram reports no ready: it does not wait for a stop, releases, and
/// ends otherwise than at 0.
#[cfg_attr(
    miri,
    ignore = "the packet layout comes from a native size computation"
)]
#[test]
fn a_served_start_that_cannot_tell_the_service_manager_releases_and_ends_at_one() {
    crate::exact_child::run(UNTOLD, DEADLINE, || {
        let state = scratch("untold");
        let counts = served_counts();
        let read = scripted(&counts);
        let absent = state.join("no-socket");
        let served = serve_guarded(&state, read, absent.to_str());
        let lines = served.lines;
        assert_eq!(served.status, 1);
        assert_eq!(
            lines.len(),
            2,
            "the ready line, then the end line: {lines:?}"
        );
        let end = record(&state, "end");
        let facts = ["ready", "held", "ok"].map(|key| value(&end, key));
        assert_eq!(facts, ["false", "none", "false"]);
        // The start says why ready went unreported behind its release and its end record, not while the transport is up, and each of its lines opens with the program's name.
        let said = served.said;
        assert_eq!(said.len(), 2, "{said:?}");
        let unreported = "kestrike-client: ready went unreported: ";
        assert!(said[0].0.starts_with(unreported), "{said:?}");
        let unmet = "kestrike-client: the start ended otherwise than at 0: ready went unreported";
        assert_eq!(said[1].0, unmet);
        assert!(
            said.iter().all(|(_, stood)| *stood),
            "the end record stood where each line was written: {said:?}"
        );
        // A start that passed its guard keeps its lock to the process's exit.
        let kept = OwnerLock::acquire(&state).map(drop);
        let kept = kept.map_err(|error| error.kind());
        assert_eq!(kept, Err(std::io::ErrorKind::WouldBlock));
        let _ = std::fs::remove_dir_all(&state);
    });
}

/// In a process of its own, a served start whose listener fails behind
/// its ready line asks for no further accept: it stops its runtime by the
/// one stop, releases, and ends at 1. The case makes the first accept
/// fail with the error of a process that has no descriptor left, and a
/// second one stands behind it untaken. The end record keeps
/// `ready=true`, names the service as what failed and reads `ok=false`
/// over a release that held nothing, and the start says why behind it.
///
/// The case rejects a service that reads every error of its accept as an
/// empty queue, which leaves the unit ready while each word times out.
#[cfg_attr(
    miri,
    ignore = "the packet layout comes from a native size computation"
)]
#[test]
fn a_served_start_whose_listener_fails_behind_ready_stops_releases_and_ends_at_one() {
    crate::exact_child::run(FAULTED, DEADLINE, || {
        let state = scratch("faulted");
        let read = scripted(&served_counts());
        let failed = || Err(std::io::Error::from_raw_os_error(libc::EMFILE));
        ACCEPTS.set(VecDeque::from([failed(), failed()]));
        let served = serve_guarded(&state, read, None);
        assert_eq!(ACCEPTS.take().len(), 1, "one accept was asked for");
        assert_eq!(served.status, 1);
        let lines = served.lines;
        assert_eq!(
            lines.len(),
            2,
            "the ready line, then the end line: {lines:?}"
        );
        assert!(
            lines[0].starts_with("READY format=1 word=serve"),
            "{lines:?}"
        );
        let end = record(&state, "end");
        let facts = ["ready", "failed", "held", "ok"].map(|key| value(&end, key));
        assert_eq!(facts, ["true", "Service", "none", "false"]);
        let said = served.said;
        assert_eq!(said.len(), 2, "{said:?}");
        let failed = "kestrike-client: the service failed behind ready: the requests' socket: ";
        assert!(said[0].0.starts_with(failed), "{said:?}");
        let unmet =
            "kestrike-client: the start ended otherwise than at 0: the service failed behind ready";
        assert_eq!(said[1].0, unmet);
        assert!(
            said.iter().all(|(_, stood)| *stood),
            "the end record stood where each line was written: {said:?}"
        );
        let _ = std::fs::remove_dir_all(&state);
    });
}

/// In a process of its own, a start whose SIGTERM guard is refused, here
/// because another guard of the process stands, ends at 1 ahead of its
/// first count and gives its lock back: the state directory's lock has no
/// holder behind it.
/// The state directory lock remains available even if the refusal write blocks.
#[test]
fn a_start_the_signal_guard_refuses_gives_its_locks_back() {
    crate::exact_child::run(UNGUARDED, DEADLINE, || {
        let state = scratch("unguarded");
        let standing = Serving::try_installed().expect("the case's own guard");
        let heard = Rc::new(std::cell::RefCell::new(Vec::new()));
        let listener = Rc::clone(&heard);
        let locked = state.clone();
        super::hosted::HEARD.set(Some(Box::new(move |line: &str| {
            let free = OwnerLock::acquire(&locked).map(drop);
            let free = free.map_err(|error| error.kind());
            listener.borrow_mut().push((line.to_owned(), free));
        })));
        let read = || -> Option<Free> { panic!("a start its guard refuses reads no count") };
        let Served { status, lines, .. } = serve_guarded(&state, read, None);
        super::hosted::HEARD.set(None);
        drop(standing);
        assert_eq!(status, 1);
        assert!(lines.is_empty(), "{lines:?}");
        assert_eq!(
            *heard.borrow(),
            [(
                "the stop signals: one serving loop owns SIGTERM at a time".to_owned(),
                Ok(())
            )],
            "the refusal names the guard's signals, of which the install can refuse each, and the lock is free where its line is written"
        );
        assert!(
            !state.join("end").exists(),
            "no record of a start that did not begin"
        );
        let free = OwnerLock::acquire(&state).map(drop);
        let free = free.map_err(|error| error.kind());
        assert_eq!(free, Ok(()), "the refused start gave its lock back");
        let _ = std::fs::remove_dir_all(&state);
    });
}

/// `handler_of` reads only `sa_sigaction` through a raw pointer, so no byte the call left unwritten is moved.
fn handler_of(signal: libc::c_int) -> libc::sighandler_t {
    let mut found = std::mem::MaybeUninit::<libc::sigaction>::zeroed();
    // SAFETY: a null new action changes nothing, and `found` is writable storage for the one action the call writes.
    let read = unsafe { libc::sigaction(signal, std::ptr::null(), found.as_mut_ptr()) };
    assert_eq!(read, 0, "the action of signal {signal} reads");
    // SAFETY: the storage was zeroed and the call that returned 0 wrote the handler's field; the read goes through a raw pointer to that field alone.
    unsafe { (&raw const (*found.as_ptr()).sa_sigaction).read() }
}

/// In a process of its own, a second start, called through the program's entry while a first start's SIGTERM
/// guard stands, is refused at once: it ends at 1 with the guard's refusal as its one line, takes no lock in
/// its state directory, and the signal's action is the first start's handler behind it as ahead of it. The
/// first start is the case's own guard, as a start that came up holds it.
#[test]
fn a_second_start_in_one_process_is_refused_at_once_and_leaves_the_first_start_s_handler() {
    crate::exact_child::run(SECOND, DEADLINE, || {
        let state = scratch("second-start");
        let standing = Serving::try_installed().expect("the first start's guard");
        let ahead = handler_of(libc::SIGTERM);
        let heard = Rc::new(std::cell::RefCell::new(Vec::new()));
        let listener = Rc::clone(&heard);
        super::hosted::HEARD.set(Some(Box::new(move |line: &str| {
            listener.borrow_mut().push(line.to_owned());
        })));
        let status = run_client(words("serve", &state, ROUTED), None);
        super::hosted::HEARD.set(None);
        let behind = handler_of(libc::SIGTERM);
        let left = names(&state);
        drop(standing);
        let _ = std::fs::remove_dir_all(&state);
        assert_ne!(ahead, libc::SIG_DFL, "the premise: the guard's handler");
        assert_eq!(behind, ahead, "the first start's handler stays in place");
        assert_eq!(status, 1);
        assert_eq!(
            *heard.borrow(),
            ["SIGTERM: one serving loop owns SIGTERM at a time"],
            "refused at once"
        );
        assert_eq!(left, Vec::<String>::new(), "the refused start took no lock");
    });
}

/// A pipe of the case's own, apart from the test's output: its read end
/// and its write end.
pub(super) fn pipe() -> (File, File) {
    let (reader, writer) = std::io::pipe().expect("a pipe");
    let (reader, writer) = (OwnedFd::from(reader), OwnedFd::from(writer));
    (File::from(reader), File::from(writer))
}

/// Another opening of `pipe`'s write side, one that never waits, so a case
/// fills and probes the pipe while the start's own handle writes as the
/// program's does.
fn unwaiting(pipe: &File) -> File {
    let path = format!("/proc/self/fd/{}", pipe.as_raw_fd());
    let mut open = std::fs::OpenOptions::new();
    let open = open.write(true).custom_flags(libc::O_NONBLOCK);
    open.open(path).expect("the pipe's write side opens again")
}

/// Whether `pipe` has room for no byte.
fn full(pipe: &File) -> bool {
    let refused = unwaiting(pipe).write(b".");
    refused.map_err(|error| error.kind()) == Err(std::io::ErrorKind::WouldBlock)
}

/// Fills `pipe` until it has room for no byte.
pub(super) fn fill(pipe: &File) {
    let mut filler = unwaiting(pipe);
    for piece in [&[b'.'; 4096][..], b"."] {
        while filler.write(piece).is_ok() {}
    }
    assert!(full(pipe), "the pipe takes no byte");
}

/// The write end of a pipe with room for no byte, twice: one handle for
/// the start and one the case probes the pipe through. The read end is
/// leaked, so it stays open and unread to the process's exit and a write
/// to the pipe waits for good.
fn stalled() -> (File, File) {
    let (reader, writer) = pipe();
    std::mem::forget(reader);
    fill(&writer);
    let probe = writer.try_clone().expect("a second handle");
    (writer, probe)
}

/// A stream that takes every byte and whose flush does not return.
struct Unflushed(Taken);

impl std::io::Write for Unflushed {
    fn write(&mut self, bytes: &[u8]) -> std::io::Result<usize> {
        self.0.lock().unwrap().push((bytes.to_vec(), false));
        Ok(bytes.len())
    }

    fn flush(&mut self) -> std::io::Result<()> {
        loop {
            std::thread::park();
        }
    }
}

/// `Cut` accepts all but the last byte of the first write and blocks in
/// the second.
struct Cut(Taken);

impl std::io::Write for Cut {
    fn write(&mut self, bytes: &[u8]) -> std::io::Result<usize> {
        let mut taken = self.0.lock().unwrap();
        if taken.is_empty() {
            let short = bytes.len() - 1;
            taken.push((bytes[..short].to_vec(), false));
            return Ok(short);
        }
        drop(taken);
        loop {
            std::thread::park();
        }
    }

    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

/// A start's scripted counts, which the case keeps while the start's two threads read them.
type Scripted = Arc<Mutex<VecDeque<Option<Free>>>>;

/// A reader that takes `counts` in order.
fn scripted(counts: &Scripted) -> impl FnMut() -> Option<Free> + Send + 'static {
    let counts = Arc::clone(counts);
    move || {
        let mut counts = counts.lock().unwrap();
        counts.pop_front().expect("a count the case scripted")
    }
}

/// The scripted counts of a served start that came up and released.
fn served_counts() -> Scripted {
    let counts = no_share(free(10), free(6), free(10));
    Arc::new(Mutex::new(VecDeque::from(counts)))
}

/// The three facts of `state`'s end record a stalled stream is held to.
fn ended(state: &Path) -> [String; 3] {
    let end = record(state, "end");
    ["ready", "held", "ok"].map(|key| value(&end, key))
}

/// A notify socket of the case's own in the abstract namespace, with the
/// word a start names it by.
fn manager(state: &Path) -> (UnixDatagram, String) {
    let name = format!("kestrike-hosted-{}", state.file_name().unwrap().display());
    let address = SocketAddr::from_abstract_name(&name).unwrap();
    let manager = UnixDatagram::bind_addr(&address).unwrap();
    manager.set_read_timeout(Some(DEADLINE / 2)).unwrap();
    (manager, format!("@{name}"))
}

/// What a served start whose ready line does not go out is given to
/// release and return in with no stop sent: ten times the two seconds the
/// program waits on a stream for that line.
const UNSTOPPED: Duration = Duration::from_secs(20);

/// A start waits two seconds for stalled output, including a blocked flush.
const STREAM_WAIT: Duration = Duration::from_secs(2);

/// The bounds assume one stalled-stream wait.
fn held_to_the_stream_wait(waited: Duration) {
    assert!(
        waited >= STREAM_WAIT && waited < 2 * STREAM_WAIT,
        "the start returned in {waited:?}, and the bounds are its wait on a stream of {STREAM_WAIT:?} and twice that wait"
    );
}

/// A served start whose ready line does not go out whole over `out`, with
/// no stop sent: the start tells the manager nothing and waits for no
/// stop. Inside [`UNSTOPPED`] its release has run to its end, its end
/// record reads a ready that went unreported, it has said why behind that
/// record, and it has ended at 1. The start runs on a thread of its own
/// and this one waits for its status, so a start that waited for a stop
/// fails the case at that bound. No thread of the case sends a signal, so
/// none reaches the process behind the start's guard.
/// The elapsed-time bounds assume one stalled-stream wait.
fn unreported_at_the_ready_line(name: &str, out: Stream) {
    let state = scratch(name);
    let (manager, socket) = manager(&state);
    let (err, said) = Kept::over(&state);
    let (returned, start) = mpsc::channel();
    let served = state.clone();
    let began = Instant::now();
    let thread = std::thread::spawn(move || {
        let counts = served_counts();
        let read = scripted(&counts);
        let swept = Box::new(std::io::sink());
        let status = serve_over(&served, read, Some(&socket), Streams { out, err, swept });
        // The case has gone on where it stopped waiting: its end of the channel is closed then.
        let _ = returned.send((status, counts.lock().unwrap().len()));
    });
    let (status, unread) = match start.recv_timeout(UNSTOPPED) {
        Ok(ended) => ended,
        Err(mpsc::RecvTimeoutError::Timeout) => {
            let _ = std::fs::remove_dir_all(&state);
            panic!(
                "no stop was sent, and the start has not released and returned inside {UNSTOPPED:?}"
            )
        }
        Err(mpsc::RecvTimeoutError::Disconnected) => {
            let panicked = thread
                .join()
                .expect_err("the start's thread gave no status");
            std::panic::resume_unwind(panicked)
        }
    };
    let waited = began.elapsed();
    thread.join().expect("the start's thread ended");
    assert!(!Serving::requested(), "the premise: no stop was asked for");
    assert_eq!(status, 1);
    assert_eq!(unread, 0, "the release ran to the third count");
    assert_eq!(ended(&state), ["false", "none", "false"]);
    manager.set_nonblocking(true).unwrap();
    let told = manager.recv(&mut [0; 64]).map_err(|error| error.kind());
    let untold = Err(std::io::ErrorKind::WouldBlock);
    assert_eq!(told, untold, "the manager is told of no ready");
    let said = lines_of(&said);
    assert_eq!(said.len(), 2, "{said:?}");
    let unreported = "kestrike-client: ready went unreported: ";
    assert!(said[0].0.starts_with(unreported), "{said:?}");
    assert!(said.iter().all(|(_, stood)| *stood), "{said:?}");
    let _ = std::fs::remove_dir_all(&state);
    held_to_the_stream_wait(waited);
}

/// In a process of its own, a served start whose output stream takes no
/// byte of its ready line, a pipe with no room that nothing reads, is not
/// held by that stream and waits for no stop: with none sent it releases,
/// publishes an end record that reads no ready, and ends at 1 inside the
/// case's bound, and the pipe has taken no byte when it has.
#[cfg_attr(
    miri,
    ignore = "the packet layout comes from a native size computation"
)]
#[test]
fn a_ready_line_its_stream_does_not_take_leaves_ready_unreported_and_the_start_releases() {
    crate::exact_child::run(STALLED, DEADLINE, || {
        let (out, probe) = stalled();
        unreported_at_the_ready_line("stalled", Box::new(out));
        assert!(full(&probe), "the stream took no byte of the line");
    });
}

/// In a process of its own, the same holds for a stream that takes the
/// whole ready line and whose flush does not return: the bound on the
/// line covers its flush.
#[cfg_attr(
    miri,
    ignore = "the packet layout comes from a native size computation"
)]
#[test]
fn a_ready_line_whose_flush_does_not_return_leaves_ready_unreported_and_the_start_releases() {
    crate::exact_child::run(UNFLUSHED, DEADLINE, || {
        let taken = Taken::default();
        let out = Unflushed(Arc::clone(&taken));
        unreported_at_the_ready_line("unflushed", Box::new(out));
        let lines = lines_of(&taken);
        assert_eq!(lines.len(), 1, "the ready line and no end line: {lines:?}");
        let ready = format!("READY format=1 word=serve run={RUN} first=");
        assert!(lines[0].0.starts_with(&ready), "{lines:?}");
    });
}

/// The stream must accept the `READY` line's terminating line feed for the
/// start to report readiness.
#[cfg_attr(
    miri,
    ignore = "the packet layout comes from a native size computation"
)]
#[test]
fn a_ready_line_cut_short_of_its_line_feed_leaves_ready_unreported_and_the_start_releases() {
    crate::exact_child::run(CUT, DEADLINE, || {
        let taken = Taken::default();
        unreported_at_the_ready_line("cut", Box::new(Cut(Arc::clone(&taken))));
        let taken = taken.lock().unwrap();
        assert_eq!(taken.len(), 1, "one short write");
        let part = String::from_utf8_lossy(&taken[0].0);
        let ready = format!("READY format=1 word=serve run={RUN} first=");
        assert!(part.starts_with(&ready) && !part.contains('\n'), "{part}");
    });
}

/// The step of the lines' helper, on the case's own thread and with a
/// channel the case owns: a job that returns past the deadline it was
/// given sends nothing, whatever it returned, and a job whose deadline
/// stands far ahead sends what it returned. The late job sleeps until its
/// own clock reads past its deadline, and the case reads the channel once
/// the step has returned, so no order of two threads decides it. A step
/// that sends whatever its job returned leaves the late job's value in
/// the channel.
#[test]
fn a_job_that_returns_past_its_deadline_sends_nothing_and_one_far_ahead_of_it_sends_its_value() {
    let (done, returned) = mpsc::sync_channel(1);
    let began = std::cell::Cell::new(None);
    let until = Instant::now() + Duration::from_millis(200);
    let late = || {
        began.set(Some(Instant::now()));
        while Instant::now() <= until {
            std::thread::sleep(Duration::from_millis(1));
        }
        "late"
    };
    answered(until, late, &done);
    assert!(
        began.get().is_some_and(|began| began <= until),
        "premise: the late job began ahead of its deadline"
    );
    let unsent = Err(mpsc::TryRecvError::Empty);
    assert_eq!(returned.try_recv(), unsent, "a job past its deadline");
    answered(Instant::now() + DEADLINE, || "timely", &done);
    assert_eq!(returned.try_recv(), Ok("timely"), "a job far ahead");
}

/// A bound that the clock cannot add to its reading answers `None` with
/// no job run: the wait starts no helper thread for it. An addition that
/// is not checked panics on the calling thread there.
#[test]
fn a_bound_past_the_clock_s_range_answers_none_and_runs_no_job() {
    let ran = Arc::new(AtomicBool::new(false));
    let job = {
        let ran = Arc::clone(&ran);
        move || ran.store(true, Ordering::SeqCst)
    };
    assert_eq!(within(Duration::MAX, job), None);
    let ran = Arc::into_inner(ran).expect("the job was dropped");
    assert!(!ran.into_inner(), "the job did not run");
}

const TERMINAL: &str = "native::hosted_tests::a_line_to_a_terminal_that_stops_background_writers_goes_out_and_stops_no_writer";
const SHOWN: Duration = Duration::from_secs(10);
const LINE: &str = "a line from a background group\n";
const WRITER_STOPPED: i32 = 21;
const PREMISE_FAILED: i32 = 22;
const WRITER_OVERDUE: i32 = 23;
const WRITER_FAILED: i32 = 24;
const LINE_UNSHOWN: i32 = 25;

fn plainly_written(mut terminal: File) -> i32 {
    i32::from(terminal.write_all(LINE.as_bytes()).is_err())
}

fn written_by_the_helper(terminal: File) -> i32 {
    let written = within(SHOWN, move || {
        let mut terminal = terminal;
        terminal.write_all(LINE.as_bytes())
    });
    i32::from(!matches!(written, Some(Ok(()))))
}

fn on_standard_error(terminal: &File) -> bool {
    // SAFETY: `terminal` is an open descriptor, and `dup2` repoints descriptor 2 of the calling process alone.
    unsafe { libc::dup2(terminal.as_raw_fd(), 2) == 2 }
}

fn written_by_the_park(terminal: File) -> i32 {
    use crate::storage::device::connect::{HELD, hold};
    if !on_standard_error(&terminal) {
        return PREMISE_FAILED;
    }
    // SAFETY: `_exit` takes its status by value and ends the calling process.
    HELD.set(Some(Box::new(|_| unsafe { libc::_exit(0) })));
    hold(LINE.trim_end())
}

fn written_by_the_echo(terminal: File) -> i32 {
    if !on_standard_error(&terminal) {
        return PREMISE_FAILED;
    }
    super::env::echo(LINE);
    0
}

type BackgroundWriter = fn(File) -> i32;

fn written_from_a_background_group(write: BackgroundWriter, shown: &str) -> i32 {
    crate::exact_child::child_only();
    let mut name = [0 as libc::c_char; 64];
    // SAFETY: `name` is writable for the length `ptsname_r` is given and holds a NUL-terminated path where the
    // call returns 0, `modes` is a writable `termios`, and each descriptor is one the calls above it opened.
    let (master, terminal) = unsafe {
        let master = libc::posix_openpt(libc::O_RDWR | libc::O_NOCTTY);
        let led = libc::setsid() != -1
            && libc::signal(libc::SIGHUP, libc::SIG_IGN) != libc::SIG_ERR
            && master >= 0
            && libc::grantpt(master) == 0
            && libc::unlockpt(master) == 0
            && libc::ptsname_r(master, name.as_mut_ptr(), name.len()) == 0
            && libc::fcntl(master, libc::F_SETFL, libc::O_NONBLOCK) == 0;
        let terminal = if led {
            libc::open(name.as_ptr(), libc::O_RDWR)
        } else {
            -1
        };
        let mut modes = std::mem::zeroed::<libc::termios>();
        let stops = terminal >= 0 && libc::tcgetattr(terminal, &mut modes) == 0 && {
            modes.c_lflag |= libc::TOSTOP;
            libc::tcsetattr(terminal, libc::TCSANOW, &modes) == 0
        };
        if !stops || libc::tcgetpgrp(terminal) != libc::getpgrp() {
            return PREMISE_FAILED;
        }
        (File::from_raw_fd(master), File::from_raw_fd(terminal))
    };
    // SAFETY: the child calls `write` only if `armed` and passes either branch's status to `_exit`.
    let writer = unsafe { libc::fork() };
    if writer == 0 {
        // SAFETY: `sigemptyset` initializes `set` ahead of `sigaddset` and `pthread_sigmask`, which read it, and a
        // null old mask is valid.
        let armed = unsafe {
            let mut set = std::mem::zeroed::<libc::sigset_t>();
            libc::setpgid(0, 0) == 0
                && libc::sigemptyset(&mut set) == 0
                && libc::sigaddset(&mut set, libc::SIGTTOU) == 0
                && libc::signal(libc::SIGTTOU, libc::SIG_DFL) != libc::SIG_ERR
                && libc::pthread_sigmask(libc::SIG_UNBLOCK, &set, std::ptr::null_mut()) == 0
        };
        let status = if armed {
            write(terminal)
        } else {
            PREMISE_FAILED
        };
        // SAFETY: `_exit` takes its status by value and ends the calling process.
        unsafe { libc::_exit(status) }
    }
    if writer < 0 {
        return PREMISE_FAILED;
    }
    let until = Instant::now() + SHOWN;
    let mut status = 0;
    loop {
        // SAFETY: `status` is a writable `c_int`, and `writer` is this process's unreaped child.
        let waited = unsafe { libc::waitpid(writer, &mut status, libc::WUNTRACED | libc::WNOHANG) };
        let stopped = waited == writer && libc::WIFSTOPPED(status);
        if waited == writer && !stopped {
            break;
        }
        if waited == 0 && Instant::now() < until {
            std::thread::sleep(Duration::from_millis(5));
            continue;
        }
        if waited >= 0 {
            // SAFETY: `writer` is positive and names this process's unreaped child.
            unsafe {
                libc::kill(writer, libc::SIGKILL);
                libc::waitpid(writer, &mut status, 0);
            }
        }
        return if stopped {
            WRITER_STOPPED
        } else {
            WRITER_OVERDUE
        };
    }
    if !libc::WIFEXITED(status) || libc::WEXITSTATUS(status) != 0 {
        return WRITER_FAILED;
    }
    let (mut master, until, mut seen) = (master, Instant::now() + SHOWN, Vec::new());
    loop {
        let mut part = [0; 4096];
        if let Ok(taken) = std::io::Read::read(&mut master, &mut part) {
            seen.extend_from_slice(&part[..taken]);
        }
        if String::from_utf8_lossy(&seen).replace("\r\n", "\n") == shown {
            return 0;
        }
        if Instant::now() >= until {
            return LINE_UNSHOWN;
        }
        std::thread::sleep(Duration::from_millis(5));
    }
}

#[test]
fn a_line_to_a_terminal_that_stops_background_writers_goes_out_and_stops_no_writer() {
    crate::exact_child::run(TERMINAL, DEADLINE, || {
        let notice = format!(
            "kestrike: {}; custody stays held until the host is contained\n\
             kestrike: SIGKILL, another fatal signal or a unit's stop timeout ends this custody, and none of \
             them proves the device contained\n",
            LINE.trim_end()
        );
        let rows: [(&str, BackgroundWriter, &str, i32); 4] = [
            ("a plain write", plainly_written, LINE, WRITER_STOPPED),
            ("the lines' helper", written_by_the_helper, LINE, 0),
            ("the park's notice", written_by_the_park, &notice, 0),
            ("the native log's echo", written_by_the_echo, LINE, 0),
        ];
        for (writer, write, shown, ends) in rows {
            let until = Instant::now() + 3 * SHOWN;
            let led = || written_from_a_background_group(write, shown);
            let ended = crate::bind::configfs_pin_tests::in_a_copy_by(until, led);
            assert_eq!(
                ended, ends,
                "{writer}: status 21 is a writer that SIGTTOU stopped, 22 a failed premise of the terminal, of \
                 the group or of the signal, 23 a writer past its bound, 24 a writer that ended otherwise than \
                 at 0, 25 a terminal that shows other bytes than the writer's line"
            );
        }
    });
}

/// Whether `reached` became true inside [`DEADLINE`], asked once a
/// millisecond.
pub(crate) fn reaches(mut reached: impl FnMut() -> bool) -> bool {
    let began = Instant::now();
    while !reached() {
        if began.elapsed() >= DEADLINE {
            return false;
        }
        std::thread::sleep(Duration::from_millis(1));
    }
    true
}

/// The signals a write can be answered with, which a lines' helper and a
/// start's polling thread block on themselves.
pub(crate) const WRITE_SIGNALS: [libc::c_int; 3] = [libc::SIGXFSZ, libc::SIGPIPE, libc::SIGTTOU];

/// Which of [`WRITE_SIGNALS`] the calling thread's mask blocks, in their
/// order.
pub(crate) fn write_signals_masked() -> [bool; 3] {
    let mut mask = std::mem::MaybeUninit::<libc::sigset_t>::zeroed();
    // SAFETY: with a null new set `pthread_sigmask` only reads the calling thread's mask into `mask`, which is writable storage for one `sigset_t`, and `sigismember` reads that storage behind the read.
    unsafe {
        let read = libc::pthread_sigmask(libc::SIG_BLOCK, std::ptr::null(), mask.as_mut_ptr());
        assert_eq!(read, 0, "the thread's mask reads");
        WRITE_SIGNALS.map(|signal| libc::sigismember(mask.as_ptr(), signal) == 1)
    }
}

/// What a masked stream took: the bytes of each write, with which of
/// [`WRITE_SIGNALS`] the writing thread's mask blocked inside that write.
type Masks = Arc<Mutex<Vec<(Vec<u8>, [bool; 3])>>>;

/// A stream that keeps what it is written and reads, inside each write,
/// the mask of the thread that makes it.
struct Masked(Masks);

impl std::io::Write for Masked {
    fn write(&mut self, bytes: &[u8]) -> std::io::Result<usize> {
        let write = (bytes.to_vec(), write_signals_masked());
        self.0.lock().unwrap().push(write);
        Ok(bytes.len())
    }

    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

/// In a process of its own, a served start whose starter has SIGXFSZ,
/// SIGPIPE and SIGTTOU unblocked makes each write of a line with all
/// three blocked on the writing thread: the ready line, on its helper,
/// and the end line, on the helper of the last lines. Each stream reads
/// the mask inside its `write`, and the starter reads its own mask behind
/// the start: the three are as open on it as they were.
///
/// The case rejects a helper that keeps the mask it was started with,
/// which is its starter's: its write of a line is then answered with a
/// signal whose default action stops or ends the process. It rejects a
/// start that blocks the three on its starter for its helpers to inherit
/// as well: a host's own thread would keep them blocked behind the start.
#[cfg_attr(
    miri,
    ignore = "the packet layout comes from a native size computation"
)]
#[test]
fn a_served_start_writes_each_line_with_the_write_signals_blocked() {
    crate::exact_child::run(MASKED, DEADLINE, || {
        let state = scratch("masked");
        let (manager, socket) = manager(&state);
        for signal in WRITE_SIGNALS {
            let open = crate::net::serving::only(signal);
            // SAFETY: `open` is an initialized set and a null old mask is valid.
            let opened =
                unsafe { libc::pthread_sigmask(libc::SIG_UNBLOCK, &open, std::ptr::null_mut()) };
            assert_eq!(opened, 0, "signal {signal} is open on the starter");
        }
        let unblocked = write_signals_masked();
        assert_eq!(unblocked, [false; 3], "the premise: the starter's mask");
        let stop = std::thread::spawn(move || {
            let mut datagram = [0; 64];
            let read = manager.recv(&mut datagram).expect("the unit reports ready");
            assert_eq!(&datagram[..read], b"READY=1");
            stop_the_unit();
        });
        let taken = Masks::default();
        let stream = || -> Stream { Box::new(Masked(Arc::clone(&taken))) };
        let (out, err) = (stream(), stream());
        let swept = Box::new(std::io::sink());
        let read = scripted(&served_counts());
        let status = serve_over(&state, read, Some(&socket), Streams { out, err, swept });
        let behind = write_signals_masked();
        assert_eq!(behind, [false; 3], "the starter's mask behind the start");
        stop.join().expect("the manager's thread saw ready");
        assert_eq!(status, 0);
        let taken = taken.lock().unwrap();
        let line = |(bytes, masked): &(Vec<u8>, [bool; 3])| {
            let word = bytes.split(|byte| *byte == b' ').next();
            (
                String::from_utf8_lossy(word.unwrap_or_default()).into_owned(),
                *masked,
            )
        };
        let lines: Vec<(String, [bool; 3])> = taken.iter().map(line).collect();
        let blocked = [
            ("READY".to_owned(), [true; 3]),
            ("END".to_owned(), [true; 3]),
        ];
        assert_eq!(lines, blocked, "each line's word and its writer's mask");
        let _ = std::fs::remove_dir_all(&state);
    });
}

/// A line whose helper cannot block the write signals is not written and
/// counts as one that did not go out: `printed` answers `TimedOut`, the
/// stream took no byte and does not come back. The seam `UNBLOCKED`
/// refuses the block for the first call's helper alone, so the second
/// call is the control: its helper blocks the three, writes the line
/// whole with them blocked and gives the stream back.
///
/// The case rejects a helper that writes whatever its mask is.
#[test]
fn a_line_whose_helper_cannot_block_the_write_signals_is_not_written() {
    let taken = Masks::default();
    let stream = || -> Option<Stream> { Some(Box::new(Masked(Arc::clone(&taken)))) };
    let line = || "READY\n".to_owned();
    let mut slot = stream();
    UNBLOCKED.set(true);
    let unwritten = printed(&mut slot, line(), DEADLINE).map_err(|error| error.kind());
    assert_eq!(unwritten, Err(std::io::ErrorKind::TimedOut));
    assert!(slot.is_none(), "the stream does not come back");
    assert_eq!(*taken.lock().unwrap(), [], "nothing is written");
    let mut slot = stream();
    let written = printed(&mut slot, line(), DEADLINE).map_err(|error| error.kind());
    assert_eq!(
        written,
        Ok(()),
        "the control: a helper that blocks the three"
    );
    assert!(slot.is_some(), "the control's stream comes back");
    let whole = [(line().into_bytes(), [true; 3])];
    assert_eq!(*taken.lock().unwrap(), whole, "the control's line");
}

/// What the two steps of a handoff's case share.
#[derive(Default)]
struct Order {
    /// The kernel's ID of the helper's thread, and 0 until its write ran.
    helper: AtomicI32,
    /// The thread that ran the stream's write.
    writer: Mutex<Option<std::thread::ThreadId>>,
    /// Whether the helper came to its send inside the bound.
    sending: AtomicBool,
    /// Whether the starter's wait has ended.
    waited: AtomicBool,
}

/// A stream that takes every byte and tells, where it is dropped, which
/// thread dropped it. With an `order`, its write sets its helper's step
/// of the handoff: the helper says that it came to its send and holds
/// that send until the starter's wait has ended. It stays runnable while
/// it holds, so its thread reads as sleeping only inside its send.
struct Handed {
    order: Option<Arc<Order>>,
    dropped: mpsc::Sender<std::thread::ThreadId>,
}

impl std::io::Write for Handed {
    fn write(&mut self, bytes: &[u8]) -> std::io::Result<usize> {
        let Some(order) = self.order.clone() else {
            return Ok(bytes.len());
        };
        *order.writer.lock().unwrap() = Some(std::thread::current().id());
        // SAFETY: `gettid` takes no argument.
        let helper = unsafe { libc::gettid() };
        order.helper.store(helper, Ordering::SeqCst);
        HANDOFF.set(Some(Box::new(move || {
            order.sending.store(true, Ordering::SeqCst);
            let began = Instant::now();
            while !order.waited.load(Ordering::SeqCst) && began.elapsed() < DEADLINE {
                std::thread::yield_now();
            }
        })));
        Ok(bytes.len())
    }

    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

impl Drop for Handed {
    fn drop(&mut self) {
        // The case has gone on where it failed: its end of the channel is closed then.
        let _ = self.dropped.send(std::thread::current().id());
    }
}

/// The state of this process's thread `thread` as `/proc` shows it: the
/// letter behind the thread's name in its `stat`, and `None` for a thread
/// that has exited.
fn thread_state(thread: i32) -> Option<char> {
    let stat = std::fs::read_to_string(format!("/proc/self/task/{thread}/stat")).ok()?;
    let state = stat.rsplit_once(") ")?.1.chars().next()?;
    (!matches!(state, 'Z' | 'X')).then_some(state)
}

/// The starter's step of a handoff's case: it says that its wait has
/// ended, which lets the helper go on to its send, and returns, which
/// drops the starter's end of the channel, only once that send has come:
/// the helper's thread sleeps inside a send that waits for its taker, or
/// has exited behind a send that returned. A helper that came to its
/// send past the bound sends nothing and exits as well.
fn waited(order: &Arc<Order>) -> Box<dyn FnOnce()> {
    let order = Arc::clone(order);
    Box::new(move || {
        order.waited.store(true, Ordering::SeqCst);
        let sent = reaches(|| {
            let helper = order.helper.load(Ordering::SeqCst);
            let sending = order.sending.load(Ordering::SeqCst);
            helper != 0 && thread_state(helper).is_none_or(|state| sending && state == 'S')
        });
        assert!(sent, "the helper neither stands in its send nor has exited");
    })
}

/// A stream whose result the helper sends behind the end of the starter's
/// wait and ahead of the drop of the starter's end of the channel is
/// dropped by the helper, the thread that wrote it, and not by the
/// starter, which waits on a stream inside its bound alone.
///
/// The two steps of the seam `HANDOFF` hold the order. The helper comes
/// to its send inside the bound and holds there until the starter says
/// that its wait has ended; the starter then keeps its end of the channel
/// until the helper's thread sleeps inside its send or has exited
/// ([`waited`]). Where a helper came to its send past its bound, it sent
/// nothing, and the case tries again with twice the bound.
///
/// The case rejects a channel with a buffered place: the send then
/// returns with no taker, the helper exits, and the starter drops the
/// stream with its end of the channel.
#[test]
fn a_stream_whose_result_is_sent_behind_the_wait_s_end_is_dropped_by_its_helper() {
    let starter = std::thread::current().id();
    let mut bound = Duration::from_millis(50);
    let (writer, dropper) = loop {
        let order = Arc::new(Order::default());
        let (dropped, drops) = mpsc::channel();
        let handed = Handed {
            order: Some(Arc::clone(&order)),
            dropped,
        };
        let mut slot: Option<Stream> = Some(Box::new(handed));
        HANDOFF.set(Some(waited(&order)));
        let untaken = printed(&mut slot, "READY\n".to_owned(), bound).map_err(|error| error.kind());
        assert_eq!(untaken, Err(std::io::ErrorKind::TimedOut));
        assert!(slot.is_none(), "the stream does not come back");
        let dropper = drops.recv_timeout(DEADLINE).expect("the stream's drop");
        if order.sending.load(Ordering::SeqCst) {
            break (*order.writer.lock().unwrap(), dropper);
        }
        bound *= 2;
        assert!(bound < DEADLINE, "no helper came to its send in time");
    };
    assert_ne!(dropper, starter, "the starter dropped the stream");
    assert_eq!(Some(dropper), writer, "the helper that wrote it drops it");
}

/// The control of the handoff: a stream whose write and flush returned
/// and whose result the starter's wait took inside the bound is back with
/// the starter, undropped, and the starter drops it.
#[test]
fn a_stream_whose_result_the_starter_took_inside_the_bound_is_the_starter_s_to_drop() {
    let (dropped, drops) = mpsc::channel();
    let handed = Handed {
        order: None,
        dropped,
    };
    let mut slot: Option<Stream> = Some(Box::new(handed));
    let taken = printed(&mut slot, "READY\n".to_owned(), DEADLINE).map_err(|error| error.kind());
    assert_eq!(taken, Ok(()));
    assert!(slot.is_some(), "the stream is back with the starter");
    let undropped = Err(mpsc::TryRecvError::Empty);
    assert_eq!(drops.try_recv(), undropped, "no thread dropped it");
    drop(slot);
    let starter = std::thread::current().id();
    assert_eq!(drops.try_recv(), Ok(starter), "the starter drops it");
}

/// A stream whose write says that it began and then returns only on its
/// case's word or once the case has dropped the word's sender, as a case
/// that failed does. The write has no clock of its own: a call that
/// waited for it stays with it, and the case then ends at the deadline of
/// its process.
struct Held {
    began: mpsc::Sender<()>,
    release: mpsc::Receiver<()>,
    returned: Arc<AtomicBool>,
}

impl std::io::Write for Held {
    fn write(&mut self, bytes: &[u8]) -> std::io::Result<usize> {
        // A case that failed has dropped its ends: the write then returns at once.
        let _ = self.began.send(());
        let _ = self.release.recv();
        self.returned.store(true, Ordering::SeqCst);
        Ok(bytes.len())
    }

    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

/// In a process of its own, whose list of helpers' handles holds this
/// case's helpers alone: the handle of a lines' helper stands in the list
/// behind the call that started it, for a helper whose job has returned
/// and for one that still stands inside its write. No call joins a helper
/// inside its write: the call that started it returns at its bound and a
/// later call returns as well, each while the write stands. Once the
/// write has returned, a join takes both handles the list still holds.
///
/// The case rejects a handle dropped where its thread starts, which
/// detaches a thread that may be exiting, and a call that joins every
/// handle it holds.
#[test]
fn a_lines_helper_s_handle_is_kept_from_its_start_and_no_call_joins_a_helper_inside_its_write() {
    crate::exact_child::run(KEPT_HELPERS, DEADLINE, || {
        let line = || "READY\n".to_owned();
        let taking = || -> Option<Stream> { Some(Box::new(Masked(Masks::default()))) };
        assert_eq!(HELPERS.keep([]), 0, "the premise: the list is empty");
        let mut slot = taking();
        printed(&mut slot, line(), DEADLINE).expect("the line goes out");
        assert_eq!(HELPERS.keep([]), 1, "a helper whose job has returned");
        assert!(reaches(|| HELPERS.unfinished() == 0), "that helper ends");
        let (began, entered) = mpsc::channel();
        let (word, release) = mpsc::channel();
        let returned = Arc::new(AtomicBool::new(false));
        let held = Held {
            began,
            release,
            returned: Arc::clone(&returned),
        };
        let mut slot: Option<Stream> = Some(Box::new(held));
        let late =
            printed(&mut slot, line(), Duration::from_millis(50)).map_err(|error| error.kind());
        assert_eq!(late, Err(std::io::ErrorKind::TimedOut));
        let inside = entered.recv_timeout(DEADLINE);
        assert_eq!(inside, Ok(()), "the helper stands inside its write");
        let mut slot = taking();
        printed(&mut slot, line(), DEADLINE).expect("a later line goes out");
        assert!(
            !returned.load(Ordering::SeqCst),
            "both calls returned while the write stood"
        );
        // The first helper had ended, so the second call joined it; the list holds the second and the third.
        assert_eq!(HELPERS.keep([]), 2, "the helper inside its write is kept");
        assert!(HELPERS.unfinished() >= 1, "and it has not finished");
        drop(word);
        assert!(reaches(|| HELPERS.unfinished() == 0), "both helpers end");
        let mut joined = 0;
        HELPERS.join_finished(|outcome| {
            joined += 1;
            kept_threads::forget_payload(outcome);
        });
        assert_eq!(joined, 2, "a join takes each finished helper's handle");
        assert_eq!(HELPERS.keep([]), 0, "the list is empty behind the join");
    });
}

/// A served start whose ready goes unreported while its error stream is a
/// pipe with no room that nothing reads: the start ends with the failed
/// verdict, its end record is published though the line that says why
/// cannot go out, and it comes back with the pipe as full as it was.
/// `unpublished` plants a directory under the ready record's name, which
/// refuses the record; otherwise the notify socket is one nothing is bound
/// to. The end line waits behind the error stream's lines, so the output
/// stream holds the ready line of a published ready and nothing else.
/// The elapsed-time bounds assume one stalled-stream wait.
fn ends_over_a_stalled_error_stream(name: &str, unpublished: bool) {
    let state = scratch(name);
    if unpublished {
        std::fs::create_dir(state.join("ready")).unwrap();
    }
    let absent = state.join("no-socket");
    let notify = absent.to_str().filter(|_| !unpublished);
    let (err, probe) = stalled();
    let (out, printed) = Kept::over(&state);
    let counts = served_counts();
    let read = scripted(&counts);
    let err: Stream = Box::new(err);
    let swept = Box::new(std::io::sink());
    let began = Instant::now();
    let status = serve_over(&state, read, notify, Streams { out, err, swept });
    let waited = began.elapsed();
    assert_eq!(status, 1);
    let unread = counts.lock().unwrap().len();
    assert_eq!(unread, 0, "the release ran to the third count");
    assert_eq!(ended(&state), ["false", "none", "false"]);
    let printed = lines_of(&printed);
    assert_eq!(printed.len(), usize::from(!unpublished), "{printed:?}");
    assert!(printed.iter().all(|(line, _)| line.starts_with("READY ")));
    assert!(full(&probe), "the error stream took no byte of a line");
    let _ = std::fs::remove_dir_all(&state);
    held_to_the_stream_wait(waited);
}

/// In a process of its own, a served start that cannot tell the service
/// manager, with an error stream that takes no byte, publishes its end
/// record with the failed verdict, ends at 1 and lets the process exit
/// while that stream stays full.
#[cfg_attr(
    miri,
    ignore = "the packet layout comes from a native size computation"
)]
#[test]
fn an_untold_start_ends_and_exits_while_its_error_stream_takes_no_line() {
    crate::exact_child::run(UNSAID, DEADLINE, || {
        ends_over_a_stalled_error_stream("unsaid-stalled", false);
    });
}

/// In a process of its own, the same holds for a served start that cannot
/// publish its ready record.
#[cfg_attr(
    miri,
    ignore = "the packet layout comes from a native size computation"
)]
#[test]
fn an_unpublished_ready_ends_and_exits_while_the_error_stream_takes_no_line() {
    crate::exact_child::run(UNPUBLISHED, DEADLINE, || {
        ends_over_a_stalled_error_stream("unpublished-stalled", true);
    });
}

/// In a process of its own, a served start whose ready line went out and
/// whose output stream then fills, a pipe nothing reads, ends as a start
/// over a stream that is read does: behind the stop it releases, publishes
/// an end record that reads `ok`, and ends at 0, though its end line
/// cannot go out. The manager's datagram comes behind the whole ready
/// line; the case's thread then fills the pipe and sends the stop.
#[cfg_attr(
    miri,
    ignore = "the packet layout comes from a native size computation"
)]
#[test]
fn a_served_start_ends_at_zero_though_its_stream_takes_no_end_line() {
    crate::exact_child::run(UNENDED, DEADLINE, || {
        let state = scratch("unended");
        let (manager, socket) = manager(&state);
        let (reader, out) = pipe();
        std::mem::forget(reader);
        let filler = out.try_clone().expect("a second handle");
        let stop = std::thread::spawn(move || {
            let mut datagram = [0; 64];
            let read = manager.recv(&mut datagram).expect("the unit reports ready");
            assert_eq!(&datagram[..read], b"READY=1");
            fill(&filler);
            stop_the_unit();
            filler
        });
        let counts = served_counts();
        let read = scripted(&counts);
        let (err, said) = Kept::over(&state);
        let out: Stream = Box::new(out);
        let swept = Box::new(std::io::sink());
        let status = serve_over(&state, read, Some(&socket), Streams { out, err, swept });
        let probe = stop.join().expect("the manager's thread saw ready");
        assert_eq!(status, 0);
        let unread = counts.lock().unwrap().len();
        assert_eq!(unread, 0, "the release ran to the third count");
        assert_eq!(ended(&state), ["true", "none", "true"]);
        assert_eq!(
            lines_of(&said),
            [],
            "a start that met its rule says nothing"
        );
        assert!(full(&probe), "the stream took no byte of the end line");
        let _ = std::fs::remove_dir_all(&state);
    });
}

/// In a process of its own, the control of the stalled streams' cases: a
/// served start whose output stream is a pipe that is read prints its
/// ready line, tells the service manager, waits for the stop, prints its
/// end line, closes the stream and ends at 0.
#[cfg_attr(
    miri,
    ignore = "the packet layout comes from a native size computation"
)]
#[test]
fn a_served_start_over_a_pipe_that_is_read_prints_both_lines_and_ends_at_zero() {
    crate::exact_child::run(DRAINED, DEADLINE, || {
        let state = scratch("drained");
        let (manager, socket) = manager(&state);
        let (reader, out) = pipe();
        let (line, lines) = mpsc::channel();
        let drain = std::thread::spawn(move || {
            let lines = std::io::BufReader::new(reader).lines();
            lines.for_each(|read| line.send(read.expect("a line")).expect("the case reads"));
        });
        let stop = std::thread::spawn(move || {
            let mut datagram = [0; 64];
            let read = manager.recv(&mut datagram).expect("the unit reports ready");
            assert_eq!(&datagram[..read], b"READY=1");
            stop_the_unit();
        });
        let counts = served_counts();
        let read = scripted(&counts);
        let (err, said) = Kept::over(&state);
        let out: Stream = Box::new(out);
        let swept = Box::new(std::io::sink());
        let status = serve_over(&state, read, Some(&socket), Streams { out, err, swept });
        stop.join().expect("the manager's thread saw ready");
        assert_eq!(status, 0);
        assert_eq!(ended(&state), ["true", "none", "true"]);
        assert_eq!(
            lines_of(&said),
            [],
            "a start that met its rule says nothing"
        );
        // The start's handle closes behind its end line, so the pipe ends there and the reader's thread with it.
        drain.join().expect("the pipe ended behind the last line");
        let printed: Vec<String> = lines.try_iter().collect();
        assert_eq!(printed.len(), 2, "{printed:?}");
        let ready = format!("READY format=1 word=serve run={RUN} first=");
        assert!(printed[0].starts_with(&ready), "{printed:?}");
        let end = format!("END format=1 word=serve run={RUN} ready=true failed=none held=none");
        assert!(printed[1].starts_with(&end), "{printed:?}");
        assert!(printed[1].ends_with(" ok=true"), "{printed:?}");
        let _ = std::fs::remove_dir_all(&state);
    });
}

/// In a process of its own, a start whose environment stage kept its
/// native log for it writes that log on the error stream behind its end
/// record's publication, line by line and ahead of its own lines, and
/// writes none of it before: here a `start-fail`, which also says which
/// stage refused. The case reads nothing of the output stream, which
/// raises no signal at the end line ([`fails_over`]).
#[cfg_attr(
    miri,
    ignore = "the packet layout comes from a native size computation"
)]
#[test]
fn the_environment_s_native_log_goes_out_behind_the_end_record() {
    crate::exact_child::run(LOGGED, DEADLINE, || {
        let state = scratch("logged");
        let probe = ["EAL: probe line one", "EAL: probe line two"];
        let prepare = |process: &Process| {
            let log = "EAL: probe line one\nEAL: probe line two\n";
            process.script.probe.set(Some(log));
            Hooks::default()
        };
        let (err, said) = Kept::over(&state);
        let (swept, reported) = Kept::over(&state);
        let lines = vec!["the state directory: a line of its sweep".to_owned()];
        let status = fails_behind_a_sweep(&state, prepare, err, (lines, swept));
        assert_eq!(status, 0, "a start that failed at its stations and freed");
        let swept = "kestrike-client: the state directory: a line of its sweep";
        assert_eq!(
            lines_of(&reported),
            [(swept.to_owned(), false)],
            "the sweep's line goes out on its own stream ahead of the stages, with no end record standing"
        );
        let said = lines_of(&said);
        assert_eq!(said.len(), 3, "{said:?}");
        for (line, logged) in said.iter().zip(probe) {
            assert_eq!(*line, (logged.to_owned(), true), "{said:?}");
        }
        let (failed, stood) = &said[2];
        assert!(failed.contains("the start failed: ") && *stood, "{said:?}");
        let _ = std::fs::remove_dir_all(&state);
    });
}

#[cfg_attr(
    miri,
    ignore = "the packet layout comes from a native size computation"
)]
#[test]
fn an_admitted_start_runs_its_stages_while_the_stream_of_its_sweep_s_lines_takes_no_byte() {
    crate::exact_child::run(SWEPT, DEADLINE, || {
        let client = Client::new("serve", false);
        let (mapped, keys) = (
            client.bound.join("mappings"),
            client.root.join("principal.key"),
        );
        mappings(false).write(&mapped).unwrap();
        staged_record(&client.state.join("ready.tmp"), b"");
        let changed = [
            ("--mappings", mapped.to_str().unwrap()),
            ("--key-file", keys.to_str().unwrap()),
        ];
        let (kind, start) = start_with("start-fail", &client.state, UNROUTED, &changed);
        let mut lines = Vec::new();
        let admitted =
            super::hosted::admitted_on(&Host::system(), &start, Duration::ZERO, &mut lines);
        let (locks, mappings, run) = admitted.expect("the start is admitted");
        assert_eq!(lines.len(), 1, "the premise: a sweep's line: {lines:?}");
        let locked = Locked {
            kind,
            words: &start,
            credential: &credential(),
            run: run.trim(),
            mappings: &mappings,
            locks,
            swept: lines,
        };
        let read = reader(scripted(&served_counts()));
        let (swept, probe) = stalled();
        let ((out, _), (err, said)) = (Kept::over(&client.state), Kept::over(&client.state));
        let swept: Stream = Box::new(swept);
        let streams = Streams { out, err, swept };
        let status = hosted_guarded(locked, |_| Hooks::default(), &read, None, streams);
        let said = lines_of(&said);
        assert_eq!(status, 0, "the start ran its stages and freed: {said:?}");
        assert!(client.state.join("end").exists(), "the end record stands");
        assert!(full(&probe), "the sweep's stream took no byte of a line");
        let failed = |(line, stood): &(String, bool)| line.contains("the start failed: ") && *stood;
        assert!(
            said.iter().any(failed),
            "the stages' line goes out: {said:?}"
        );
    });
}

#[test]
fn a_refused_start_gives_both_locks_back_ahead_of_the_lines_of_its_sweeps() {
    // A child another case forks while a lock's file is open here would hold the lock until it executes.
    let _live = Live::enter();
    let user = std::fs::metadata("/proc/thread-self").unwrap().uid();
    let client = Client::new("serve", false);
    staged_record(&client.state.join("authority.tmp"), b"");
    let heard = Rc::new(std::cell::RefCell::new(Vec::new()));
    let listener = Rc::clone(&heard);
    let directories = [client.bound.clone(), client.state.clone()];
    super::hosted::HEARD.set(Some(Box::new(move |line: &str| {
        let free = directories.each_ref().map(|directory| {
            let taken = OwnerLock::acquire(directory).map(drop);
            taken.map_err(|error| error.kind())
        });
        listener.borrow_mut().push((line.to_owned(), free));
    })));
    let counts = reader(|| -> Option<Free> {
        panic!("a start that ends ahead of its first count reads none")
    });
    let ((out, _), (err, _)) = (Kept::over(&client.state), Kept::over(&client.state));
    let swept = Box::new(std::io::sink());
    let streams = (
        Streams { out, err, swept },
        Box::new(std::io::sink()) as Stream,
    );
    let status = native(
        client.kind,
        &client.start,
        Duration::ZERO,
        None,
        &counts,
        streams,
    );
    super::hosted::HEARD.set(None);
    let heard = heard.borrow().clone();
    assert_eq!(status, 1, "the start ends at its mappings: {heard:?}");
    let removed = format!(
        "the state directory: removed the staging entry \"authority.tmp\" in {}: a file of user {user} with one \
         name, empty",
        client.state.display()
    );
    assert_eq!(
        heard.first(),
        Some(&(removed, [Ok(()), Ok(())])),
        "the first line, with whether each directory's lock was free where it was written: {heard:?}"
    );
    assert_eq!(heard.len(), 2, "the sweep's line and the refusal's");
}

/// The stages a start over the process's native calls hands to its guard
/// keep the environment's native log: `native_stages` makes the value
/// `native` passes on, and it reads as the kept form, where the plain
/// form, whose environment stage writes the log to the error stream under
/// the start's locks, does not. A take of the kept log leaves the stages
/// in that form: the log comes out of their slot, and the slot stays.
///
/// The case rejects stages that give their slot away with the log, whose
/// next environment stage would write to the error stream.
#[test]
fn the_stages_a_native_start_hands_its_guard_keep_the_environment_s_native_log() {
    let mut stages = native_stages();
    assert!(
        stages.keeps_log(),
        "a hosted start's native stages keep the environment's native log"
    );
    assert!(
        !Native::default().keeps_log(),
        "the premise: the plain form keeps no log"
    );
    stages.kept_log().keep("EAL: probe line one\n".to_owned());
    let taken = Stages::<LinuxPlatform>::native_log(&mut stages);
    let kept = Some("EAL: probe line one\n");
    assert_eq!(taken.as_deref(), kept, "the premise: the log was taken");
    assert!(
        stages.keeps_log(),
        "the stages keep the log behind its take"
    );
    let again = Stages::<LinuxPlatform>::native_log(&mut stages);
    assert_eq!(again, None, "the log goes out once");
}

/// The program's start places its polling thread as the library's start
/// does. On a thread allowed a CPU on each side of a limit, the bench of a
/// start over the native stages binds the thread to the one below the
/// limit ahead of its stages, so the core those stages then read for the
/// environment is one the environment can name. On a thread allowed no CPU
/// below the limit the bench holds the placement's refusal, at the
/// thread's stage with an unreadable core's cause, and the thread keeps
/// its CPUs. The limit is the case's own, the higher of two CPUs the
/// kernel allows its thread, so the case needs no host of more CPUs than
/// the environment's limit.
///
/// The case rejects a bench that places no thread, which hands the
/// environment whatever CPU the scheduler put the polling thread on, and
/// one that drops the placement's refusal.
#[test]
fn the_program_s_native_bench_binds_its_thread_below_the_limit_ahead_of_the_core_s_read() {
    // The bindings are a thread's own and end with it.
    let ran = std::thread::spawn(|| {
        let now = || -> Vec<usize> {
            let allowed = CpuSet::current().expect("this thread's affinity reads");
            allowed.cpus().collect()
        };
        let allowed = now();
        let (Some(&low), Some(&high)) = (allowed.first(), allowed.last()) else {
            panic!("a thread is allowed a CPU");
        };
        if low == high {
            return crate::bind::fixture::not_run("the case needs two CPUs its thread is allowed");
        }
        let bind = |cpus: &[usize]| {
            let set = CpuSet::from_cpus(cpus).expect("CPUs the kernel named");
            set.apply_current().expect("the thread's own allowed CPUs");
        };
        let limit = u32::try_from(high).expect("a CPU number");

        bind(&[low, high]);
        let unread = || Box::new(std::io::sink()) as Stream;
        let mut bench = super::hosted::native_bench(limit, unread());
        assert_eq!(bench.placed, Ok(()), "a CPU below the limit is allowed");
        assert_eq!(now(), [low], "bound to its one allowed CPU below the limit");
        let core = Stages::<LinuxPlatform>::core(&mut bench.stages);
        let read = core.map(|core| core as usize);
        assert_eq!(read, Some(low), "the core the native stages read");

        bind(&[high]);
        let Err(StartError::Stage(refusal)) = super::hosted::native_bench(limit, unread()).placed
        else {
            panic!("a thread with no allowed CPU below the limit is refused at a stage");
        };
        let core = Failure::Dataplane(super::bringup::StartError::Core);
        assert_eq!(
            (refusal.stage, refusal.cause),
            (super::hosted::Stage::Thread, core)
        );
        assert_eq!(now(), [high], "a refused thread keeps its CPUs");
    });
    if let Err(panic) = ran.join() {
        std::panic::resume_unwind(panic);
    }
}

/// A start over the scripted stages opens no session on an owner: its rig
/// lends the client's driver the silent transport. Over a served start's life, from
/// its ready step to its end record, the driver offers its opening and the
/// silent transport takes none of it and hands in none, and the port's own
/// transport sends and receives no datagram. The ready step waits for two
/// turns of the polling thread, so the driver has had its turns when the
/// start is stopped.
#[cfg_attr(
    miri,
    ignore = "the packet layout comes from a native size computation"
)]
#[test]
fn a_served_start_sends_and_receives_nothing_from_ready_to_its_end_record() {
    let state = scratch("silent");
    let (kind, start) = start_of("serve", &state, ROUTED);
    let turns = Arc::new(AtomicU64::new(0));
    let crossed = Arc::new(Mutex::new(None));
    let prepare = {
        let (turns, crossed) = (Arc::clone(&turns), Arc::clone(&crossed));
        move |_: &Process| Hooks {
            between: Box::new(move |_| {
                turns.fetch_add(1, Ordering::SeqCst);
            }),
            crossed: Box::new(move |port, silent| {
                *crossed.lock().unwrap() = Some((port, silent));
            }),
            supervisor: None,
        }
    };
    let given = Given {
        kind,
        words: &start,
        credential: &credential(),
        run: RUN,
        state: &held(&state),
        mappings: &mappings(false),
    };
    let read = reader(scripted(&served_counts()));
    let (_bound, lock) = Bound::locked();
    let ran = hosted_started(given, lock, prepare, &read, |_, _| {
        let began = Instant::now();
        while turns.load(Ordering::SeqCst) < 2 {
            assert!(began.elapsed() < DEADLINE, "the polling thread turns");
            std::thread::sleep(Duration::from_millis(1));
        }
        Ok(())
    });
    let ran = ran.expect("the start returned its release");
    assert!(ran.ok, "{:?}", ran.unsaid);
    let (port, silent) = crossed.lock().unwrap().take().expect("the body ended");
    assert_eq!(
        (port.sent, port.received),
        (0, 0),
        "the port's own transport carried no datagram"
    );
    let silent = silent.expect("the scripted rig lends the silent transport");
    assert!(silent.offered > 0, "the driver offered its opening");
    assert_eq!((silent.taken, silent.handed_in), (0, 0));
    let end = record(&state, "end");
    assert_eq!(
        ["ready", "failed", "ok"].map(|key| value(&end, key)),
        ["true", "none", "true"]
    );
    let _ = std::fs::remove_dir_all(&state);
}

/// A start of an owner and its standby comes up over the scripted stages
/// with an inventory that records a next hop for each address, which the
/// strict read of a mappings file takes as the fixture writes it: it reports
/// ready and ends by its rule for 0, and its `ready` and `end` records hold
/// the keys a start of one owner writes, in that start's order, so no
/// record names a peer. The start is sized for both clients. Under one
/// request slot and a reserve of 2, each client's 32 fetch boxes ask 64
/// receive buffers beside the reserve: a `packet-receive` pool of 66 comes
/// up, and one of 65 is refused at load by the configuration's check of
/// the clients' boxes together, as `Boxes`, ahead of every stage, so its
/// end record's `failed` reads `unstarted`. Two `read-response`
/// buffers, one source slot for each client, come up. A start that built
/// one client for its two peers is refused ahead of every stage as well.
/// At 65 the row tells the two places of the bound apart: the load's
/// `Config(Boxes)`, with the end record at `unstarted`, from the request
/// driver's `Driver(Boxes)` at its stage, which sums both clients' boxes
/// as well and would end the record at `Driver`.
#[cfg_attr(
    miri,
    ignore = "the packet layout comes from a native size computation"
)]
#[test]
fn a_start_of_an_owner_and_its_standby_comes_up_where_its_pools_hold_both_clients() {
    // Premise: the inventory of two owners is one a start can be handed, since the strict read takes its written record as the fixture gives it.
    let bound = scratch("inventory-of-two");
    let written = bound.join("mappings");
    mappings_of_two().write(&written).unwrap();
    let read =
        Mappings::read(&written).expect("premise: the strict read takes the inventory of two");
    assert_eq!(
        read,
        mappings_of_two(),
        "premise: the read gives the fixture"
    );
    let _ = std::fs::remove_dir_all(&bound);

    let keys = |state: &Path| {
        ["ready", "end"].map(|name| {
            let record = record(state, name);
            record.into_iter().map(|(key, _)| key).collect::<Vec<_>>()
        })
    };
    let state = scratch("one-owner");
    let counts = no_share(free(10), free(6), free(10));
    let shown = run_start("serve", &state, ROUTED, (None, None), &counts, true);
    assert!(shown.ok && shown.reported, "{:?}", shown.said);
    let of_one = keys(&state);
    let _ = std::fs::remove_dir_all(&state);

    let started = |receive: u32| {
        let state = scratch("two-owners");
        let receive_pool = format!("packet-receive:{receive}x16384");
        let pools = ["read-response:2x16384", &receive_pool, POOLS[2]];
        let second = ["--peer", STANDBY, "--endpoint", STANDBY_ENDPOINT];
        let (kind, start) = start_behind(words_over("serve", &state, ROUTED, &pools), &second);
        // The scripted stages hold the receive ring's bound and the reserve to what they are given: the words' own.
        let prepare = move |process: &Process| {
            process.script.sized.set(Some((receive, 2)));
            Hooks::default()
        };
        let given = Given {
            kind,
            words: &start,
            credential: &credential(),
            run: RUN,
            state: &held(&state),
            mappings: &mappings_of_two(),
        };
        let read = reader(scripted(&served_counts()));
        let (_bound, lock) = Bound::locked();
        let mut reported = false;
        let ran = hosted_started(given, lock, prepare, &read, |_, _| {
            reported = true;
            Ok(())
        });
        let ran = ran.expect("the start returned its release");
        (state, ran.ok, reported, ran.unsaid)
    };
    let (state, ok, reported, said) = started(66);
    assert!(ok && reported, "66 receive buffers: {said:?}");
    let end = record(&state, "end");
    assert_eq!(
        ["ready", "failed", "ok"].map(|key| value(&end, key)),
        ["true", "none", "true"]
    );
    assert_eq!(keys(&state), of_one, "the records of one owner's start");
    let _ = std::fs::remove_dir_all(&state);

    let (state, ok, reported, said) = started(65);
    assert!(!ok && !reported, "65 receive buffers: {said:?}");
    assert_eq!(
        value(&record(&state, "end"), "failed"),
        "unstarted",
        "{said:?}"
    );
    let boxes = |line: &String| line.contains("Config(Boxes)");
    assert!(said.iter().any(boxes), "{said:?}");
    let _ = std::fs::remove_dir_all(&state);
}

/// A start runs the hosted configuration's checks ahead of every stage, so
/// words those checks refuse end the start with its first and third count
/// alone and an end record that reads no stage: two peers with one
/// identifier, one peer with two and three peers with two, so a start that
/// pads the missing identifier with the first, or that drops the peer or
/// the identifier past the shorter list, fails here; a base
/// port whose source ports pass the port numbers, a relative hugepage
/// directory, a budget of one byte, which the entries' debit passes, a
/// budget of two owners one byte below what their configuration charges, no
/// `read-response` pool, one `read-response` buffer for two owners, two
/// request slots, whose 64 fetch boxes are more than the 32 receive
/// buffers the reserve leaves, and a
/// reserve at the receive pool's count, which
/// the bring-up's own view stage refused behind the first stages. Words
/// that give the arena no valid configuration read the arena's stage, as
/// the bring-up names an invalid arena, with no stage called either. A
/// deadline word of zero is no row here: the words' reader refuses it, so
/// it reaches no check of the configuration.
#[cfg_attr(
    miri,
    ignore = "the packet layout comes from a native size computation"
)]
#[test]
fn words_the_hosted_configuration_refuses_end_a_start_ahead_of_every_stage() {
    let peers = |state: &Path| {
        let mut words = words("serve", state, ROUTED);
        words.extend(["--peer", "10.0.2.8:9000"].map(OsString::from));
        match parse(words) {
            Ok(Step::Start(kind, start)) => (kind, start),
            other => panic!("the words name a start: {other:?}"),
        }
    };
    type Words = Box<dyn Fn(&Path) -> (Kind, Start)>;
    let rows: [(&str, Words, &str, &str); 15] = [
        ("two peers", Box::new(peers), "unstarted", "Config(Peers)"),
        (
            "one peer with two identifiers",
            Box::new(|state| {
                let second = ["--endpoint", STANDBY_ENDPOINT];
                start_behind(words("serve", state, ROUTED), &second)
            }),
            "unstarted",
            "Config(Peers)",
        ),
        (
            "three peers with two identifiers",
            Box::new(|state| {
                let more = ["--peer", STANDBY, "--endpoint", STANDBY_ENDPOINT];
                let third = ["--peer", UNROUTED];
                start_behind(
                    words("serve", state, ROUTED),
                    &[more.as_slice(), &third].concat(),
                )
            }),
            "unstarted",
            "Config(Peers)",
        ),
        (
            "two owners over one read-response buffer",
            Box::new(|state| {
                let pools = ["read-response:1x16384", POOLS_OF_TWO[1], POOLS[2]];
                let second = ["--peer", STANDBY, "--endpoint", STANDBY_ENDPOINT];
                start_behind(words_over("serve", state, ROUTED, &pools), &second)
            }),
            "unstarted",
            "Config(Sources)",
        ),
        (
            "two request slots, whose 64 fetch boxes pass the 32 receive buffers the reserve leaves",
            Box::new(|state| start_with("serve", state, ROUTED, &[("--slots", "2")])),
            "unstarted",
            "Config(Boxes)",
        ),
        (
            "two owners under a budget one byte below what their configuration charges",
            Box::new(|state| {
                let (kind, pair) = start_of_two("serve", state, ROUTED, STANDBY);
                let whole = pair.hosted(&credential()).engine_bytes_needed();
                let budget = whole.expect("the configuration of two owners states its sum") - 1;
                (kind, Start { budget, ..pair })
            }),
            "unstarted",
            "Config(EngineBytes { exceeded: EngineBudgetExceeded {",
        ),
        (
            "a shard number of zero",
            Box::new(|state| start_with("serve", state, ROUTED, &[("--shard", "0")])),
            "unstarted",
            "the start failed: --shard 0 is no shard number: Config(Slots)",
        ),
        (
            "a base port whose last source port is past the port numbers",
            Box::new(|state| start_with("serve", state, ROUTED, &[("--port", "65529")])),
            "unstarted",
            "Config(Port)",
        ),
        (
            "a relative hugepage directory",
            Box::new(|state| {
                start_with(
                    "serve",
                    state,
                    ROUTED,
                    &[("--hugepage-dir", "dev/hugepages")],
                )
            }),
            "unstarted",
            "Config(HugepageDir)",
        ),
        (
            "a budget of one byte, which the entries' debit passes",
            Box::new(|state| start_with("serve", state, ROUTED, &[("--engine-bytes", "1")])),
            "unstarted",
            "Config(EngineBytes { exceeded: EngineBudgetExceeded { limit: 1, used: 0,",
        ),
        (
            "no read-response pool",
            Box::new(|state| start_over("serve", state, ROUTED, &POOLS[1..], &[])),
            "unstarted",
            "Config(Sources)",
        ),
        (
            "read-response buffers shorter than one fragment",
            Box::new(|state| {
                let pools = ["read-response:8x4096", POOLS[1], POOLS[2]];
                start_over("serve", state, ROUTED, &pools, &[])
            }),
            "unstarted",
            "Config(Sources)",
        ),
        (
            "receive buffers whose room passes an mbuf's",
            Box::new(|state| {
                let pools = [POOLS[0], "packet-receive:34x131072", POOLS[2]];
                start_over("serve", state, ROUTED, &pools, &[])
            }),
            "unstarted",
            "Config(PacketRoom(PacketReceive))",
        ),
        (
            "a reserve at the receive pool's count",
            Box::new(|state| start_with("serve", state, ROUTED, &[("--reserve", "34")])),
            "unstarted",
            "Config(Endpoint(Receive(Reserve)))",
        ),
        (
            "no valid arena",
            Box::new(|state| start_over("serve", state, ROUTED, &["packet-receive:0x16384"], &[])),
            "Arena",
            "Config(Arena(",
        ),
    ];
    for (bound, words, failed, refusal) in rows {
        let state = scratch("refused");
        let (kind, start) = words(&state);
        // The words' own configuration is what the checks refuse, by the refusal the start then writes: the row's text from its `Config(` on, behind whatever the start's line says ahead of it.
        let named = refusal.find("Config(").map(|at| &refusal[at..]);
        let named = named.expect("the row names a refusal of the configuration");
        let checked = start.hosted(&credential()).validate().err();
        let checked = checked.map(|refused| format!("Config({refused:?})"));
        assert!(
            checked.as_ref().is_some_and(|read| read.starts_with(named)),
            "{bound}: {checked:?}"
        );
        let two = [free(10), free(10)];
        let shown = run_in(kind, &start, &held(&state), (None, None), &two, true);
        assert!(!shown.ok && !shown.reported, "{bound}");
        assert_eq!(shown.reads, [(0, 0), (0, 0)], "{bound}: no stage called");
        let end = record(&state, "end");
        let facts = ["ready", "failed", "held", "second", "ok"].map(|key| value(&end, key));
        assert_eq!(
            facts,
            ["false", failed, "none", "unasked", "false"],
            "{bound}"
        );
        let said = shown.said.iter().any(|line| line.contains(refusal));
        assert!(said, "{bound}: {:?}", shown.said);
        let _ = std::fs::remove_dir_all(&state);
    }
}

/// The value of `failed` in the end record of a `serve` over the cases'
/// words with `changed` among them, whatever its counts read, and the
/// start's lines for the error stream.
fn failed_with(changed: &[(&str, &str)]) -> (String, Vec<String>) {
    failed_over(None, changed)
}

/// [`failed_with`] over a scripted port that reports `ring` as its effective receive ring, where the case names one.
fn failed_over(ring: Option<u16>, changed: &[(&str, &str)]) -> (String, Vec<String>) {
    let state = scratch("funded");
    let (kind, start) = start_with("serve", &state, ROUTED, changed);
    let given = Given {
        kind,
        words: &start,
        credential: &credential(),
        run: RUN,
        state: &held(&state),
        mappings: &mappings(false),
    };
    let read = reader(|| free(10));
    let (_bound, lock) = Bound::locked();
    let prepare = move |process: &Process| {
        process.script.ring.set(ring);
        Hooks::default()
    };
    let ran = hosted_started(given, lock, prepare, &read, |_, _| Ok(()));
    let ran = ran.expect("the start returned its release");
    let failed = value(&record(&state, "end"), "failed");
    let _ = std::fs::remove_dir_all(&state);
    (failed, ran.unsaid)
}

/// [`failed_with`] for `budget` as the words' engine budget.
fn failed_under(budget: usize) -> (String, Vec<String>) {
    failed_with(&[("--engine-bytes", &budget.to_string())])
}

/// A start that a stage of the runtime's own refuses reads that stage in
/// its end record, by its written name: `Driver`, for a refusal the
/// program's words reach. The words' reserve of 2 holds the client's
/// batch, which the program holds under the reserve, and the load judges
/// the reserve against no ring, which only a started port states. The
/// scripted port reports a receive ring of 16, the ring a port asks over
/// the words' 34 receive buffers. So the engine client refuses its receive
/// pool inside the request driver's build, behind the bring-up's stages:
/// the reserve of 2 lies below that ring plus the client's batch of 2, and
/// the refusal's line holds the three values.
///
/// The case rejects an end record that names another stage for the
/// driver's, as the memory stage ahead of it, and one that reads
/// `unstarted` behind stages that completed.
#[cfg_attr(
    miri,
    ignore = "the packet layout comes from a native size computation"
)]
#[test]
fn a_start_whose_reserve_lies_below_its_port_s_ring_and_batch_reads_driver_in_its_end_record() {
    let asked = crate::native::ena::rx_ring_for(34, u16::MAX);
    assert_eq!(asked, 16, "premise: the ring a port asks over 34 buffers");
    let (failed, said) = failed_over(Some(16), &[]);
    assert_eq!(failed, "Driver", "{said:?}");
    let pool = |line: &String| line.contains("reserve: 2, ring: 16, batch: 2");
    assert!(said.iter().any(pool), "{said:?}");
}

/// The words' budget holds the program's own client behind the stages:
/// the release board, the polling side's storage, the source slots, the
/// routes and the driver with its engine client charge it too, and the
/// whole is held at load. The whole is measured: the budget's own count
/// where a start of the words' configuration returns under the words' own
/// roomy budget, which each constructor debits. The public sum of that
/// configuration equals it, the program started with it as its engine
/// budget comes up, and the budget one byte below it is refused as the
/// configuration's, naming the upload core, the last charge of the
/// runtime's `Driver` stage. A budget of exactly what the entries and the
/// bring-up's stages charge is refused the same way, with no stage called:
/// the limit holds those bytes, and the release board, the first charge of
/// the runtime's `Memory` stage, is the first part past it. The bytes
/// between the two budgets, the client's whole charge, stay below 64 KiB
/// for the cases' eight source buffers.
#[cfg_attr(
    miri,
    ignore = "the packet layout comes from a native size computation"
)]
#[test]
fn a_budget_that_holds_the_stages_and_not_the_client_s_memory_is_refused_at_load() {
    // What the entries and the bring-up's stages charge: the entries by the configuration's own debit, and the stages by the bring-up cases' own figures for the same dataplane and its one peer.
    let state = scratch("staged");
    let (_, roomy) = start_with("serve", &state, ROUTED, &[]);
    let hosted = roomy.hosted(&credential());
    let sum = hosted.engine_bytes_needed();
    // The whole, measured apart from the sum: what the words' configuration has charged its budget where its start returns, under the words' own budget and over the scripted stages the program's starts run over.
    let quiet = |_: &bringup_tests::Script| -> Box<dyn FnMut(u64)> { Box::new(|_| {}) };
    let latch = bringup_tests::process_latch();
    let measured = bringup_tests::hosted_start(hosted.clone(), latch, quiet);
    let measured = measured.expect("the words' configuration starts under its own budget");
    let whole = measured.charged();
    drop(measured.stop());
    assert_eq!(sum, Ok(whole), "the public sum is what the start charges");
    let (_, charged) = (hosted.validate())
        .expect("the fixture's words pass")
        .table();
    let stages = charged.budget.used() + bringup_tests::charges(1).iter().sum::<usize>();
    let _ = std::fs::remove_dir_all(&state);
    let (failed, said) = failed_under(whole);
    assert_eq!(failed, "none", "a budget of {whole}: {said:?}");
    let (failed, said) = failed_under(stages);
    assert_eq!(failed, "unstarted", "a budget of {stages}");
    let refusal = format!("EngineBudgetExceeded {{ limit: {stages}, used: {stages}, ");
    let named = |line: &String| line.contains(&refusal) && line.contains("part: \"release board\"");
    assert!(said.iter().any(named), "a budget of {stages}: {said:?}");
    let (failed, said) = failed_under(whole - 1);
    assert_eq!(failed, "unstarted", "a budget of {}", whole - 1);
    let named = |line: &String| line.contains("part: \"upload core\"");
    assert!(
        said.iter().any(named),
        "a budget of {}: {said:?}",
        whole - 1
    );
    let client = whole - stages;
    assert!(
        (1..1 << 16).contains(&client),
        "the program's own client charges {client} bytes behind the stages"
    );
}

fn staged_record(path: &Path, bytes: &[u8]) {
    std::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(0o600)
        .open(path)
        .and_then(|mut file| file.write_all(bytes))
        .unwrap();
}

fn published_records() -> [(&'static str, Vec<u8>); 2] {
    let client = Client::new("serve", false);
    mappings(false)
        .write(&client.bound.join("mappings"))
        .unwrap();
    let admitted = super::hosted::admitted_on(
        &Host::system(),
        &client.start,
        Duration::ZERO,
        &mut Vec::new(),
    );
    let (locks, _, _) = admitted.expect("the start is admitted");
    let counts = no_share(free(10), free(6), free(10));
    let shown = run_in(
        client.kind,
        &client.start,
        &held(&client.state),
        (None, None),
        &counts,
        true,
    );
    drop(locks);
    assert!(shown.ok && shown.reported, "{:?}", shown.said);
    ["ready", "end"].map(|name| (name, std::fs::read(client.state.join(name)).unwrap()))
}

#[test]
fn a_start_removes_a_whole_or_empty_staged_record_and_then_publishes_its_records() {
    let [(_, ready), (_, end)] = published_records();
    // The published end record without its reading's line, as a program that makes no such reading writes it: a whole record all the same.
    let keyless = String::from_utf8(end.clone()).unwrap();
    let keyless = keyless.replacen("view=2048kB:9,1048576kB:0\n", "", 1);
    assert_ne!(keyless.as_bytes(), end, "the published record's reading");
    for (name, staged) in [
        ("ready.tmp", &ready[..]),
        ("end.tmp", &end[..]),
        ("end.tmp", keyless.as_bytes()),
        ("ready.tmp", &b""[..]),
        ("end.tmp", &b""[..]),
    ] {
        let client = Client::new("serve", false);
        mappings(false)
            .write(&client.bound.join("mappings"))
            .unwrap();
        staged_record(&client.state.join(name), staged);
        let admitted = super::hosted::admitted_on(
            &Host::system(),
            &client.start,
            Duration::ZERO,
            &mut Vec::new(),
        );
        let (locks, _, _) = admitted.expect("the start is admitted");
        assert!(!client.state.join(name).exists(), "{name} {staged:?}");
        let counts = no_share(free(10), free(6), free(10));
        let shown = run_in(
            client.kind,
            &client.start,
            &held(&client.state),
            (None, None),
            &counts,
            true,
        );
        drop(locks);
        assert!(shown.ok && shown.reported, "{name}: {:?}", shown.said);
        assert_eq!(value(&record(&client.state, "ready"), "run"), RUN, "{name}");
        assert_eq!(value(&record(&client.state, "end"), "run"), RUN, "{name}");
    }
}

/// A start leaves a record's displaced name alone. A whole record of the start's user with one link stands
/// under `ready.displaced` and under `end.displaced`, the names an exchanging write of those records would
/// leave a displaced entry under, in a state directory that holds no staged record. The start is admitted, so
/// its sweep keeps no entry and it is refused for none; behind the admission it runs, and publishes its ready
/// and its end beside the two files, so neither write is denied for the entry at its record's displaced name
/// or consumes it. Behind the admission and again behind the run, each file holds its bytes, and its name
/// links the file laid there, with its one name: the case holds a descriptor of each across the start, so
/// no later file can take the inode it compares.
#[test]
fn a_start_leaves_a_whole_file_at_a_record_s_displaced_name_and_is_admitted_beside_it() {
    let [(_, ready), (_, end)] = published_records();
    let client = Client::new("serve", false);
    mappings(false)
        .write(&client.bound.join("mappings"))
        .unwrap();
    let entries = [("ready.displaced", ready), ("end.displaced", end)];
    let laid = entries.each_ref().map(|(name, bytes)| {
        let path = client.state.join(name);
        staged_record(&path, bytes);
        std::fs::File::open(path).unwrap()
    });
    let left = || {
        std::array::from_fn::<_, 2, _>(|at| {
            let (name, bytes) = &entries[at];
            let path = client.state.join(name);
            let kept = std::fs::read(&path).ok().map(|kept| &kept == bytes);
            (kept, crate::bind::fixture::laid(&path, &laid[at]))
        })
    };
    let stood = [(Some(true), Some((true, 1))); 2];
    let admitted = super::hosted::admitted_on(
        &Host::system(),
        &client.start,
        Duration::ZERO,
        &mut Vec::new(),
    );
    let behind_admission = left();
    let (locks, refused) = match admitted {
        Ok((locks, _, _)) => (Some(locks), Ok(())),
        Err(refused) => (None, Err(refused)),
    };
    assert_eq!(refused, Ok(()), "the start is admitted");
    assert_eq!(
        behind_admission, stood,
        "behind the admission, each displaced name's file: its bytes, and whether its name links the file \
         laid there with its one name"
    );
    let counts = no_share(free(10), free(6), free(10));
    let shown = run_in(
        client.kind,
        &client.start,
        &held(&client.state),
        (None, None),
        &counts,
        true,
    );
    drop(locks);
    let published = ["ready", "end"].map(|name| {
        let path = client.state.join(name);
        let text = std::fs::read_to_string(path).ok();
        text.map(|text| text.contains(&format!("run={RUN}\n")))
    });
    assert_eq!(
        (shown.ok, shown.reported, published),
        (true, true, [Some(true); 2]),
        "the start behind the admission: it ran, it reported, and its ready and its end hold its run: {:?}",
        shown.said
    );
    assert_eq!(
        left(),
        stood,
        "behind the start's ready and end, each displaced name's file: its bytes, and whether its name \
         links the file laid there with its one name"
    );
}

/// RECORDS: a start refuses a state directory whose whole end record names a held release, under its locks and ahead of its sweep and its removal. The refusal is one line that names the record's run and the stage, and the `end` record, the `ready` record and the staged files `end.tmp` and `ready.tmp`, which an admitted start's sweep removes, stand byte for byte. A `start-fail` publishes no ready record, so the end record of one whose release held, at another stage, stands alone: the start is refused by that record's run and stage, and the record stands. The first directory with the end record of a release that ran to its end admits the start, which sweeps the staged files and removes both records. So does a `ready` record with no end record, which every kill of a served client leaves, and so does a held end record cut behind its `held` pair, which holds no verdict and reads as none.
///
/// The case rejects a start that removes the records without reading the end record, a refusal that stands behind the sweep or behind the removal, a refusal whose line names no stage, one that asks a `ready` record of the end record's run, one for the port's stop alone, a start that refuses a `ready` record alone, and one that takes the `held` pair of a record its reader refuses.
#[test]
fn a_start_refuses_a_state_directory_whose_end_record_names_a_held_release() {
    let [(_, ready), (_, end)] = published_records();
    let freed = String::from_utf8(end).unwrap();
    assert!(
        freed.contains("\nheld=none\n") && freed.ends_with("\nok=true\n"),
        "the premise, a release that ran to its end: {freed}"
    );
    let held = freed
        .replacen("\nheld=none\n", "\nheld=PortStop\n", 1)
        .replacen("\nok=true\n", "\nok=false\n", 1);
    // The held record cut behind its `held` pair: it names the stage and holds no verdict.
    let pair = "\nheld=PortStop\n";
    let cut = &held[..held.find(pair).unwrap() + pair.len()];
    // A `start-fail`'s own end record, with its release held at another stage than the port's stop.
    let failed = scratch("held-start-fail");
    let counts = no_share(free(10), free(6), free(10));
    let shown = run_start("start-fail", &failed, UNROUTED, (None, None), &counts, true);
    assert!(shown.ok && !shown.reported, "{:?}", shown.said);
    let unready = std::fs::read_to_string(failed.join("end")).unwrap();
    let _ = std::fs::remove_dir_all(&failed);
    assert!(
        unready.contains("\nword=start-fail\n")
            && unready.contains("\nheld=none\n")
            && unready.ends_with("\nok=true\n"),
        "the premise, a failed start whose release ran to its end: {unready}"
    );
    let held_pool = unready
        .replacen("\nheld=none\n", "\nheld=HeaderPool\n", 1)
        .replacen("\nok=true\n", "\nok=false\n", 1);
    let named = |stage: &str| {
        format!(
            "the state directory: its end record names run={RUN}, whose release held at {stage}: that stop is \
             unresolved, and a start begins here only once that record is gone"
        )
    };
    // Each row: what it holds, whether a ready record stands, its end record, where one stands, whether a staged file of each record stands beside them, and the start's answer.
    let rows = [
        (
            "a held release",
            true,
            Some(&held[..]),
            true,
            Err(named("PortStop")),
        ),
        (
            "a held release that a start-fail left",
            false,
            Some(&held_pool[..]),
            false,
            Err(named("HeaderPool")),
        ),
        (
            "a release that ran to its end",
            true,
            Some(&freed[..]),
            true,
            Ok(()),
        ),
        ("a ready record alone", true, None, false, Ok(())),
        (
            "a held record cut behind its held pair",
            true,
            Some(cut),
            false,
            Ok(()),
        ),
    ];
    for (what, served, end, staged, answer) in rows {
        let client = Client::new("serve", false);
        mappings(false)
            .write(&client.bound.join("mappings"))
            .unwrap();
        // A `Client` plants an earlier start's records, which these replace, each at a mode a reader takes under any umask.
        for planted in ["end", "ready"] {
            std::fs::remove_file(client.state.join(planted)).unwrap();
        }
        let records = [
            ("ready", served.then_some(&ready[..])),
            ("end", end.map(str::as_bytes)),
        ];
        for (name, bytes) in records {
            let Some(bytes) = bytes else { continue };
            let record = client.state.join(name);
            std::fs::write(&record, bytes).unwrap();
            std::fs::set_permissions(&record, Permissions::from_mode(0o600)).unwrap();
        }
        if staged {
            // A whole staged end record and an empty staged ready record: an admitted start's sweep removes both.
            let whole = end.expect("a row with staged files holds an end record");
            staged_record(&client.state.join("end.tmp"), whole.as_bytes());
            staged_record(&client.state.join("ready.tmp"), b"");
        }
        let stood = kept_texts(&client.state);
        let admitted = super::hosted::admitted_on(
            &Host::system(),
            &client.start,
            Duration::ZERO,
            &mut Vec::new(),
        )
        .map(drop);
        let left = kept_texts(&client.state);
        assert_eq!(admitted, answer, "{what}");
        match answer {
            Err(_) => assert_eq!(
                left, stood,
                "{what}: the records and their staged files stand"
            ),
            Ok(()) => assert_eq!(left, Vec::new(), "{what}: the admitted start's removal"),
        }
    }
}

#[test]
fn a_start_and_a_check_print_a_line_for_each_entry_their_sweeps_removed_or_kept() {
    let user = std::fs::metadata("/proc/thread-self").unwrap().uid();
    let listened = || {
        let heard = Rc::new(std::cell::RefCell::new(Vec::new()));
        let listener = Rc::clone(&heard);
        super::hosted::HEARD.set(Some(Box::new(move |line: &str| {
            listener.borrow_mut().push(line.to_owned());
        })));
        heard
    };
    let client = Client::new("serve", false);
    mappings(false)
        .write(&client.bound.join("mappings"))
        .unwrap();
    staged_record(
        &client.bound.join("mappings.tmp"),
        b"format=4\ninstance=cut",
    );
    staged_record(&client.state.join("authority.tmp"), b"");
    staged_record(&client.state.join("ready.tmp"), b"");
    let heard = listened();
    let mut lines = Vec::new();
    let admitted =
        super::hosted::admitted_on(&Host::system(), &client.start, Duration::ZERO, &mut lines);
    super::hosted::HEARD.set(None);
    assert_eq!(
        *heard.borrow(),
        [""; 0],
        "the admission writes no line while it holds its locks"
    );
    drop(admitted.expect("the start is admitted beside the kept entry"));
    let (bound, state) = (client.bound.display(), client.state.display());
    let gone = |name: &str| {
        format!(
            "removed the staging entry {name:?} in {state}: a file of user {user} with one name, empty"
        )
    };
    assert_eq!(
        lines,
        [
            format!(
                "the mappings' directory: kept the staging entry \"mappings.tmp\" in {bound}: bytes its \
                 record's proof refuses; see RB-bind-volume step 3"
            ),
            format!("the state directory: {}", gone("authority.tmp")),
            format!("the state directory: {}", gone("ready.tmp")),
        ],
        "the start's lines: its two locks' sweeps, then the sweep of its own records"
    );
    let checked = Client::new("serve", false);
    staged_record(&checked.state.join("authority.tmp"), b"");
    let heard = listened();
    let mut out = Vec::new();
    super::hosted::checked(&checked.state, &mut || free(10), &mut out);
    super::hosted::HEARD.set(None);
    let state = checked.state.display();
    let gone = format!(
        "removed the staging entry \"authority.tmp\" in {state}: a file of user {user} with one name, empty"
    );
    assert_eq!(
        heard.borrow().first(),
        Some(&format!("--state: {gone}")),
        "the check's first line: {:?}",
        heard.borrow()
    );
    assert!(out.starts_with(b"RESULT "), "the check's line stands");
}

#[test]
fn a_start_removes_a_staged_record_of_the_calling_thread_s_user_where_the_leader_s_differs() {
    let client = Client::new("serve", false);
    mappings(false)
        .write(&client.bound.join("mappings"))
        .unwrap();
    staged_record(&client.state.join("ready.tmp"), b"");
    let user = std::fs::metadata("/proc/thread-self").unwrap().uid();
    crate::bind::PROCFS_USER.set(Some(("/proc/self", user.checked_add(1).unwrap())));
    let admitted = super::hosted::admitted_on(
        &Host::system(),
        &client.start,
        Duration::ZERO,
        &mut Vec::new(),
    )
    .map(drop);
    let removed = !client.state.join("ready.tmp").exists();
    let other = Client::new("serve", false);
    mappings(false)
        .write(&other.bound.join("mappings"))
        .unwrap();
    staged_record(&other.state.join("ready.tmp"), b"");
    crate::bind::PROCFS_USER.set(Some(("/proc/thread-self", user.checked_add(1).unwrap())));
    let refused = super::hosted::admitted_on(
        &Host::system(),
        &other.start,
        Duration::ZERO,
        &mut Vec::new(),
    )
    .map(drop);
    crate::bind::PROCFS_USER.set(None);
    assert_eq!((admitted, removed), (Ok(()), true));
    let kept = format!(
        "the state directory: kept the staging entry \"ready.tmp\" in {}: a file of user {user}; see \
         RB-bind-volume step 3",
        other.state.display()
    );
    assert_eq!(
        refused,
        Err(kept),
        "the start holds a staging file to the calling thread's user"
    );
    assert!(other.state.join("ready.tmp").exists());
}

#[test]
fn a_start_refuses_a_cut_staged_record_by_name_and_leaves_the_records_as_they_stand() {
    let client = Client::new("serve", false);
    mappings(false)
        .write(&client.bound.join("mappings"))
        .unwrap();
    let cut = b"format=1\nword=ser";
    staged_record(&client.state.join("ready.tmp"), cut);
    let stood = files(&client.state);
    let refused = super::hosted::admitted_on(
        &Host::system(),
        &client.start,
        Duration::ZERO,
        &mut Vec::new(),
    )
    .map(drop);
    let named = format!(
        "the state directory: kept the staging entry \"ready.tmp\" in {}: bytes its record's proof refuses; \
         see RB-bind-volume step 3",
        client.state.display()
    );
    assert_eq!(refused, Err(named));
    let left: Vec<_> = files(&client.state)
        .into_iter()
        .filter(|(name, _)| name != "bind.lock")
        .collect();
    assert_eq!(left, stood, "the records and the staged file stand");
}

#[test]
fn a_start_refuses_a_staged_record_cut_at_a_pair_boundary_by_name() {
    for (name, whole) in published_records() {
        let ends: Vec<usize> = whole
            .iter()
            .enumerate()
            .filter(|(_, byte)| **byte == b'\n')
            .map(|(at, _)| at + 1)
            .collect();
        assert!(ends.len() > 2, "{name}: {ends:?}");
        for &cut in &ends[..ends.len() - 1] {
            let client = Client::new("serve", false);
            mappings(false)
                .write(&client.bound.join("mappings"))
                .unwrap();
            let staging = format!("{name}.tmp");
            staged_record(&client.state.join(&staging), &whole[..cut]);
            let stood = files(&client.state);
            let refused = super::hosted::admitted_on(
                &Host::system(),
                &client.start,
                Duration::ZERO,
                &mut Vec::new(),
            )
            .map(drop);
            let named = format!(
                "the state directory: kept the staging entry {staging:?} in {}: bytes its record's proof \
                 refuses; see RB-bind-volume step 3",
                client.state.display()
            );
            assert_eq!(refused, Err(named), "{name} cut at {cut}");
            let left: Vec<_> = files(&client.state)
                .into_iter()
                .filter(|(entry, _)| entry != "bind.lock")
                .collect();
            assert_eq!(left, stood, "{name} cut at {cut}");
        }
    }
}

#[cfg_attr(
    miri,
    ignore = "the packet layout comes from a native size computation"
)]
#[test]
fn a_client_with_no_iommu_on_a_host_that_moves_its_pages_prints_what_stood_and_its_acts() {
    let state = scratch("movable");
    let (kind, start) = start_with("serve", &state, ROUTED, &[("--no-iommu", "allowed")]);
    let scene = Arc::new(Scene {
        physical: true,
        movable: true,
        ..Scene::default()
    });
    let shown = run_scene(
        &scene,
        (kind, &start),
        &held(&state),
        &mappings(false),
        (None, None),
        &[free(10), free(10)],
        true,
    );
    assert!(!shown.ok && !shown.reported);
    let line = "the start failed: Dma(DmaObserved { guest_iommu: Some(false), vfio_no_iommu: Some(true), movable: Some(no IOMMU pins a huge page here, and the kernel may move one that a device addresses: CmaTotal: 65536 kB: take numa_cma= off the kernel's command line, add cma=0 there and boot the host; and vm.enable_soft_offline = 1: set vm.enable_soft_offline=0) })";
    assert_eq!(shown.said.first().map(String::as_str), Some(line));
    assert_eq!(shown.reads, [(0, 0), (0, 0)], "no stage called");
    assert_eq!(value(&record(&state, "end"), "failed"), "unstarted");
    let _ = std::fs::remove_dir_all(&state);
}
