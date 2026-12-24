//! A surviving `/proc/<pid>` entry detects both a live child and a zombie.

use std::fs;
use std::path::Path;
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

use super::run::{Failure, OUTPUT_BOUND, Stderr, execute_by, run};
use crate::store::fixture::{Case, processes};

fn shell(script: &str) -> crate::sys::Passed {
    let mut command = crate::sys::Passed::new("/bin/sh");
    command.args(["-c", script]);
    command
}

fn reaped(pid: &Path) {
    let pid = fs::read_to_string(pid).expect("the child wrote its pid");
    assert!(
        !Path::new(&format!("/proc/{}", pid.trim())).exists(),
        "the direct child is reaped"
    );
}

fn stop_descendant(pid: &Path) {
    let pid = fs::read_to_string(pid).expect("the descendant pid is recorded");
    Command::new("kill")
        .args(["-KILL", pid.trim()])
        .status()
        .expect("kill runs");
}

/// Counting pipes isolates the reader-closed check from the files and
/// directories other threads' tests open concurrently.
fn pipes() -> usize {
    fs::read_dir("/proc/self/fd")
        .expect("fds list")
        .filter_map(|entry| fs::read_link(entry.ok()?.path()).ok())
        .filter(|target| target.to_string_lossy().starts_with("pipe:"))
        .count()
}

#[test]
fn a_stream_past_its_bound_is_oversize() {
    let _processes = processes();
    let case = Case::new();
    let pid = case.root.join("pid");
    let bytes = |count: u64| format!("head -c {count} /dev/zero");
    for script in [bytes(OUTPUT_BOUND), format!("{} >&2", bytes(OUTPUT_BOUND))] {
        let ran = run(shell(&script), Stderr::Capture, None).expect("the bound is admitted");
        assert!(ran.status.success());
        assert_eq!((ran.stdout.len() + ran.stderr.len()) as u64, OUTPUT_BOUND);
    }
    for script in [
        bytes(OUTPUT_BOUND + 1),
        format!("{} >&2", bytes(OUTPUT_BOUND + 1)),
        format!("{}; exec sleep 30", bytes(OUTPUT_BOUND + 1)),
    ] {
        let started = Instant::now();
        let script = format!("echo $$ > {pid:?}; {script}");
        let failed = run(shell(&script), Stderr::Capture, None);
        assert!(
            matches!(failed, Err(Failure::Oversize)),
            "{script}: {failed:?}"
        );
        assert!(started.elapsed() < Duration::from_secs(10));
        reaped(&pid);
    }
}

#[test]
fn a_child_or_stream_past_its_deadline_is_stopped() {
    let _processes = processes();
    let case = Case::new();
    let pid = case.root.join("pid");
    let descendant = case.root.join("descendant");
    let deadline = Duration::from_millis(100);
    for script in [
        "exec sleep 30".to_owned(),
        format!("sleep 30 & echo $! > {descendant:?}; exit 0"),
        format!("sleep 30 >/dev/null & echo $! > {descendant:?}; exit 0"),
    ] {
        let started = Instant::now();
        let script = format!("echo $$ > {pid:?}; {script}");
        let before = pipes();
        let failed = run(shell(&script), Stderr::Capture, Some(deadline));
        assert!(
            matches!(failed, Err(Failure::Deadline)),
            "{script}: {failed:?}"
        );
        assert!(started.elapsed() < Duration::from_secs(10), "{script}");
        reaped(&pid);
        assert_eq!(pipes(), before);
        if descendant.exists() {
            stop_descendant(&descendant);
            fs::remove_file(&descendant).expect("pid removed");
        }
    }
}

#[test]
fn an_oversize_stream_is_observed_while_the_other_stream_stays_open() {
    let _processes = processes();
    let case = Case::new();
    let descendant = case.root.join("descendant");
    for (held, overflowing) in [(">/dev/null", ""), ("2>/dev/null", ">&2")] {
        let script = format!(
            "sleep 30 {held} & echo $! > {descendant:?}; head -c {} /dev/zero {overflowing}",
            OUTPUT_BOUND + 1
        );
        let started = Instant::now();
        let failed = run(shell(&script), Stderr::Capture, None);
        stop_descendant(&descendant);
        assert!(matches!(failed, Err(Failure::Oversize)), "{failed:?}");
        assert!(started.elapsed() < Duration::from_secs(10));
    }
}

#[test]
fn inherited_stderr_overrides_a_preconfigured_pipe() {
    let _processes = processes();
    let mut command = shell("echo done; echo err >&2");
    command.stderr(Stdio::piped());
    let ran = run(command, Stderr::Inherit, Some(Duration::from_secs(10)))
        .expect("the quick child finishes");
    assert_eq!(ran.stdout, b"done\n");
    assert!(ran.stderr.is_empty());
}

#[test]
fn a_deadline_past_the_clock_s_range_is_refused_before_the_child_starts() {
    let _processes = processes();
    let starts = std::cell::Cell::new(0);
    let start = |command: crate::sys::Passed| {
        starts.set(starts.get() + 1);
        Ok(command.spawn()?)
    };
    let deadline = Some(Duration::MAX);
    let refused = execute_by(start, shell("exit 0"), Stderr::Capture, deadline, None);
    assert!(
        matches!(&refused, Err(Failure::Io(error)) if error.kind() == std::io::ErrorKind::InvalidInput),
        "{refused:?}"
    );
    assert_eq!(starts.get(), 0, "the refusal reaches no start");
    let deadline = Some(Duration::from_secs(10));
    let ran = execute_by(start, shell("exit 0"), Stderr::Capture, deadline, None);
    assert!(ran.is_ok_and(|ran| ran.status.success()));
    assert_eq!(
        starts.get(),
        1,
        "a deadline inside the range starts its child"
    );
}

#[test]
fn a_handed_back_child_s_unread_output_is_closed_ahead_of_the_stop_s_wait() {
    const ID: &str = "archive::run_tests::\
        a_handed_back_child_s_unread_output_is_closed_ahead_of_the_stop_s_wait";
    let _processes = processes();
    if !crate::store::fixture::enters_alone(ID, Duration::from_secs(60)) {
        return;
    }
    crate::sys::tests::answered(libc::SYS_kill, |_| Some(-i64::from(libc::EPERM)));
    let start = |command: crate::sys::Passed| {
        let child = command.spawn()?;
        Err(crate::sys::Unstarted {
            error: std::io::Error::from_raw_os_error(libc::EIO),
            unreaped: Some(child),
        })
    };
    let began = Instant::now();
    let failed = execute_by(
        start,
        shell("while echo full; do :; done"),
        Stderr::Capture,
        None,
        None,
    );
    let stopped = began.elapsed();
    assert!(
        matches!(&failed, Err(Failure::Io(error)) if error.raw_os_error() == Some(libc::EIO)),
        "{failed:?}"
    );
    assert!(
        stopped < Duration::from_secs(10),
        "the child at its full pipe outlives the stop's wait: {stopped:?}"
    );
    assert_eq!(
        crate::sys::tests::retained(),
        [0; 0],
        "the stopped child is reaped"
    );
}

#[test]
fn a_refused_pause_ends_a_capture_and_its_interruption_stop_goes_on_to_the_group_kill() {
    const ID: &str = "archive::run_tests::\
        a_refused_pause_ends_a_capture_and_its_interruption_stop_goes_on_to_the_group_kill";
    let _processes = processes();
    if !crate::store::fixture::enters_alone(ID, Duration::from_secs(60)) {
        return;
    }
    let case = Case::new();
    let noted = case.root.join("pid");
    let context = super::command::Context::open().unwrap();
    let (seen, limit) = (noted.clone(), Instant::now() + Duration::from_secs(30));
    let stopped = move || {
        let pid = fs::read_to_string(&seen).ok()?.trim().parse::<u32>().ok()?;
        let stat = fs::read_to_string(format!("/proc/{pid}/stat")).ok()?;
        stat.rsplit(") ").next()?.starts_with('T').then_some(())
    };
    let mut seen = false;
    crate::sys::tests::answered(libc::SYS_clock_nanosleep, move |_| {
        while !seen && Instant::now() < limit {
            seen = stopped().is_some();
            std::thread::yield_now();
        }
        Some(-i64::from(libc::EPERM))
    });
    let script = format!("echo $$ > {noted:?}; kill -STOP $$");
    let failed = super::run::execute(shell(&script), Stderr::Capture, None, Some(&context));
    assert!(
        matches!(&failed, Err(Failure::Io(error)) if error.raw_os_error() == Some(libc::EPERM)),
        "{failed:?}"
    );
    let child: u32 = fs::read_to_string(&noted).unwrap().trim().parse().unwrap();
    let deadline = Instant::now() + Duration::from_secs(10);
    while crate::sys::exited(child).is_ok_and(|exited| !exited) {
        assert!(
            Instant::now() < deadline,
            "the stopped child {child} outlives the stop's group kill"
        );
        std::thread::yield_now();
    }
}

#[test]
fn a_capture_whose_reap_stays_interrupted_ends_at_its_deadline() {
    const ID: &str =
        "archive::run_tests::a_capture_whose_reap_stays_interrupted_ends_at_its_deadline";
    let _processes = processes();
    if !crate::store::fixture::enters_alone(ID, Duration::from_secs(60)) {
        return;
    }
    let limit = Instant::now() + Duration::from_secs(4);
    crate::sys::tests::answered(libc::SYS_wait4, move |_| {
        (Instant::now() < limit).then_some(-i64::from(libc::EINTR))
    });
    let deadline = Some(Duration::from_secs(1));
    let failed = super::run::execute(shell("exit 0"), Stderr::Capture, deadline, None);
    assert!(matches!(failed, Err(Failure::Deadline)), "{failed:?}");
}
