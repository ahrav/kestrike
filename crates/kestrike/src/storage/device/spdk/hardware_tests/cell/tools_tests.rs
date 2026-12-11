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

use super::inputs::Workload;
use super::measure::published;
use super::measure_tests::{WORKLOAD, clock, inputs, provenance, released, sh, stand_in};
use super::owner_tests::Scratch;
use super::phases_tests::TAPE;
use super::record::{Unjudged, ended};
use super::tape::Tape;
use super::tools::{
    Clock, Hashed, IMAGE_BYTES, Output, POLL, Reading, Tools, Unpinned, Watched, anonymous,
    children_awaited, drained, heard, imaged, limits_as_errors, memory_file, parsed, piped,
    read_apart, readable, relayed, sha256_of, sha256_through, sha256_within, taped, threaded, tool,
    turn, until, watched,
};
use super::units::Ran;

fn staged_names(scratch: &Scratch) -> Vec<String> {
    let entries = std::fs::read_dir(scratch.path()).unwrap();
    let names = entries.map(|entry| entry.unwrap().file_name().into_string().unwrap());
    names.filter(|name| name.starts_with('.')).collect()
}

#[test]
fn a_tool_that_prints_past_its_budget_is_ended_and_its_output_is_dropped() {
    let scratch = Scratch::new();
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
        pid.display()
    );
    let over = Err("cell-out: printed more than 4096 bytes".to_owned());
    assert_eq!(run(&endless, 4096, 100_000), over);
    let child = std::fs::read_to_string(&pid).unwrap();
    let gone = !std::path::Path::new(&format!("/proc/{}", child.trim())).exists();
    assert!(gone, "{child}");
    assert_eq!(staged_names(&scratch), Vec::<String>::new());
    assert!(!scratch.path().join("cell-out").exists());
}

/// When a faulting write leaves a zero-length pipe slot, `poll` reports the pipe as readable. With `out` open, `drained` must consume the slot and return `Output::Quiet`. The change in readiness distinguishes consumption from an early return. If the read blocks, the closer drops `out` after 60 seconds and the test fails.
#[test]
fn a_readable_pipe_that_holds_no_byte_reads_quiet_and_does_not_sleep_in_its_read() {
    let (mut pipe, out) = piped().unwrap();
    // SAFETY: the kernel checks the address as it copies and returns `EFAULT`; the call reads and writes no memory of this process.
    let faulted = unsafe { libc::write(out.as_raw_fd(), std::ptr::null(), 4096) };
    let fault = io::Error::last_os_error().raw_os_error();
    assert_eq!((faulted, fault), (-1, Some(libc::EFAULT)));
    let kernel = std::fs::read_to_string("/proc/sys/kernel/osrelease").unwrap();
    assert_eq!(
        readable(&pipe).ok(),
        Some(true),
        "kernel {} leaves no empty slot behind a write that faults: the case cannot run on it",
        kernel.trim()
    );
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
    let scratch = Scratch::new();
    let inputs = inputs(scratch.path());
    let (own, go) = (scratch.path().join("pid"), scratch.path().join("go"));
    let body = format!(
        "echo $$ > {}; while [ ! -e {} ]; do sleep 0.01; done; echo out",
        own.display(),
        go.display()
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
}

const SIGNALLED: &str = "storage::device::spdk::hardware_tests::cell::tools_tests::a_stream_of_signals_does_not_hold_a_tool_s_capture_past_its_limit";
const AWAITED: &str = "storage::device::spdk::hardware_tests::cell::tools_tests::a_command_started_with_sigchld_ignored_keeps_its_children_until_it_waits";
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
const UNFINISHED: &str = "storage::device::spdk::hardware_tests::cell::tools_tests::a_case_unfinished_at_the_launcher_s_limit_is_a_named_failure_and_its_process_is_reaped";
const FILTERED_MERGE: &str = super::merge_tests::FILTERED;
const OUTLIVED: &str = "storage::device::spdk::hardware_tests::cell::tools_tests::a_child_that_outlives_another_case_s_one_case_child_is_reaped_with_its_status";
const STARTED_MERGE: &str = super::merge_tests::STARTED;
const LINGERING: &str = "storage::device::spdk::hardware_tests::cell::tools_tests::a_case_started_with_sigchld_ignored_stays_alive_and_ends_by_itself";
const STAYS: &str = "cell launcher fixture: stays alive as process ";
const ENDS: &str = "cell launcher fixture: ends by itself";
const LINGER: Duration = Duration::from_secs(3);

/// `in_a_child_this_process_reaps` runs `body` as case `id` in a one-case child of the test executable. The default `SIGCHLD` disposition lets the parent collect the child's exit status even if the parent inherited `SIG_IGN`.
pub(crate) fn in_a_child_this_process_reaps(id: &str, body: impl FnOnce()) {
    assert_eq!(children_awaited(), Ok(()));
    assert!(!ignored(libc::SIGCHLD));
    crate::exact_child::run(id, Duration::from_secs(60), body);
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
fn launcher(id: &str, said: &Path) -> Command {
    let mut launched = Command::new(std::env::current_exe().unwrap());
    launched
        .args(["--exact", id, "--test-threads=1"])
        .env_remove("EXACT_CHILD")
        .env_remove("KESTRIKE_EXACT_CHILD")
        .stderr(File::create_new(said).unwrap());
    for (name, _) in std::env::vars_os() {
        if name.as_encoded_bytes().starts_with(b"KESTRIKE_CELL_CASE_") {
            launched.env_remove(name);
        }
    }
    launched
}

fn launched_alone(
    id: &str,
    said: &Path,
    marker: Option<&str>,
    clock: Clock<'_>,
) -> Result<(ExitStatus, String), Ran> {
    use std::os::unix::process::CommandExt;
    let mut launched = launcher(id, said);
    if let Some(marker) = marker {
        launched.env(marker, "1");
    }
    // SAFETY: the closure runs in the forked child ahead of its exec and makes async-signal-safe calls alone: `signal`, the three calls of `masked`, and a read of `errno` where one fails. It allocates nothing and takes no lock. No safe call of `Command` sets a disposition for the started program.
    unsafe { launched.pre_exec(launcher_s_signals) };
    super::units::ran(id, launched, true, clock)
}

fn error_stream(said: &Path) -> String {
    match std::fs::read(said) {
        Ok(bytes) => String::from_utf8_lossy(&bytes).into_owned(),
        Err(error) => format!("the case's error stream: {error}"),
    }
}

const INSTALLS: &str = "premise: this thread installs the filter";

/// `probed` runs `probe` on its own thread and waits up to `limit` for its value. It returns `Err` for the host's seccomp refusal when the probe's `String` or `&str` panic payload contains `INSTALLS`.
///
/// # Panics
///
/// `probed` panics on timeout. It resumes every probe panic except one with a `String` or `&str` payload containing `INSTALLS`.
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
        Some(said) if said.contains(INSTALLS) => {
            Err("this host refuses a seccomp filter".to_owned())
        }
        _ => std::panic::resume_unwind(panic),
    }
}

/// `filter_premise` returns `Ok` when the probe reports within `limit` that both `socketpair` and `socket` succeeded under the filter for an empty call list.
fn filter_premise(limit: Duration) -> Result<(), String> {
    use std::os::unix::net::{UnixDatagram, UnixStream};
    let admitted = probed(limit, || {
        refuse_calls(&[]);
        (UnixStream::pair().is_ok(), UnixDatagram::unbound().is_ok())
    })?;
    assert_eq!(admitted, (true, true), "the filter of no call");
    Ok(())
}

/// Each case that runs a one-case child sets the signal state it rests on itself. The test executable is started here on each of those cases with the signal state of `launcher_s_signals`, and each case passes: a case that took its state from its launcher fails there.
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
    ];
    let head_form = include_str!("binding.rs") != include_str!("binding_start.rs");
    let other_kinds = [(UNRECORDED_START, 6), (ENTRY_EXITS, 5)]
        .into_iter()
        .filter(|_| head_form);
    let listed: Vec<(&str, u64)> = both_forms.into_iter().chain(other_kinds).collect();
    let most = listed.iter().map(|(_, children)| *children).max().unwrap();
    let limit_us = (most * super::commands_tests::CHILD_LIMIT_S + 30) * 1_000_000;
    for (id, _) in listed {
        let premise = match id {
            FULL_OWNER => super::commands_tests::owner_cleanup_premise(),
            IDENTITY => super::commands_tests::identity_premise(),
            FILTERED_MERGE => filter_premise(Duration::from_micros(limit_us)),
            _ => Ok(()),
        };
        if let Err(premise) = premise {
            eprintln!("skipped: {id}: {premise}");
            continue;
        }
        let scratch = Scratch::new();
        let said = scratch.path().join("stderr");
        let mut clock = super::measure::clock_us;
        let limit = clock().unwrap() + limit_us;
        let ran = launched_alone(id, &said, None, (&mut clock, limit));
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
        let mut clock = super::measure::clock_us;
        let limit_us = (super::commands_tests::CHILD_LIMIT_S + 30) * 1_000_000;
        let limit = clock().unwrap() + limit_us;
        let ran = launched_alone(OUTLIVED, &said, Some(MARKED), (&mut clock, limit));
        let said = error_stream(&said);
        let (status, printed) = ran.unwrap_or_else(|ran| panic!("{}\n{said}", String::from(ran)));
        let passed = status.success() && printed.contains("test result: ok. 1 passed; 0 failed");
        assert!(passed, "{status:?}\n{printed}\n{said}");
        return;
    }
    assert!(
        ignored(libc::SIGCHLD),
        "premise: the launcher starts the marked process with SIGCHLD ignored"
    );
    let other = std::thread::spawn(|| {
        let began = Instant::now();
        while ignored(libc::SIGCHLD) {
            let waited = began.elapsed();
            assert!(waited < Duration::from_secs(20), "{waited:?}");
            std::thread::sleep(Duration::from_millis(5));
        }
        assert_eq!(children_awaited(), Ok(()));
        let quiet = super::binding::spawn_quiet();
        let child = Command::new("/bin/sh")
            .args(["-c", "sleep 2; exit 3"])
            .stdout(Stdio::null())
            .spawn();
        drop(quiet);
        child.unwrap()
    });
    in_a_child_this_process_reaps(OUTLIVED, body);
    let mut child = other.join().unwrap();
    assert!(!ignored(libc::SIGCHLD));
    let ended = child.wait().map(|status| status.code());
    assert_eq!(ended.ok(), Some(Some(3)));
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
    let refused = probed(limit, || panic!("{INSTALLS}: Operation not permitted"));
    let skipped = "this host refuses a seccomp filter".to_owned();
    assert_eq!(refused, Err::<(), _>(skipped));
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
    let installer = calls.iter().filter(|call| call.0 == "tools_tests.rs");
    assert_eq!(
        installer.count(),
        2,
        "the scan reads the filter's two calls"
    );
    let two = "fn made() { unsafe { libc::prctl(option, mode, &raw const program) }; }";
    assert_eq!(prctl_operands(two), [(1, 3, 0)]);
    let made = "fn made() {\n    let (set, unused): (libc::c_ulong, libc::c_ulong) = (1, 0);\n    let mode = libc::c_ulong::from(libc::SECCOMP_MODE_FILTER);\n    let address = (&raw const program).expose_provenance() as libc::c_ulong;\n    libc::prctl(\n        option,\n        mode,\n        address,\n        unused,\n        unused,\n    );\n    libc::prctl(option, set, &raw const program, unused, 0);\n}\nfn other() {\n    libc::prctl(option, mode, address, unused, unused);\n}";
    assert_eq!(prctl_operands(made), [(5, 5, 4), (12, 5, 2), (15, 5, 0)]);
}

#[test]
fn the_case_launcher_scrubs_an_inherited_stalled_marker() {
    const CASE: &str = concat!(
        "storage::device::spdk::hardware_tests::cell::tools_tests::",
        "the_case_launcher_scrubs_an_inherited_stalled_marker",
    );
    const MARKER: &str = "KESTRIKE_CELL_CASE_STALLED_MISMATCH";
    const LIMIT_S: u64 = super::commands_tests::CHILD_LIMIT_S + 10;

    assert_eq!(children_awaited(), Ok(()));
    let scratch = Scratch::new();
    if !crate::exact_child::is_child(CASE) {
        let missing = scratch.path().join("absent");
        let child =
            crate::exact_child::ExactChild::spawn(CASE, &[(MARKER, missing.to_str().unwrap())])
                .unwrap();
        let outcome = child.finish(Instant::now() + Duration::from_secs(LIMIT_S));
        assert!(crate::exact_child::credited(CASE, &outcome), "{outcome:?}");
        return;
    }

    assert!(
        std::env::var_os(MARKER).is_some(),
        "launcher inherited {MARKER}"
    );
    crate::exact_child::report(&crate::exact_child::entered(CASE));
    let said = scratch.path().join("stderr");
    let mut clock = super::measure::clock_us;
    let limit = clock()
        .unwrap()
        .checked_add((LIMIT_S - 5) * 1_000_000)
        .unwrap();
    let ran = launched_alone(STALLED_MISMATCH, &said, None, (&mut clock, limit));
    let (status, printed) = ran.unwrap_or_else(|ran| panic!("{}", String::from(ran)));
    let passed = status.success() && printed.contains("test result: ok. 1 passed; 0 failed");
    assert!(
        passed,
        "{STALLED_MISMATCH}: {status}\n{printed}\n{}",
        error_stream(&said)
    );
    assert!(super::commands_tests::lines_of(&printed, super::commands_tests::ENDED).is_empty());
}

#[test]
fn a_digest_case_refuses_a_stale_child_marker_before_reporting_a_result() {
    use super::commands_tests::{CHILD_LIMIT_S, DIGEST_LAUNCH, ENDED, lines_of};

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
            let mut clock = super::measure::clock_us;
            let limit = clock()
                .unwrap()
                .checked_add(CHILD_LIMIT_S * 1_000_000)
                .unwrap();
            let (status, out) = super::units::ran(id, child, true, (&mut clock, limit)).unwrap();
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

#[test]
fn a_case_unfinished_at_the_launcher_s_limit_is_a_named_failure_and_its_process_is_reaped() {
    assert_eq!(children_awaited(), Ok(()));
    let scratch = Scratch::new();
    let child_limit = Duration::from_secs(super::commands_tests::CHILD_LIMIT_S);
    let said = scratch.path().join("short");
    let (began, mut alive) = (Instant::now(), None);
    let mut clock = || {
        if alive.is_none() {
            alive = lingering(&said).map(|child| (Instant::now(), child, own_child(child)));
        }
        match alive {
            Some((alive, _, _)) => u64::try_from(alive.elapsed().as_micros()).ok(),
            None => (began.elapsed() < child_limit).then_some(0),
        }
    };
    let ran = launched_alone(LINGERING, &said, None, (&mut clock, 200_000));
    let text = error_stream(&said);
    let unfinished = Ran::Unknown(format!("{LINGERING}: unfinished at the limit"));
    assert_eq!(ran, Err(unfinished), "{text}");
    let (_, child, running) = alive.unwrap_or_else(|| panic!("no first line: {text}"));
    let ran_as_a_child = matches!(running, Ok(Some(state)) if state != 'Z');
    assert!(ran_as_a_child, "{child}: {running:?}");
    assert_eq!(text, format!("{STAYS}{child}\n"));
    assert_eq!(own_child(child), Ok(None), "{child}");

    let said = scratch.path().join("whole");
    let mut clock = super::measure::clock_us;
    let limit = clock().unwrap() + super::commands_tests::CHILD_LIMIT_S * 1_000_000;
    let ran = launched_alone(LINGERING, &said, None, (&mut clock, limit));
    let text = error_stream(&said);
    let (status, printed) =
        ran.unwrap_or_else(|ran| panic!("{LINGERING}: {}\n{text}", String::from(ran)));
    let passed = status.success() && printed.contains("test result: ok. 1 passed; 0 failed");
    assert!(passed, "{status:?}\n{printed}\n{text}");
    let child = lingering(&said).unwrap_or_else(|| panic!("no first line: {text}"));
    assert_eq!(text, format!("{STAYS}{child}\n{ENDS}\n"));
}

static NOTED: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);

extern "C" fn noted(_signal: libc::c_int) {
    NOTED.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
}

/// Changes the calling thread's mask for `signal` by `how`, which is `SIG_BLOCK` or `SIG_UNBLOCK`.
fn masked(how: libc::c_int, signal: libc::c_int) -> io::Result<()> {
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
    use std::sync::Arc;
    use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
    let scratch = Scratch::new();
    let inputs = inputs(scratch.path());
    let held = sh();
    let pid = scratch.path().join("pid");
    stand_in(
        &inputs,
        &format!("echo $$ > {}; exec sleep 30", pid.display()),
    );
    // SAFETY: `noted` adds one to an atomic counter and returns, so it is safe to run in a signal's context; the call changes the disposition of `SIGUSR1` alone.
    let installed =
        unsafe { libc::signal(libc::SIGUSR1, noted as *const () as libc::sighandler_t) };
    assert_ne!(installed, libc::SIG_ERR);
    masked(libc::SIG_UNBLOCK, libc::SIGUSR1).unwrap();
    assert!(!listed("SigBlk:", libc::SIGUSR1));
    // SAFETY: `pthread_self` reads the calling thread's own handle.
    let capturing = unsafe { libc::pthread_self() };
    let (sent, done) = (
        Arc::new(AtomicU64::new(0)),
        Arc::new(AtomicBool::new(false)),
    );
    let (counted, stopped) = (sent.clone(), done.clone());
    let sender = std::thread::spawn(move || {
        let mut refused = 0u64;
        while !stopped.load(Ordering::SeqCst) {
            if pid.exists() {
                // SAFETY: the capturing thread joins this one before it ends, so `capturing` names a live thread.
                let code = unsafe { libc::pthread_kill(capturing, libc::SIGUSR1) };
                refused += u64::from(code != 0);
                counted.fetch_add(1, Ordering::SeqCst);
            }
            std::thread::sleep(Duration::from_micros(200));
        }
        refused
    });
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
    done.store(true, Ordering::SeqCst);
    let refused = sender.join().unwrap();
    assert_eq!(ended, Err("cell-out: unfinished at the limit".to_owned()));
    assert!(during > 0, "the capture ended ahead of the first signal");
    assert!(
        taken > 0,
        "no signal of {during} reached the capturing thread"
    );
    assert_eq!(refused, 0);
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
        let quiet = super::binding::spawn_quiet();
        let mut child = std::process::Command::new("/bin/sh")
            .args(exits)
            .stdout(Stdio::null())
            .spawn();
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
/// chain sets no `.stdout(..)`, and for each `Command::status` or `Command::spawn` path call.
fn unset_outputs(text: &str) -> Vec<usize> {
    let tokens = crate::oracle::guard_tests::tokens(text);
    let line = |token: &str| {
        let at = (token.as_ptr() as usize).saturating_sub(text.as_ptr() as usize);
        text[..at.min(text.len())].matches('\n').count() + 1
    };
    let mut unset = Vec::new();
    for (at, start) in tokens.iter().enumerate() {
        if at == 0 || !matches!(*start, "status" | "spawn") || tokens.get(at + 1) != Some(&"(") {
            continue;
        }
        let set = match tokens[at - 1] {
            "." if tokens.get(at + 2) == Some(&")") => chain_sets_stdout(&tokens[..at - 1]),
            "::" if at >= 2 && tokens[at - 2] == "Command" => false,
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
        .filter(|(path, _)| path.ends_with("_tests.rs"))
        .collect();
    assert!(tests.len() > 20, "{}", tests.len());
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
    let scratch = Scratch::new();
    let inputs = inputs(scratch.path());
    let go = scratch.path().join("go");
    let body = format!(
        "while [ ! -e {} ]; do sleep 0.01; done; head -c 1000000 /dev/zero",
        go.display()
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
struct Scripted {
    waits: std::collections::VecDeque<io::Result<Option<ExitStatus>>>,
    calls: Vec<&'static str>,
    pauses: Vec<Duration>,
    refused: Option<i32>,
    lost: Option<i32>,
}

impl Scripted {
    fn new(waits: impl IntoIterator<Item = io::Result<Option<ExitStatus>>>) -> Self {
        Self {
            waits: waits.into_iter().collect(),
            calls: Vec::new(),
            pauses: Vec::new(),
            refused: None,
            lost: None,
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

    fn wait(&mut self) -> io::Result<ExitStatus> {
        self.calls.push("wait");
        let killed = ExitStatus::from_raw(libc::SIGKILL);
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

    let mut child = Scripted::new([exited()]);
    child.refused = Some(libc::EPERM);
    let ended = watched(named, &mut child, |_| Ok(Output::Over), || AMPLE);
    assert_eq!(ended, Err("cell-out: printed more than 9 bytes".to_owned()));
    assert_eq!(child.calls, ["try_wait"]);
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
struct Traced<'t>(Scripted, &'t std::cell::RefCell<Vec<&'static str>>);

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

    fn wait(&mut self) -> io::Result<ExitStatus> {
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

    fn wait(&mut self) -> io::Result<ExitStatus> {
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

    let quiet = super::binding::spawn_quiet();
    let spawned = Command::new("/bin/sh")
        .args(["-c", ":"])
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .spawn();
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
    let scratch = Scratch::new();
    let inputs = inputs(scratch.path());
    let go = scratch.path().join("go");
    let body = format!(
        "while [ ! -e {} ]; do sleep 0.01; done; printf second",
        go.display()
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
}

/// `received` marks the next `read` call after `Output::Staged`. A further `Output::Quiet` during `time` shows the reader can poll while the callback waits; stage growth beyond the five bytes of `first` after `time` writes `go` shows the reader can also stage bytes from `second` before the callback returns.
#[test]
fn a_tool_s_output_is_staged_while_the_command_s_thread_reads_its_clock() {
    use std::sync::Arc;
    use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
    let scratch = Scratch::new();
    let (go, staged) = (scratch.path().join("go"), scratch.path().join("stage"));
    let body = format!(
        "printf first; while [ ! -e {} ]; do sleep 0.01; done; printf second",
        go.display()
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
        let quiet = super::binding::spawn_quiet();
        let spawned = command.stdout(out).spawn();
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

    let scratch = Scratch::new();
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
            format!("while [ ! -e {} ]; do sleep 0.01; done", file.display())
        };
        let (held, last) = (until(&go), until(&exit));
        let body = format!(
            "echo $$ > {}; ({held}{tail}) & echo $! > {}; echo early; {last}",
            own.display(),
            holder.display()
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
}

#[test]
fn the_tape_step_gives_the_generator_the_bytes_the_workload_bounds() {
    let workload = Workload::parse(WORKLOAD.as_bytes()).unwrap();
    assert_eq!(workload.tape_bytes(), 4096 + 64 * (8 + 9 + 8));
    assert!(TAPE.len() as u64 <= workload.tape_bytes());
    let scratch = Scratch::new();
    let inputs = inputs(scratch.path());
    std::fs::write(scratch.path().join("golden"), TAPE).unwrap();
    stand_in(&inputs, &format!("cat {}/golden", scratch.path().display()));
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
    let scratch = Scratch::new();
    let inputs = inputs(scratch.path());
    let digest = Tape::parse(TAPE).unwrap().header().workload_sha256.clone();
    let mut lines = TAPE.splitn(3, '\n');
    let (header, section, rows) = (
        lines.next().unwrap(),
        lines.next().unwrap(),
        lines.next().unwrap(),
    );
    let golden = scratch.path().join("golden");
    stand_in(&inputs, &format!("cat {}", golden.display()));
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
}

#[test]
fn a_refused_reservation_of_a_section_s_rows_ends_the_run_with_exit_1_and_its_cut() {
    let scratch = Scratch::new();
    let inputs = inputs(scratch.path());
    let tape = Tape::parse(TAPE).unwrap();
    let digest = tape.header().workload_sha256.clone();
    let header = TAPE.lines().next().unwrap();
    let rows = u64::MAX / 2;
    let golden = scratch.path().join("golden");
    let declared = format!("{header}\n{{\"section\":\"load\",\"rows\":{rows}}}\n");
    std::fs::write(&golden, declared).unwrap();
    stand_in(&inputs, &format!("cat {}", golden.display()));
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
    let held = sh();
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
    let copied = Tools::pinned(std::path::Path::new("/bin/sh")).err();
    let named = "the tools image: copy: FileTooLarge".to_owned();
    assert_eq!(copied, Some(Unpinned::Image(named)));
    let text = "0".repeat(1 << 16);
    let (lock, digest) = published(scratch.path(), &text, None);
    assert!(lock.is_some() && digest.is_none());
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
    ] {
        assert!(
            relayed(&format!("{refused}\n"), "made").is_err(),
            "{refused}"
        );
        let behind = format!("{valid}\n{refused}\n");
        assert!(relayed(&behind, "made").is_err(), "{refused}");
    }
    let twice = format!("{valid}\n{}\n", line("made.origin-load", "4", "4", "4"));
    let refused = relayed(&twice, "made").unwrap_err();
    assert_eq!(refused, "measure-judge printed origin-load twice");
    let other = line("made.refill-time", "4.000000", "4.000000", "4.000000");
    let two = format!("{valid}\n{other}\n");
    assert_eq!(relayed(&two, "made"), Ok(vec![valid, other]));
}

/// Both tools inherit the calling thread's seccomp filter, under which `socket` and `socketpair` return `EPERM`, and each tool sees descriptors 0, 1 and 2 alone. The sealed image's descriptor carries `FD_CLOEXEC` ahead of both starts. After both starts the parent holds the planted descriptor with `FD_CLOEXEC` set.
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
        let census = r#"for fd in /proc/$$/fd/*; do
            if [ -L "$fd" ]; then printf '%s\n' "${fd##*/}"; fi
        done"#;
        let shell = sh();
        let image = flags(shell.image().as_raw_fd());
        assert_eq!(image, libc::FD_CLOEXEC, "the sealed image's descriptor");
        refuse_calls(&[libc::SYS_socket, libc::SYS_socketpair]);
        let paired = std::os::unix::net::UnixStream::pair().map_err(|error| error.kind());
        assert_eq!(
            paired.err(),
            Some(io::ErrorKind::PermissionDenied),
            "premise: the filter"
        );
        let opened = std::os::unix::net::UnixDatagram::unbound().map_err(|error| error.kind());
        assert_eq!(
            opened.err(),
            Some(io::ErrorKind::PermissionDenied),
            "premise: the filter refuses `socket`"
        );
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
            assert_eq!(text, "0\n1\n2\n", "{name}: child descriptors");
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

fn filter_calls(calls: &[libc::c_long], action: u32) {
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
    let program = libc::sock_fprog {
        len: u16::try_from(filter.len()).expect("the filter's statements fit a u16 count"),
        filter: filter.as_ptr().cast_mut(),
    };
    let (set, unused): (libc::c_ulong, libc::c_ulong) = (1, 0);
    // SAFETY: `prctl` reads four `unsigned long` operands after the option. `PR_SET_NO_NEW_PRIVS` takes the scalar values 1, 0, 0, 0.
    let unprivileged =
        unsafe { libc::prctl(libc::PR_SET_NO_NEW_PRIVS, set, unused, unused, unused) };
    assert_eq!(
        unprivileged,
        0,
        "premise: this thread sets no_new_privs: {}",
        io::Error::last_os_error()
    );
    let mode = libc::c_ulong::from(libc::SECCOMP_MODE_FILTER);
    let address = (&raw const program).expose_provenance() as libc::c_ulong;
    // SAFETY: `prctl` reads four `unsigned long` operands after the option. For `PR_SET_SECCOMP` with `SECCOMP_MODE_FILTER`, `address` holds the address of `program`, a `sock_fprog` that lives through the call with its statements, and the kernel copies both during the call.
    let installed = unsafe { libc::prctl(libc::PR_SET_SECCOMP, mode, address, unused, unused) };
    assert_eq!(installed, 0, "{INSTALLS}: {}", io::Error::last_os_error());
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
    let scratch = Scratch::new();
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
    let path = file.display();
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
}

/// The recheck reads the file that the pin opened, through that descriptor. A file put at the pinned path behind the pin is not read, so the recheck passes over it; other bytes in the opened file, which has no name by then, are refused. The usage text says which file is read.
#[test]
fn the_recheck_reads_the_file_the_pin_opened_and_no_file_put_at_its_path_since() {
    let scratch = Scratch::new();
    let file = scratch.path().join("tools");
    std::fs::copy("/bin/sh", &file).unwrap();
    std::fs::set_permissions(&file, PermissionsExt::from_mode(0o755)).unwrap();
    let held = Tools::pinned(&file).unwrap();
    let opened = OpenOptions::new().write(true).open(&file).unwrap();
    let other = scratch.path().join("other");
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
    let file = scratch.path().join("tools");
    std::fs::copy("/bin/sh", &file).unwrap();
    std::fs::set_permissions(&file, PermissionsExt::from_mode(0o755)).unwrap();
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
    let held = Tools::pinned(std::path::Path::new("/bin/sh")).unwrap();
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
    let source = File::open("/bin/sh").unwrap();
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
                (Some(true), Some(digest_of("/bin/sh")))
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

    let scratch = Scratch::new();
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

/// `token` must be a subslice of `text`.
fn line_of(text: &str, token: &str) -> usize {
    let at = token.as_ptr() as usize - text.as_ptr() as usize;
    text[..at].matches('\n').count() + 1
}

const CALLS: [&str; 16] = [
    "fork",
    "vfork",
    "forkpty",
    "posix_spawn",
    "posix_spawnp",
    "unshare",
    "close_range",
    "popen",
    "syscall",
    "SYS_clone",
    "SYS_clone3",
    "SYS_fork",
    "SYS_vfork",
    "SYS_unshare",
    "SYS_close_range",
    "kept_threads",
];

const MARK_EXEC_FDS: &str = "libc::syscall(libc::SYS_close_range, 3_i64, 0xffff_ffff_i64, libc::CLOSE_RANGE_CLOEXEC as i64, 0_i64, 0_i64, 0_i64,)";

fn start_at(tokens: &[&str], at: usize) -> Option<String> {
    let word = tokens[at];
    let mark_offset = match word {
        "syscall" => at.checked_sub(2),
        "SYS_close_range" => at.checked_sub(6),
        _ => None,
    };
    if mark_offset.is_some_and(|first| {
        tokens[first..].starts_with(&crate::oracle::guard_tests::tokens(MARK_EXEC_FDS))
    }) {
        return None;
    }
    let before = |back: usize| at.checked_sub(back).map(|at| tokens[at]);
    let after = |ahead: usize| tokens.get(at + ahead).copied();
    let ends = matches!(word, "spawn" | "output" | "status");
    let called = after(1) == Some("(") && after(2) == Some(")");
    let path = before(1) == Some("::");
    if ends && before(1) == Some(".") && called {
        Some(format!(".{word}()"))
    } else if (ends && path && matches!(before(2), Some("Command" | ">"))) || CALLS.contains(&word)
    {
        Some(word.to_owned())
    } else if matches!(word, "clone" | "system" | "daemon") && path && before(2) == Some("libc") {
        Some(format!("libc::{word}"))
    } else if word == "libc" && after(1) == Some("::") && matches!(after(2), Some("{" | "*")) {
        Some(format!("libc::{}", tokens[at + 2]))
    } else if word == "Command" && after(1) == Some("as") {
        Some("Command as".to_owned())
    } else if word == "Command" && tokens[statement(tokens, at)..at].contains(&"type") {
        Some("type Command".to_owned())
    } else {
        None
    }
}

fn statement(tokens: &[&str], at: usize) -> usize {
    let ends = |token: &&str| matches!(*token, ";" | "{" | "}");
    tokens[..at].iter().rposition(ends).map_or(0, |end| end + 1)
}

fn bound<'t>(tokens: &[&'t str], at: usize) -> Option<&'t str> {
    if !tokens[at + 1..].starts_with(&["(", ")", ";"]) {
        return None;
    }
    let (name, path) = match &tokens[statement(tokens, at)..at] {
        ["let", "mut", name, "=", path @ ..] | ["let", name, "=", path @ ..] => (*name, path),
        _ => return None,
    };
    let named = |token: &&str| *token == "::" || token.starts_with(char::is_alphanumeric);
    (name != "_" && path.iter().all(named)).then_some(name)
}

const UNENDED: [&str; 10] = [
    "move", "mut", "return", "in", "else", "match", "if", "while", "break", "async",
];

fn operand(before: &str) -> bool {
    let value = |first: char| first.is_alphanumeric() || matches!(first, '_' | '"' | '\'');
    matches!(before, ")" | "]" | "}" | "?")
        || (before.starts_with(value) && !UNENDED.contains(&before))
}

const BLOCKS: [&str; 17] = [
    "if", "match", "while", "for", "loop", "unsafe", "fn", "'", "impl", "mod", "struct", "enum",
    "union", "trait", "extern", "async", "const",
];

fn head_of(tokens: &[&str], open: usize) -> Option<usize> {
    let (mut nested, mut ended) = (0_usize, None);
    for at in (0..open).rev() {
        match tokens[at] {
            ")" | "]" => nested += 1,
            "(" | "[" if nested == 0 => return None,
            "(" | "[" => nested -= 1,
            ";" if nested == 0 && ended.is_none() => ended = Some(at + 1),
            ";" | "{" | "}" if nested == 0 => return ended.or(Some(at + 1)),
            _ => {}
        }
    }
    ended.or(Some(0))
}

fn prefix(head: &[&str]) -> usize {
    let mut at = 0;
    loop {
        let rest = &head[at..];
        let group = match rest {
            ["#", "[", ..] | ["pub", "(", ..] => 1,
            ["#", "!", "[", ..] => 2,
            ["pub", ..] => {
                at += 1;
                continue;
            }
            _ => return at,
        };
        let mut nested = 0_usize;
        let closes = |token: &&str| {
            match *token {
                "(" | "[" => nested += 1,
                ")" | "]" => nested -= 1,
                _ => {}
            }
            nested == 0
        };
        match rest[group..].iter().position(closes) {
            Some(closed) => at += group + closed + 1,
            None => return at,
        }
    }
}

fn arrow(head: &[&str]) -> bool {
    let mut nested = 0_usize;
    head.windows(2).any(|pair| {
        match pair[0] {
            "(" | "[" | "{" => nested += 1,
            ")" | "]" | "}" => nested = nested.saturating_sub(1),
            _ => {}
        }
        nested == 0 && pair == ["=", ">"]
    })
}

/// `close` must index a `}`.
fn pair(tokens: &[&str], close: usize) -> Option<usize> {
    let mut depth = 0_usize;
    let matched = |token: &&str| {
        match *token {
            "}" => depth += 1,
            "{" => depth -= 1,
            _ => {}
        }
        depth == 0
    };
    tokens[..=close].iter().rposition(matched)
}

#[derive(Clone, Copy, PartialEq)]
enum Bar {
    Closure,
    Operator,
    Unsure,
}

fn headed(tokens: &[&str], at: usize, open: usize) -> Bar {
    let Some(start) = head_of(tokens, at) else {
        return Bar::Operator;
    };
    let from = start + prefix(&tokens[start..open]);
    let named = |first: char| first.is_alphanumeric() || first == '_';
    let block = match &tokens[from..open] {
        [] => true,
        arm if arrow(arm) => false,
        ["const", _, ":", ..] => false,
        ["union", name, ..] if !name.starts_with(named) => false,
        [head, ..] => BLOCKS.contains(head),
    };
    let inner = start.checked_sub(1).filter(|close| tokens[*close] == "}");
    match inner.and_then(|close| pair(tokens, close)) {
        _ if block => Bar::Closure,
        Some(inner) if headed(tokens, inner, open) != Bar::Operator => Bar::Unsure,
        _ => Bar::Operator,
    }
}

/// `close` must index a `}`.
fn block_statement(tokens: &[&str], close: usize) -> Bar {
    pair(tokens, close).map_or(Bar::Closure, |open| headed(tokens, open, open))
}

fn rest(tokens: &[&str], from: usize) -> usize {
    let mut nested = 0_usize;
    let ends = |token: &&str| match *token {
        "(" | "[" | "{" => {
            nested += 1;
            false
        }
        ")" | "]" | "}" if nested == 0 => true,
        ")" | "]" | "}" => {
            nested -= 1;
            false
        }
        ";" => nested == 0,
        _ => false,
    };
    let end = tokens[from..].iter().position(ends);
    end.map_or(tokens.len(), |end| from + end)
}

fn closing(list: &[&str]) -> Option<usize> {
    let mut nested = 0_usize;
    let closes = |token: &&str| {
        match *token {
            "(" | "[" | "{" => nested += 1,
            ")" | "]" | "}" => nested = nested.saturating_sub(1),
            _ => {}
        }
        nested == 0 && *token == "|"
    };
    list.iter().position(closes)
}

fn closures(tokens: &[&str]) -> Vec<(usize, usize)> {
    let mut found = Vec::new();
    let mut at = 0;
    while at < tokens.len() {
        if tokens[at] != "|" {
            at += 1;
            continue;
        }
        let bar = match at.checked_sub(1).map(|before| tokens[before]) {
            Some("}") => block_statement(tokens, at - 1),
            Some(before) if operand(before) => Bar::Operator,
            _ => Bar::Closure,
        };
        let end = rest(tokens, at + 1);
        let closed = closing(&tokens[at + 1..end]);
        if bar == Bar::Unsure || (bar == Bar::Closure && closed.is_none()) {
            found.push((at + 1, end));
        }
        match (bar, closed) {
            (Bar::Operator, Some(0)) => at += 2,
            (Bar::Operator, _) | (_, None) => at += 1,
            (_, Some(closed)) => {
                let body = at + closed + 2;
                found.push((body, closure_end(tokens, body)));
                at = body;
            }
        }
    }
    found
}

fn cast(tokens: &[&str], at: usize) -> bool {
    let named = |first: char| first.is_alphanumeric() || first == '_';
    let path = |token: &&str| matches!(*token, "::" | "*" | "&") || token.starts_with(named);
    let ahead = tokens[..at]
        .iter()
        .rposition(|token| *token == "as" || !path(token));
    ahead.is_some_and(|ahead| tokens[ahead] == "as")
}

fn closure_end(tokens: &[&str], body: usize) -> usize {
    let typed = tokens[body..].starts_with(&["-", ">"]);
    let (mut nested, mut angles, mut block) = (0_usize, Vec::<usize>::new(), false);
    for at in body..tokens.len() {
        let before = tokens[at - 1];
        let returned = typed && !block;
        let shift = before == "<" && before.as_ptr().wrapping_add(1) == tokens[at].as_ptr();
        let opens = || before == "::" || !(operand(before) || shift) || cast(tokens, at);
        let level = angles.last().is_none_or(|open| *open == nested);
        let named = |first: char| first.is_alphanumeric() || first == '_';
        let invoked = before == "!" && tokens[at - 2].starts_with(named);
        match tokens[at] {
            "<" if ((returned || !angles.is_empty()) && level) || opens() => angles.push(nested),
            ">" if angles.last() == Some(&nested) && before != "-" => {
                angles.pop();
            }
            "{" if returned && angles.is_empty() && nested == 0 && !invoked => {
                block = true;
                nested += 1;
            }
            "(" | "[" | "{" => nested += 1,
            ")" | "]" | "}" if nested == 0 => return at,
            ")" | "]" | "}" => {
                nested -= 1;
                if block && nested == 0 {
                    return at + 1;
                }
            }
            "," | ";" if nested == 0 && angles.is_empty() && !typed => return at,
            _ => {}
        }
    }
    tokens.len()
}

fn starts(tree: &[(String, String)]) -> Vec<(String, usize, String, bool)> {
    let mut found = Vec::new();
    for (path, text) in tree {
        let tokens = crate::oracle::guard_tests::tokens(text);
        let mut closures = closures(&tokens).into_iter().peekable();
        let mut open = Vec::<(usize, usize, Option<(&str, usize)>)>::new();
        let (mut depth, mut signatures) = (0_usize, Vec::<usize>::new());
        for at in 0..tokens.len() {
            while open.last().is_some_and(|(_, end, _)| *end <= at) {
                open.pop();
            }
            if let Some((_, end)) = closures.next_if(|(body, _)| *body == at) {
                open.push((0, end, None));
            }
            match (tokens[at], signatures.last().copied()) {
                ("fn", _) if tokens.get(at + 1) != Some(&"(") => signatures.push(0),
                ("(" | "[", Some(nested)) => {
                    signatures.pop();
                    signatures.push(nested + 1);
                }
                (")" | "]", Some(nested)) => {
                    signatures.pop();
                    signatures.push(nested.saturating_sub(1));
                }
                (";", Some(0)) => {
                    signatures.pop();
                }
                ("{", pending) => {
                    depth += 1;
                    if pending == Some(0) {
                        signatures.pop();
                        open.push((depth, usize::MAX, None));
                    }
                }
                ("}", _) => {
                    depth = depth.saturating_sub(1);
                    if open.last().is_some_and(|(body, ..)| *body > depth) {
                        open.pop();
                    } else if let Some((.., guard)) = open.last_mut()
                        && guard.is_some_and(|(_, block)| block > depth)
                    {
                        *guard = None;
                    }
                }
                ("spawn_quiet", _) => {
                    if let (Some(name), Some((.., guard))) = (bound(&tokens, at), open.last_mut()) {
                        *guard = Some((name, depth));
                    }
                }
                ("drop", _) => {
                    let call = &tokens[at + 1..];
                    let reach = match call.starts_with(&["::", "<"]) {
                        true => call.iter().position(|token| *token == ";"),
                        false => Some(1),
                    };
                    let passed = |name: &str| {
                        (0..reach.unwrap_or(call.len())).any(|from| {
                            let args = &call[from..];
                            args.starts_with(&["(", name, ")"])
                                || args.starts_with(&["(", name, ",", ")"])
                        })
                    };
                    for (.., guard) in &mut open {
                        if guard.is_some_and(|(name, _)| passed(name)) {
                            *guard = None;
                        }
                    }
                }
                _ => {}
            }
            if let Some(start) = start_at(&tokens, at) {
                let item = tokens[..at].iter().rposition(|token| *token == "use");
                let imported = item.is_some_and(|item| !tokens[item..at].contains(&";"));
                let held = open.last().is_some_and(|(.., guard)| guard.is_some());
                let guarded = held && !imported;
                found.push((path.clone(), line_of(text, tokens[at]), start, guarded));
            }
        }
    }
    found
}

fn unguarded(read: &[(String, usize, String, bool)]) -> Vec<(&str, usize, &str)> {
    let outside = read.iter().filter(|start| !start.3);
    outside
        .map(|(path, line, start, _)| (path.as_str(), *line, start.as_str()))
        .collect()
}

#[test]
fn every_process_start_in_the_cell_s_sources_has_the_spawn_guard_ahead_of_it_in_its_function() {
    let cell = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("src/storage/device/spdk/hardware_tests/cell");
    let mut tree = Vec::new();
    crate::oracle::guard_tests::sources(&cell, &cell, &mut tree);
    let read = starts(&tree);
    assert_eq!(unguarded(&read), Vec::new());
    for (path, start) in [
        ("tools.rs", ".spawn()"),
        ("units.rs", ".spawn()"),
        ("tools_tests.rs", ".spawn()"),
        ("owner_tests.rs", "unshare"),
    ] {
        let seen = |(file, _, token, guarded): &(String, usize, String, bool)| {
            file == path && token == start && *guarded
        };
        let moved = "the scan reads no such start under a guard; where the start went under a helper, its row goes";
        assert!(read.iter().any(seen), "{path}: {start}: {moved}");
    }
}

#[test]
fn the_start_scan_exempts_only_the_fixed_close_on_exec_call() {
    let seen = |call: &str| {
        let tree = [("made.rs".into(), format!("fn made() {{ {call}; }}"))];
        let starts = starts(&tree);
        unguarded(&starts)
            .iter()
            .map(|row| row.2.to_owned())
            .collect::<Vec<_>>()
    };
    assert!(seen(MARK_EXEC_FDS).is_empty());
    let closes = MARK_EXEC_FDS.replace("libc::CLOSE_RANGE_CLOEXEC as i64", "0_i64");
    assert_eq!(seen(&closes), ["syscall", "SYS_close_range"]);
    let unshares = MARK_EXEC_FDS.replace("libc::CLOSE_RANGE_CLOEXEC", "libc::CLOSE_RANGE_UNSHARE");
    assert_eq!(seen(&unshares), ["syscall", "SYS_close_range"]);
}

#[test]
fn the_start_scan_reports_each_planted_start_outside_a_live_guard_with_its_line() {
    type Read = &'static [(usize, &'static str, bool)];
    let none: Read = &[];
    let planted: [(&str, Read); 118] = [
        (
            "fn case() {\n    let child = Command::new(\"true\").spawn();\n}\n",
            &[(2, ".spawn()", false)],
        ),
        (
            "fn case() {\n    let quiet = spawn_quiet();\n    let child = command.spawn();\n    drop(quiet);\n}\n",
            &[(3, ".spawn()", true)],
        ),
        (
            "fn helper() {\n    let _quiet = spawn_quiet();\n}\nfn case() {\n    command.output();\n}\n",
            &[(5, ".output()", false)],
        ),
        (
            "fn case() {\n    command.status();\n    let _quiet = spawn_quiet();\n}\n",
            &[(2, ".status()", false)],
        ),
        (
            "fn case() {\n    let quiet = spawn_quiet();\n    drop(quiet);\n    command.spawn();\n}\n",
            &[(4, ".spawn()", false)],
        ),
        (
            "fn case() {\n    {\n        let _quiet = spawn_quiet();\n    }\n    command.spawn();\n}\n",
            &[(5, ".spawn()", false)],
        ),
        (
            "fn case() {\n    let _ = spawn_quiet();\n    command.spawn();\n}\n",
            &[(3, ".spawn()", false)],
        ),
        (
            "fn case() {\n    use super::binding::spawn_quiet;\n    command.spawn();\n}\n",
            &[(3, ".spawn()", false)],
        ),
        (
            "fn case() {\n    let quiet = spawn_quiet();\n    drop(quiet);\n    let _quiet = spawn_quiet();\n    command.spawn();\n}\n",
            &[(5, ".spawn()", true)],
        ),
        (
            "fn case() {\n    let alone = move || unsafe { libc::unshare(libc::CLONE_FILES) };\n}\n",
            &[(2, "unshare", false)],
        ),
        (
            "fn case() {\n    let _quiet = spawn_quiet();\n    let alone = move || unsafe { libc::unshare(libc::CLONE_FILES) };\n}\n",
            &[(3, "unshare", false)],
        ),
        (
            "fn case() {\n    let _quiet = spawn_quiet();\n    fn inner() {\n        command.spawn();\n    }\n}\n",
            &[(4, ".spawn()", false)],
        ),
        (
            "fn case() {\n    fn inner() {\n        let _quiet = spawn_quiet();\n    }\n    command.spawn();\n}\n",
            &[(5, ".spawn()", false)],
        ),
        (
            "fn case(run: fn() -> bool, bytes: [u8; 4]) {\n    let _quiet = spawn_quiet();\n    command.spawn();\n}\n",
            &[(3, ".spawn()", true)],
        ),
        (
            "fn case(bytes: [u8; { 4 }]) {\n    let _quiet = spawn_quiet();\n    command.spawn();\n}\n",
            &[(3, ".spawn()", true)],
        ),
        (
            "fn case() {\n    let _quiet = spawn_quiet();\n    fn inner(bytes: [u8; { 4 }]) {\n        command.spawn();\n    }\n}\n",
            &[(4, ".spawn()", false)],
        ),
        (
            "fn case() {\n    let _quiet = spawn_quiet();\n    fn inner(_: [u8; { const fn len() -> usize { 4 } len() }]) {\n        command.status();\n    }\n    command.spawn();\n}\n",
            &[(4, ".status()", false), (6, ".spawn()", true)],
        ),
        (
            "fn case() {\n    let _quiet = spawn_quiet();\n    let run: fn() = if fast {\n        command.spawn();\n        quick\n    } else {\n        slow\n    };\n}\n",
            &[(4, ".spawn()", true)],
        ),
        (
            "fn case() {\n    let _quiet = spawn_quiet();\n    trait Runs {\n        fn run(&self);\n    }\n    unsafe {\n        libc::fork();\n    }\n}\n",
            &[(7, "fork", true)],
        ),
        (
            "fn case() -> [u8; 4] {\n    let _quiet = spawn_quiet();\n    command.spawn();\n    [0; 4]\n}\n",
            &[(3, ".spawn()", true)],
        ),
        (
            "trait Runs {\n    fn run(&self);\n}\nimpl Runs for Case {\n    fn run(&self) {\n        Command::status(&mut command);\n    }\n}\n",
            &[(6, "status", false)],
        ),
        (
            "fn case() {\n    <Command>::status(&mut command);\n}\n",
            &[(2, "status", false)],
        ),
        (
            "use std::process::Command as Run;\n",
            &[(1, "Command as", false)],
        ),
        ("use libc::fork;\n", &[(1, "fork", false)]),
        ("use libc::{c_int, system};\n", &[(1, "libc::{", false)]),
        ("use libc::*;\n", &[(1, "libc::*", false)]),
        (
            "fn case() {\n    unsafe { libc::syscall(libc::SYS_clone3, 0, 0) };\n    unsafe { libc::system(line) };\n}\n",
            &[
                (2, "syscall", false),
                (2, "SYS_clone3", false),
                (3, "libc::system", false),
            ],
        ),
        (
            "fn case() {\n    unsafe { libc::forkpty(a, b, c, d) };\n    unsafe { libc::close_range(3, 9, libc::CLOSE_RANGE_UNSHARE as _) };\n}\n",
            &[(2, "forkpty", false), (3, "close_range", false)],
        ),
        (
            "use kept_threads::child::ExactChild;\nfn case() {\n    kept_threads::child::run(ID, LIMIT, body);\n}\n",
            &[(1, "kept_threads", false), (3, "kept_threads", false)],
        ),
        (
            "fn case() {\n    vfork();\n    posix_spawn();\n    posix_spawnp();\n    popen();\n    libc::clone();\n    libc::daemon();\n    SYS_clone;\n    SYS_fork;\n    SYS_vfork;\n    SYS_unshare;\n    SYS_close_range;\n}\n",
            &[
                (2, "vfork", false),
                (3, "posix_spawn", false),
                (4, "posix_spawnp", false),
                (5, "popen", false),
                (6, "libc::clone", false),
                (7, "libc::daemon", false),
                (8, "SYS_clone", false),
                (9, "SYS_fork", false),
                (10, "SYS_vfork", false),
                (11, "SYS_unshare", false),
                (12, "SYS_close_range", false),
            ],
        ),
        (
            "fn case() {\n    std::thread::spawn(|| ());\n    scope.spawn(move || ());\n    let copy = name.clone();\n}\n",
            none,
        ),
        (
            "// command.spawn()\nconst TEXT: &str = \"libc::fork()\";\n",
            none,
        ),
        (
            "type Run = std::process::Command;\nfn case() {\n    Run::spawn(&mut command);\n}\n",
            &[(1, "type Command", false)],
        ),
        (
            "fn case() {\n    let make = || spawn_quiet();\n    command.spawn();\n}\n",
            &[(3, ".spawn()", false)],
        ),
        (
            "fn case() {\n    let held = *spawn_quiet();\n    command.spawn();\n}\n",
            &[(3, ".spawn()", false)],
        ),
        (
            "fn case() {\n    let count = spawn_quiet().clone();\n    command.spawn();\n}\n",
            &[(3, ".spawn()", false)],
        ),
        (
            "fn case() {\n    let quiet = spawn_quiet();\n    use std::process::Command as Run;\n    use libc::{c_int, system};\n    use libc::*;\n    use kept_threads::child::ExactChild;\n    command.spawn();\n    drop(quiet);\n    unsafe { system(line) };\n}\n",
            &[
                (3, "Command as", false),
                (4, "libc::{", false),
                (5, "libc::*", false),
                (6, "kept_threads", false),
                (7, ".spawn()", true),
            ],
        ),
        (
            "fn make() -> impl FnOnce() {\n    let _quiet = spawn_quiet();\n    move || command.spawn()\n}\n",
            &[(3, ".spawn()", false)],
        ),
        (
            "fn case() {\n    let quiet = spawn_quiet();\n    let run = || command.spawn();\n    drop(quiet);\n    run();\n}\n",
            &[(3, ".spawn()", false)],
        ),
        (
            "fn case() {\n    let _quiet = spawn_quiet();\n    std::thread::spawn(move || command.spawn());\n    command.spawn();\n}\n",
            &[(3, ".spawn()", false), (4, ".spawn()", true)],
        ),
        (
            "fn case() {\n    let run = move || {\n        let _quiet = spawn_quiet();\n        command.spawn();\n    };\n    command.status();\n}\n",
            &[(4, ".spawn()", true), (6, ".status()", false)],
        ),
        (
            "fn case() {\n    let _quiet = spawn_quiet();\n    let run = move || -> Result<(), String> {\n        command.spawn();\n        Ok(())\n    };\n    command.output();\n}\n",
            &[(4, ".spawn()", false), (7, ".output()", true)],
        ),
        (
            "fn case() {\n    let _quiet = spawn_quiet();\n    walk(&mut |first, second| command.spawn());\n    let run = || cast::<A, B>(command.status());\n    command.output();\n}\n",
            &[
                (3, ".spawn()", false),
                (4, ".status()", false),
                (5, ".output()", true),
            ],
        ),
        (
            "fn case() {\n    let _quiet = spawn_quiet();\n    let both = first || second;\n    let mut bits = left | right;\n    bits |= 1;\n    let named = matches!(word, \"a\" | \"b\") || matches!(mode, Mode::A { .. } | Mode::B { .. });\n    command.spawn();\n}\n",
            &[(7, ".spawn()", true)],
        ),
        (
            "fn case() {\n    let _quiet = spawn_quiet();\n    let ran = ready || command.status().is_ok();\n    let done = first || second;\n    let bits = left | command.output().is_ok() as u8;\n}\n",
            &[(3, ".status()", true), (5, ".output()", true)],
        ),
        (
            "fn case() {\n    let _quiet = spawn_quiet();\n    let run = || {\n        command.spawn();\n    };\n    command.output();\n}\n",
            &[(4, ".spawn()", false), (6, ".output()", true)],
        ),
        (
            "fn case() {\n    let quiet = spawn_quiet();\n    let run = || { Command::new(\"true\") }.status();\n    drop(quiet);\n    run();\n}\n",
            &[(3, ".status()", false)],
        ),
        (
            "fn case() {\n    let _quiet = spawn_quiet();\n    let run = move || -> Buf<{ 4 }> {\n        command.spawn();\n    };\n    command.output();\n}\n",
            &[(4, ".spawn()", false), (6, ".output()", true)],
        ),
        (
            "fn case() {\n    let _quiet = spawn_quiet();\n    let run = move || -> [u8; { 4 }] {\n        command.spawn();\n        [0; 4]\n    };\n    command.output();\n}\n",
            &[(4, ".spawn()", false), (7, ".output()", true)],
        ),
        (
            "fn case() {\n    let _quiet = spawn_quiet();\n    let one = || cast::<Vec<A>, B>(command.status());\n    let two = || cast::<fn() -> A, B>(command.status());\n    let three = || Ok::<Option<_>, std::io::Error>(Some(command.status()?));\n    let four = || <Command as Runs<A, B>>::status(&mut command);\n    command.output();\n}\n",
            &[
                (3, ".status()", false),
                (4, ".status()", false),
                (5, ".status()", false),
                (6, "Command as", false),
                (6, "status", false),
                (7, ".output()", true),
            ],
        ),
        (
            "fn case() {\n    let _quiet = spawn_quiet();\n    let f = || make() as Pair<A, B> == command.status();\n    command.output();\n}\n",
            &[(3, ".status()", false), (4, ".output()", true)],
        ),
        (
            "fn case() {\n    let _quiet = spawn_quiet();\n    let f = || x as <T as Tr<A, B>>::Out == command.status();\n    command.output();\n}\n",
            &[(3, ".status()", false), (4, ".output()", true)],
        ),
        (
            "fn case() {\n    let _quiet = spawn_quiet();\n    let f = || 1 << n;\n    command.output();\n    consume(|| 1 << n, command.status());\n    consume(|| a < b, c > command.spawn());\n}\n",
            &[
                (4, ".output()", true),
                (5, ".status()", true),
                (6, ".spawn()", true),
            ],
        ),
        (
            "fn case() {\n    let _quiet = spawn_quiet();\n    let f = || n < <Pair<A, B>>::LEN && command.status().is_ok();\n    command.output();\n}\n",
            &[(3, ".status()", false), (4, ".output()", true)],
        ),
        (
            "fn case() {\n    let g = spawn_quiet();\n    match || {0} { _ => drop(g) };\n    c.status();\n}\n",
            &[(4, ".status()", false)],
        ),
        (
            "fn case() {\n    let g = spawn_quiet();\n    consume(|| num::<{1 << 2}>(), drop(g));\n    c.status();\n}\n",
            &[(4, ".status()", false)],
        ),
        (
            "fn case() {\n    let g = spawn_quiet();\n    consume(|| 0 as u8 <= 1, drop(g));\n    c.status();\n}\n",
            &[(4, ".status()", false)],
        ),
        (
            "fn case() {\n    let g = spawn_quiet();\n    let f = || { let h = spawn_quiet(); drop(h); };\n    c.status();\n}\n",
            &[(4, ".status()", true)],
        ),
        (
            "fn case() {\n    let g = spawn_quiet();\n    drop(g,);\n    c.status();\n}\n",
            &[(4, ".status()", false)],
        ),
        (
            "fn case() {\n    let g = spawn_quiet();\n    drop(g,);\n    let _f = || n < <Buf<{1 < 2}>>::LEN;\n    { let h = spawn_quiet(); }\n    let _ = 1 > 0;\n    c.status();\n}\n",
            &[(7, ".status()", false)],
        ),
        (
            "fn case() {\n    let g = spawn_quiet();\n    let mut f = move || take::<{4 >> 1}, 2>(c.status());\n    drop(g);\n    f();\n}\n",
            &[(3, ".status()", false)],
        ),
        (
            "fn case() {\n    let g = spawn_quiet();\n    let mut f = move || -> Buf<{4 >> 1}, {2}> { c.spawn(); Buf };\n    drop(g);\n    f();\n}\n",
            &[(3, ".spawn()", false)],
        ),
        (
            "fn case() {\n    let g = spawn_quiet();\n    let _f = || num::<{1 << 2}>();\n    c.output();\n}\n",
            &[(4, ".output()", true)],
        ),
        (
            "fn case() {\n    let g = spawn_quiet();\n    let _f = || -> Buf<{1 << 2}> { Buf };\n    c.output();\n}\n",
            &[(4, ".output()", true)],
        ),
        (
            "fn case() {\n    let g = spawn_quiet();\n    let _f = || pick::<{ 1 < 2 }, B>();\n    c.output();\n}\n",
            &[(4, ".output()", true)],
        ),
        (
            "fn case() {\n    let g = spawn_quiet();\n    let mut f = move || p as *const Pair<u8, u8> == { c.status(); std::ptr::null() };\n    drop(g);\n    f();\n}\n",
            &[(3, ".status()", false)],
        ),
        (
            "fn case() {\n    let g = spawn_quiet();\n    let f = || p as *const Pair<<T as Tr>::Out, u8> == { c.status(); std::ptr::null() };\n    c.output();\n}\n",
            &[(3, ".status()", false), (4, ".output()", true)],
        ),
        (
            "fn case() {\n    let g = spawn_quiet();\n    let mut f = move || -> ty!{} { c.spawn(); };\n    c.output();\n    drop(g);\n    f();\n}\n",
            &[(3, ".spawn()", false), (4, ".output()", true)],
        ),
        (
            "fn case() {\n    let g = spawn_quiet();\n    let mut f = move || -> ! { c.spawn(); loop {} };\n    c.output();\n}\n",
            &[(3, ".spawn()", false), (4, ".output()", true)],
        ),
        (
            "fn case() {\n    let g = spawn_quiet();\n    drop::<_>(g);\n    c.status();\n}\n",
            &[(4, ".status()", false)],
        ),
        (
            "fn case() {\n    let g = spawn_quiet();\n    drop::<_>(g,);\n    c.status();\n}\n",
            &[(4, ".status()", false)],
        ),
        (
            "fn case() {\n    let g = spawn_quiet();\n    drop::<Buf<{4 >> 1}>>(g);\n    c.status();\n}\n",
            &[(4, ".status()", false)],
        ),
        (
            "fn case() {\n    let g = spawn_quiet();\n    drop::<_>(h);\n    c.status();\n}\n",
            &[(4, ".status()", true)],
        ),
        (
            "fn case() {\n    let g = spawn_quiet();\n    let mut f = move || p as &Pair<u8, u8> == { c.status(); q };\n    drop(g);\n    f();\n}\n",
            &[(3, ".status()", false)],
        ),
        (
            "fn case() {\n    let g = spawn_quiet();\n    drop::<_>(h);\n    keep(g);\n    c.status();\n}\n",
            &[(5, ".status()", true)],
        ),
        (
            "fn prepare_after_angle(ready: bool) -> impl FnOnce() {\n    let _quiet = spawn_quiet();\n    let _f = || num::<{ 1 << 2 }>();\n    if ready {\n        std::hint::black_box(());\n    }\n    || {\n        let _ = std::process::Command::new(\"true\").status();\n    }\n}\n",
            &[(8, ".status()", false)],
        ),
        (
            "fn prepare(ready: bool) -> impl FnOnce() {\n    let _quiet = spawn_quiet();\n    if ready {\n        std::hint::black_box(());\n    }\n    || {\n        let _ = std::process::Command::new(\"true\").status();\n    }\n}\n",
            &[(7, ".status()", false)],
        ),
        (
            "fn case(ready: bool) {\n    let _quiet = spawn_quiet();\n    let both = if ready { a } else { b } || c.status().is_ok();\n    let either = match v { _ => a } || c.output().is_ok();\n}\n",
            &[(3, ".status()", true), (4, ".output()", true)],
        ),
        (
            "fn prepare(ready: bool) -> impl FnOnce() {\n    if ready {\n        std::hint::black_box(());\n    }\n    || {\n        let _quiet = spawn_quiet();\n        let _ = std::process::Command::new(\"true\").status();\n    }\n}\n",
            &[(7, ".status()", true)],
        ),
        (
            "fn make(ready: bool) -> impl FnOnce(u8) -> u8 {\n    let _quiet = spawn_quiet();\n    if ready {\n        std::hint::black_box(());\n    }\n    |n| {\n        c.status();\n        n\n    }\n}\n",
            &[(7, ".status()", false)],
        ),
        (
            "fn a() -> impl FnOnce() {\n    let g = spawn_quiet();\n    if x { y } else if z { y } else { y }\n    || c.status()\n}\nfn b() -> impl FnOnce() {\n    let g = spawn_quiet();\n    match v { _ => {} }\n    || c.status()\n}\nfn c() -> impl FnOnce() {\n    let g = spawn_quiet();\n    while x { y }\n    || c.status()\n}\nfn d() -> impl FnOnce() {\n    let g = spawn_quiet();\n    for x in y { z }\n    || c.status()\n}\nfn e() -> impl FnOnce() {\n    let g = spawn_quiet();\n    'out: loop { break 'out; }\n    || c.status()\n}\nfn f() -> impl FnOnce() {\n    let g = spawn_quiet();\n    unsafe { y() }\n    || c.status()\n}\nfn g() -> impl FnOnce() {\n    let g = spawn_quiet();\n    { y() }\n    || c.status()\n}\nfn h() -> impl FnOnce() {\n    let g = spawn_quiet();\n    fn inner() {}\n    || c.status()\n}\n",
            &[
                (4, ".status()", false),
                (9, ".status()", false),
                (14, ".status()", false),
                (19, ".status()", false),
                (24, ".status()", false),
                (29, ".status()", false),
                (34, ".status()", false),
                (39, ".status()", false),
            ],
        ),
        (
            "fn a() -> impl FnOnce() {\n    let g = spawn_quiet();\n    impl Local { fn foo() {} }\n    || c.status()\n}\nfn b() -> impl FnOnce() {\n    let g = spawn_quiet();\n    mod inner { fn foo() {} }\n    || c.status()\n}\nfn c() -> impl FnOnce() {\n    let g = spawn_quiet();\n    struct S { a: u8 }\n    || c.status()\n}\nfn d() -> impl FnOnce() {\n    let g = spawn_quiet();\n    enum E { A, B }\n    || c.status()\n}\nfn e() -> impl FnOnce() {\n    let g = spawn_quiet();\n    union U { a: u8 }\n    || c.status()\n}\nfn f() -> impl FnOnce() {\n    let g = spawn_quiet();\n    trait T { fn foo(); }\n    || c.status()\n}\nfn g() -> impl FnOnce() {\n    let g = spawn_quiet();\n    extern \"C\" { fn ext(); }\n    || c.status()\n}\nfn h() -> impl FnOnce() {\n    let g = spawn_quiet();\n    pub fn inner() {}\n    || c.status()\n}\nfn i() -> impl FnOnce() {\n    let g = spawn_quiet();\n    async { y() }\n    || c.status()\n}\nfn j() -> impl FnOnce() {\n    let g = spawn_quiet();\n    const fn inner() {}\n    || c.status()\n}\nfn k() -> impl FnOnce() {\n    let g = spawn_quiet();\n    #[inline] fn inner() {}\n    || c.status()\n}\n",
            &[
                (4, ".status()", false),
                (9, ".status()", false),
                (14, ".status()", false),
                (19, ".status()", false),
                (24, ".status()", false),
                (29, ".status()", false),
                (34, ".status()", false),
                (39, ".status()", false),
                (44, ".status()", false),
                (49, ".status()", false),
                (54, ".status()", false),
            ],
        ),
        (
            "fn make() -> impl FnOnce() {\n    let g = spawn_quiet();\n    let s = S { a: 1 };\n    || c.status()\n}\nfn case(m: Mode) {\n    let g = spawn_quiet();\n    match m {\n        Mode::A { .. } | Mode::B { .. } | Mode::C => c.output(),\n    };\n}\n",
            &[(4, ".status()", false), (9, ".output()", true)],
        ),
        (
            "fn a() -> impl FnOnce() {\n    let g = spawn_quiet();\n    for x in [0; 4] { z }\n    || c.status()\n}\nfn b() -> impl FnOnce() {\n    let g = spawn_quiet();\n    fn inner(_: [u8; 4]) {}\n    || c.status()\n}\n",
            &[(4, ".status()", false), (9, ".status()", false)],
        ),
        (
            "fn make(v: &[Step]) -> impl FnOnce() {\n    let g = spawn_quiet();\n    if v.iter().any(|x| { x.ok() }) { y }\n    || c.status()\n}\n",
            &[(4, ".status()", false)],
        ),
        (
            "fn case(ready: bool) {\n    let g = spawn_quiet();\n    let n = [0; 4].len() | usize::from(c.status().is_ok());\n    let both = check(if ready { a } else { b } || c.output().is_ok());\n}\n",
            &[(3, ".status()", true), (4, ".output()", true)],
        ),
        (
            "fn case() {\n    let g = spawn_quiet();\n    #[allow(unused)]\n    let ok = matches!(m, Mode::A { .. } | Mode::B);\n    let run = |a: u8, b: u8| c.status();\n    drop(g);\n    run(1, 2);\n}\n",
            &[(5, ".status()", false)],
        ),
        (
            "const OK: bool = matches!(MODE, Mode::A { .. } | Mode::B);\nfn case() {\n    let g = spawn_quiet();\n    let run = |a: u8, b: u8| c.status();\n    drop(g);\n    run(1, 2);\n}\n",
            &[(4, ".status()", false)],
        ),
        (
            "fn case() {\n    let g = spawn_quiet();\n    #[allow(unused)]\n    let mask = Flags { bits: 1 } | other;\n    let run = |a: u8, b: u8| c.status();\n    drop(g);\n    run(1, 2);\n}\n",
            &[(5, ".status()", false)],
        ),
        (
            "const MASK: Flags = Flags { bits: 1 } | OTHER;\nfn case() {\n    let g = spawn_quiet();\n    let run = |a: u8, b: u8| c.status();\n    drop(g);\n    run(1, 2);\n}\n",
            &[(4, ".status()", false)],
        ),
        (
            "pub(crate) static MASK: Flags = Flags { bits: 1 } | OTHER;\nfn case() {\n    let g = spawn_quiet();\n    let run = |a: u8, b: u8| c.status();\n    drop(g);\n    run(1, 2);\n}\n",
            &[(4, ".status()", false)],
        ),
        (
            "fn case() {\n    let g = spawn_quiet();\n    union |= Flags { bits: 1 } | other;\n    let run = |a: u8, b: u8| c.status();\n    drop(g);\n    run(1, 2);\n}\n",
            &[(4, ".status()", false)],
        ),
        (
            "fn a() -> impl FnOnce() {\n    let g = spawn_quiet();\n    #[cfg(test)] #[inline] fn inner() {}\n    || c.status()\n}\nfn b() -> impl FnOnce() {\n    let g = spawn_quiet();\n    pub(crate) fn inner() {}\n    || c.status()\n}\nfn c() -> impl FnOnce() {\n    let g = spawn_quiet();\n    const unsafe fn inner() {}\n    || c.status()\n}\n",
            &[
                (4, ".status()", false),
                (9, ".status()", false),
                (14, ".status()", false),
            ],
        ),
        (
            "fn case(a: bool) {\n    let g = spawn_quiet();\n    #[allow(unused)]\n    let n = if a { 1 } else { 2 } | b | usize::from(c.status().is_ok());\n}\n",
            &[(4, ".status()", true)],
        ),
        (
            "fn case() {\n    let g = spawn_quiet();\n    if matches!(m, Mode::A { .. } | Mode::B) { y }\n    let run = |a: u8, b: u8| c.status();\n    drop(g);\n    run(1, 2);\n}\n",
            &[(4, ".status()", false)],
        ),
        (
            "struct S([u8; { A } | B]);\nfn case() {\n    let g = spawn_quiet();\n    let run = |a: u8, b: u8| c.status();\n    drop(g);\n    run(1, 2);\n}\n",
            &[(4, ".status()", false)],
        ),
        (
            "fn case(m: Mode) {\n    let g = spawn_quiet();\n    match m {\n        Mode::Cycle { .. } if ready => a,\n        Mode::Closed | Mode::Cycle { .. } | Mode::Open { .. } => b,\n    }\n    let run = |a: u8, b: u8| c.status();\n    drop(g);\n    run(1, 2);\n}\n",
            &[(7, ".status()", false)],
        ),
        (
            "fn a() -> impl FnOnce() {\n    let g = spawn_quiet();\n    fn inner<const N: usize = 4>() {}\n    || c.status()\n}\nfn b() -> impl FnOnce() {\n    let g = spawn_quiet();\n    if n >= 4 { y }\n    || c.status()\n}\n",
            &[(4, ".status()", false), (9, ".status()", false)],
        ),
        (
            "fn make(v: &[Mode]) -> impl FnOnce() {\n    let g = spawn_quiet();\n    if v.iter().any(|m| match m { Mode::A => true, _ => false }) { y }\n    || c.status()\n}\n",
            &[(4, ".status()", false)],
        ),
        (
            "fn a() -> impl FnOnce() {\n    let g = spawn_quiet();\n    if let Pair { field: true } = p { let y = 1; }\n    || c.status()\n}\nfn b() -> impl FnOnce() {\n    let g = spawn_quiet();\n    while let Pair { a, .. } = it.next() { y }\n    || c.status()\n}\n",
            &[(4, ".status()", false), (9, ".status()", false)],
        ),
        (
            "fn make() -> impl FnOnce() {\n    let g = spawn_quiet();\n    if unsafe { f() } == 3 { y }\n    || c.status()\n}\n",
            &[(4, ".status()", false)],
        ),
        (
            "fn make() -> impl FnOnce() {\n    let g = spawn_quiet();\n    for x in take::<{ 4 }>() { z }\n    || c.status()\n}\n",
            &[(4, ".status()", false)],
        ),
        (
            "fn make() -> impl FnOnce() {\n    let g = spawn_quiet();\n    if match m { Mode::A => true, _ => false } && ready { y }\n    || c.status()\n}\n",
            &[(4, ".status()", false)],
        ),
        (
            "fn make() -> impl FnOnce() {\n    let g = spawn_quiet();\n    if let Pair { field: true } = p { y }\n    || {\n        let quiet = spawn_quiet();\n        c.status();\n    }\n}\n",
            &[(6, ".status()", true)],
        ),
        (
            "fn case() {\n    let g = spawn_quiet();\n    let n = if unsafe { f() } == 3 { 1 } else { 2 } | usize::from(c.status().is_ok());\n}\n",
            &[(3, ".status()", true)],
        ),
        (
            "fn a() {\n    let g = spawn_quiet();\n    if ready { y }\n    let n = if c { 1 } else { 2 } | mask;\n    let run = |a: u8, b: u8| c.status();\n    drop(g);\n    run(1, 2);\n}\nfn b() {\n    let g = spawn_quiet();\n    if ready { y }\n    let ok = if c { d } else { e } || late;\n    let run = |a: u8, b: u8| c.status();\n    drop(g);\n    run(1, 2);\n}\n",
            &[(5, ".status()", false), (13, ".status()", false)],
        ),
        (
            "fn make() -> impl FnOnce(u8, u8) {\n    let g = spawn_quiet();\n    if let Pair { field: true } = p { y }\n    |a: u8, b: u8| c.status()\n}\n",
            &[(4, ".status()", false)],
        ),
        (
            "fn a() -> impl FnOnce(Vec<u8>) {\n    let g = spawn_quiet();\n    if x { y } else { z }\n    |v: Vec<u8>| c.status()\n}\nfn b() {\n    let g = spawn_quiet();\n    let run = |a: u8, b: u8| c.status();\n    drop(g);\n    run(1, 2);\n}\n",
            &[(4, ".status()", false), (8, ".status()", false)],
        ),
        (
            "fn case() {\n    let g = spawn_quiet();\n    const MASK: u8 = Flags { bits: 1 } | low | c.status().code();\n    union |= Flags { bits: 1 } | low | c.output().len();\n    pub(crate) static WIDE: u8 = Flags { bits: 1 } | low | c.spawn().id();\n}\n",
            &[
                (3, ".status()", true),
                (4, ".output()", true),
                (5, ".spawn()", true),
            ],
        ),
        (
            "fn case() {\n    let g = spawn_quiet();\n    if check(Flags { bits: 1 } | low | c.status().is_ok()) { y }\n    let v = [0; { WIDE } | low | c.output().len()];\n}\n",
            &[(3, ".status()", true), (4, ".output()", true)],
        ),
        (
            "fn case(m: Mode) {\n    let g = spawn_quiet();\n    match m {\n        Mode::Cycle { .. } if ready => a,\n        Mode::Closed | Mode::Cycle { .. } | Mode::Open { .. } | Mode::Wide => c.status(),\n    };\n}\n",
            &[(5, ".status()", true)],
        ),
        (
            "fn case() {\n    let g = spawn_quiet();\n    let ok = ready || low | c.status().code();\n}\n",
            &[(3, ".status()", true)],
        ),
        (
            "fn case() {\n    let g = spawn_quiet();\n    if ready { y }\n    let n = if c { 1 } else { 2 } | keep(|a: u8, b: u8| c.status());\n}\n",
            &[(4, ".status()", false)],
        ),
        (
            "fn make() -> impl FnOnce([u8; 3], u8) {\n    let g = spawn_quiet();\n    |_: [u8; { 1 | 2 }], _: u8| c.status()\n}\n",
            &[(3, ".status()", false)],
        ),
        (
            "fn make() -> impl FnOnce(u8) {\n    let g = spawn_quiet();\n    if ready { y }\n    |x: u8| keep(|a: u8, b: u8| c.status())\n}\n",
            &[(4, ".status()", false)],
        ),
        (
            "fn case() {\n    let g = spawn_quiet();\n    if ready { y }\n    || late;\n    let run = |a: u8, b: u8| c.status();\n    drop(g);\n    run(1, 2);\n}\n",
            &[(5, ".status()", false)],
        ),
        (
            "fn case() {\n    let g = spawn_quiet();\n    if ready { y }\n    let n = if c { 1 } else { 2 } | |a: u8, b: u8| c.status();\n}\n",
            &[(4, ".status()", false)],
        ),
        (
            "fn case(m: Mode) {\n    let g = spawn_quiet();\n    match m {\n        | Mode::A => c.status(),\n    };\n}\n",
            &[(4, ".status()", false)],
        ),
    ];
    for (text, expected) in planted {
        let read = starts(&[("planted.rs".to_owned(), text.to_owned())]);
        let found: Vec<_> = read
            .iter()
            .map(|(_, line, start, guarded)| (*line, start.as_str(), *guarded))
            .collect();
        assert_eq!(found, expected, "{text}");
    }
}
