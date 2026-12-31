//! `relayed` preserves the judge's printed `MEASURE` lines byte for byte.

use std::ffi::OsStr;
use std::fs::{File, OpenOptions};
use std::io::{self, Seek, SeekFrom, Write};
use std::os::fd::{AsRawFd, FromRawFd, OwnedFd};
use std::os::unix::fs::{FileExt, MetadataExt, PermissionsExt};
use std::os::unix::process::ExitStatusExt;
use std::path::Path;
use std::process::{Command, ExitStatus, Stdio};
use std::sync::mpsc::{RecvTimeoutError, channel, sync_channel};
use std::time::{Duration, Instant};

use super::binding::OwnerLock;
use super::inputs::Workload;
use super::measure::published;
use super::measure_tests::{
    Quoted, WORKLOAD, clock, counts_of_no_get, inputs, provenance, released, sh, shell_in,
    shell_word, stand_in,
};
use super::owner_tests::Scratch;
use super::phases_tests::TAPE;
use super::record::{Unjudged, ended};
use super::tape::Tape;
use super::tools::{
    Clock, Hashed, IMAGE_BYTES, Output, POLL, Pinned, Reading, Tools, Unpinned, Watched, anonymous,
    children_awaited, drained, heard, imaged, limits_as_errors, memory_file, parsed, piped,
    read_apart, readable, relayed, sha256_of, sha256_read_at, sha256_through, sha256_within, taped,
    threaded, tool, turn, until, watched, written_within,
};
use super::units::Ran;

fn staged_names(scratch: &Scratch) -> Vec<String> {
    let entries = std::fs::read_dir(scratch.path()).unwrap();
    let names = entries.map(|entry| entry.unwrap().file_name().into_string().unwrap());
    names.filter(|name| name.starts_with('.')).collect()
}

#[test]
fn a_tool_that_prints_past_its_budget_is_ended_and_its_output_is_dropped() {
    let scratch = Quoted::new();
    let inputs = inputs(scratch.path());
    let words: [&OsStr; 1] = ["word".as_ref()];
    let run = |body: &str, budget: u64, limit: u64| {
        stand_in(&inputs, body);
        tool(
            (&inputs, &sh()),
            &words,
            ("cell-out", budget),
            (&mut clock(), limit),
        )
    };
    assert_eq!(
        run("printf 0123456789", 10, u64::MAX),
        Ok((0, "0123456789".to_owned()))
    );
    let over = Err("cell-out: printed more than 9 bytes".to_owned());
    assert_eq!(run("printf 0123456789", 9, u64::MAX), over);
    let pid = scratch.path().join("pid");
    let endless = format!(
        "echo $$ > {}; while :; do echo 0123456789; done",
        shell_word(&pid)
    );
    let over = Err("cell-out: printed more than 4096 bytes".to_owned());
    assert_eq!(run(&endless, 4096, 100_000), over);
    let child = std::fs::read_to_string(&pid).unwrap();
    let gone = !std::path::Path::new(&format!("/proc/{}", child.trim())).exists();
    assert!(gone, "{child}");
    assert_eq!(staged_names(&scratch), Vec::<String>::new());
    assert!(!scratch.path().join("cell-out").exists());
    scratch.held();
}

/// When a faulting write leaves a zero-length pipe slot, `poll` reports the pipe as readable. With `out` open, `drained` must consume the slot and return `Output::Quiet`. The change in readiness distinguishes consumption from an early return. If the read blocks, the closer drops `out` after 60 seconds and the test fails. A kernel whose pipe write copies ahead of taking its slot leaves the pipe unreadable behind the fault, and the case then reports that it did not run.
#[test]
fn a_readable_pipe_that_holds_no_byte_reads_quiet_and_does_not_sleep_in_its_read() {
    let (mut pipe, out) = piped().unwrap();
    // SAFETY: the kernel checks the address as it copies and returns `EFAULT`; the call reads and writes no memory of this process.
    let faulted = unsafe { libc::write(out.as_raw_fd(), std::ptr::null(), 4096) };
    let fault = io::Error::last_os_error().raw_os_error();
    assert_eq!((faulted, fault), (-1, Some(libc::EFAULT)));
    let kernel = std::fs::read_to_string("/proc/sys/kernel/osrelease").unwrap();
    if !readable(&pipe).expect("the pipe is polled") {
        return eprintln!(
            "not run: kernel {} leaves no empty slot behind a write that faults",
            kernel.trim()
        );
    }
    let scratch = Scratch::new();
    let mut stage = File::create(scratch.path().join("stage")).unwrap();
    let mut left = 9;
    let (returned, read) = std::sync::mpsc::channel::<()>();
    let closer = std::thread::spawn(move || {
        let open = read.recv_timeout(Duration::from_secs(60)).is_ok();
        drop(out);
        open
    });
    let first = drained(&mut pipe, &mut stage, &mut left).ok();
    let behind = readable(&pipe).ok();
    let _ = returned.send(());
    assert_eq!((first, behind), (Some(Output::Quiet), Some(false)));
    let open = closer.join().unwrap();
    assert!(open, "the read returned behind the writer's close");
    let mut turns = (0..12_000).map(|_| drained(&mut pipe, &mut stage, &mut left).ok());
    let last = turns.find(|turn| *turn != Some(Output::Quiet));
    assert_eq!((last, left), (Some(Some(Output::Ended)), 9));
}

#[test]
fn a_timed_write_ends_at_its_deadline_on_a_full_pipe_and_lands_once_the_pipe_has_room() {
    use super::commands_tests::{filler_of, topped_up};
    use std::io::Read;
    let case = "a timed write";
    let (mut pipe, out) = io::pipe().unwrap();
    let mut filling = filler_of(&out);
    let fd = filling.as_raw_fd();
    let unread = written_within(fd, b"line", &mut || None, 1);
    assert_eq!(unread.ok(), Some(4), "a writable pipe needs no reading");
    let mut line = [0; 4];
    pipe.read_exact(&mut line).unwrap();
    assert_eq!(&line, b"line");
    let long = vec![b'x'; libc::PIPE_BUF * 2];
    let capped = written_within(fd, &long, &mut || None, 1);
    assert_eq!(capped.ok(), Some(libc::PIPE_BUF));

    let held = libc::PIPE_BUF + topped_up(case, &mut filling);
    let mut readings = 0_u64;
    let mut stepping = || {
        readings += 1;
        Some(readings * 400_000)
    };
    let late = written_within(fd, b"line", &mut stepping, 1);
    assert_eq!(
        (late.map_err(|error| error.kind()), readings),
        (Err(io::ErrorKind::TimedOut), 4),
        "the window's reading, then one reading behind each poll up to the deadline"
    );
    let unread = written_within(fd, b"line", &mut || None, 1);
    assert_eq!(
        unread.map_err(|error| error.kind()),
        Err(io::ErrorKind::TimedOut),
        "a full pipe beside an absent reading"
    );
    assert_eq!(topped_up(case, &mut filling), 0, "the pipe stayed full");

    let mut filler = vec![1; held];
    let mut readings = 0_u64;
    let mut draining = || {
        readings += 1;
        if readings == 3 {
            pipe.read_exact(&mut filler).unwrap();
        }
        Some(readings)
    };
    let wrote = written_within(fd, b"line", &mut draining, 1);
    assert_eq!(
        (wrote.ok(), readings),
        (Some(4), 4),
        "the window's reading, then one reading behind each poll, the writable one included"
    );
    assert!(filler[..libc::PIPE_BUF].iter().all(|byte| *byte == b'x'));
    assert!(filler[libc::PIPE_BUF..].iter().all(|byte| *byte == 0));
    pipe.read_exact(&mut line).unwrap();
    assert_eq!(&line, b"line");
}

/// The second clock reading drains the full pipe behind the first waiting poll, so the second waiting poll reports the pipe writable. The third reading must precede `DEADLINE` for `written_within` to write.
#[test]
fn a_timed_write_whose_pipe_takes_bytes_at_or_past_the_deadline_writes_no_byte() {
    use super::commands_tests::{filler_of, topped_up};
    use std::io::Read;
    const OPENED: u64 = 7;
    const DEADLINE: u64 = OPENED + 1_000_000;
    let (mut pipe, out) = io::pipe().unwrap();
    let mut filling = filler_of(&out);
    let fd = filling.as_raw_fd();
    let mut row = |behind_the_writable_poll: Option<u64>| {
        let mut held = vec![0; topped_up("readiness at the deadline", &mut filling)];
        let mut readings = 0_u64;
        let mut clock = || {
            readings += 1;
            match readings {
                1 => Some(OPENED),
                2 => {
                    pipe.read_exact(&mut held).unwrap();
                    Some(DEADLINE - 1)
                }
                3 => behind_the_writable_poll,
                _ => panic!("reading {readings} follows the one behind the writable poll"),
            }
        };
        let wrote = written_within(fd, b"line", &mut clock, 1);
        let mut arrived = vec![0; 8];
        let took = if readable(&pipe).unwrap() {
            pipe.read(&mut arrived).unwrap()
        } else {
            0
        };
        arrived.truncate(took);
        (wrote.map_err(|error| error.kind()), readings, arrived)
    };
    let refused = (Err(io::ErrorKind::TimedOut), 3, Vec::new());
    assert_eq!(row(Some(DEADLINE)), refused, "at the deadline");
    assert_eq!(row(Some(DEADLINE + 1)), refused, "past the deadline");
    assert_eq!(row(None), refused, "no reading");
    assert_eq!(
        row(Some(DEADLINE - 1)),
        (Ok(4), 3, b"line".to_vec()),
        "one microsecond ahead of the deadline"
    );
}

#[test]
fn the_capture_s_pipe_has_a_non_blocking_reader_and_a_blocking_writer() {
    let (pipe, out) = piped().unwrap();
    let flags = |fd: i32| status_flags(&fd.to_string()) & (libc::O_ACCMODE | libc::O_NONBLOCK);
    assert_eq!(flags(pipe.as_raw_fd()), libc::O_RDONLY | libc::O_NONBLOCK);
    assert_eq!(flags(out.as_raw_fd()), libc::O_WRONLY);
}

fn status_flags(fd: &str) -> libc::c_int {
    let info = std::fs::read_to_string(format!("/proc/self/fdinfo/{fd}")).unwrap();
    let flags = info.lines().find_map(|line| line.strip_prefix("flags:"));
    libc::c_int::from_str_radix(flags.unwrap().trim(), 8).unwrap()
}

/// The stand-in waits for `go` so its standard output still identifies the pipe when `clock` samples the capture's descriptors.
#[test]
fn a_tool_s_capture_holds_one_non_blocking_reader_on_the_tool_s_output_pipe() {
    let scratch = Quoted::new();
    let inputs = inputs(scratch.path());
    let (own, go) = (scratch.path().join("pid"), scratch.path().join("go"));
    let body = format!(
        "echo $$ > {}; while [ ! -e {} ]; do sleep 0.01; done; echo out",
        shell_word(&own),
        shell_word(&go)
    );
    stand_in(&inputs, &body);
    let (mut turns, mut held) = (0, None);
    let mut clock = || {
        turns += 1;
        let pid = std::fs::read_to_string(&own).unwrap_or_default();
        if held.is_none() && pid.ends_with('\n') {
            let output = std::fs::read_link(format!("/proc/{}/fd/1", pid.trim())).unwrap();
            let flags = |entry: std::fs::DirEntry| {
                let on_it = std::fs::read_link(entry.path()).ok()? == output;
                on_it.then(|| status_flags(entry.file_name().to_str().unwrap()))
            };
            let fds = std::fs::read_dir("/proc/self/fd").unwrap();
            held = Some(
                fds.filter_map(|entry| flags(entry.ok()?))
                    .collect::<Vec<_>>(),
            );
            std::fs::write(&go, "").unwrap();
        }
        Some(turns)
    };
    let words: [&OsStr; 1] = ["word".as_ref()];
    let ended = tool(
        (&inputs, &sh()),
        &words,
        ("cell-out", 4096),
        (&mut clock, 120_000),
    );
    assert_eq!(ended, Ok((0, "out\n".to_owned())));
    let reader = libc::O_RDONLY | libc::O_NONBLOCK;
    let held: Vec<_> = (held.unwrap().iter())
        .map(|flags| flags & (libc::O_ACCMODE | libc::O_NONBLOCK))
        .collect();
    assert_eq!(held, [reader]);
    scratch.held();
}

const SIGNALLED: &str = "storage::device::spdk::hardware_tests::cell::tools_tests::a_stream_of_signals_does_not_hold_a_tool_s_capture_past_its_limit";
const AWAITED: &str = "storage::device::spdk::hardware_tests::cell::tools_tests::a_command_started_with_sigchld_ignored_keeps_its_children_until_it_waits";
#[cfg(kestrike_tsan)]
const BESIDE_ATOMICS: &str = "storage::device::spdk::hardware_tests::cell::tools_tests::each_child_executes_beside_threads_of_atomic_operations";
const LIMITED: &str = "storage::device::spdk::hardware_tests::cell::tools_tests::a_write_of_the_command_that_meets_the_file_size_limit_is_a_named_error_and_no_signal";
const FULL_STREAM: &str = "storage::device::spdk::hardware_tests::cell::commands_tests::a_refused_input_exits_2_where_the_error_stream_is_a_full_device";
const FULL_LAUNCH: &str = "storage::device::spdk::hardware_tests::cell::commands_tests::an_unstarted_launch_releases_its_record_where_the_error_stream_is_a_full_device";
const FULL_OWNER: &str = "storage::device::spdk::hardware_tests::cell::commands_tests::an_owner_s_cleanup_clears_its_mark_and_ends_1_where_the_error_stream_is_a_full_device";
const FULL_HOLD: &str = "storage::device::spdk::hardware_tests::cell::commands_tests::an_owner_whose_error_stream_is_a_full_device_reaches_its_hold_behind_an_unproven_stop";
const FULL_FILL: &str = "storage::device::spdk::hardware_tests::cell::commands_tests::a_fill_behind_a_refused_open_exits_1_where_the_error_stream_is_a_full_device";
const NO_IOMMU_LAUNCH: &str = "storage::device::spdk::hardware_tests::cell::commands_tests::start_submits_one_unit_with_its_kind_s_variables_once_and_unwinds_that_unit";
const DIGEST_MISMATCH: &str = "storage::device::spdk::hardware_tests::cell::commands_tests::start_exits_1_with_no_open_line_where_its_owner_confirms_another_workload_than_start_read";
const DIGEST_MATCH: &str = "storage::device::spdk::hardware_tests::cell::commands_tests::start_opens_where_its_owner_confirms_the_workload_start_read";
const DIGEST_HELD: &str = "storage::device::spdk::hardware_tests::cell::commands_tests::a_digest_case_reads_its_child_s_result_from_its_captured_output_and_the_descriptor_it_made";
const STALLED_MISMATCH: &str = "storage::device::spdk::hardware_tests::cell::commands_tests::a_start_whose_owner_confirms_another_workload_unwinds_ahead_of_a_stalled_diagnostic";
const STALLED_PRELAUNCH: &str = "storage::device::spdk::hardware_tests::cell::commands_tests::a_start_that_cannot_launch_hands_its_volume_back_ahead_of_a_stalled_diagnostic";
const IDENTITY: &str = "storage::device::spdk::hardware_tests::cell::commands_tests::each_command_forwards_the_process_s_own_identity_to_its_guard";
const UNRECORDED_START: &str = "storage::device::spdk::hardware_tests::cell::binding::kinds::tests::a_start_that_holds_no_record_of_its_bind_releases_nothing_and_leaves_a_replacement_standing";
const ENTRY_EXITS: &str = "storage::device::spdk::hardware_tests::cell::binding::kinds::tests::an_exit_2_of_each_entry_ends_with_its_own_case_path_and_its_two_variables";
pub(super) const KIND_GATE_ROWS: &str = "storage::device::spdk::hardware_tests::cell::binding::kinds::tests::the_measure_gate_refuses_each_word_but_the_stated_kind_s_at_exit_2_with_its_line_and_nothing_written";
const GATED_PLANS: &str = "storage::device::spdk::hardware_tests::gated::commands_tests::the_gated_owner_s_sizing_and_storage_plan_on_the_pair_they_are_given";
const UNFINISHED: &str = "storage::device::spdk::hardware_tests::cell::tools_tests::a_case_unfinished_at_the_launcher_s_limit_is_a_named_failure_and_its_process_is_reaped";
const FILTERED_MERGE: &str = super::merge_tests::FILTERED;
const OUTLIVED: &str = "storage::device::spdk::hardware_tests::cell::tools_tests::a_child_that_outlives_another_case_s_one_case_child_is_reaped_with_its_status";
const STARTED_MERGE: &str = super::merge_tests::STARTED;
const UNREAD_WRITER: &str = super::binding_tests::UNREAD_WRITER;
const LINGERING: &str = "storage::device::spdk::hardware_tests::cell::tools_tests::a_case_started_with_sigchld_ignored_stays_alive_and_ends_by_itself";
const STAYS: &str = "cell launcher fixture: stays alive as process ";
const ENDS: &str = "cell launcher fixture: ends by itself";
const LINGER: Duration = Duration::from_secs(3);
const OUTSTAYS: &str = "KESTRIKE_CELL_CASE_OUTSTAYS";

/// Restoring the default `SIGCHLD` disposition lets a process that inherited `SIG_IGN` collect its children's exit statuses.
fn this_process_reaps() {
    assert_eq!(children_awaited(), Ok(()));
    assert!(!ignored(libc::SIGCHLD));
}

/// After spawning a one-case child, a helper of this file waits up to `CHILD_WAIT` for it to exit.
pub(crate) const CHILD_WAIT: Duration = Duration::from_secs(60);

const LAUNCH: Duration = Duration::from_secs(60);
const REAP: Duration = Duration::from_secs(5);
const SLACK: Duration = Duration::from_secs(15);

/// `outlasting` budgets time for a starter to spawn its child, wait up to `wait` for it to exit, and still have time to kill it, reap it, and drain its pipes.
pub(crate) fn outlasting(wait: Duration) -> Duration {
    SLACK + LAUNCH + wait + REAP + crate::exact_child::DRAINS
}

pub(super) fn waitable(
    kind: libc::idtype_t,
    id: libc::id_t,
    more: libc::c_int,
) -> (libc::c_int, Option<i32>) {
    let mut info = std::mem::MaybeUninit::<libc::siginfo_t>::zeroed();
    let options = libc::WEXITED | libc::WNOHANG | libc::WNOWAIT | more;
    // SAFETY: `info` provides writable storage for one `siginfo_t`. `WNOHANG` makes `waitid` return immediately, and `WNOWAIT` leaves an exited child waitable.
    let waited = unsafe { libc::waitid(kind, id, info.as_mut_ptr(), options) };
    let error = io::Error::last_os_error().raw_os_error();
    (waited, error.filter(|_| waited == -1))
}

/// The child detects the starter's exit by polling its parent process ID.
fn stalled(starter: u32, most: Duration) -> bool {
    let began = Instant::now();
    while began.elapsed() < most {
        if std::os::unix::process::parent_id() != starter {
            return true;
        }
        std::thread::sleep(Duration::from_millis(50));
    }
    false
}

#[test]
fn a_stall_lasts_its_cap_under_the_real_parent_and_ends_at_once_for_another_id() {
    let parent = std::os::unix::process::parent_id();
    let cap = Duration::from_millis(200);
    let began = Instant::now();
    assert!(!stalled(parent, cap), "the parent of this process stands");
    assert!(began.elapsed() >= cap, "{:?}", began.elapsed());
    let began = Instant::now();
    assert!(
        stalled(parent ^ 1, CHILD_WAIT),
        "another ID than the parent's"
    );
    assert!(began.elapsed() < CHILD_WAIT, "{:?}", began.elapsed());
}

/// Runs `body` as case `id` in a one-case child of the test executable, which this process reaps.
pub(crate) fn in_a_child_this_process_reaps(id: &str, body: impl FnOnce()) {
    this_process_reaps();
    crate::exact_child::run(id, CHILD_WAIT, body);
}

pub(crate) trait ChildValue {
    fn of(value: &OsStr) -> &Self;
}

impl ChildValue for OsStr {
    fn of(value: &OsStr) -> &Self {
        value
    }
}

impl ChildValue for str {
    fn of(value: &OsStr) -> &Self {
        value
            .to_str()
            .expect("a child's environment value is UTF-8")
    }
}

pub(crate) fn child_env<'a, V: ChildValue + ?Sized>(
    env: &[(&'a str, &'a OsStr)],
) -> Vec<(&'a str, &'a V)> {
    env.iter()
        .map(|&(key, value)| (key, V::of(value)))
        .collect()
}

/// Runs only case `id` in a child with `env` and returns the lines the case reports.
///
/// # Panics
///
/// Panics unless the child reports its entry into `id` and its one case passes.
pub(crate) fn told_by_a_child_this_process_reaps(id: &str, env: &[(&str, &OsStr)]) -> Vec<String> {
    this_process_reaps();
    let child = crate::exact_child::ExactChild::spawn(id, child_env(env).as_slice()).unwrap();
    let outcome = child.finish(Instant::now() + CHILD_WAIT);
    let credited = crate::exact_child::credited(id, &outcome);
    assert!(credited, "{id} in a fresh child: {outcome:?}");
    let crate::exact_child::Outcome::Completed { reports } = outcome else {
        unreachable!("a credited outcome is a completed run");
    };
    reports
}

const BODY_RAN: &str = "the case's body ran";
const NOT_RUN: &str = "not run: this host refuses `unshare(CLONE_FILES)`";

/// Returns whether the body of case `id` ran in a one-case child started with `env` added to its command. The child must report exactly one of [`BODY_RAN`] and [`NOT_RUN`].
pub(crate) fn ran_in_a_child_this_process_reaps(id: &str, env: &[(&str, &OsStr)]) -> bool {
    let reports = told_by_a_child_this_process_reaps(id, env);
    let ends = reports.iter().map(String::as_str);
    let ends: Vec<&str> = ends
        .filter(|line| [BODY_RAN, NOT_RUN].contains(line))
        .collect();
    match ends[..] {
        [BODY_RAN] => true,
        [NOT_RUN] => false,
        _ => panic!("the child reports one end of its body: {reports:?}"),
    }
}

/// Runs `body` as case `id` in a one-case child with `env`, which this process reaps. `body` returns `false` where `unshare(CLONE_FILES)` is refused, and this process then prints [`NOT_RUN`].
///
/// # Panics
///
/// Panics before any spawn if the calling thread's name differs from `id`.
pub(crate) fn on_a_table_of_its_own_in_a_child(
    id: &str,
    env: &[(&str, &OsStr)],
    body: impl FnOnce() -> bool,
) {
    on_a_table_started_by(id, body, || ran_in_a_child_this_process_reaps(id, env));
}

fn on_a_table_started_by(id: &str, body: impl FnOnce() -> bool, started: impl FnOnce() -> bool) {
    let caller = std::thread::current();
    assert_eq!(
        caller.name(),
        Some(id),
        "the test on this thread declares another ID"
    );
    if crate::exact_child::is_child(id) {
        crate::exact_child::report(&crate::exact_child::entered(id));
        return crate::exact_child::report(if body() { BODY_RAN } else { NOT_RUN });
    }
    if !started() {
        eprintln!("{NOT_RUN}");
    }
}

/// Sets the signal state of a test executable between its fork and its exec: `SIGCHLD` and `SIGXFSZ` ignored, `SIGUSR1` and `SIGXFSZ` blocked.
fn launcher_s_signals() -> io::Result<()> {
    for signal in [libc::SIGCHLD, libc::SIGXFSZ] {
        // SAFETY: `SIG_IGN` installs no handler; the call changes the disposition of `signal` alone, in the forked child.
        if unsafe { libc::signal(signal, libc::SIG_IGN) } == libc::SIG_ERR {
            return Err(io::Error::last_os_error());
        }
    }
    masked(libc::SIG_BLOCK, libc::SIGUSR1)?;
    masked(libc::SIG_BLOCK, libc::SIGXFSZ)
}

/// Each launch starts with a fresh case environment: `launcher` clears both spellings of the inherited child marker and the `KESTRIKE_CELL_CASE_` settings.
pub(super) fn launcher(id: &str, said: &Path) -> Command {
    let mut launched = fresh(said);
    launched.args(["--exact", id, "--test-threads=1"]);
    launched
}

/// `fresh` is the test executable with no word, its standard error the new file `said`, and a case environment that holds neither spelling of the child marker and no `KESTRIKE_CELL_CASE_` setting.
pub(super) fn fresh(said: &Path) -> Command {
    let mut launched = Command::new(std::env::current_exe().unwrap());
    launched
        .env_remove("EXACT_CHILD")
        .env_remove("KESTRIKE_EXACT_CHILD")
        .stderr(File::create_new(said).unwrap());
    without_case_markers(&mut launched);
    launched
}

pub(super) fn without_case_markers(launched: &mut Command) {
    for (name, _) in std::env::vars_os() {
        if name.as_encoded_bytes().starts_with(b"KESTRIKE_CELL_CASE_") {
            launched.env_remove(name);
        }
    }
}

fn launcher_under_signals(id: &str, said: &Path, marker: Option<&str>) -> Command {
    use std::os::unix::process::CommandExt;
    let mut launched = launcher(id, said);
    if let Some(marker) = marker {
        launched.env(marker, "1");
    }
    // SAFETY: the closure runs in the forked child ahead of its exec and makes async-signal-safe calls alone: `signal`, the three calls of `masked`, and a read of `errno` where one fails. It allocates nothing and takes no lock. No safe call of `Command` sets a disposition for the started program.
    unsafe { launched.pre_exec(launcher_s_signals) };
    launched
}

fn launched_alone(
    id: &str,
    said: &Path,
    marker: Option<&str>,
    clock: Clock<'_>,
) -> Result<(ExitStatus, String), Ran> {
    let launched = launcher_under_signals(id, said, marker);
    super::units::ran(id, launched, true, clock)
}

fn launched_alone_within(
    id: &str,
    said: &Path,
    marker: Option<&str>,
    limit: Duration,
) -> Result<(ExitStatus, String), Ran> {
    let launched = launcher_under_signals(id, said, marker);
    super::units_tests::ran_within(id, launched, true, limit)
}

pub(super) fn error_stream(said: &Path) -> String {
    match std::fs::read(said) {
        Ok(bytes) => String::from_utf8_lossy(&bytes).into_owned(),
        Err(error) => format!("the case's error stream: {error}"),
    }
}

/// Cases that reach the writers of the cell's lines on a thread of libtest: the commands' diagnostics with their `OPEN` and `RELEASE` lines, the merge's and the measure's diagnostics, and an owner that a case starts as its child.
const TELLING: [&str; 6] = [
    FULL_LAUNCH,
    "storage::device::spdk::hardware_tests::cell::commands_tests::check_and_fill_behind_an_ended_owner_exit_1_without_reaching_the_socket",
    "storage::device::spdk::hardware_tests::cell::commands_tests::a_start_hands_its_unit_its_launch_and_waits_on_the_directory_it_holds",
    "storage::device::spdk::hardware_tests::cell::extend_tests::an_owner_held_behind_an_unwritten_mark_outlives_a_failed_start_s_unwind_and_keeps_its_device",
    "storage::device::spdk::hardware_tests::cell::merge_tests::a_removal_that_fails_behind_a_failed_publication_is_named_in_the_refusal",
    "storage::device::spdk::hardware_tests::cell::device_tests::a_rig_whose_pair_differs_from_its_authority_s_is_refused_with_no_driver_made_and_one_whose_pair_equals_it_reaches_the_registration",
];

/// `selected` runs `TELLING` in one process of the test executable, selected by name and four at a time, with `flag` as a further word. It returns what the process wrote to its standard output and to its standard error.
///
/// # Panics
///
/// `selected` panics where the process is unfinished at its limit or a case of it fails.
fn selected(scratch: &Path, flag: Option<&str>) -> (String, String) {
    let said = scratch.join(flag.unwrap_or("captured"));
    let mut harness = fresh(&said);
    harness.args(TELLING).arg("--test-threads=4").args(flag);
    harness.env_remove("RUST_TEST_NOCAPTURE");
    let cases = u64::try_from(TELLING.len()).unwrap();
    let limit = Duration::from_secs(cases * super::commands_tests::CHILD_LIMIT_S + 30);
    let ran = super::units_tests::ran_within("the selection", harness, true, limit);
    let said = error_stream(&said);
    let (status, printed) = ran.unwrap_or_else(|ran| panic!("{}\n{said}", String::from(ran)));
    let passed = format!("test result: ok. {cases} passed; 0 failed; 0 ignored;");
    let passed = status.success() && printed.contains(&passed);
    assert!(passed, "{status:?}\n{printed}\n{said}");
    (printed, said)
}

/// Each entry is selected by its name as a filter, with neither `--exact` nor `--nocapture`, and with no variable of the cell: it exits 2 and its usage text stands on the error stream of its process.
#[test]
fn a_command_entry_started_by_a_filter_alone_writes_its_usage_to_its_own_error_stream() {
    assert_eq!(children_awaited(), Ok(()));
    let scratch = Scratch::new();
    let both_forms = [
        ("commands::stop", "cell: ", "commands::<case>"),
        ("measure::measure", "measure: ", "measure::measure"),
        ("merge::merge", "merge: ", "merge::merge"),
    ];
    let other_kinds = [
        ("binding::kinds::stop", "cell: ", "binding::kinds::stop"),
        (
            "binding::kinds::measure",
            "measure: ",
            "binding::kinds::measure",
        ),
    ];
    let head_form = include_str!("binding.rs") != include_str!("binding_start.rs");
    let entries = (both_forms.into_iter()).chain(other_kinds.into_iter().filter(|_| head_form));
    for (row, (entry, by, usage)) in entries.enumerate() {
        let said = scratch.path().join(format!("stderr-{row}"));
        let mut command = fresh(&said);
        let cell = "storage::device::spdk::hardware_tests::cell";
        let case = format!("{cell}::{entry}");
        command.args(["--ignored", &case, "--test-threads=1"]);
        command.env_remove("RUST_TEST_NOCAPTURE");
        for (name, _) in std::env::vars_os() {
            if name.as_encoded_bytes().starts_with(b"KESTRIKE_CELL_") {
                command.env_remove(name);
            }
        }
        let ran =
            super::commands_tests::ran_as_a_child(&case, command, true, super::measure::clock_us);
        let said = error_stream(&said);
        let (status, printed) = ran.unwrap_or_else(|ran| panic!("{}\n{said}", String::from(ran)));
        assert_eq!(status.code(), Some(2), "{entry}:\n{printed}\n{said}");
        assert!(said.starts_with(by), "{entry}: {said}");
        let run = format!("  <test executable> --ignored --exact {cell}::{usage} --nocapture\n");
        assert!(said.contains(&run), "{entry}: {said}");
    }
}

const UNHELD: &str = "KESTRIKE_CELL_CASE_UNHELD_LINE";

/// The start routine of a thread that the C library makes, which holds no capture of libtest.
extern "C" fn tells(_: *mut libc::c_void) -> *mut libc::c_void {
    super::said::written(&"a line of a thread outside libtest's capture");
    std::ptr::null_mut()
}

/// The child is a harness whose standard error is the full device. A panic that left `tells` would abort the child, so its passing run shows that the refused write stopped no caller.
#[test]
fn a_line_of_a_thread_outside_libtest_s_capture_continues_where_the_error_stream_is_a_full_device()
{
    let case = "storage::device::spdk::hardware_tests::cell::tools_tests::a_line_of_a_thread_outside_libtest_s_capture_continues_where_the_error_stream_is_a_full_device";
    if std::env::var_os(UNHELD).is_some() {
        let mut thread = std::mem::MaybeUninit::uninit();
        // SAFETY: `thread` is writable storage for one thread handle, the attributes are the defaults, and `tells` reads no argument.
        let made = unsafe {
            libc::pthread_create(
                thread.as_mut_ptr(),
                std::ptr::null(),
                tells,
                std::ptr::null_mut(),
            )
        };
        assert_eq!(made, 0, "premise: the thread starts");
        // SAFETY: `pthread_create` returned 0, so it wrote the handle of a joinable thread that no other call joins.
        let joined = unsafe { libc::pthread_join(thread.assume_init(), std::ptr::null_mut()) };
        assert_eq!(joined, 0);
        return;
    }
    assert_eq!(children_awaited(), Ok(()));
    let mut harness = Command::new(std::env::current_exe().unwrap());
    harness.args([case, "--test-threads=1"]).env(UNHELD, "1");
    harness.env_remove("RUST_TEST_NOCAPTURE");
    harness
        .env_remove("EXACT_CHILD")
        .env_remove("KESTRIKE_EXACT_CHILD");
    harness.stderr(super::commands_tests::full_device());
    let ran = super::commands_tests::ran_as_a_child(case, harness, true, super::measure::clock_us);
    let (status, printed) = ran.unwrap_or_else(|ran| panic!("{}", String::from(ran)));
    let passed = status.success() && printed.contains("test result: ok. 1 passed; 0 failed");
    assert!(passed, "{status:?}\n{printed}");
}

/// The run under `--nocapture` is the control: there the same cases put the cell's lines on both streams of their process, so the first run's streams are quiet because libtest's capture holds those lines.
#[test]
fn a_harness_of_a_selection_writes_libtest_s_lines_alone_to_its_two_streams() {
    assert_eq!(children_awaited(), Ok(()));
    let scratch = Scratch::new();
    let (printed, said) = selected(scratch.path(), None);
    assert_eq!(said, "", "the harness's standard error");
    let running = format!("running {} tests", TELLING.len());
    let outcome = |(name, rest): (&str, &str)| {
        let slow = "has been running for over 60 seconds";
        TELLING.contains(&name) && (rest == "... ok" || rest == slow)
    };
    let own = |line: &str| {
        let case = line.strip_prefix("test ");
        let case = case.and_then(|rest| rest.split_once(' '));
        let summary = line.starts_with("test result: ok. ");
        line.is_empty() || line == running || summary || case.is_some_and(outcome)
    };
    let foreign: Vec<&str> = printed.lines().filter(|line| !own(line)).collect();
    assert_eq!(foreign, Vec::<&str>::new(), "the harness's standard output");
    for name in TELLING {
        let whole = format!("test {name} ... ok");
        let outcomes = printed.lines().filter(|line| *line == whole).count();
        assert_eq!(outcomes, 1, "{name}:\n{printed}");
    }
    let (printed, said) = selected(scratch.path(), Some("--nocapture"));
    let told = [
        "cell: the owner of start 1 has ended with status 0\n",
        "\nmerge: ",
        "\nmeasure: ",
    ];
    for line in told {
        assert!(said.contains(line), "the error stream lacks {line:?}");
    }
    for tag in ["\nRELEASE {", "\nOPEN {"] {
        assert!(printed.contains(tag), "{tag:?}:\n{printed}");
    }
}

const INSTALLS: &str = "premise: this thread installs";
const REFUSALS: [libc::c_int; 2] = [libc::EPERM, libc::ENOSYS];

/// The probe treats a line of the panic text that contains `INSTALLS` and ends with the OS error text for `EPERM` or `ENOSYS` as a host refusal. It propagates an install panic whose line ends with the OS error text for `EINVAL`.
fn refused(said: &str) -> bool {
    let named = |line: &str, code: &libc::c_int| {
        let error = io::Error::from_raw_os_error(*code);
        line.ends_with(&error.to_string())
    };
    let installs = |line: &str| line.contains(INSTALLS);
    (said.lines().filter(|line| installs(line)))
        .any(|line| REFUSALS.iter().any(|code| named(line, code)))
}

/// `probed` runs `probe` on its own thread and waits up to `limit` for its value. It returns `Err` for the host's seccomp refusal when `refused` holds for the probe's `String` or `&str` panic payload.
///
/// # Panics
///
/// `probed` panics on timeout. It resumes every probe panic except one with a `String` or `&str` payload for which `refused` holds.
fn probed<T: Send + 'static>(
    limit: Duration,
    probe: impl FnOnce() -> T + Send + 'static,
) -> Result<T, String> {
    let (done, ended) = channel();
    std::thread::spawn(move || {
        let ended = std::panic::catch_unwind(std::panic::AssertUnwindSafe(probe));
        done.send(ended).is_ok()
    });
    let panic = match ended.recv_timeout(limit) {
        Ok(Ok(value)) => return Ok(value),
        Ok(Err(panic)) => panic,
        Err(error) => panic!("the probe thread is unfinished at {limit:?}: {error}"),
    };
    let said = panic.downcast_ref::<String>().map(String::as_str);
    match said.or_else(|| panic.downcast_ref::<&str>().copied()) {
        Some(said) if refused(said) => Err("this host refuses a seccomp filter".to_owned()),
        _ => std::panic::resume_unwind(panic),
    }
}

/// `filter_premise` returns `Ok` when the probe reports within `limit` that both `socketpair` and `socket` succeeded under the filter for an empty call list.
pub(crate) fn filter_premise(limit: Duration) -> Result<(), String> {
    use std::os::unix::net::{UnixDatagram, UnixStream};
    let admitted = probed(limit, || {
        refuse_calls(&[]);
        (UnixStream::pair().is_ok(), UnixDatagram::unbound().is_ok())
    })?;
    assert_eq!(admitted, (true, true), "the filter of no call");
    Ok(())
}

/// The launcher ignores `SIGCHLD` and `SIGXFSZ` and blocks `SIGUSR1` and `SIGXFSZ` to check that each listed case establishes the signal state its one-case child requires.
#[test]
fn a_case_that_runs_a_child_passes_under_a_launcher_s_own_signal_state() {
    assert_eq!(children_awaited(), Ok(()));
    let both_forms = [
        (SIGNALLED, 1),
        (AWAITED, 1),
        (LIMITED, 1),
        (FULL_STREAM, 4),
        (FULL_LAUNCH, 1),
        (FULL_OWNER, 1),
        (FULL_HOLD, 1),
        (FULL_FILL, 2),
        (NO_IOMMU_LAUNCH, 3),
        (DIGEST_MISMATCH, 1),
        (DIGEST_MATCH, 1),
        (DIGEST_HELD, 3),
        (STALLED_MISMATCH, 1),
        (STALLED_PRELAUNCH, 2),
        (IDENTITY, 5),
        (UNFINISHED, 2),
        (FILTERED_MERGE, 1),
        (OUTLIVED, 3),
        (STARTED_MERGE, 2),
        (UNREAD_WRITER, 4),
    ];
    let head_form = include_str!("binding.rs") != include_str!("binding_start.rs");
    let other_kinds = [
        (UNRECORDED_START, 6),
        (ENTRY_EXITS, 5),
        (KIND_GATE_ROWS, 2),
        (GATED_PLANS, 2),
    ]
    .into_iter()
    .filter(|_| head_form);
    let listed: Vec<(&str, u64)> = both_forms.into_iter().chain(other_kinds).collect();
    let most = listed.iter().map(|(_, children)| *children).max().unwrap();
    let limit = Duration::from_secs(most * super::commands_tests::CHILD_LIMIT_S + 30);
    for (id, _) in listed {
        let premise = match id {
            FULL_OWNER => super::commands_tests::owner_cleanup_premise(),
            IDENTITY => super::commands_tests::identity_premise(),
            FILTERED_MERGE | GATED_PLANS => filter_premise(limit),
            _ => Ok(()),
        };
        if let Err(premise) = premise {
            eprintln!("skipped: {id}: {premise}");
            continue;
        }
        let scratch = Scratch::new();
        let said = scratch.path().join("stderr");
        let ran = launched_alone_within(id, &said, None, limit);
        let said = error_stream(&said);
        let (status, printed) =
            ran.unwrap_or_else(|ran| panic!("{id}: {}\n{said}", String::from(ran)));
        let passed = status.success() && printed.contains("test result: ok. 1 passed; 0 failed");
        assert!(passed, "{id}: {status:?}\n{printed}\n{said}");
        let as_child = super::commands_tests::lines_of(&printed, super::commands_tests::ENDED);
        assert!(as_child.is_empty(), "{id}: run as its own child\n{printed}");
    }
}

#[test]
fn a_child_that_outlives_another_case_s_one_case_child_is_reaped_with_its_status() {
    const MARKED: &str = "KESTRIKE_CELL_CASE_OUTLIVED";
    let body = || std::thread::sleep(Duration::from_millis(500));
    if crate::exact_child::is_child(OUTLIVED) {
        return in_a_child_this_process_reaps(OUTLIVED, body);
    }
    if std::env::var_os(MARKED).is_none() {
        assert_eq!(children_awaited(), Ok(()));
        let scratch = Scratch::new();
        let said = scratch.path().join("stderr");
        let limit = outlasting(CHILD_WAIT);
        let ran = launched_alone_within(OUTLIVED, &said, Some(MARKED), limit);
        let said = error_stream(&said);
        let (status, printed) = ran.unwrap_or_else(|ran| panic!("{}\n{said}", String::from(ran)));
        let passed = status.success() && printed.contains("test result: ok. 1 passed; 0 failed");
        assert!(passed, "{status:?}\n{printed}\n{said}");
        return;
    }
    let launched = (
        ignored(libc::SIGCHLD),
        ignored(libc::SIGXFSZ),
        listed("SigBlk:", libc::SIGUSR1),
        listed("SigBlk:", libc::SIGXFSZ),
    );
    assert_eq!(
        launched,
        (true, true, true, true),
        "premise: the launcher starts the marked process with SIGCHLD and SIGXFSZ ignored and SIGUSR1 and SIGXFSZ blocked"
    );
    let other = std::thread::spawn(|| {
        let began = Instant::now();
        while ignored(libc::SIGCHLD) {
            let waited = began.elapsed();
            assert!(waited < Duration::from_secs(20), "{waited:?}");
            std::thread::sleep(Duration::from_millis(5));
        }
        assert_eq!(children_awaited(), Ok(()));
        let mut outliving = Command::new("/bin/sh");
        outliving.args(["-c", "sleep 2; exit 3"]);
        outliving.stderr(Stdio::null());
        let limit = Duration::from_secs(30);
        let ran = super::units_tests::ran_within("the outliving child", outliving, false, limit);
        ran.map_err(String::from)
    });
    in_a_child_this_process_reaps(OUTLIVED, body);
    let ran = other.join().unwrap();
    assert!(!ignored(libc::SIGCHLD));
    assert_eq!(ran.map(|(status, _)| status.code()), Ok(Some(3)));
}

#[test]
fn a_starter_s_limit_covers_its_child_s_launch_its_wait_the_reap_and_both_pipe_drains() {
    for wait_s in [2, 5, 60] {
        let bounds = Duration::from_secs(60 + wait_s + 5 + 2 * 5);
        let limit = outlasting(Duration::from_secs(wait_s));
        assert!(
            limit > bounds,
            "a wait of {wait_s} s: {limit:?} against {bounds:?}"
        );
    }
}

const STALLS: &str = "KESTRIKE_CELL_CASE_STALLS";

#[test]
fn a_starter_whose_one_case_child_stalls_ends_and_reaps_it_inside_a_limit_that_outlasts_its_wait() {
    const NAME: &str = concat!(
        "storage::device::spdk::hardware_tests::cell::tools_tests::",
        "a_starter_whose_one_case_child_stalls_ends_and_reaps_it_inside_a_limit_that_outlasts_its_wait",
    );
    const WAIT: Duration = Duration::from_secs(5);
    if crate::exact_child::is_child(NAME) {
        let starter = std::os::unix::process::parent_id();
        crate::exact_child::report(&crate::exact_child::entered(NAME));
        let _ = stalled(starter, 4 * outlasting(WAIT));
        return;
    }
    if std::env::var_os(STALLS).is_some() {
        this_process_reaps();
        let ended = ended_by(NAME, &[], WAIT);
        let entry = crate::exact_child::entered(NAME);
        let stalled =
            |outcome: &String| outcome.starts_with("stalled\n") && outcome.contains(&entry);
        let stalled = ended.as_ref().is_err_and(stalled);
        assert!(stalled, "the supervisor's outcome: {ended:?}");
        let none = (-1, Some(libc::ECHILD));
        return assert_eq!(waitable(libc::P_ALL, 0, 0), none, "the starter's children");
    }
    assert_eq!(children_awaited(), Ok(()));
    let scratch = Scratch::new();
    let said = scratch.path().join("stderr");
    let mut starter = launcher(NAME, &said);
    starter.arg("--nocapture").env(STALLS, "starter");
    let ran = super::units_tests::ran_within(NAME, starter, true, outlasting(WAIT));
    let said = error_stream(&said);
    let (status, printed) = ran.unwrap_or_else(|ran| panic!("{}\n{said}", String::from(ran)));
    let passed = status.success() && printed.contains("test result: ok. 1 passed; 0 failed");
    assert!(passed, "{status:?}\n{printed}\n{said}");
}

#[test]
fn a_stalled_child_ends_once_the_process_that_started_it_has_ended() {
    use std::io::BufRead;
    const NAME: &str = concat!(
        "storage::device::spdk::hardware_tests::cell::tools_tests::",
        "a_stalled_child_ends_once_the_process_that_started_it_has_ended",
    );
    const ABANDONED: &str = "KESTRIKE_CELL_CASE_ABANDONED";
    const STALLS_UNDER: &str = "the child read its starter's process ID";
    const ENDED: &str = "the stalled child ended behind its starter";
    const BESIDE: &str = concat!(
        "storage::device::spdk::hardware_tests::cell::tools_tests::",
        "a_starter_s_limit_covers_its_child_s_launch_its_wait_the_reap_and_both_pipe_drains",
    );
    let role = std::env::var_os(ABANDONED);
    match role.as_deref().map(|role| (role.to_str(), role)) {
        Some((Some("child"), _)) => {
            let starter = std::os::unix::process::parent_id();
            eprintln!("{STALLS_UNDER}");
            if stalled(starter, 2 * CHILD_WAIT) {
                crate::exact_child::report(ENDED);
            }
            return;
        }
        Some((Some("starter"), _)) => {
            let mut child = Command::new(std::env::current_exe().unwrap());
            child.args(["--exact", NAME, "--nocapture", "--test-threads=1"]);
            child.env(ABANDONED, "child").stdin(Stdio::null());
            child.stderr(Stdio::piped());
            let mut quiet = super::binding::spawn_quiet();
            let spawned = super::binding::spawned(&mut quiet, child.stdout(Stdio::inherit()));
            drop(quiet);
            let erred = spawned.unwrap().stderr.take().unwrap();
            let mut entered = String::new();
            let read = io::BufReader::new(erred).read_line(&mut entered);
            assert!(read.is_ok() && entered.trim_end() == STALLS_UNDER);
            return;
        }
        Some((_, other)) => panic!("the case takes no role {other:?}"),
        None => {}
    }
    assert_eq!(children_awaited(), Ok(()));
    let scratch = Scratch::new();
    let said = scratch.path().join("stderr");
    let mut starter = fresh(&said);
    starter.args(["--exact", NAME, BESIDE, "--test-threads=1", "--nocapture"]);
    starter.env(ABANDONED, "starter");
    let ran = super::units_tests::ran_within(NAME, starter, true, CHILD_WAIT);
    let said = error_stream(&said);
    let (status, printed) = ran.unwrap_or_else(|ran| panic!("{}\n{said}", String::from(ran)));
    let behind = printed.split_once("test result: ok. 2 passed; 0 failed");
    let ended = behind.is_some_and(|(_, behind)| behind.contains(ENDED));
    assert!(
        status.success() && ended,
        "the child reports behind the starter's summary of its two cases: {status:?}\n{printed}\n{said}"
    );
    let said = scratch.path().join("shared");
    let mut shared = fresh(&said);
    shared.args(["--exact", NAME, BESIDE, "--test-threads=1"]);
    shared.env(ABANDONED, "another role");
    let ran = super::units_tests::ran_within("a shared harness", shared, true, CHILD_WAIT);
    let said = error_stream(&said);
    let (status, printed) = ran.unwrap_or_else(|ran| panic!("{}\n{said}", String::from(ran)));
    let whole = printed.contains("test result: FAILED. 1 passed; 1 failed");
    assert!(
        status.code() == Some(101) && whole,
        "a harness of two cases under an unknown role: {status:?}\n{printed}\n{said}"
    );
}

#[test]
fn the_table_helper_refuses_an_id_its_calling_thread_does_not_carry_ahead_of_its_start_of_a_child()
{
    const NAME: &str = concat!(
        "storage::device::spdk::hardware_tests::cell::tools_tests::",
        "the_table_helper_refuses_an_id_its_calling_thread_does_not_carry_ahead_of_its_start_of_a_child",
    );
    use std::sync::atomic::{AtomicUsize, Ordering};
    let starts = AtomicUsize::new(0);
    let started = || {
        starts.fetch_add(1, Ordering::SeqCst);
        true
    };
    let unentered = || -> bool { panic!("the body runs in a child of the case alone") };
    let misnamed = std::thread::Builder::new().name("another-case".to_owned());
    let ended = std::thread::scope(|scope| {
        let call = || on_a_table_started_by(NAME, unentered, started);
        misnamed.spawn_scoped(scope, call).unwrap().join()
    });
    let refused = ended.map_err(|panic| panic.downcast::<String>().ok().map(|text| *text));
    let refused = refused.err().flatten().unwrap_or_default();
    let another = "the test on this thread declares another ID";
    assert!(refused.contains(another), "the helper's end: {refused:?}");
    let behind = starts.load(Ordering::SeqCst);
    assert_eq!(behind, 0, "the starts of a child behind the refusal");
    on_a_table_started_by(NAME, unentered, started);
    let carried = starts.load(Ordering::SeqCst);
    assert_eq!(carried, 1, "premise: a caller that carries the ID starts");
}

/// The launcher clears both inherited spellings of the one-case child marker: `EXACT_CHILD` and `KESTRIKE_EXACT_CHILD`.
#[test]
fn the_case_launcher_removes_both_spellings_of_the_child_marker() {
    let scratch = Scratch::new();
    let launched = launcher(LINGERING, &scratch.path().join("stderr"));
    let removed = |name: &str| {
        let mut changes = launched.get_envs();
        changes.any(|(key, value)| key == OsStr::new(name) && value.is_none())
    };
    assert!(removed("EXACT_CHILD"));
    assert!(removed("KESTRIKE_EXACT_CHILD"));
}

#[test]
fn a_probe_s_fault_other_than_a_refused_filter_fails_its_caller() {
    use std::panic::{AssertUnwindSafe, catch_unwind};
    let limit = Duration::from_secs(20);
    assert_eq!(probed(limit, || 7), Ok(7));
    let host = |code: libc::c_int| io::Error::from_raw_os_error(code);
    let skipped = "this host refuses a seccomp filter".to_owned();
    for (said, code) in [
        ("a seccomp filter", libc::EPERM),
        ("its filter", libc::ENOSYS),
    ] {
        let refused = probed(limit, move || {
            assert_eq!(-1, 0, "{INSTALLS} {said}: {}", host(code));
        });
        assert_eq!(refused, Err::<(), _>(skipped.clone()), "{said}");
    }
    let unloaded = format!("{INSTALLS} a seccomp filter: {}", host(libc::EINVAL));
    let text = unloaded.clone();
    let faulted = catch_unwind(|| probed(limit, move || assert_eq!(-1, 0, "{text}")));
    let said = faulted.unwrap_err();
    let said = said.downcast_ref::<String>().unwrap();
    assert!(
        said.contains(&unloaded) && said.ends_with("right: 0"),
        "{said}"
    );
    let unset = format!(
        "premise: this thread sets no_new_privs: {}",
        host(libc::EPERM)
    );
    let text = unset.clone();
    let faulted = catch_unwind(|| probed(limit, move || assert_eq!(-1, 0, "{text}")));
    let said = faulted.unwrap_err();
    let said = said.downcast_ref::<String>().unwrap();
    assert!(
        said.contains(&unset) && said.ends_with("right: 0"),
        "{said}"
    );
    let faulted = catch_unwind(|| probed::<()>(limit, || panic!("another fault")));
    let said = faulted.unwrap_err();
    assert_eq!(said.downcast_ref::<&str>(), Some(&"another fault"));
    let (release, held) = channel::<()>();
    let waits = AssertUnwindSafe(move || held.recv().is_err());
    let late = catch_unwind(|| probed(Duration::from_millis(50), waits));
    drop(release);
    let said = late.unwrap_err();
    let said = said.downcast_ref::<String>().unwrap();
    assert!(
        said.starts_with("the probe thread is unfinished at"),
        "{said}"
    );

    struct Held(std::sync::mpsc::Receiver<()>);
    impl Drop for Held {
        fn drop(&mut self) {
            let _ = self.0.recv_timeout(Duration::from_secs(10));
        }
    }
    thread_local! {
        static HELD: std::cell::RefCell<Option<Held>> = const { std::cell::RefCell::new(None) };
    }
    let (release, held) = channel::<()>();
    let lingers = AssertUnwindSafe(move || {
        HELD.with(|slot| *slot.borrow_mut() = Some(Held(held)));
        panic!("a fault ahead of a slow exit")
    });
    let began = Instant::now();
    let faulted = catch_unwind(|| probed::<()>(limit, lingers));
    let returned = began.elapsed();
    drop(release);
    let said = faulted.unwrap_err();
    assert_eq!(
        said.downcast_ref::<&str>(),
        Some(&"a fault ahead of a slow exit")
    );
    assert!(returned < Duration::from_secs(5), "{returned:?}");
}

fn bound_as_word(ahead: &[&str], operand: &[&str]) -> bool {
    let [name] = operand else {
        return false;
    };
    let word = ["libc", "::", "c_ulong"];
    ahead.split(|token| *token == ";").any(|statement| {
        let from = statement.iter().rposition(|token| *token == "let");
        let statement = from.map_or(&[][..], |from| &statement[from + 1..]);
        let Some(equals) = statement.iter().position(|token| *token == "=") else {
            return false;
        };
        let (left, value) = (&statement[..equals], &statement[equals + 1..]);
        let colon = left.iter().position(|token| *token == ":");
        let (pattern, annotation) =
            colon.map_or((left, &[][..]), |at| (&left[..at], &left[at + 1..]));
        let typed = annotation.windows(3).any(|run| run == word)
            && (annotation.iter())
                .all(|token| matches!(*token, "(" | ")" | "," | "libc" | "::" | "c_ulong"));
        let converted = value.starts_with(&["libc", "::", "c_ulong", "::", "from"])
            || value.ends_with(&["as", "libc", "::", "c_ulong"]);
        pattern.contains(name) && (typed || converted)
    })
}

/// `prctl_operands` counts top-level arguments in tokenized `prctl` calls, treating nested delimiters as part of an argument.
fn prctl_operands(text: &str) -> Vec<(usize, usize, usize)> {
    let tokens = crate::oracle::guard_tests::tokens(text);
    let mut found = Vec::new();
    for at in 0..tokens.len() {
        if tokens[at] != "prctl" || tokens.get(at + 1) != Some(&"(") {
            continue;
        }
        let (mut depth, mut from) = (0_usize, at + 2);
        let mut operands: Vec<&[&str]> = Vec::new();
        for (ahead, token) in tokens[at + 1..].iter().enumerate() {
            let here = at + 1 + ahead;
            match *token {
                "(" | "[" | "{" => depth += 1,
                ")" | "]" | "}" => depth -= 1,
                _ => {}
            }
            if depth == 0 || (depth == 1 && *token == ",") {
                operands.extend((from < here).then(|| &tokens[from..here]));
                from = here + 1;
            }
            if depth == 0 {
                break;
            }
        }
        let function = tokens[..at].iter().rposition(|token| *token == "fn");
        let ahead = &tokens[function.unwrap_or(0)..at];
        let words = operands.iter().skip(1);
        let words = words
            .filter(|operand| bound_as_word(ahead, operand))
            .count();
        let line = text[..tokens[at].as_ptr() as usize - text.as_ptr() as usize]
            .matches('\n')
            .count();
        found.push((line + 1, operands.len(), words));
    }
    found
}

#[test]
fn every_prctl_call_in_the_cell_s_sources_passes_the_option_and_four_operands_of_the_word_type() {
    let cell = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("src/storage/device/spdk/hardware_tests/cell");
    let mut tree = Vec::new();
    crate::oracle::guard_tests::sources(&cell, &cell, &mut tree);
    let calls = tree.iter().flat_map(|(path, text)| {
        let read = prctl_operands(text).into_iter();
        read.map(move |(line, operands, words)| (path.as_str(), line, operands, words))
    });
    let calls: Vec<(&str, usize, usize, usize)> = calls.collect();
    let other: Vec<_> = (calls.iter())
        .filter(|call| (call.2, call.3) != (5, 4))
        .collect();
    assert_eq!(other, Vec::<&(&str, usize, usize, usize)>::new());
    let installer = calls.iter().filter(|call| call.0 == "binding_start.rs");
    assert_eq!(
        installer.count(),
        2,
        "the scan reads the start form's two calls"
    );
    let two = "fn made() { unsafe { libc::prctl(option, mode, &raw const program) }; }";
    assert_eq!(prctl_operands(two), [(1, 3, 0)]);
    let made = "fn made() {\n    let (set, unused): (libc::c_ulong, libc::c_ulong) = (1, 0);\n    let mode = libc::c_ulong::from(libc::SECCOMP_MODE_FILTER);\n    let address = (&raw const program).expose_provenance() as libc::c_ulong;\n    libc::prctl(\n        option,\n        mode,\n        address,\n        unused,\n        unused,\n    );\n    libc::prctl(option, set, &raw const program, unused, 0);\n}\nfn other() {\n    libc::prctl(option, mode, address, unused, unused);\n}";
    assert_eq!(prctl_operands(made), [(5, 5, 4), (12, 5, 2), (15, 5, 0)]);
}

/// The launcher takes each inherited `KESTRIKE_CELL_CASE_` setting out of the environment of the case it starts. A
/// launcher that left `DIGEST_LAUNCH` there would start that case as the digest child, which passes and prints
/// `ENDED`.
#[test]
fn the_case_launcher_scrubs_an_inherited_case_marker() {
    use super::commands_tests::{CHILD_LIMIT_S, DIGEST_LAUNCH, ENDED, lines_of};
    const CASE: &str = concat!(
        "storage::device::spdk::hardware_tests::cell::tools_tests::",
        "the_case_launcher_scrubs_an_inherited_case_marker",
    );
    const LIMIT_S: u64 = CHILD_LIMIT_S + 10;

    assert_eq!(children_awaited(), Ok(()));
    if !crate::exact_child::is_child(CASE) {
        let scratch = Scratch::new();
        let made = scratch.path().join("made");
        super::owner_tests::private(&made);
        let made = made.as_os_str();
        let inherited = [(DIGEST_LAUNCH, made), ("TMPDIR", made)];
        let inherited = child_env(&inherited);
        let child = crate::exact_child::ExactChild::spawn(CASE, inherited.as_slice()).unwrap();
        let outcome = child.finish(Instant::now() + Duration::from_secs(LIMIT_S));
        assert!(crate::exact_child::credited(CASE, &outcome), "{outcome:?}");
        return;
    }

    let marker = std::env::var_os(DIGEST_LAUNCH).expect("the launcher inherited the marker");
    let marker = Path::new(&marker);
    assert!(marker.is_absolute() && marker.is_dir(), "{marker:?}");
    assert_eq!(std::env::temp_dir(), marker, "the digest child's premise");
    crate::exact_child::report(&crate::exact_child::entered(CASE));
    let scratch = Scratch::new();
    let said = scratch.path().join("stderr");
    let limit = Duration::from_secs(LIMIT_S - 5);
    let ran = launched_alone_within(DIGEST_MISMATCH, &said, None, limit);
    let (status, printed) = ran.unwrap_or_else(|ran| panic!("{}", String::from(ran)));
    let passed = status.success() && printed.contains("test result: ok. 1 passed; 0 failed");
    assert!(
        passed,
        "{DIGEST_MISMATCH}: {status}\n{printed}\n{}",
        error_stream(&said)
    );
    let as_child = lines_of(&printed, ENDED);
    assert!(as_child.is_empty(), "run as the digest child: {printed}");
}

#[test]
fn a_digest_case_refuses_a_stale_child_marker_before_reporting_a_result() {
    use super::commands_tests::{DIGEST_LAUNCH, ENDED, lines_of, ran_as_a_child};

    assert_eq!(children_awaited(), Ok(()));
    let scratch = Scratch::new();
    let missing = scratch.path().join("absent");
    let rows = [
        (
            OsStr::new("stale"),
            "expected an absolute scratch directory",
        ),
        (missing.as_os_str(), "inspect scratch directory"),
    ];
    for id in [DIGEST_MISMATCH, DIGEST_MATCH, DIGEST_HELD] {
        for (marker, reason) in rows {
            let mut child = Command::new(std::env::current_exe().unwrap());
            child
                .args(["--exact", id, "--test-threads=1"])
                .env(DIGEST_LAUNCH, marker)
                .stderr(Stdio::null());
            let ran = ran_as_a_child(id, child, true, super::measure::clock_us);
            let (status, out) = ran.unwrap();
            assert!(!status.success(), "{id} accepted {marker:?}:\n{out}");
            assert!(out.contains(&format!("{DIGEST_LAUNCH}: {reason}")), "{out}");
            assert!(lines_of(&out, ENDED).is_empty(), "{out}");
        }
    }
}

#[test]
fn a_case_started_with_sigchld_ignored_stays_alive_and_ends_by_itself() {
    if !ignored(libc::SIGCHLD) {
        return;
    }
    let mut stream = io::stderr();
    writeln!(stream, "{STAYS}{}", std::process::id()).unwrap();
    if std::env::var_os(OUTSTAYS).is_some() {
        std::thread::sleep(Duration::from_secs(super::commands_tests::CHILD_LIMIT_S));
        panic!("no launcher ended the fixture inside the child limit");
    }
    std::thread::sleep(LINGER);
    writeln!(stream, "{ENDS}").unwrap();
}

/// `lingering` takes the process number from a complete line alone, so a line the fixture is still writing gives no number.
fn lingering(said: &Path) -> Option<u32> {
    let text = std::fs::read_to_string(said).ok()?;
    let (whole, _) = text.rsplit_once('\n')?;
    let mut numbers = whole.lines().filter_map(|line| line.strip_prefix(STAYS));
    numbers.next()?.parse().ok()
}

/// `own_child` returns the state letter of process `id` when this process is its parent; `Z` marks an exited child that awaits its parent's wait. It returns `Ok(None)` when `/proc` holds no entry for `id` or the entry names another parent.
fn own_child(id: u32) -> Result<Option<char>, String> {
    let stat = match std::fs::read_to_string(format!("/proc/{id}/stat")) {
        Ok(stat) => stat,
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(None),
        Err(error) => return Err(format!("/proc/{id}/stat: {error}")),
    };
    let fields = stat.rsplit_once(") ").map(|(_, fields)| fields.split(' '));
    let mut fields = fields.ok_or_else(|| format!("/proc/{id}/stat: {stat}"))?;
    let state = fields.next().and_then(|state| state.chars().next());
    let parent = fields.next().and_then(|parent| parent.parse::<u32>().ok());
    match (state, parent) {
        (Some(state), Some(parent)) => Ok((parent == std::process::id()).then_some(state)),
        _ => Err(format!("/proc/{id}/stat: {stat}")),
    }
}

/// `Alive` records the instant `first_line_reading` detects the fixture's first line, the process ID named by that line, and the result of `own_child` for that process at detection.
type Alive = (Instant, u32, Result<Option<char>, String>);

/// `first_line_reading` calls `waited` only while `alive` is `None`. If `waited` returns `None` or reports at least `CHILD_LIMIT_S` seconds in microseconds since child start, `first_line_reading` returns `None` before polling `said`. Otherwise, it polls `said` and returns `Some(0)` while awaiting the first line. On detection, it records an `Alive` snapshot. That reading and all later readings use the snapshot's instant to return elapsed microseconds, or `None` if the count exceeds `u64::MAX`.
fn first_line_reading(
    said: &Path,
    waited: &mut dyn FnMut() -> Option<u64>,
    alive: &mut Option<Alive>,
) -> Option<u64> {
    if alive.is_none() {
        if waited()? >= super::commands_tests::CHILD_LIMIT_S * 1_000_000 {
            return None;
        }
        *alive = lingering(said).map(|child| (Instant::now(), child, own_child(child)));
    }
    match alive {
        Some((alive, _, _)) => u64::try_from(alive.elapsed().as_micros()).ok(),
        None => Some(0),
    }
}

#[test]
fn a_first_line_that_stands_at_or_past_the_child_limit_starts_no_count() {
    let scratch = Scratch::new();
    let said = scratch.path().join("said");
    let own = std::process::id();
    std::fs::write(&said, format!("{STAYS}{own}\n")).unwrap();
    assert_eq!(lingering(&said), Some(own), "the line stands");
    let limit = super::commands_tests::CHILD_LIMIT_S * 1_000_000;
    let mut alive = None;
    for waited in [Some(limit), Some(limit + 1), Some(u64::MAX), None] {
        assert_eq!(first_line_reading(&said, &mut || waited, &mut alive), None);
        assert!(alive.is_none(), "{waited:?}: {alive:?}");
    }
    let inside = first_line_reading(&said, &mut || Some(limit - 1), &mut alive);
    assert!(inside.is_some_and(|since| since < limit), "{inside:?}");
    assert!(matches!(alive, Some((_, child, _)) if child == own));
    let unread = &mut || panic!("a reading behind the first line read the wait's clock");
    let counted = first_line_reading(&said, unread, &mut alive);
    assert!(counted.is_some(), "a found line counts from its reading");
}

/// `unfinished_behind_its_first_line` starts the 200 ms limit for `LINGERING` when a launch clock reading detects the first line in `said`. `first_line_reading` allows `CHILD_LIMIT_S` seconds for that line.
///
/// # Panics
///
/// `unfinished_behind_its_first_line` requires the launch to return the `unfinished at the limit` error and `said` to hold one `STAYS` line alone. The process that line names must be a running child of this process at the reading that finds the line and reaped when `launched_alone` returns. Each failed check panics.
fn unfinished_behind_its_first_line(said: &Path, base: impl FnMut() -> Option<u64>) {
    let (mut since, mut alive) = (super::units_tests::since_the_spawn(base), None);
    let mut clock = || first_line_reading(said, &mut since, &mut alive);
    let ran = launched_alone(LINGERING, said, Some(OUTSTAYS), (&mut clock, 200_000));
    let text = error_stream(said);
    let unfinished = Ran::Unknown(format!("{LINGERING}: unfinished at the limit"));
    assert_eq!(ran, Err(unfinished), "{text}");
    let (_, child, running) = alive.unwrap_or_else(|| panic!("no first line: {text}"));
    let was_running = matches!(running, Ok(Some(state)) if state != 'Z');
    assert!(was_running, "{child}: {running:?}");
    assert_eq!(text, format!("{STAYS}{child}\n"));
    assert_eq!(own_child(child), Ok(None), "{child}");
}

#[test]
fn a_case_unfinished_at_the_launcher_s_limit_is_a_named_failure_and_its_process_is_reaped() {
    assert_eq!(children_awaited(), Ok(()));
    let scratch = Scratch::new();
    let said = scratch.path().join("short");
    unfinished_behind_its_first_line(&said, super::measure::clock_us);

    let said = scratch.path().join("whole");
    let limit = Duration::from_secs(super::commands_tests::CHILD_LIMIT_S);
    let ran = launched_alone_within(LINGERING, &said, None, limit);
    let text = error_stream(&said);
    let (status, printed) =
        ran.unwrap_or_else(|ran| panic!("{LINGERING}: {}\n{text}", String::from(ran)));
    let passed = status.success() && printed.contains("test result: ok. 1 passed; 0 failed");
    assert!(passed, "{status:?}\n{printed}\n{text}");
    let child = lingering(&said).unwrap_or_else(|| panic!("no first line: {text}"));
    assert_eq!(text, format!("{STAYS}{child}\n{ENDS}\n"));
}

#[test]
fn the_wait_for_a_case_s_first_line_counts_from_its_start_behind_a_held_spawn_guard() {
    assert_eq!(children_awaited(), Ok(()));
    let scratch = Scratch::new();
    let said = scratch.path().join("held");
    super::commands_tests::launched_behind_a_held_guard(|base| {
        unfinished_behind_its_first_line(&said, base);
    });
}

static NOTED: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);

extern "C" fn noted(_signal: libc::c_int) {
    NOTED.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
}

/// Changes the calling thread's mask for `signal` by `how`, which is `SIG_BLOCK` or `SIG_UNBLOCK`.
pub(crate) fn masked(how: libc::c_int, signal: libc::c_int) -> io::Result<()> {
    let mut set = std::mem::MaybeUninit::<libc::sigset_t>::uninit();
    // SAFETY: `sigemptyset` initializes the set that `set` points to, `sigaddset` and `pthread_sigmask` read that initialized set, and the null pointer asks for no old mask. The three calls are async-signal-safe and touch no other memory. The standard library has no call that changes a thread's signal mask.
    let changed = unsafe {
        libc::sigemptyset(set.as_mut_ptr());
        libc::sigaddset(set.as_mut_ptr(), signal);
        libc::pthread_sigmask(how, set.as_ptr(), std::ptr::null_mut())
    };
    match changed {
        0 => Ok(()),
        code => Err(io::Error::from_raw_os_error(code)),
    }
}

// The case runs in a fresh child of the test executable that runs only this case, since a signal's handler is the process's.
#[test]
fn a_stream_of_signals_does_not_hold_a_tool_s_capture_past_its_limit() {
    in_a_child_this_process_reaps(
        SIGNALLED,
        a_capture_under_a_signal_each_200_microseconds_ends_at_its_limit,
    );
}

/// The clock starts the silent child's 300-millisecond capture limit on the first clock read that observes `sent > 0`. The sender sleeps 200 microseconds between `SIGUSR1` attempts; repeated signals must preserve the capture deadline. The case unblocks `SIGUSR1` on the capturing thread itself, and the handler's count shows that signals reached that thread inside the capture.
fn a_capture_under_a_signal_each_200_microseconds_ends_at_its_limit() {
    use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
    struct Stopping<'a>(&'a AtomicBool);
    impl Drop for Stopping<'_> {
        fn drop(&mut self) {
            self.0.store(true, Ordering::SeqCst);
        }
    }
    let scratch = Quoted::new();
    let inputs = inputs(scratch.path());
    let held = sh();
    let pid = scratch.path().join("pid");
    stand_in(
        &inputs,
        &format!("echo $$ > {}; exec sleep 30", shell_word(&pid)),
    );
    // SAFETY: `noted` adds one to an atomic counter and returns, so it is safe to run in a signal's context; the call changes the disposition of `SIGUSR1` alone.
    let installed =
        unsafe { libc::signal(libc::SIGUSR1, noted as *const () as libc::sighandler_t) };
    assert_ne!(installed, libc::SIG_ERR);
    masked(libc::SIG_UNBLOCK, libc::SIGUSR1).unwrap();
    assert!(!listed("SigBlk:", libc::SIGUSR1));
    // SAFETY: `pthread_self` reads the calling thread's own handle.
    let capturing = unsafe { libc::pthread_self() };
    let (sent, done) = (AtomicU64::new(0), AtomicBool::new(false));
    let (ended, during, taken, refused) = std::thread::scope(|scope| {
        let sender = scope.spawn(|| {
            let mut refused = 0u64;
            while !done.load(Ordering::SeqCst) {
                if pid.exists() {
                    // SAFETY: the capturing thread joins this one before it ends, so `capturing` names a live thread.
                    let code = unsafe { libc::pthread_kill(capturing, libc::SIGUSR1) };
                    refused += u64::from(code != 0);
                    sent.fetch_add(1, Ordering::SeqCst);
                }
                std::thread::sleep(Duration::from_micros(200));
            }
            refused
        });
        let stopping = Stopping(&done);
        let mut first = None;
        let mut clock = || {
            if first.is_none() && sent.load(Ordering::SeqCst) > 0 {
                first = Some(Instant::now());
            }
            Some(first.map_or(0, |first| first.elapsed().as_micros() as u64))
        };
        let words: [&OsStr; 1] = ["word".as_ref()];
        let ended = tool(
            (&inputs, &held),
            &words,
            ("cell-out", 4096),
            (&mut clock, 300_000),
        );
        let (during, taken) = (sent.load(Ordering::SeqCst), NOTED.load(Ordering::SeqCst));
        drop(stopping);
        (ended, during, taken, sender.join().unwrap())
    });
    assert_eq!(ended, Err("cell-out: unfinished at the limit".to_owned()));
    assert!(during > 0, "the capture ended ahead of the first signal");
    assert!(
        taken > 0,
        "no signal of {during} reached the capturing thread"
    );
    assert_eq!(refused, 0);
    scratch.held();
}

#[cfg(kestrike_tsan)]
#[test]
fn each_child_executes_beside_threads_of_atomic_operations() {
    use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
    crate::exact_child::run(BESIDE_ATOMICS, Duration::from_secs(600), || {
        let stopped = AtomicBool::new(false);
        let refused = std::thread::scope(|scope| {
            for _ in 0..3 {
                scope.spawn(|| {
                    let word = AtomicU64::new(0);
                    while !stopped.load(Ordering::Acquire) {
                        word.fetch_add(1, Ordering::AcqRel);
                    }
                });
            }
            let refused =
                (0..2000).find_map(|_| {
                    match crate::exact_child::ExactChild::spawn_under("true", &[], "", &[]) {
                        Ok(child) => match child.finish(Instant::now() + CHILD_WAIT) {
                            crate::exact_child::Outcome::Failed { status, .. }
                                if status.success() =>
                            {
                                None
                            }
                            ended => Some(format!("{ended:?}")),
                        },
                        Err(error) => Some(error.to_string()),
                    }
                });
            stopped.store(true, Ordering::Release);
            refused
        });
        assert!(refused.is_none(), "{refused:?}");
    });
}

// The case runs in a fresh child of the test executable that runs only this case, since a disposition is the process's.
#[test]
fn a_command_started_with_sigchld_ignored_keeps_its_children_until_it_waits() {
    in_a_child_this_process_reaps(
        AWAITED,
        a_child_keeps_its_number_until_the_wait_behind_the_default_disposition,
    );
}

/// Whether the calling thread's `/proc` status lists `signal` in the mask of `field`: `SigIgn:` for the process's ignored signals, `SigBlk:` for the thread's blocked ones.
fn listed(field: &str, signal: libc::c_int) -> bool {
    let status = std::fs::read_to_string("/proc/thread-self/status").unwrap();
    let mask = status.lines().find_map(|line| line.strip_prefix(field));
    let mask = u64::from_str_radix(mask.unwrap().trim(), 16).unwrap();
    mask & (1 << (signal - 1)) != 0
}

fn ignored(signal: libc::c_int) -> bool {
    listed("SigIgn:", signal)
}

/// The case sets `SIGCHLD` to ignored itself, which leaves the process as one started with that disposition: the kernel reaps a child at its exit and the wait for it finds no child. Behind `children_awaited` the disposition reads as the default, and a child that has exited stands as a zombie under its number until the wait returns its status.
fn a_child_keeps_its_number_until_the_wait_behind_the_default_disposition() {
    // SAFETY: `SIG_IGN` installs no handler, so the call runs no code of this process in a signal's context; it changes the disposition of `SIGCHLD` alone, in the one-case child.
    let set = unsafe { libc::signal(libc::SIGCHLD, libc::SIG_IGN) };
    assert_ne!(set, libc::SIG_ERR);
    assert!(ignored(libc::SIGCHLD));
    let state = |id: u32| {
        let stat = std::fs::read_to_string(format!("/proc/{id}/stat")).ok()?;
        let (_, state) = stat.rsplit_once(") ")?;
        state.chars().next()
    };
    let ended = |last: Option<char>| {
        let exits = ["-c", "exit 3"];
        let mut quiet = super::binding::spawn_quiet();
        let mut child = super::binding::spawned(
            &mut quiet,
            std::process::Command::new("/bin/sh")
                .args(exits)
                .stderr(Stdio::null())
                .stdout(Stdio::null()),
        );
        drop(quiet);
        let child = child.as_mut().unwrap();
        let began = Instant::now();
        while state(child.id()) != last {
            assert!(began.elapsed() < Duration::from_secs(20), "{last:?}");
            std::thread::sleep(Duration::from_millis(5));
        }
        child.wait().map(|status| status.code())
    };
    let reaped = ended(None).map_err(|error| error.raw_os_error());
    assert_eq!(reaped, Err(Some(libc::ECHILD)));
    assert_eq!(children_awaited(), Ok(()));
    assert!(!ignored(libc::SIGCHLD));
    assert_eq!(ended(Some('Z')).ok(), Some(Some(3)));
}

/// `unset_outputs` reports sorted, 1-based line numbers for `.status()` and `.spawn()` calls whose own method
/// chain sets no `.stdout(..)`, and for each `Command::status` or `Command::spawn` path call. It reports a
/// `spawned(..)` call when the method chain of its last argument leaves stdout unset.
fn unset_outputs(text: &str) -> Vec<usize> {
    let tokens = crate::oracle::guard_tests::tokens(text);
    let line = |token: &str| {
        let at = (token.as_ptr() as usize).saturating_sub(text.as_ptr() as usize);
        text[..at.min(text.len())].matches('\n').count() + 1
    };
    let mut unset = Vec::new();
    let mut imported = false;
    for (at, start) in tokens.iter().enumerate() {
        let import = *start == "use" && tokens.get(at + 1) != Some(&"<");
        imported = (imported || import) && *start != ";";
        if at == 0 {
            continue;
        }
        let called = tokens.get(at + 1) == Some(&"(");
        let set = match (*start, tokens[at - 1]) {
            ("status" | "spawn", ".") if called && tokens.get(at + 2) == Some(&")") => {
                chain_sets_stdout(&tokens[..at - 1])
            }
            ("status" | "spawn", "::") if called && at >= 2 && tokens[at - 2] == "Command" => false,
            ("spawned", "::") if !called => false,
            ("spawned", before) if !called && imported && before != "as" => false,
            ("spawned", before) if called && !matches!(before, "." | "fn") => {
                let mut depth = 0_usize;
                let close = tokens[at + 1..].iter().position(|token| {
                    depth += usize::from(*token == "(");
                    depth -= usize::from(*token == ")");
                    depth == 0
                });
                close.is_some_and(|close| {
                    let last = &tokens[..at + 1 + close];
                    let attributed = last[at + 2..].contains(&"#");
                    !attributed && chain_sets_stdout(last.strip_suffix(&[","]).unwrap_or(last))
                })
            }
            _ => continue,
        };
        if !set {
            unset.push(line(start));
        }
    }
    unset.sort_unstable();
    unset
}

fn chain_sets_stdout(before: &[&str]) -> bool {
    let mut end = before.len();
    loop {
        while end > 0 && before[end - 1] == "?" {
            end -= 1;
        }
        if end == 0 || before[end - 1] != ")" {
            return false;
        }
        let mut depth = 0_usize;
        let mut open = None;
        for at in (0..end).rev() {
            match before[at] {
                ")" => depth += 1,
                "(" => {
                    depth -= 1;
                    if depth == 0 {
                        open = Some(at);
                        break;
                    }
                }
                _ => {}
            }
        }
        match open {
            Some(open) if open >= 2 && before[open - 2] == "." => {
                if before[open - 1] == "stdout" {
                    return true;
                }
                end = open - 2;
            }
            _ => return false,
        }
    }
}

#[test]
fn every_process_start_of_the_cell_s_test_files_sets_its_standard_output() {
    let cell = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("src/storage/device/spdk/hardware_tests/cell");
    let mut tree = Vec::new();
    crate::oracle::guard_tests::sources(&cell, &cell, &mut tree);
    let tests: Vec<_> = (tree.iter())
        .filter(|(path, _)| path.ends_with("_tests.rs") || path.contains("_tests/"))
        .collect();
    assert!(tests.len() > 20, "{}", tests.len());
    for below in ["owner_tests/reach.rs", "binding_tests/stand_in.rs"] {
        let read = tests.iter().any(|(path, _)| path == below);
        assert!(read, "{below}: a file below a directory of test files");
    }
    let unset: Vec<(&str, Vec<usize>)> = (tests.iter())
        .map(|(path, text)| (path.as_str(), unset_outputs(text)))
        .filter(|(_, lines)| !lines.is_empty())
        .collect();
    assert_eq!(unset, Vec::new());
    let inherited = concat!(
        "fn an_exit_2_of_each_entry() {\n",
        "    let entry = |case: &str| {\n",
        "        let mut entry = std::process::Command::new(std::env::current_exe().unwrap());\n",
        "        entry.stdin(std::process::Stdio::null());\n",
        "        entry\n",
        "    };\n",
        "    let full = std::fs::OpenOptions::new().write(true).open(\"/dev/full\");\n",
        "    let unwritten = entry(\"measure\").stderr(full.unwrap()).status().unwrap();\n",
        "}\n",
        "fn spawned() {\n",
        "    let child = std::process::Command::new(\"true\").spawn();\n",
        "}\n",
    );
    assert_eq!(
        unset_outputs(inherited),
        [8, 11],
        "an inherited standard output"
    );
    let set = inherited
        .replace(
            ".stderr(full.unwrap()).status()",
            ".stderr(full.unwrap()).stdout(Stdio::null()).status()",
        )
        .replace(
            "\"true\").spawn()",
            "\"true\").stdout(Stdio::null()).spawn()",
        );
    assert_eq!(
        unset_outputs(&set),
        Vec::<usize>::new(),
        "a null standard output"
    );
    let quoted =
        "fn case() {\n    let text = \"a.spawn()\";\n    // b.status()\n    let c = '\"';\n}\n";
    assert_eq!(
        unset_outputs(quoted),
        Vec::<usize>::new(),
        "literals and comments"
    );
    let two = concat!(
        "fn two() {\n",
        "    let set = Command::new(\"true\").stdout(Stdio::null()).spawn();\n",
        "    let unset = Command::new(\"true\").spawn();\n",
        "    let mut command = Command::new(\"true\");\n",
        "    command.stdout(Stdio::null());\n",
        "    let named = command.status();\n",
        "    let other = second.status();\n",
        "    let suffixed = mand.status();\n",
        "}\n",
    );
    assert_eq!(unset_outputs(two), [3, 6, 7, 8], "starts of one function");
    let masked = "fn case() {\n    let a = r##\"x.spawn()\"#\"##;\n    /* b.status()\n */ let c = br\"d.spawn()\";\n}\n";
    assert_eq!(
        unset_outputs(masked),
        Vec::<usize>::new(),
        "raw strings and block comments"
    );
    let unseen = concat!(
        "fn unseen() {\n",
        "    let mut command = Command::new(\"true\");\n",
        "    if quiet { command.stdout(Stdio::null()); }\n",
        "    let branched = command.status();\n",
        "    let (a, b) = (Command::new(\"x\").stdout(Stdio::null()).spawn(), Command::new(\"y\").spawn());\n",
        "    let qualified = Command::spawn(&mut command);\n",
        "    let spaced = Command::new(\"z\") . spawn ( );\n",
        "    /* a /* nested */ c.spawn() */ let d = '\"'; let e = Command::new(\"w\")./* x */status();\n",
        "    let f = Command::new(\"v\").stdout(Stdio::null())?.spawn();\n",
        "}\n",
    );
    assert_eq!(
        unset_outputs(unseen),
        [4, 5, 6, 7, 8],
        "a branch, a second command of a statement, a path call, spaced and commented calls"
    );
    let lent = concat!(
        "fn lent() {\n",
        "    let set = super::binding::spawned(&mut quiet, command.stdout(Stdio::null()));\n",
        "    let unset = super::binding::spawned(&mut quiet, &mut command);\n",
        "    let other = spawned(&mut quiet, command.arg(\"x\").stderr(Stdio::null()));\n",
        "    let wrapped = spawned(\n        &mut quiet,\n        command.stdout(out).stderr(err),\n    );\n",
        "    let first = spawned(command.stdout(out), &mut second);\n",
        "    let named = spawned.map_err(drop);\n",
        "    let gated = spawned(&mut quiet, &mut command, #[cfg(any())] command.stdout(out));\n",
        "    let value = super::binding::spawned;\n",
        "}\n",
        "use super::binding::spawned as started;\n",
        "use super::binding::spawned;\n",
    );
    assert_eq!(
        unset_outputs(lent),
        [3, 4, 9, 11, 12, 14, 15],
        "starts through the start function: a named command, a chain with no output, a first argument's output, an argument under an attribute, and the function's path as a value, under another name and imported"
    );
    let renamed = concat!(
        "use super::binding::{spawn_quiet, spawned as started};\n",
        "fn renamed() {\n",
        "    let child = started(&mut quiet, &mut command);\n",
        "}\n",
    );
    let valued = concat!(
        "use super::{\n    binding::{spawn_quiet, spawned},\n    units::Ran,\n};\n",
        "fn valued() {\n",
        "    let start = spawned;\n",
        "    let child = start(&mut quiet, &mut command);\n",
        "}\n",
    );
    let ended = concat!(
        "use super::binding::spawn_quiet;\n",
        "fn ended() {\n",
        "    let seen = spawned.is_some();\n",
        "}\n",
    );
    let captured = concat!(
        "fn captured<'a>(spawned: &'a u8) -> impl Sized + use<'a> {\n",
        "    spawned\n",
        "}\n",
        "fn empty(spawned: u8) -> impl Sized + use<> {\n",
        "    spawned\n",
        "}\n",
    );
    let aliased = "use std::thread::{self as spawned};\n";
    let found = [renamed, valued, ended, captured, aliased].map(unset_outputs);
    assert_eq!(
        found,
        [vec![1], vec![2], vec![], vec![], vec![]],
        "the start function in a grouped import: under another name and called by it, as a value, its name behind an import's end, a local of that name behind a capture bound, and another item imported under that name"
    );
}

fn unnamed_stage(scratch: &Scratch) -> Option<std::fs::File> {
    let under = std::fs::canonicalize(scratch.path()).unwrap();
    let held = std::fs::read_dir("/proc/self/fd").unwrap();
    let mut stages = held.filter_map(|entry| {
        let entry = entry.ok()?.path();
        let target = std::fs::read_link(&entry).ok()?;
        let name = target.to_str()?;
        let staged = target.starts_with(&under) && name.ends_with(".out (deleted)");
        staged.then(|| std::fs::File::open(&entry).ok()).flatten()
    });
    stages.next()
}

#[test]
fn a_burst_far_past_the_budget_leaves_the_unnamed_stage_within_it() {
    let scratch = Quoted::new();
    let inputs = inputs(scratch.path());
    let go = scratch.path().join("go");
    let body = format!(
        "while [ ! -e {} ]; do sleep 0.01; done; head -c 1000000 /dev/zero",
        shell_word(&go)
    );
    stand_in(&inputs, &body);
    let (mut turns, mut kept, mut named) = (0, None, Vec::new());
    let mut clock = || {
        turns += 1;
        named.extend(staged_names(&scratch));
        if kept.is_none() {
            kept = unnamed_stage(&scratch);
            if kept.is_some() {
                std::fs::write(&go, "").unwrap();
            }
        }
        Some(turns)
    };
    let words: [&OsStr; 1] = ["word".as_ref()];
    let ended = tool(
        (&inputs, &sh()),
        &words,
        ("cell-out", 4096),
        (&mut clock, 4000),
    );
    let over = Err("cell-out: printed more than 4096 bytes".to_owned());
    assert_eq!(ended, over);
    let written = kept.unwrap().metadata().unwrap().len();
    assert!(written <= 4096, "{written}");
    assert_eq!(named, Vec::<String>::new());
    scratch.held();
}

#[test]
fn a_failed_output_read_and_a_failed_wait_are_each_named_inside_the_limit() {
    let fault = || io::Error::from(io::ErrorKind::PermissionDenied);
    let running = || -> io::Result<Option<ExitStatus>> { Ok(None) };
    let ended =
        |raw: i32| -> io::Result<Option<ExitStatus>> { Ok(Some(ExitStatus::from_raw(raw))) };
    let named = ("cell-out", 9);
    let refused = |text: &str| Err(format!("cell-out: {text}"));
    assert_eq!(
        turn(named, Err(fault()), running(), true),
        refused("its output: PermissionDenied")
    );
    for output in [
        Ok(Output::Quiet),
        Ok(Output::Staged),
        Ok(Output::Over),
        Ok(Output::Ended),
        Err(fault()),
    ] {
        for timely in [true, false] {
            assert_eq!(
                turn(
                    named,
                    output.as_ref().map_err(|_| fault()).copied(),
                    Err(fault()),
                    timely
                ),
                refused("its wait: PermissionDenied")
            );
        }
    }
    for waited in [running(), ended(0)] {
        let over = refused("printed more than 9 bytes");
        assert_eq!(turn(named, Ok(Output::Over), waited, false), over);
    }
    assert_eq!(
        turn(named, Ok(Output::Ended), ended(3 << 8), true),
        Ok(Some(3))
    );
    assert_eq!(
        turn(named, Ok(Output::Ended), ended(libc::SIGKILL), true),
        refused("ended by a signal")
    );
    assert_eq!(turn(named, Ok(Output::Staged), ended(0), true), Ok(None));
    assert_eq!(turn(named, Ok(Output::Quiet), running(), true), Ok(None));
    for (output, late) in [
        (Output::Ended, "ended at or past the limit"),
        (
            Output::Quiet,
            "exited with the end of its output unread at or past the limit",
        ),
        (
            Output::Staged,
            "exited with the end of its output unread at or past the limit",
        ),
    ] {
        assert_eq!(turn(named, Ok(output), ended(0), false), refused(late));
        assert_eq!(
            turn(named, Ok(output), running(), false),
            refused("unfinished at the limit")
        );
    }
}

/// `Scripted` answers each `try_wait` from `waits` and records every call, with the bound of each pause in `pauses`. `refused` is the error number of its kill and `lost` that of its blocking wait; `None` lets the call succeed.
pub(super) struct Scripted {
    waits: std::collections::VecDeque<io::Result<Option<ExitStatus>>>,
    calls: Vec<&'static str>,
    pauses: Vec<Duration>,
    pub(super) refused: Option<i32>,
    lost: Option<i32>,
    unreaped: bool,
}

impl Scripted {
    pub(super) fn new(waits: impl IntoIterator<Item = io::Result<Option<ExitStatus>>>) -> Self {
        Self {
            waits: waits.into_iter().collect(),
            calls: Vec::new(),
            pauses: Vec::new(),
            refused: None,
            lost: None,
            unreaped: false,
        }
    }
}

const AMPLE: Duration = Duration::from_secs(1);

fn left(timely: bool) -> Duration {
    if timely { AMPLE } else { Duration::ZERO }
}

impl Watched for Scripted {
    fn try_wait(&mut self) -> io::Result<Option<ExitStatus>> {
        self.calls.push("try_wait");
        self.waits.pop_front().expect("a reading for each turn")
    }

    fn pause(&mut self, most: Duration) {
        self.calls.push("pause");
        self.pauses.push(most);
    }

    fn kill(&mut self) -> io::Result<()> {
        self.calls.push("kill");
        self.refused
            .map_or(Ok(()), |code| Err(io::Error::from_raw_os_error(code)))
    }

    fn wait(&mut self) -> io::Result<Option<ExitStatus>> {
        self.calls.push("wait");
        let killed = (!self.unreaped).then(|| ExitStatus::from_raw(libc::SIGKILL));
        self.lost
            .map_or(Ok(killed), |code| Err(io::Error::from_raw_os_error(code)))
    }
}

#[test]
fn a_child_whose_wait_fails_receives_no_kill_and_no_second_wait() {
    let lost = || io::Error::from_raw_os_error(libc::ECHILD);
    let running = || -> io::Result<Option<ExitStatus>> { Ok(None) };
    let named = ("cell-out", 9);
    let unwaited = Err(format!("cell-out: its wait: {:?}", lost().kind()));
    let outputs: [fn() -> io::Result<Output>; 5] = [
        || Ok(Output::Quiet),
        || Ok(Output::Staged),
        || Ok(Output::Over),
        || Err(io::Error::from(io::ErrorKind::PermissionDenied)),
        || Ok(Output::Ended),
    ];
    for output in outputs {
        for timely in [true, false] {
            let mut child = Scripted::new([Err(lost())]);
            let ended = watched(named, &mut child, |_| output(), || left(timely));
            assert_eq!(ended, unwaited, "{:?} {timely}", output());
            assert_eq!(child.calls, ["try_wait"], "{:?} {timely}", output());
        }
    }
    let mut child = Scripted::new([running(), running(), Err(lost())]);
    let ended = watched(named, &mut child, |_| Ok(Output::Quiet), || AMPLE);
    assert_eq!(ended, unwaited);
    assert_eq!(child.calls, ["try_wait"; 3]);

    let ends = [
        (outputs[0], false, "unfinished at the limit"),
        (outputs[2], true, "printed more than 9 bytes"),
        (outputs[3], true, "its output: PermissionDenied"),
    ];
    for (output, timely, text) in ends {
        let mut child = Scripted::new([running()]);
        let ended = watched(named, &mut child, |_| output(), || left(timely));
        assert_eq!(ended, Err(format!("cell-out: {text}")));
        assert_eq!(child.calls, ["try_wait", "kill", "wait"], "{text}");
    }
    let exited = || -> io::Result<Option<ExitStatus>> { Ok(Some(ExitStatus::from_raw(3 << 8))) };
    let mut child = Scripted::new([running(), exited()]);
    let ended = watched(named, &mut child, |_| Ok(Output::Ended), || AMPLE);
    assert_eq!(ended, Ok(3));
    assert_eq!(child.calls, ["try_wait", "pause", "try_wait"]);
}

/// A kill that is refused leaves the child running for all the capture knows, so the capture makes no wait that can sleep behind it: it reads the child once more and returns the capture's own error with the refusal and that reading. A wait that fails behind an accepted kill is named as well. A child whose last reading was its exit receives no kill.
#[test]
fn a_refused_kill_is_named_with_one_more_reading_of_the_child_and_no_wait_that_can_sleep() {
    let lost = || io::Error::from_raw_os_error(libc::ECHILD);
    let running = || -> io::Result<Option<ExitStatus>> { Ok(None) };
    let exited = || -> io::Result<Option<ExitStatus>> { Ok(Some(ExitStatus::from_raw(0))) };
    let named = ("cell-out", 9);
    let unreached = "no kill reached it (PermissionDenied)";
    let unwaited = format!("its wait: {:?}", lost().kind());
    let readings = [
        (running(), "it still runs"),
        (exited(), "it has exited since"),
        (Err(lost()), unwaited.as_str()),
    ];
    for (reading, left) in readings {
        let mut child = Scripted::new([running(), reading]);
        child.refused = Some(libc::EPERM);
        let ended = watched(named, &mut child, |_| Ok(Output::Quiet), || Duration::ZERO);
        let late = format!("cell-out: unfinished at the limit; {unreached}: {left}");
        assert_eq!(ended, Err(late));
        assert_eq!(child.calls, ["try_wait", "kill", "try_wait"], "{left}");
    }
    type Read = fn() -> io::Result<Output>;
    let ends: [(Read, &str); 2] = [
        (|| Ok(Output::Over), "printed more than 9 bytes"),
        (
            || Err(io::Error::from(io::ErrorKind::PermissionDenied)),
            "its output: PermissionDenied",
        ),
    ];
    for (output, text) in ends {
        let mut child = Scripted::new([running(), running()]);
        child.refused = Some(libc::EPERM);
        let ended = watched(named, &mut child, |_| output(), || AMPLE);
        let named = format!("cell-out: {text}; {unreached}: it still runs");
        assert_eq!(ended, Err(named));
        assert_eq!(child.calls, ["try_wait", "kill", "try_wait"], "{text}");
    }

    let mut child = Scripted::new([running()]);
    child.lost = Some(libc::ECHILD);
    let ended = watched(named, &mut child, |_| Ok(Output::Quiet), || Duration::ZERO);
    let behind = format!("its wait behind the kill: {:?}", lost().kind());
    let late = format!("cell-out: unfinished at the limit; {behind}");
    assert_eq!(ended, Err(late));
    assert_eq!(child.calls, ["try_wait", "kill", "wait"]);

    let mut child = Scripted::new([running()]);
    child.unreaped = true;
    let ended = watched(named, &mut child, |_| Ok(Output::Quiet), || Duration::ZERO);
    let late = "cell-out: unfinished at the limit; it still runs behind its kill";
    assert_eq!(ended, Err(late.to_owned()));
    assert_eq!(child.calls, ["try_wait", "kill", "wait"]);
    assert_eq!(children_awaited(), Ok(()));
    let mut quiet = super::binding::spawn_quiet();
    let sleeper = super::binding::spawned(
        &mut quiet,
        Command::new("sleep")
            .arg("60")
            .stdin(Stdio::null())
            .stderr(Stdio::null())
            .stdout(Stdio::null()),
    );
    drop(quiet);
    let mut sleeper = sleeper.unwrap();
    let running = super::tools::exited_within(&mut sleeper, 3);
    assert!(matches!(running, Ok(None)), "{running:?}");
    sleeper.kill().unwrap();
    let killed = Watched::wait(&mut sleeper).unwrap();
    let killed = killed.and_then(|status| status.signal());
    assert_eq!(killed, Some(libc::SIGKILL));

    let mut child = Scripted::new([exited()]);
    child.refused = Some(libc::EPERM);
    let ended = watched(named, &mut child, |_| Ok(Output::Over), || AMPLE);
    assert_eq!(ended, Err("cell-out: printed more than 9 bytes".to_owned()));
    assert_eq!(child.calls, ["try_wait"]);
}

#[test]
fn a_poll_s_wait_rounds_up_to_whole_milliseconds_and_stops_at_the_call_s_largest_wait() {
    use super::tools::poll_ms;
    let rows = [
        (Duration::ZERO, 0),
        (Duration::from_nanos(1), 1),
        (Duration::from_micros(999), 1),
        (super::tools::POLL, 5),
        (Duration::from_micros(5_001), 6),
        (Duration::from_secs(1), 1_000),
        (
            Duration::from_millis(libc::c_int::MAX as u64),
            libc::c_int::MAX,
        ),
        (
            Duration::from_millis(libc::c_int::MAX as u64 + 1),
            libc::c_int::MAX,
        ),
        (Duration::MAX, libc::c_int::MAX),
    ];
    for (wait, most) in rows {
        assert_eq!(poll_ms(wait), most, "{wait:?}");
    }
}

#[test]
fn the_unit_runner_s_reap_names_a_child_that_still_runs_behind_its_kill_and_no_wait_blocks() {
    use super::units::reaped;
    let late = "cell-out: unfinished at the limit; it still runs behind its kill";
    let mut child = Scripted::new([Ok(None)]);
    child.unreaped = true;
    let mut clock = || Some(10_u64);
    let ended = reaped(&mut child, "cell-out", (&mut clock, 10), &mut || Ok(()));
    let unknown = Ran::Unknown(late.to_owned());
    assert_eq!(ended, Err(unknown), "the unit runner's reap");
    assert_eq!(child.calls, ["try_wait", "kill", "wait"]);

    let source = include_str!("tools.rs");
    let own = &source[source.find("\nimpl Watched for Child {").unwrap()..];
    let own = &own[..own.find("\n}\n").unwrap()];
    let bounded = "\n    fn wait(&mut self) -> io::Result<Option<ExitStatus>> {\n        exited_within(self, REAPS)\n    }";
    assert_eq!(own.matches(bounded).count(), 1, "a child's wait: {own}");
    assert_eq!(own.matches("fn wait(").count(), 1, "{own}");
    let count = "\nconst REAPS: u32 = 2_000;\n";
    assert_eq!(source.matches(count).count(), 1, "the count of exit checks");
    assert_eq!(
        source.matches("\n    for check in 0..checks {\n").count(),
        1
    );
    assert_eq!(source.matches("Child::wait(").count(), 0);
    assert_eq!(
        source.matches(".wait()").count(),
        1,
        "the one wait of `stopped`"
    );
    assert_eq!(include_str!("units.rs").matches(".wait()").count(), 0);
}

/// A turn that stages the last bytes of a pipe whose writers have all closed has read neither the pipe's end nor an open writer. Behind the child's exit at the limit, its text says that the end stayed unread and says nothing of a writer.
#[test]
fn a_late_turn_behind_the_last_staged_block_names_the_output_s_end_as_unread() {
    let (mut pipe, mut out) = piped().unwrap();
    out.write_all(b"last").unwrap();
    drop(out);
    let scratch = Scratch::new();
    let mut stage = File::create(scratch.path().join("stage")).unwrap();
    let mut left = 9;
    let mut child = Scripted::new([Ok(Some(ExitStatus::from_raw(0)))]);
    let output = |_| drained(&mut pipe, &mut stage, &mut left);
    let ended = watched(("cell-out", 9), &mut child, output, || Duration::ZERO);
    let unread = "cell-out: exited with the end of its output unread at or past the limit";
    assert_eq!(ended, Err(unread.to_owned()));
    assert_eq!((child.calls, left), (vec!["try_wait"], 5));
}

/// The test releases the read after `read_apart` returns. A `true` report distinguishes release from the 60-second timeout and establishes that the asserted limit error, kill, and wait preceded read completion. The second receive detects the drop of `woke`, which the read owns.
#[test]
fn a_read_that_sleeps_holds_neither_the_clock_nor_the_kill_of_its_capture() {
    let (release, held) = channel::<()>();
    let (woke, read_end) = channel();
    let mut asleep = true;
    let read = move || {
        if std::mem::take(&mut asleep) {
            let released = held.recv_timeout(Duration::from_secs(60)).is_ok();
            let _ = woke.send(released);
        }
        Ok(Output::Quiet)
    };
    let running = || -> io::Result<Option<ExitStatus>> { Ok(None) };
    let trace = std::cell::RefCell::new(Vec::new());
    let child = || {
        Ok(Traced(
            Scripted::new([running(), running(), running()]),
            &trace,
        ))
    };
    let mut readings = 0;
    let time = || {
        readings += 1;
        left(readings < 4)
    };
    let ended = read_apart(("cell-out", 9), read, threaded, child, time);
    let _ = release.send(());
    let released = read_end.recv();
    assert_eq!(released, Ok(true), "the capture waited for its read");
    assert_eq!(ended, Err("cell-out: unfinished at the limit".to_owned()));
    assert_eq!(
        trace.take(),
        ["try_wait", "try_wait", "try_wait", "kill", "wait"]
    );
    assert!(read_end.recv().is_err());
}

/// `Traced` writes each call on its child into a trace that the case's output and clock write into as well.
pub(super) struct Traced<'t>(
    pub(super) Scripted,
    pub(super) &'t std::cell::RefCell<Vec<&'static str>>,
);

impl Watched for Traced<'_> {
    fn try_wait(&mut self) -> io::Result<Option<ExitStatus>> {
        self.1.borrow_mut().push("try_wait");
        self.0.try_wait()
    }

    fn pause(&mut self, _: Duration) {
        self.1.borrow_mut().push("pause");
    }

    fn kill(&mut self) -> io::Result<()> {
        self.1.borrow_mut().push("kill");
        self.0.kill()
    }

    fn wait(&mut self) -> io::Result<Option<ExitStatus>> {
        self.1.borrow_mut().push("wait");
        self.0.wait()
    }
}

/// When `try_wait` reports exit after `Output::Staged`, `watched` continues draining the pipe. When `Output::Ended` and `try_wait` reports exit, that turn's clock reading determines whether the exit meets the deadline. If the child is still running at `Output::Ended` and time remains, `watched` pauses and checks the clock again.
#[test]
fn a_child_read_as_exited_at_its_pipe_s_end_meets_the_clock_with_no_pause_ahead_of_it() {
    let exited = || -> io::Result<Option<ExitStatus>> { Ok(Some(ExitStatus::from_raw(3 << 8))) };
    let trace = std::cell::RefCell::new(Vec::new());
    let run = |waits: Vec<io::Result<Option<ExitStatus>>>, outputs: Vec<Output>, limit: u32| {
        let mut child = Traced(Scripted::new(waits), &trace);
        let mut outputs = outputs.into_iter();
        let output = |_| {
            trace.borrow_mut().push("output");
            Ok(outputs.next().expect("an output for each turn"))
        };
        let mut readings = 0;
        let time = || {
            trace.borrow_mut().push("clock");
            readings += 1;
            left(readings < limit)
        };
        let ended = watched(("cell-out", 9), &mut child, output, time);
        (ended, trace.take())
    };
    let turn = ["output", "try_wait", "clock"];
    let once = [&["clock"], &turn[..]].concat();
    assert_eq!(run(vec![exited()], vec![Output::Ended], 3), (Ok(3), once));
    let paused = [&["clock"], &turn[..], &["pause", "clock"], &turn[..]].concat();
    let at_the_end = vec![Output::Ended, Output::Ended];
    let still = || vec![Ok(None), exited()];
    assert_eq!(run(still(), at_the_end.clone(), 5), (Ok(3), paused.clone()));
    let late = Err("cell-out: ended at or past the limit".to_owned());
    assert_eq!(run(still(), at_the_end, 4), (late, paused));
    let unpaused = [&["clock"], &turn[..], &turn[..], &turn[..]].concat();
    let moving = vec![Output::Quiet, Output::Staged, Output::Ended];
    assert_eq!(
        run(vec![Ok(None), exited(), exited()], moving, 5),
        (Ok(3), unpaused)
    );

    let (mut pipe, out) = piped().unwrap();
    drop(out);
    let scratch = Scratch::new();
    let mut stage = File::create(scratch.path().join("stage")).unwrap();
    let mut child = Traced(Scripted::new((0..12_000).map(|_| exited())), &trace);
    let output = |_| drained(&mut pipe, &mut stage, &mut 9);
    let ended = watched(("cell-out", 9), &mut child, output, || AMPLE);
    assert_eq!(ended, Ok(3));
    assert!(trace.take().iter().all(|call| *call == "try_wait"));
}

/// `read_apart` starts the reader before calling `child` and returns the output error if reader startup fails. The reader waits for `child` to return before its first `read`. If `child` fails, channel disconnection confirms that the reader dropped `read`, which owns the sender.
#[test]
fn the_reading_thread_starts_ahead_of_the_child_and_reads_behind_the_child_s_launch() {
    let exited = || -> io::Result<Option<ExitStatus>> { Ok(Some(ExitStatus::from_raw(3 << 8))) };
    let named = ("cell-out", 9);
    let mut started = false;
    let child = || {
        started = true;
        Ok(Scripted::new([]))
    };
    let refused = |_: Reading| Err(io::Error::from(io::ErrorKind::WouldBlock));
    let read = || Ok(Output::Quiet);
    let ended = read_apart(named, read, refused, child, || AMPLE);
    assert_eq!(ended, Err("cell-out: its output: WouldBlock".to_owned()));
    assert!(!started, "a child started behind a refused reading thread");

    let (called, calls) = channel::<()>();
    let read = move || {
        let _ = called.send(());
        Ok(Output::Ended)
    };
    let mut early = None;
    let child = || {
        early = Some(calls.recv_timeout(POLL * 40).is_ok());
        Ok(Scripted::new((0..12_000).map(|_| exited())))
    };
    let ended = read_apart(named, read, threaded, child, || AMPLE);
    assert_eq!((ended, early), (Ok(3), Some(false)));

    let (owned, dropped) = channel::<()>();
    let read = move || {
        let _ = &owned;
        Ok(Output::Quiet)
    };
    let child = || Err::<Scripted, _>("cell-tools: NotFound".to_owned());
    let ended = read_apart(named, read, threaded, child, || AMPLE);
    assert_eq!(ended, Err("cell-tools: NotFound".to_owned()));
    let gone = dropped.recv_timeout(Duration::from_secs(60));
    assert_eq!(gone, Err(RecvTimeoutError::Disconnected));
}

/// `at = (kind, n)` makes the shared clock expire during the nth call of that kind.
struct Spending<'c> {
    child: Scripted,
    left: &'c std::cell::Cell<Duration>,
    at: (&'static str, usize),
}

impl Spending<'_> {
    fn spend(&self, call: &'static str) {
        let made = self.child.calls.iter().filter(|made| **made == call);
        if self.at == (call, made.count()) {
            self.left.set(Duration::ZERO);
        }
    }
}

impl Watched for Spending<'_> {
    fn try_wait(&mut self) -> io::Result<Option<ExitStatus>> {
        let waited = self.child.try_wait();
        self.spend("try_wait");
        waited
    }

    fn pause(&mut self, most: Duration) {
        self.child.pause(most);
        self.spend("pause");
    }

    fn kill(&mut self) -> io::Result<()> {
        self.child.kill()
    }

    fn wait(&mut self) -> io::Result<Option<ExitStatus>> {
        self.child.wait()
    }
}

/// `watched` bounds each output wait and pause by the smaller of `POLL` and the time remaining when it starts, even if the clock expired during the preceding `try_wait` or `pause`.
#[test]
fn a_wait_of_the_capture_lasts_at_most_the_time_left_when_it_starts() {
    let running = || -> io::Result<Option<ExitStatus>> { Ok(None) };
    let exited = || -> io::Result<Option<ExitStatus>> { Ok(Some(ExitStatus::from_raw(3 << 8))) };
    let (short, none) = (Duration::from_micros(700), Duration::ZERO);
    let left = std::cell::Cell::new(AMPLE);
    type Waits = Vec<io::Result<Option<ExitStatus>>>;
    let run = |(start, at): (Duration, (&'static str, usize)), outputs: &[Output], waits: Waits| {
        left.set(start);
        let child = Scripted::new(waits);
        let mut child = Spending {
            child,
            left: &left,
            at,
        };
        let (mut asked, mut outputs) = (Vec::new(), outputs.iter());
        let output = |most| {
            asked.push((most, left.get()));
            Ok(*outputs.next().expect("an output for each turn"))
        };
        let ended = watched(("cell-out", 9), &mut child, output, || left.get());
        (ended, asked, child.child.pauses)
    };
    let never = ("", 0);
    let at_the_end = || vec![running(), exited()];
    assert_eq!(
        run((AMPLE, never), &[Output::Ended; 2], at_the_end()),
        (Ok(3), vec![(POLL, AMPLE); 2], vec![POLL])
    );
    assert_eq!(
        run((short, never), &[Output::Ended; 2], at_the_end()),
        (Ok(3), vec![(short, short); 2], vec![short])
    );
    let unfinished = Err("cell-out: unfinished at the limit".to_owned());
    assert_eq!(
        run((short, ("try_wait", 1)), &[Output::Quiet], vec![running()]),
        (unfinished.clone(), vec![(short, short)], vec![])
    );
    let late = Err("cell-out: ended at or past the limit".to_owned());
    assert_eq!(
        run((short, ("pause", 1)), &[Output::Ended; 2], at_the_end()),
        (late, vec![(short, short), (none, none)], vec![short])
    );
    assert_eq!(
        run((none, never), &[Output::Quiet], vec![running()]),
        (unfinished, vec![(none, none)], vec![])
    );
    assert_eq!(until(Some(3), 703), short);
    assert_eq!(until(Some(703), 703), none);
    assert_eq!(until(Some(u64::MAX), 703), none);
    assert_eq!(until(None, 703), none);
}

/// `heard` waits its whole bound for a reader that sends nothing, and a child's `pause` sleeps its whole bound. Each bound here is twelve times `POLL`, so a wait of `POLL` under any bound returns early and fails the case.
#[test]
fn the_wait_for_a_result_and_a_child_s_pause_each_last_their_bound() {
    let bound = POLL * 12;
    let (turns, results) = sync_channel::<io::Result<Output>>(0);
    let began = Instant::now();
    assert_eq!(heard(&results, bound).ok(), Some(Output::Quiet));
    assert!(began.elapsed() >= bound, "{:?}", began.elapsed());
    drop(turns);
    let closed = heard(&results, bound).map_err(|error| error.kind());
    assert_eq!(closed, Err(io::ErrorKind::BrokenPipe));

    let mut quiet = super::binding::spawn_quiet();
    let spawned = super::binding::spawned(
        &mut quiet,
        Command::new("/bin/sh")
            .args(["-c", ":"])
            .stdin(Stdio::null())
            .stderr(Stdio::null())
            .stdout(Stdio::null()),
    );
    drop(quiet);
    let mut child = spawned.unwrap();
    let began = Instant::now();
    Watched::pause(&mut child, bound);
    assert!(began.elapsed() >= bound, "{:?}", began.elapsed());
    let _ = child.wait();
}

/// Writing `go` releases the stand-in's first output. Stage growth before `clock` returns shows that a separate reader thread stages that output while `clock` waits.
#[test]
fn a_tool_s_first_output_is_staged_inside_the_clock_reading_that_releases_it() {
    let scratch = Quoted::new();
    let inputs = inputs(scratch.path());
    let go = scratch.path().join("go");
    let body = format!(
        "while [ ! -e {} ]; do sleep 0.01; done; printf second",
        shell_word(&go)
    );
    stand_in(&inputs, &body);
    let (mut turns, mut kept, mut grew) = (0, None, false);
    let mut clock = || {
        turns += 1;
        if kept.is_none() {
            kept = unnamed_stage(&scratch);
            if let Some(stage) = &kept {
                std::fs::write(&go, "").unwrap();
                let began = Instant::now();
                while !grew && began.elapsed() < Duration::from_secs(60) {
                    std::thread::sleep(Duration::from_micros(100));
                    grew = stage.metadata().unwrap().len() > 0;
                }
            }
        }
        Some(turns)
    };
    let words: [&OsStr; 1] = ["word".as_ref()];
    let ended = tool(
        (&inputs, &sh()),
        &words,
        ("cell-out", 4096),
        (&mut clock, u64::MAX),
    );
    assert_eq!(ended, Ok((0, "second".to_owned())));
    assert!(grew, "no byte was staged inside a clock reading");
    scratch.held();
}

/// `received` marks the next `read` call after `Output::Staged`. A further `Output::Quiet` during `time` shows the reader can poll while the callback waits; stage growth beyond the five bytes of `first` after `time` writes `go` shows the reader can also stage bytes from `second` before the callback returns.
#[test]
fn a_tool_s_output_is_staged_while_the_command_s_thread_reads_its_clock() {
    use std::sync::Arc;
    use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
    let scratch = Quoted::new();
    let (go, staged) = (scratch.path().join("go"), scratch.path().join("stage"));
    let body = format!(
        "printf first; while [ ! -e {} ]; do sleep 0.01; done; printf second",
        shell_word(&go)
    );
    let (mut pipe, out) = piped().unwrap();
    let mut stage = File::create_new(&staged).unwrap();
    let seen = Arc::new((AtomicBool::new(false), AtomicU32::new(0)));
    let marks = Arc::clone(&seen);
    let (mut left, mut taken) = (4096, false);
    let read = move || {
        let (received, idle) = &*marks;
        received.fetch_or(taken, Ordering::SeqCst);
        let output = drained(&mut pipe, &mut stage, &mut left);
        taken |= matches!(output, Ok(Output::Staged));
        if matches!(output, Ok(Output::Quiet)) {
            idle.fetch_add(1, Ordering::SeqCst);
        }
        output
    };
    let child = || {
        let mut command = Command::new("/bin/sh");
        command.args(["-c", &body]).stdin(Stdio::null());
        command.stderr(Stdio::null());
        let mut quiet = super::binding::spawn_quiet();
        let spawned = super::binding::spawned(&mut quiet, command.stdout(out));
        drop(quiet);
        drop(command);
        spawned.map_err(|error| format!("{:?}", error.kind()))
    };
    let length = || std::fs::metadata(&staged).unwrap().len();
    let within = |met: &dyn Fn() -> bool| {
        let began = Instant::now();
        while !met() && began.elapsed() < Duration::from_secs(60) {
            std::thread::sleep(Duration::from_micros(100));
        }
        met()
    };
    let (began, mut released, mut grew) = (Instant::now(), false, false);
    let time = || {
        let (received, idle) = &*seen;
        if received.load(Ordering::SeqCst) && !released {
            released = true;
            let polls = idle.load(Ordering::SeqCst);
            let polled = within(&|| idle.load(Ordering::SeqCst) > polls);
            std::fs::write(&go, "").unwrap();
            grew = polled && within(&|| length() > 5);
        }
        Duration::from_secs(300).saturating_sub(began.elapsed())
    };
    let ended = read_apart(("cell-out", 4096), read, threaded, child, time);
    assert_eq!(ended, Ok(0));
    assert_eq!(std::fs::read_to_string(&staged).unwrap(), "firstsecond");
    assert!(grew, "no byte was staged inside a clock reading");
    scratch.held();
}

/// A tool's output ends where its pipe ends. An idle poll behind the child's exit ends nothing, so the bytes of a process that inherited the pipe and writes behind that exit are captured; a capture that reaches the limit behind the child's exit with the pipe's end unread is named and yields no output.
#[test]
fn a_tool_s_capture_ends_at_its_pipe_s_end_and_no_idle_poll_behind_its_exit_ends_it() {
    let exited = || -> io::Result<Option<ExitStatus>> { Ok(Some(ExitStatus::from_raw(3 << 8))) };
    let named = ("cell-out", 9);
    assert_eq!(turn(named, Ok(Output::Quiet), exited(), true), Ok(None));
    assert_eq!(turn(named, Ok(Output::Ended), Ok(None), true), Ok(None));

    let mut child = Scripted::new([Ok(None), exited(), exited(), exited(), exited()]);
    let mut turns = [
        Output::Quiet,
        Output::Quiet,
        Output::Staged,
        Output::Quiet,
        Output::Ended,
    ]
    .into_iter();
    let output = |_| Ok(turns.next().expect("an output for each turn"));
    let ended = watched(named, &mut child, output, || AMPLE);
    assert_eq!(ended, Ok(3));
    assert_eq!(child.calls, ["try_wait"; 5]);
    let mut child = Scripted::new([exited(), exited(), exited()]);
    let mut readings = 0;
    let time = || {
        readings += 1;
        left(readings < 4)
    };
    let ended = watched(named, &mut child, |_| Ok(Output::Quiet), time);
    let open = "cell-out: exited with the end of its output unread at or past the limit".to_owned();
    assert_eq!(ended, Err(open.clone()));
    assert_eq!(child.calls, ["try_wait"; 3]);

    let scratch = Quoted::new();
    let inputs = inputs(scratch.path());
    let words: [&OsStr; 1] = ["word".as_ref()];
    let (own, go) = (scratch.path().join("pid"), scratch.path().join("go"));
    let (exit, holder) = (scratch.path().join("exit"), scratch.path().join("holder"));
    let reaped = || {
        let pid = std::fs::read_to_string(&own).unwrap_or_default();
        let stat = std::fs::read_to_string(format!("/proc/{}/stat", pid.trim()));
        let state = |stat: String| {
            stat.rsplit_once(") ")
                .map(|(_, state)| state.starts_with('Z'))
        };
        stat.ok().and_then(state) == Some(true)
    };
    let run = |tail: &str, released: u32, (late, limit): (u64, u64)| {
        for left in [&own, &go, &exit, &holder] {
            let _ = std::fs::remove_file(left);
        }
        let until = |file: &std::path::Path| {
            format!("while [ ! -e {} ]; do sleep 0.01; done", shell_word(file))
        };
        let (held, last) = (until(&go), until(&exit));
        let body = format!(
            "echo $$ > {}; ({held}{tail}) & echo $! > {}; echo early; {last}",
            shell_word(&own),
            shell_word(&holder)
        );
        stand_in(&inputs, &body);
        let mut readings = 0;
        let mut clock = || {
            readings += 1;
            if readings == 2 {
                std::fs::write(&exit, "").unwrap();
            }
            let mut waits = 0;
            while readings == 2 && !reaped() {
                assert!(waits < 12_000, "the stand-in did not exit");
                std::thread::sleep(Duration::from_millis(5));
                waits += 1;
            }
            if readings == released {
                std::fs::write(&go, "").unwrap();
            }
            Some(if readings > 2 { late } else { 1 })
        };
        let ended = tool(
            (&inputs, &sh()),
            &words,
            ("cell-out", 4096),
            (&mut clock, limit),
        );
        std::fs::write(&go, "").unwrap();
        let held = std::fs::read_to_string(&holder).unwrap();
        let held = format!("/proc/{}", held.trim());
        let mut waits = 0;
        while std::path::Path::new(&held).exists() {
            assert!(
                waits < 12_000,
                "the subshell that held the pipe did not exit"
            );
            std::thread::sleep(Duration::from_millis(5));
            waits += 1;
        }
        ended
    };
    let whole = Ok((0, "early\nlate\n".to_owned()));
    assert_eq!(run("; echo late", 4, (1, u64::MAX)), whole);
    assert_eq!(run("", 0, (40, 40)), Err(open));
    scratch.held();
}

#[test]
fn the_tape_step_gives_the_generator_the_bytes_the_workload_bounds() {
    let workload = Workload::parse(WORKLOAD.as_bytes()).unwrap();
    assert_eq!(workload.tape_bytes(), 4096 + 64 * (8 + 9 + 8));
    assert!(TAPE.len() as u64 <= workload.tape_bytes());
    let scratch = Quoted::new();
    let inputs = inputs(scratch.path());
    let golden = scratch.path().join("golden");
    std::fs::write(&golden, TAPE).unwrap();
    stand_in(&inputs, &format!("cat {}", shell_word(&golden)));
    let digest = Tape::parse(TAPE).unwrap().header().workload_sha256.clone();
    let rows = workload.tape_rows();
    assert_eq!(rows, [8, 9, 8]);
    let row = std::mem::size_of::<super::timed::Row>() as u64;
    assert_eq!((row, 3 * (1 << 25) * row), (48, 9 << 29));
    assert!(super::inputs::USAGE.contains("at 48 bytes a row: at most 4.5 GiB"));
    let run = |budget: u64| {
        let sized = (rows, budget);
        taped(
            (&inputs, &sh()),
            ("made", &digest),
            sized,
            (&mut clock(), u64::MAX),
        )
    };
    assert_eq!(run(TAPE.len() as u64), Ok(Tape::parse(TAPE).unwrap()));
    let short = TAPE.len() as u64 - 1;
    let over = format!("cell-tape: printed more than {short} bytes");
    assert_eq!(run(short), Err(over));
    scratch.held();
}

/// The parse of a staged tape takes a clock reading ahead of each block of 65,536 bytes. A reading at the limit ends the parse there with the limit's name, ahead of the refusal a tape cut at that block would read, and leaves the later blocks unread.
#[test]
fn the_tape_s_parse_reads_the_clock_ahead_of_each_block_and_ends_at_the_limit() {
    let header = TAPE.lines().next().unwrap();
    let rows = 6000u64;
    let mut text = format!("{header}\n{{\"section\":\"load\",\"rows\":{rows}}}\n");
    (0..rows).for_each(|key| text.push_str(&format!("[null,\"fill\",{key},0,1]\n")));
    text.push_str("{\"section\":\"open\",\"rows\":1,\"rate\":1}\n[0,\"get\",0,0,1]\n");
    text.push_str(&format!("{{\"section\":\"saturation\",\"rows\":{rows}}}\n"));
    (0..rows).for_each(|key| text.push_str(&format!("[null,\"get\",{key},0,1]\n")));
    let (len, block) = (text.len() as u64, 1u64 << 16);
    let blocks = len.div_ceil(block);
    assert!(blocks >= 4, "{len}");
    let scratch = Scratch::new();
    let path = scratch.path().join("staged");
    std::fs::write(&path, &text).unwrap();
    let mut stage = File::open(&path).unwrap();
    let mut read = |limit: u64| {
        stage.seek(SeekFrom::Start(0)).unwrap();
        let mut readings = 0;
        let mut counted = || {
            readings += 1;
            Some(readings)
        };
        let tape = parsed(&stage, ([rows, 1, rows], len), (&mut counted, limit));
        (tape, readings, stage.stream_position().unwrap())
    };
    let whole = Tape::parse(&text).unwrap();
    assert_eq!(read(u64::MAX), (Ok(whole.clone()), blocks + 1, len));
    assert_eq!(read(blocks + 2), (Ok(whole), blocks + 1, len));
    let late = || Err("cell-tape: its parse reached the limit".to_owned());
    assert_eq!(read(blocks + 1), (late(), blocks + 1, len));
    assert_eq!(read(3), (late(), 3, 2 * block));
    assert_eq!(read(1), (late(), 1, 0));
}

#[test]
fn a_tape_line_above_4096_bytes_is_refused_ahead_of_the_tape_s_reader() {
    let scratch = Quoted::new();
    let inputs = inputs(scratch.path());
    let digest = Tape::parse(TAPE).unwrap().header().workload_sha256.clone();
    let mut lines = TAPE.splitn(3, '\n');
    let (header, section, rows) = (
        lines.next().unwrap(),
        lines.next().unwrap(),
        lines.next().unwrap(),
    );
    let golden = scratch.path().join("golden");
    stand_in(&inputs, &format!("cat {}", shell_word(&golden)));
    let run = |width: usize| {
        let wide = format!("[{}]", "0".repeat(width - 2));
        std::fs::write(&golden, format!("{header}\n{section}\n{wide}\n{rows}")).unwrap();
        let room = ([8, 9, 8], (TAPE.len() + width + 1) as u64);
        taped(
            (&inputs, &sh()),
            ("made", &digest),
            room,
            (&mut clock(), u64::MAX),
        )
    };
    assert_eq!(run(4096), Err("line 3: a row".to_owned()));
    let above = "the tape: line 3 holds more than 4096 bytes";
    assert_eq!(run(4097), Err(above.to_owned()));
    scratch.held();
}

#[test]
fn a_refused_reservation_of_a_section_s_rows_ends_the_run_with_exit_1_and_its_cut() {
    let scratch = Quoted::new();
    let inputs = inputs(scratch.path());
    let tape = Tape::parse(TAPE).unwrap();
    let digest = tape.header().workload_sha256.clone();
    let header = TAPE.lines().next().unwrap();
    let rows = u64::MAX / 2;
    let golden = scratch.path().join("golden");
    let declared = format!("{header}\n{{\"section\":\"load\",\"rows\":{rows}}}\n");
    std::fs::write(&golden, declared).unwrap();
    stand_in(&inputs, &format!("cat {}", shell_word(&golden)));
    let sized = ([rows, 9, rows], 1 << 20);
    let refused = taped(
        (&inputs, &sh()),
        ("made", &digest),
        sized,
        (&mut clock(), u64::MAX),
    );
    let named = format!("line 2: no memory for the {rows} rows of section load");
    assert_eq!(refused, Err(named.clone()));
    let unstarted = || -> Result<Vec<String>, Unjudged> { panic!("the judge started") };
    let end = ended(
        (&inputs, "made"),
        Err(named.clone()),
        released(),
        unstarted,
        provenance(),
    );
    assert_eq!((end.exit, end.measures.len()), (1, 0));
    assert_eq!(end.record["cut"], named.as_str());
    assert_eq!(end.record["kernel_read"], "ok");
    scratch.held();
}

// The case runs in a fresh child of the test executable that runs only this case, since the file size limit and the disposition of `SIGXFSZ` are the process's.
#[test]
fn a_write_of_the_command_that_meets_the_file_size_limit_is_a_named_error_and_no_signal() {
    in_a_child_this_process_reaps(
        LIMITED,
        the_stage_the_image_and_the_samples_each_name_a_write_past_the_limit,
    );
}

/// The case starts from `SIGXFSZ` at its default and unblocked, which it sets itself, so a write past the limit would end the process. Under a file size limit of 4096 bytes and `limits_as_errors`, the three writes of the command's own process each return their step's error: the stage of a tool that prints 1,000,000 bytes, the copy of a tools binary into its image, and the publication of a samples text of 65,536 bytes, which leaves no samples file.
fn the_stage_the_image_and_the_samples_each_name_a_write_past_the_limit() {
    // SAFETY: `SIG_DFL` installs no handler, so the call runs no code of this process in a signal's context; it changes the disposition of `SIGXFSZ` alone, in the one-case child.
    let set = unsafe { libc::signal(libc::SIGXFSZ, libc::SIG_DFL) };
    assert_ne!(set, libc::SIG_ERR);
    masked(libc::SIG_UNBLOCK, libc::SIGXFSZ).unwrap();
    assert!(!ignored(libc::SIGXFSZ) && !listed("SigBlk:", libc::SIGXFSZ));
    assert_eq!(limits_as_errors(), Ok(()));
    assert!(ignored(libc::SIGXFSZ));
    let scratch = Scratch::new();
    let inputs = inputs(scratch.path());
    let shell = shell_in(&scratch);
    let held = Tools::pinned(&shell).unwrap();
    stand_in(&inputs, "head -c 1000000 /dev/zero");
    let limit = libc::rlimit {
        rlim_cur: 4096,
        rlim_max: 4096,
    };
    // SAFETY: `limit` is a valid `rlimit` for the call, which reads it and lowers the file size limit of this process alone. The standard library has no call that sets a resource limit.
    assert_eq!(unsafe { libc::setrlimit(libc::RLIMIT_FSIZE, &limit) }, 0);

    let words: [&OsStr; 1] = ["word".as_ref()];
    let staged = tool(
        (&inputs, &held),
        &words,
        ("cell-out", 1 << 21),
        (&mut clock(), u64::MAX),
    );
    let named = "cell-out: its output: FileTooLarge".to_owned();
    assert_eq!(staged, Err(named));
    let copied = Tools::pinned(&shell).err();
    let named = "the tools image: copy: FileTooLarge".to_owned();
    assert_eq!(copied, Some(Unpinned::Image(named)));
    let text = "0".repeat(1 << 16);
    let lock = OwnerLock::acquire(scratch.path()).unwrap();
    let digest = published(&lock, &text);
    assert!(digest.is_none());
    assert!(!scratch.path().join(super::record::SAMPLES).exists());
    assert_eq!(staged_names(&scratch), Vec::<String>::new());
}

fn line(target: &str, value: &str, low: &str, high: &str) -> String {
    format!(
        "MEASURE {{\"target\": \"{target}\", \"value\": {value}, \"low\": {low}, \"high\": {high}}}"
    )
}

/// `relayed` preserves integer counts, three-decimal latencies, and six-decimal times byte for byte. Bounds are inclusive. Empty input yields `Ok(Vec::new())`.
#[test]
fn the_judges_three_printed_forms_are_relayed() {
    let lines = [
        line("made.fill-throughput", "1048576", "0", "2097152"),
        line("made.hit-latency-p99", "1.250", "1.000", "12.000"),
        line(
            "made.first-recovered-hit",
            "0.000123",
            "0.000123",
            "0.000123",
        ),
        line(
            "made.origin-load",
            "340282366920938463463374607431768211455",
            "0",
            "340282366920938463463374607431768211455",
        ),
    ];
    let text: String = lines.iter().map(|line| format!("{line}\n")).collect();
    assert_eq!(relayed(&text, "made"), Ok(lines.to_vec()));
    assert_eq!(relayed("", "made"), Ok(Vec::new()));
}

/// `relayed` requires every line to match the judge's printed form and end with LF. A malformed line, CRLF terminator, or unterminated final line yields `Err` for the entire input. For a repeated measure name, `Err` identifies the name.
#[test]
fn a_line_outside_the_judges_form_is_refused() {
    let valid = line("made.origin-load", "2", "1", "3");
    let whole = format!("{valid}\n");
    assert_eq!(relayed(&whole, "made"), Ok(vec![valid.clone()]));
    let cut = "measure-judge printed a last line with no line feed";
    assert_eq!(relayed(&valid, "made").unwrap_err(), cut);
    assert_eq!(
        relayed(&format!("{whole}{valid}"), "made").unwrap_err(),
        cut
    );
    assert!(relayed(&format!("{valid}\r\n"), "made").is_err());
    assert!(relayed("\n", "made").is_err());
    assert!(relayed(&format!("{whole}\n"), "made").is_err());
    let id = "\"target\": \"made.origin-load\"";
    let counts = counts_of_no_get();
    for refused in [
        format!("MEASURE {{{id}, \"value\": 2, \"high\": 3}}"),
        format!("MEASURE {{{id}, \"low\": 1, \"high\": 3}}"),
        "MEASURE {\"value\": 2, \"low\": 1, \"high\": 3}".to_owned(),
        format!("MEASURE {{{id}, \"value\": 2, \"low\": 1}}"),
        format!("MEASURE {{{id}, \"value\": 2, \"value\": 2, \"low\": 1, \"high\": 3}}"),
        format!("MEASURE {{{id}, \"value\": 2, \"low\": 1, \"low\": 1, \"high\": 3}}"),
        format!("MEASURE {{{id}, \"value\": 2, \"low\": 1, \"high\": 3, \"high\": 3}}"),
        format!("MEASURE {{{id}, {id}, \"value\": 2, \"low\": 1, \"high\": 3}}"),
        format!("MEASURE {{{id}, \"value\": 2, \"low\": 1, \"high\": 3, \"unit\": 1}}"),
        format!("MEASURE {{{id}, \"value\": 2, \"low\": 1, \"upper\": 3}}"),
        line("made.origin-load", "2", "\"1\"", "3"),
        line("made.origin-load", "2", "null", "3"),
        line("made.origin-load", "2", "1", "true"),
        line("made.origin-load", "two", "1", "3"),
        line("made.origin-load", "2", "1e0", "3"),
        line("made.origin-load", "2", "-1", "3"),
        line("made.origin-load", "2", "01", "3"),
        line("made.origin-load", "2", "", "3"),
        line("made.origin-load", "2", "1", "3.5"),
        line("made.origin-load", "2", "3", "3"),
        line("made.origin-load", "2", "1", "1"),
        line("made.origin-load", "2", "3", "1"),
        line("made.hit-latency-p99", "2.000", "2.001", "3.000"),
        line("made.hit-latency-p99", "2.000", "1.000", "1.999"),
        line("made.hit-latency-p99", "2.000", "1", "3.000"),
        line("made.hit-latency-p99", "2.000", "1.000", "3.000000"),
        line("made.hit-latency-p99", "2.000", "1.000", "3.00"),
        line("made.hit-latency-p99", ".500", "0.000", "3.000"),
        line("ebs.origin-load", "2", "1", "3"),
        line("made", "2", "1", "3"),
        line("made.", "2", "1", "3"),
        line("made.Origin Load", "2", "1", "3"),
        line("made-origin-load", "2", "1", "3"),
        valid.replace(": ", ":"),
        valid.replace(", ", ","),
        valid.replace("MEASURE ", "MEASURE  "),
        format!(" {valid}"),
        format!("{valid} "),
        format!("{valid}}}"),
        valid.trim_end_matches('}').to_owned(),
        "MEASURE {}".to_owned(),
        "RECORD {}".to_owned(),
        format!("\n{valid}"),
        counts[0].clone(),
        counts.join("\n"),
    ] {
        assert!(
            relayed(&format!("{refused}\n"), "made").is_err(),
            "{refused}"
        );
        let behind = format!("{valid}\n{refused}\n");
        assert!(relayed(&behind, "made").is_err(), "{refused}");
    }
    let alone = relayed(&format!("{}\n", counts.join("\n")), "made");
    let first = format!("measure-judge printed {:?}", counts[0]);
    assert_eq!(alone, Err(first), "the five GETS lines alone");
    let twice = format!("{valid}\n{}\n", line("made.origin-load", "4", "4", "4"));
    let refused = relayed(&twice, "made").unwrap_err();
    assert_eq!(refused, "measure-judge printed origin-load twice");
    let other = line("made.refill-time", "4.000000", "4.000000", "4.000000");
    let two = format!("{valid}\n{other}\n");
    assert_eq!(relayed(&two, "made"), Ok(vec![valid, other]));
}

/// Both tools inherit the calling thread's seccomp filter, under which `socket` and `socketpair` return `EPERM`: each tool reports the calling thread's `Seccomp_filters` count. Each tool sees descriptors 0, 1 and 2 alone. The sealed image's descriptor carries `FD_CLOEXEC` ahead of both starts. After both starts the parent holds the planted descriptor with `FD_CLOEXEC` set.
#[test]
fn a_sealed_tool_starts_with_no_socket_and_only_standard_descriptors() {
    let id = "storage::device::spdk::hardware_tests::cell::tools_tests::a_sealed_tool_starts_with_no_socket_and_only_standard_descriptors";
    in_a_child_this_process_reaps(id, || {
        let scratch = Scratch::new();
        let mut inputs = inputs(scratch.path());
        inputs.top = "-c".into();
        let inherited = File::open("/dev/null").unwrap();
        // SAFETY: inherited is open. F_DUPFD returns a fresh descriptor with its flags at 0.
        let fd = unsafe { libc::fcntl(inherited.as_raw_fd(), libc::F_DUPFD, 100) };
        assert!(fd >= 100, "{}", io::Error::last_os_error());
        // SAFETY: F_DUPFD gave the caller sole ownership of fd; OwnedFd::from_raw_fd takes that ownership.
        let inherited = unsafe { OwnedFd::from_raw_fd(fd) };
        // SAFETY: each descriptor read stays open across its flag read.
        let flags = |fd: libc::c_int| unsafe { libc::fcntl(fd, libc::F_GETFD) };
        assert_eq!(
            flags(inherited.as_raw_fd()),
            0,
            "premise: the planted descriptor"
        );
        // `sed` takes the status in one rendering. A shell's `read` of one line seeks back to that
        // line's end and the kernel renders the text again. `SigQ`, ahead of `Seccomp_filters`, counts
        // the signals queued for every process of the user, and where that count has changed its length
        // the next line is cut or missed.
        let census = r#"for fd in /proc/$$/fd/*; do
            if [ -L "$fd" ]; then printf '%s\n' "${fd##*/}"; fi
        done
        sed -n 's/^Seccomp_filters:[[:space:]]*/filters /p' /proc/$$/status"#;
        let shell = sh();
        let image = flags(shell.image().as_raw_fd());
        assert_eq!(image, libc::FD_CLOEXEC, "the sealed image's descriptor");
        let sockets = || {
            let paired = std::os::unix::net::UnixStream::pair().map_err(|error| error.kind());
            let opened = std::os::unix::net::UnixDatagram::unbound().map_err(|error| error.kind());
            (paired.err(), opened.err())
        };
        assert_eq!(sockets(), (None, None), "premise: ahead of the filter");
        refuse_calls(&[libc::SYS_socket, libc::SYS_socketpair]);
        let denied = Some(io::ErrorKind::PermissionDenied);
        assert_eq!(sockets(), (denied, denied), "premise: the filter");
        let status = std::fs::read_to_string("/proc/thread-self/status").unwrap();
        let filters = status.lines().find_map(|line| {
            let count = line.strip_prefix("Seccomp_filters:")?.trim();
            count.parse::<u64>().ok()
        });
        let filters = filters.expect("premise: the kernel counts a thread's filters");
        assert!(filters > 0, "premise: the calling thread holds its filter");
        let listed = format!("0\n1\n2\nfilters {filters}\n");
        for name in ["measure-tape", "measure-judge"] {
            let words = [OsStr::new(census), OsStr::new(name)];
            let (code, text) = tool(
                (&inputs, &shell),
                &words,
                (name, 4096),
                (&mut clock(), 5_000_000),
            )
            .unwrap();
            assert_eq!(code, 0, "{name}");
            assert_eq!(text, listed, "{name}: child descriptors and filters");
        }
        assert_eq!(
            flags(inherited.as_raw_fd()),
            libc::FD_CLOEXEC,
            "the planted descriptor"
        );
    });
}

/// `refuse_calls` installs on the calling thread a seccomp filter that answers each call of `calls` with `EPERM` and admits every other call. The filter holds for the thread, each thread it starts afterwards and each process those threads start.
pub(crate) fn refuse_calls(calls: &[libc::c_long]) {
    let refused = libc::SECCOMP_RET_ERRNO | u32::try_from(libc::EPERM).expect("an errno");
    filter_calls(calls, refused);
}

/// `end_at_calls` installs a filter with the same scope as `refuse_calls`. When a thread invokes a syscall listed in `calls`, the kernel terminates the process with `SIGSYS` before executing the syscall.
pub(crate) fn end_at_calls(calls: &[libc::c_long]) {
    filter_calls(calls, libc::SECCOMP_RET_KILL_PROCESS);
}

/// `coreless` sets the calling process's core file limit to zero and its dumpable attribute to 0. The kernel skips the core dump of a process whose dumpable attribute is 0, whether the core pattern names a file or a pipe.
pub(crate) fn coreless() {
    let none = libc::rlimit {
        rlim_cur: 0,
        rlim_max: 0,
    };
    // SAFETY: `none` remains valid for the duration of `setrlimit`.
    let lowered = unsafe { libc::setrlimit(libc::RLIMIT_CORE, &raw const none) };
    assert_eq!(lowered, 0, "{}", io::Error::last_os_error());
    let off: libc::c_ulong = 0;
    // SAFETY: `prctl` expects each variadic operand as a `c_ulong`.
    let cleared = unsafe { libc::prctl(libc::PR_SET_DUMPABLE, off, off, off, off) };
    assert_eq!(cleared, 0, "{}", io::Error::last_os_error());
}

/// `dumpable` returns the calling process's dumpable attribute, which is 0 after `coreless` returns in the same process.
pub(crate) fn dumpable() -> libc::c_int {
    let off: libc::c_ulong = 0;
    // SAFETY: `prctl` expects each variadic operand as a `c_ulong`.
    unsafe { libc::prctl(libc::PR_GET_DUMPABLE, off, off, off, off) }
}

/// `ended_by` runs only case `id` in a child under `env`. It returns `Ok(None)` if the case passes or `Ok(Some(signal))` if a signal terminates the child. The `limit` interval begins after `ExactChild::spawn` returns.
///
/// # Errors
///
/// `ended_by` prefixes spawn errors with `the child's start: ` and reports the child's status and stderr on case failure. For an unfinished child, it returns the debug representation of the outcome from `finish`.
pub(crate) fn ended_by(
    id: &str,
    env: &[(&str, &OsStr)],
    limit: Duration,
) -> Result<Option<i32>, String> {
    let child = crate::exact_child::ExactChild::spawn(id, child_env(env).as_slice())
        .map_err(|error| format!("the child's start: {error}"))?;
    match child.finish(Instant::now() + limit) {
        crate::exact_child::Outcome::Completed { .. } => Ok(None),
        crate::exact_child::Outcome::Crashed { signal, .. } => Ok(Some(signal)),
        crate::exact_child::Outcome::Failed { status, stderr, .. } => {
            Err(format!("{status:?}: {stderr:?}"))
        }
        unfinished => Err(format!("{unfinished:?}")),
    }
}

/// `available_parallelism` calls `sched_getaffinity` on the filtered thread, causing the kernel to terminate the entire child with `SIGSYS`.
#[test]
fn a_listed_call_on_one_thread_ends_the_whole_process_with_sigsys() {
    const CASE: &str = concat!(
        "storage::device::spdk::hardware_tests::cell::tools_tests::",
        "a_listed_call_on_one_thread_ends_the_whole_process_with_sigsys",
    );
    if crate::exact_child::is_child(CASE) {
        coreless();
        assert_eq!(dumpable(), 0, "the kernel dumps no core of this child");
        let ending = std::thread::spawn(|| {
            end_at_calls(&[libc::SYS_sched_getaffinity]);
            std::thread::available_parallelism().map(std::num::NonZero::get)
        });
        let read = ending.join();
        panic!("the affinity read returned to its process: {read:?}");
    }
    assert_eq!(children_awaited(), Ok(()));
    let limit = Duration::from_secs(super::commands_tests::CHILD_LIMIT_S);
    let unstarted = ended_by(CASE, &[("\0", OsStr::new(""))], limit).unwrap_err();
    assert!(unstarted.starts_with("the child's start: "), "{unstarted}");
    if let Err(premise) = filter_premise(limit) {
        eprintln!("skipped: {CASE}: {premise}");
        return;
    }
    assert_eq!(ended_by(CASE, &[], limit), Ok(Some(libc::SIGSYS)));
}

#[test]
fn a_tagged_line_reaches_its_writer_in_one_write() {
    struct Counted(Vec<Vec<u8>>);
    impl Write for Counted {
        fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
            self.0.push(bytes.to_vec());
            Ok(bytes.len())
        }

        fn flush(&mut self) -> io::Result<()> {
            Ok(())
        }
    }
    let mut out = Counted(Vec::new());
    super::measure::tagged(&mut out, "RECORD", "{\"exit\":0}").unwrap();
    assert_eq!(out.0, [b"\nRECORD {\"exit\":0}\n".to_vec()]);
}

#[test]
fn a_line_printed_to_a_descriptor_open_for_reading_alone_returns_the_kernel_s_refusal() {
    let id = "storage::device::spdk::hardware_tests::cell::tools_tests::a_line_printed_to_a_descriptor_open_for_reading_alone_returns_the_kernel_s_refusal";
    in_a_child_this_process_reaps(id, || {
        use std::io::Read;
        // SAFETY: `F_DUPFD_CLOEXEC` returns a fresh descriptor of the open descriptor 1.
        let kept = unsafe { libc::fcntl(libc::STDOUT_FILENO, libc::F_DUPFD_CLOEXEC, 3) };
        assert!(kept >= 3, "{}", io::Error::last_os_error());
        // SAFETY: `F_DUPFD_CLOEXEC` gave this caller sole ownership of `kept`.
        let kept = unsafe { OwnedFd::from_raw_fd(kept) };
        // SAFETY: `dup2` replaces descriptor 1 of this one-case child with an open descriptor that the caller keeps open through the call.
        let placed =
            |over: &dyn AsRawFd| match unsafe { libc::dup2(over.as_raw_fd(), libc::STDOUT_FILENO) }
            {
                -1 => Err(io::Error::last_os_error()),
                _ => Ok(()),
            };
        let reading = File::open("/dev/null").unwrap();
        placed(&reading).unwrap();
        let through_std = super::measure::tagged(&mut io::stdout().lock(), "RECORD", "{}");
        let refused = super::measure::tagged(&mut super::tools::Printed, "RECORD", "{}");
        let (mut read, written) = io::pipe().unwrap();
        let piped = placed(&written);
        let printed = super::measure::tagged(&mut super::tools::Printed, "RECORD", "{}");
        let restored = placed(&kept);
        drop(written);
        restored.unwrap();
        piped.unwrap();
        assert!(
            through_std.is_ok(),
            "premise: the standard library's writer reads the refused write as written"
        );
        let refused = refused.map_err(|error| error.raw_os_error());
        assert_eq!(refused, Err(Some(libc::EBADF)));
        assert!(printed.is_ok(), "{printed:?}");
        let mut line = String::new();
        read.read_to_string(&mut line).unwrap();
        assert_eq!(line, "\nRECORD {}\n");
    });
}

#[test]
fn the_cell_s_sources_name_no_standard_output_of_the_library_and_one_read_of_the_executable() {
    let cell = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("src/storage/device/spdk/hardware_tests/cell");
    let mut tree = Vec::new();
    crate::oracle::guard_tests::sources(&cell, &cell, &mut tree);
    let sources = || tree.iter().filter(|(path, _)| !path.ends_with("_tests.rs"));
    assert!(sources().any(|(path, _)| path == "measure.rs"));
    let naming = |call: &[&str]| {
        let found = sources().filter(|(_, text)| {
            let tokens = crate::oracle::guard_tests::tokens(text);
            tokens.windows(call.len()).any(|run| run == call)
        });
        found.map(|(path, _)| path.as_str()).collect::<Vec<_>>()
    };
    assert_eq!(naming(&["stdout", "(", ")"]), Vec::<&str>::new());
    assert_eq!(naming(&["Stdout"]), Vec::<&str>::new());
    assert_eq!(naming(&["print", "!"]), Vec::<&str>::new());
    assert_eq!(naming(&["println", "!"]), Vec::<&str>::new());
    assert_eq!(
        naming(&["Printed"]).len(),
        7,
        "premise: the scan reads the commands' sources"
    );
    let images = sources().map(|(_, text)| text.matches("/proc/self/exe").count());
    assert_eq!(images.sum::<usize>(), 1);
}

pub(crate) fn filter_calls(calls: &[libc::c_long], action: u32) {
    let statement = |code: u32, jt: u8, k: u32| libc::sock_filter {
        code: u16::try_from(code).expect("a BPF code fits 16 bits"),
        jt,
        jf: 0,
        k,
    };
    let number = |call: libc::c_long| u32::try_from(call).expect("a system call number");
    let equal = libc::BPF_JMP | libc::BPF_JEQ | libc::BPF_K;
    // The system call's number is the first word of `seccomp_data`. A call that matches jumps over the later
    // comparisons and the admitting statement to the statement of `action`.
    let mut filter = vec![statement(libc::BPF_LD | libc::BPF_W | libc::BPF_ABS, 0, 0)];
    for (at, call) in calls.iter().enumerate() {
        let over = u8::try_from(calls.len() - at).expect("the calls fit one jump");
        filter.push(statement(equal, over, number(*call)));
    }
    filter.push(statement(libc::BPF_RET, 0, libc::SECCOMP_RET_ALLOW));
    filter.push(statement(libc::BPF_RET, 0, action));
    super::binding::filtered(&filter);
}

fn digest_of(path: &str) -> String {
    sha256_of(&std::fs::read(path).unwrap())
}

fn image_digest(tools: &Tools) -> String {
    let mut image = tools.image();
    image.seek(SeekFrom::Start(0)).unwrap();
    sha256_through(image).unwrap()
}

/// Every descriptor of this process on the inode of `tools`'s image, by its `/proc/self/fd` path.
fn descriptors_of(tools: &Tools) -> Vec<std::path::PathBuf> {
    let image = tools.image().metadata().unwrap();
    let held = std::fs::read_dir("/proc/self/fd").unwrap();
    let same = |path: &std::path::PathBuf| {
        std::fs::metadata(path)
            .is_ok_and(|meta| (meta.dev(), meta.ino()) == (image.dev(), image.ino()))
    };
    (held.map(|entry| entry.unwrap().path()))
        .filter(same)
        .collect()
}

/// The tools file is rewritten in place behind the image's digest and ahead of the child's start, rewritten once more inside the child's life, and restored before the child ends. The child reads its own executable as the hashed bytes both times, and the operator's file reads restored behind it.
#[test]
fn a_tools_file_rewritten_and_restored_inside_one_child_leaves_the_child_on_the_hashed_bytes() {
    let scratch = Quoted::new();
    let mut inputs = inputs(scratch.path());
    let file = scratch.path().join("tools");
    std::fs::copy("/bin/sh", &file).unwrap();
    std::fs::set_permissions(&file, PermissionsExt::from_mode(0o755)).unwrap();
    inputs.tools = file.clone();
    let held = Tools::pinned(&file).unwrap();
    let (shell, other) = (digest_of("/bin/sh"), digest_of("/bin/false"));
    assert_ne!(shell, other);
    assert_eq!(held.sha256(), shell);

    std::fs::write(&file, std::fs::read("/bin/false").unwrap()).unwrap();
    assert!(held.unchanged((&mut clock(), u64::MAX)).is_err());
    let path = shell_word(&file);
    let body = format!(
        "sha256sum < /proc/$$/exe; cat /bin/sh > {path}; cat /bin/false > {path}; \
         sha256sum < {path}; sha256sum < /proc/$$/exe; cat /bin/sh > {path}"
    );
    stand_in(&inputs, &body);
    let words: [&OsStr; 1] = ["word".as_ref()];
    let (code, text) = tool(
        (&inputs, &held),
        &words,
        ("cell-out", 4096),
        (&mut clock(), u64::MAX),
    )
    .unwrap();
    let printed: Vec<&str> = (text.lines())
        .map(|line| line.split_whitespace().next().unwrap())
        .collect();
    assert_eq!(code, 0, "{text}");
    assert_eq!(printed, [shell.as_str(), other.as_str(), shell.as_str()]);
    assert_eq!(held.unchanged((&mut clock(), u64::MAX)), Ok(()));
    assert_eq!(image_digest(&held), shell);
    assert_eq!(held.sha256(), shell);
    scratch.held();
}

/// The recheck reads the file that the pin opened, through that descriptor. A file put at the pinned path behind the pin is not read, so the recheck passes over it; other bytes in the opened file, which has no name by then, are refused. The usage text says which file is read.
#[test]
fn the_recheck_reads_the_file_the_pin_opened_and_no_file_put_at_its_path_since() {
    let scratch = Scratch::new();
    let file = shell_in(&scratch);
    let held = Tools::pinned(&file).unwrap();
    let opened = OpenOptions::new().write(true).open(&file).unwrap();
    let other = scratch.anchored().join("other");
    std::fs::copy("/bin/false", &other).unwrap();
    std::fs::rename(&other, &file).unwrap();
    assert_eq!(digest_of(file.to_str().unwrap()), digest_of("/bin/false"));
    assert_ne!(held.sha256(), digest_of("/bin/false"));
    assert_eq!(held.unchanged((&mut clock(), u64::MAX)), Ok(()));
    opened.write_all_at(b"\x00", 0).unwrap();
    let changed = Err("the tools binary changed behind its digest".to_owned());
    assert_eq!(held.unchanged((&mut clock(), u64::MAX)), changed);
    for stated in [
        "the file that was opened for the copy is read again through that descriptor, under the limit",
        "a file put at KESTRIKE_CELL_TOOLS behind the copy is not read",
    ] {
        assert!(super::inputs::USAGE.contains(stated), "{stated}");
    }
}

/// The read position of this process's one descriptor on `file`, from its `/proc/self/fdinfo` entry.
fn position_on(file: &std::path::Path) -> u64 {
    let named = std::fs::canonicalize(file).unwrap();
    let held = std::fs::read_dir("/proc/self/fd").unwrap();
    let on: Vec<_> = (held.map(|entry| entry.unwrap()))
        .filter(|entry| std::fs::read_link(entry.path()).is_ok_and(|target| target == named))
        .collect();
    assert_eq!(on.len(), 1, "{on:?}");
    let info = std::path::Path::new("/proc/self/fdinfo").join(on[0].file_name());
    let info = std::fs::read_to_string(info).unwrap();
    let pos = info.lines().find_map(|line| line.strip_prefix("pos:"));
    pos.unwrap().trim().parse().unwrap()
}

/// The recheck of the operator's file compares its length with the image's first: a file that grew behind the pin is refused with no clock reading and its descriptor's position where it stood. A file of the image's length is hashed under the clock, and a clock at the limit ends the recheck with the limit's name ahead of the first block.
#[test]
fn a_tools_file_that_grows_behind_the_pin_is_refused_by_its_length_with_no_byte_read() {
    let scratch = Scratch::new();
    let file = shell_in(&scratch);
    let held = Tools::pinned(&file).unwrap();
    let len = held.image().metadata().unwrap().len();
    let changed = Err("the tools binary changed behind its digest".to_owned());
    let mut readings = 0;
    let mut counted = || {
        readings += 1;
        Some(readings)
    };
    assert_eq!(held.unchanged((&mut counted, u64::MAX)), Ok(()));
    let blocks = len.div_ceil(1 << 16);
    let grow = OpenOptions::new().write(true).open(&file).unwrap();
    grow.set_len(len + (1 << 30)).unwrap();
    assert_eq!(held.unchanged((&mut counted, u64::MAX)), changed);
    grow.set_len(len - 1).unwrap();
    assert_eq!(held.unchanged((&mut counted, u64::MAX)), changed);
    drop(grow);
    assert_eq!((readings, position_on(&file)), (blocks + 1, len));

    let rewrite = |bytes: &[u8]| {
        let again = OpenOptions::new().write(true).truncate(true).open(&file);
        again.unwrap().write_all(bytes).unwrap();
    };
    let mut shell = std::fs::read("/bin/sh").unwrap();
    rewrite(&shell);
    assert_eq!(held.unchanged((&mut clock(), u64::MAX)), Ok(()));
    let late = Err("the tools binary: its recheck reached the limit".to_owned());
    assert_eq!(held.unchanged((&mut || Some(20), 20)), late);
    assert_eq!(held.unchanged((&mut || None, 20)), late);
    assert_eq!(position_on(&file), 0);
    assert_eq!(held.unchanged((&mut || Some(19), 20)), Ok(()));
    *shell.last_mut().unwrap() ^= 1;
    rewrite(&shell);
    assert_eq!(held.unchanged((&mut clock(), u64::MAX)), changed);
    assert_eq!(position_on(&file), len);
}

/// `sha256_within` reads no byte past its bound but one: a file of the bound's length is hashed whole, and a longer file reads `Longer` with the position one byte past the bound. A refusal of `timely` ends it ahead of the next block.
#[test]
fn a_bounded_hash_reads_one_byte_past_its_bound_and_asks_the_clock_ahead_of_each_block() {
    let scratch = Scratch::new();
    let path = scratch.path().join("bytes");
    let bytes: Vec<u8> = (0..200_000u32).map(|at| (at % 251) as u8).collect();
    std::fs::write(&path, &bytes).unwrap();
    let mut file = File::open(&path).unwrap();
    let mut within = |bound: u64, blocks: u64| {
        file.seek(SeekFrom::Start(0)).unwrap();
        let mut asked = 0;
        let mut timely = || {
            asked += 1;
            asked <= blocks
        };
        let hashed = sha256_within(&file, bound, &mut timely).unwrap();
        (hashed, file.stream_position().unwrap())
    };
    let whole = Hashed::Whole(sha256_of(&bytes));
    assert_eq!(within(200_000, u64::MAX), (whole.clone(), 200_000));
    assert_eq!(within(u64::MAX, u64::MAX), (whole, 200_000));
    assert_eq!(within(199_999, u64::MAX), (Hashed::Longer, 200_000));
    assert_eq!(within(70_000, u64::MAX), (Hashed::Longer, 70_001));
    assert_eq!(within(0, u64::MAX), (Hashed::Longer, 1));
    assert_eq!(within(200_000, 0), (Hashed::Late, 0));
    assert_eq!(within(200_000, 2), (Hashed::Late, 2 << 16));
    assert_eq!(within(200_000, 4), (Hashed::Late, 200_000));
    let unreadable = OpenOptions::new().write(true).open(&path).unwrap();
    assert!(sha256_within(&unreadable, 200_000, &mut || true).is_err());
    assert!(sha256_through(&unreadable).is_err());
}

/// The image refuses a write, a truncation and a growth through the descriptor the run holds and through a second descriptor opened on it for writing, and reads the same digest behind every attempt.
#[test]
fn the_tools_image_refuses_a_write_through_every_descriptor_the_run_holds() {
    let held = sh();
    let shell = digest_of("/bin/sh");
    let len = held.image().metadata().unwrap().len();
    assert_eq!(len, std::fs::metadata("/bin/sh").unwrap().len());
    let denied = |written: io::Result<()>| {
        written.err().map(|error| error.kind()) == Some(io::ErrorKind::PermissionDenied)
    };
    let attempts = |mut image: &File| {
        [
            image.write_all(b"other bytes"),
            image.write_all_at(b"other bytes", 0),
            image.write_all_at(b"other bytes", len),
            image.set_len(0),
            image.set_len(len - 1),
            image.set_len(len + 1),
        ]
    };
    for written in attempts(held.image()) {
        assert!(denied(written));
    }
    let descriptors = descriptors_of(&held);
    assert_eq!(descriptors.len(), 1, "{descriptors:?}");
    for path in descriptors {
        let second = OpenOptions::new().read(true).write(true).open(&path);
        for written in attempts(&second.unwrap()) {
            assert!(denied(written));
        }
        let truncating = OpenOptions::new().write(true).truncate(true).open(&path);
        assert!(denied(truncating.map(drop)));
    }
    assert_eq!(held.image().metadata().unwrap().len(), len);
    assert_eq!(
        (image_digest(&held), held.sha256()),
        (shell.clone(), &*shell)
    );
}

/// A kernel that refuses the memory file, or a memory file that refuses its seals, is a named refusal of the image and no tools; a kernel without the execute flag is asked once more without it; a file with no ELF magic or above the image's bound is refused.
#[test]
fn a_refused_image_is_named_by_its_step_and_leaves_no_tools() {
    let scratch = Scratch::new();
    let shell = shell_in(&scratch);
    let source = File::open(&shell).unwrap();
    let image = |refused: String| Err(Unpinned::Image(refused));
    let calls = std::cell::RefCell::new(Vec::new());
    let refusing = |code: i32| {
        let calls = &calls;
        move |flags: libc::c_uint| -> io::Result<File> {
            calls.borrow_mut().push(flags);
            Err(io::Error::from_raw_os_error(code))
        }
    };
    let plain = libc::MFD_CLOEXEC | libc::MFD_ALLOW_SEALING;
    for (code, kind, asked) in [
        (libc::ENOSYS, "Unsupported", vec![plain | libc::MFD_EXEC]),
        (
            libc::EACCES,
            "PermissionDenied",
            vec![plain | libc::MFD_EXEC],
        ),
        (
            libc::EINVAL,
            "InvalidInput",
            vec![plain | libc::MFD_EXEC, plain],
        ),
    ] {
        calls.borrow_mut().clear();
        let refused = imaged(&source, refusing(code)).map(|(_, digest)| digest);
        let named = format!("the tools image: memfd_create: {kind}");
        assert_eq!((refused, calls.take()), (image(named), asked));
    }
    // The second call's file is the case's input and no policy of the running kernel: `memory_file(anonymous)` yields a file with the execute right on every kernel, as a kernel without the flag does, and the other input clears that right.
    let executable = |_flags: libc::c_uint| memory_file(anonymous);
    let plain_mode = |flags: libc::c_uint| {
        let file = anonymous(flags)?;
        file.set_permissions(PermissionsExt::from_mode(0o666))?;
        Ok(file)
    };
    type Second<'a> = &'a dyn Fn(libc::c_uint) -> io::Result<File>;
    let seconds: [(Second<'_>, bool); 2] = [(&executable, true), (&plain_mode, false)];
    for (second, kept) in seconds {
        let older = |flags: libc::c_uint| {
            calls.borrow_mut().push(flags);
            match flags & libc::MFD_EXEC {
                0 => second(flags),
                _ => Err(io::Error::from_raw_os_error(libc::EINVAL)),
            }
        };
        let made = imaged(&source, older);
        assert_eq!(calls.take(), [plain | libc::MFD_EXEC, plain]);
        let right = made
            .as_ref()
            .map(|(image, _)| image.metadata().unwrap().mode() & 0o111 != 0);
        let digest = made.as_ref().map(|(_, digest)| digest.clone());
        let unexecutable = "the tools image: its size or its execute right".to_owned();
        match kept {
            true => assert_eq!(
                (right.ok(), digest.ok()),
                (Some(true), Some(digest_of(shell.to_str().unwrap())))
            ),
            false => assert_eq!(digest.map_err(Clone::clone), image(unexecutable)),
        }
    }

    let unsealable = |flags: libc::c_uint| anonymous(flags & !libc::MFD_ALLOW_SEALING);
    let refused = imaged(&source, unsealable).map(|(_, digest)| digest);
    let named = "the tools image: seal: PermissionDenied".to_owned();
    assert_eq!(refused, image(named));
    let unwritable = |_| File::open("/dev/null");
    let refused = imaged(&source, unwritable).map(|(_, digest)| digest);
    assert!(
        matches!(&refused, Err(Unpinned::Image(named)) if named.starts_with("the tools image: copy: ")),
        "{refused:?}"
    );

    let script = scratch.path().join("script");
    std::fs::write(&script, "#!/bin/sh\n").unwrap();
    std::fs::set_permissions(&script, PermissionsExt::from_mode(0o755)).unwrap();
    assert_eq!(Tools::pinned(&script).err(), Some(Unpinned::File));
    let sparse = scratch.path().join("sparse");
    let above = File::create(&sparse).unwrap();
    above.write_all_at(b"\x7fELF", 0).unwrap();
    above.set_len(IMAGE_BYTES + 1).unwrap();
    std::fs::set_permissions(&sparse, PermissionsExt::from_mode(0o755)).unwrap();
    let named = format!("the tools image: the binary is above {IMAGE_BYTES} bytes");
    assert_eq!(Tools::pinned(&sparse).err(), Some(Unpinned::Image(named)));
    above.set_len(4).unwrap();
    let small = Tools::pinned(&sparse).unwrap();
    assert_eq!(small.sha256(), sha256_of(b"\x7fELF"));
    assert_eq!(
        memory_file(anonymous)
            .map(|file| file.metadata().unwrap().len())
            .ok(),
        Some(0)
    );
}

/// `Pinned::sealed_as` seals the copy before it refuses a length mismatch with `InvalidData`, and a content read ahead of that refusal would return `EBADF` on the write-only descriptor. On success, `Pinned::sealed_as` hashes the whole copy and leaves the shared file offset as a retained clone set it.
#[test]
fn a_targets_copy_that_a_step_refuses_or_that_holds_other_bytes_is_refused() {
    let bytes: &[u8] = br#"{"the targets": "of the preflight"}"#;
    let held = Pinned::of(bytes).unwrap();
    assert_eq!(held.sha256(), sha256_of(bytes));
    assert_eq!(std::fs::read(held.path()).unwrap(), bytes);

    let sealing = || memory_file(anonymous).unwrap();
    let reopened = |options: &mut OpenOptions| {
        let made = sealing();
        options
            .open(format!("/proc/self/fd/{}", made.as_raw_fd()))
            .unwrap()
    };
    let raw = |made: io::Result<Pinned>| made.err().and_then(|error| error.raw_os_error());
    let unwritable = reopened(OpenOptions::new().read(true));
    assert_eq!(raw(Pinned::written(unwritable, bytes)), Some(libc::EBADF));
    let unsealable = memory_file(|flags| anonymous(flags & !libc::MFD_ALLOW_SEALING)).unwrap();
    assert_eq!(raw(Pinned::written(unsealable, bytes)), Some(libc::EPERM));
    let unreadable = reopened(OpenOptions::new().write(true));
    assert_eq!(raw(Pinned::written(unreadable, bytes)), Some(libc::EBADF));

    let filled = |content: &[u8]| {
        let mut file = sealing();
        file.write_all(content).unwrap();
        file
    };
    let kind = |made: io::Result<Pinned>| made.err().map(|error| error.kind());
    let mut longer = reopened(OpenOptions::new().write(true));
    longer.write_all(&[bytes, b" "].concat()).unwrap();
    let retained = longer.try_clone().unwrap();
    let refused = kind(Pinned::sealed_as(longer, bytes));
    // SAFETY: `retained` holds its descriptor open across the call, and `F_GET_SEALS` reads and writes no memory of this process.
    let seals = unsafe { libc::fcntl(retained.as_raw_fd(), libc::F_GET_SEALS) };
    let fixed = libc::F_SEAL_WRITE | libc::F_SEAL_GROW | libc::F_SEAL_SHRINK | libc::F_SEAL_SEAL;
    assert_eq!(
        (refused, seals & fixed),
        (Some(io::ErrorKind::InvalidData), fixed)
    );
    let other: Vec<u8> = bytes.iter().map(|byte| byte ^ 1).collect();
    let refused = kind(Pinned::sealed_as(filled(&other), bytes));
    assert_eq!(refused, Some(io::ErrorKind::InvalidData));
    let whole = filled(bytes);
    let mut moved = whole.try_clone().unwrap();
    moved.seek(SeekFrom::Start(3)).unwrap();
    let digest = Pinned::sealed_as(whole, bytes).map(|pinned| pinned.sha256().to_owned());
    let left = moved.stream_position().unwrap();
    assert_eq!((digest.ok(), left), (Some(sha256_of(bytes)), 3));
}

/// `sha256_read_at` retries `Interrupted` even when `length` is zero. Before `length`, it continues hashing after a positive short read and returns `UnexpectedEof` on a zero-byte read.
#[test]
fn an_interrupted_or_short_positional_read_leaves_the_digest_of_the_whole_input() {
    let bytes: &[u8] = br#"{"the targets": "of the preflight"}"#;
    for given in [&[][..], bytes] {
        let (mut calls, mut interrupted) = (0, false);
        let read = |block: &mut [u8], at: u64| {
            calls += 1;
            if !interrupted {
                interrupted = true;
                return Err(io::ErrorKind::Interrupted.into());
            }
            let left = given
                .get(usize::try_from(at).unwrap()..)
                .unwrap_or_default();
            let taken = left.len().min(block.len()).min(4);
            block[..taken].copy_from_slice(&left[..taken]);
            Ok(taken)
        };
        let digest = sha256_read_at(read, given.len() as u64);
        assert_eq!(digest.ok(), Some(sha256_of(given)), "{} bytes", given.len());
        assert_eq!(calls, 2 + given.len().div_ceil(4).saturating_sub(1));
    }
    let ended = sha256_read_at(|_, _| Ok(0), 1).map_err(|error| error.kind());
    assert_eq!(ended, Err(io::ErrorKind::UnexpectedEof));
}

#[test]
fn a_text_moved_into_its_sealed_copy_holds_one_piece_beyond_its_own_bytes() {
    const PIECE: usize = 1 << 20;
    let text: Vec<u8> = (0..(9 * PIECE + 4097) as u32)
        .map(|at| b'a' + (at % 23) as u8)
        .collect();
    let (length, digest) = (text.len(), sha256_of(&text));
    let whole = text.clone();
    let (mut pieces, mut most) = (0, 0);
    let mut held = |copy: &File, capacity: usize| {
        pieces += 1;
        let copied = usize::try_from(copy.metadata().unwrap().blocks() * 512).unwrap();
        most = most.max(capacity + copied);
    };
    let copy = memory_file(anonymous).unwrap();
    let pinned = Pinned::moved_into(copy, text, PIECE, &mut held).unwrap();
    assert_eq!(pieces, 10, "nine whole pieces and the text's head");
    let page = 1 << 16;
    assert!(
        (length..=length + PIECE + page).contains(&most),
        "the text's capacity and the copy's allocated bytes reached {most} of {length}"
    );
    assert_eq!(pinned.sha256(), digest);
    let mapped = pinned.mapped().unwrap();
    assert!(*mapped == *whole, "the mapping reads the moved bytes");
    drop(mapped);
    let read = File::open(pinned.path()).unwrap();
    assert_eq!(sha256_through(&read).unwrap(), digest);

    let empty = Pinned::moved(String::new()).unwrap();
    assert_eq!(empty.sha256(), sha256_of(b""));
    assert!(empty.mapped().unwrap().is_empty());

    let shorter = memory_file(anonymous).unwrap();
    shorter.write_all_at(&[b'x'; 8], 0).unwrap();
    let longer = Pinned::moved_into(shorter, b"text".to_vec(), 2, &mut |_, _| ());
    let refused = longer.map(drop).map_err(|error| error.kind());
    assert_eq!(
        refused,
        Err(io::ErrorKind::InvalidData),
        "a copy that held bytes"
    );
}

#[test]
fn a_tool_s_capture_is_read_back_with_a_clock_reading_ahead_of_each_read() {
    use super::tools::read_back;
    let mut stage = memory_file(anonymous).unwrap();
    stage.write_all(b"MEASURE one\n").unwrap();
    let named = ("measure-judge", 64);
    let mut readings = 0_u64;
    let mut counting = || {
        readings += 1;
        Some(readings)
    };
    stage.rewind().unwrap();
    let text = read_back(&stage, named, (&mut counting, u64::MAX));
    assert_eq!(text.as_deref(), Ok("MEASURE one\n"));
    assert!(
        readings >= 2,
        "{readings} readings for the bytes and the end"
    );

    let late = Err("measure-judge: its read reached the limit".to_owned());
    stage.rewind().unwrap();
    assert_eq!(
        read_back(&stage, named, (&mut || Some(7), 7)),
        late,
        "at the limit"
    );
    stage.rewind().unwrap();
    assert_eq!(
        read_back(&stage, named, (&mut || None, u64::MAX)),
        late,
        "an unread clock"
    );
    let mut ticks = 0_u64;
    let mut second = || {
        ticks += 1;
        Some(ticks)
    };
    stage.rewind().unwrap();
    assert_eq!(
        read_back(&stage, named, (&mut second, 2)),
        late,
        "behind the first read"
    );

    stage.rewind().unwrap();
    let over = read_back(&stage, ("measure-judge", 4), (&mut clock(), u64::MAX));
    assert!(
        over.is_err_and(|why| why.starts_with("measure-judge: ")),
        "past its budget"
    );
    stage.set_len(0).unwrap();
    stage.rewind().unwrap();
    stage.write_all(&[0xff, b'\n']).unwrap();
    stage.rewind().unwrap();
    let text = read_back(&stage, named, (&mut clock(), u64::MAX));
    assert_eq!(text, Err("measure-judge: not UTF-8".to_owned()));
}

#[test]
fn a_tools_file_of_another_owner_or_with_a_write_right_beyond_its_owner_is_refused() {
    use super::tools::supplied;
    let (root, caller, other) = (0, 1000, 1001);
    for (owner, mode, admitted) in [
        (root, 0o755, true),
        (caller, 0o755, true),
        (caller, 0o500, true),
        (other, 0o755, false),
        (caller, 0o775, false),
        (caller, 0o757, false),
        (root, 0o777, false),
    ] {
        assert_eq!(supplied(owner, mode, caller), admitted, "{owner} {mode:o}");
    }
    assert!(
        !supplied(caller, 0o755, root),
        "another user's file under root"
    );

    let scratch = Scratch::new();
    let copy = shell_in(&scratch);
    let pinned = |mode: u32| {
        std::fs::set_permissions(&copy, PermissionsExt::from_mode(mode)).unwrap();
        Tools::pinned(&copy).map(|tools| tools.sha256().to_owned())
    };
    assert_eq!(
        pinned(0o755),
        Ok(sha256_of(&std::fs::read("/bin/sh").unwrap()))
    );
    for open in [0o775, 0o757, 0o777] {
        assert_eq!(pinned(open), Err(Unpinned::File), "{open:o}");
    }
    assert_eq!(pinned(0o644), Err(Unpinned::File), "no execute bit");
    assert_eq!(
        pinned(0o700),
        Ok(sha256_of(&std::fs::read("/bin/sh").unwrap()))
    );
}
