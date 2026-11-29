use std::ffi::{OsStr, OsString};
use std::fs;
use std::io;
use std::os::unix::fs::PermissionsExt;
use std::os::unix::process::ExitStatusExt;
use std::path::Path;
use std::thread;
use std::time::{Duration, Instant};

use super::{Ended, output_within, within};
use crate::environ::Environ;
use crate::fixtures::tests::script;
use crate::paths::tests::Scratch;

const LONG: Duration = Duration::from_secs(60);

fn caller() -> Environ {
    std::env::vars_os().collect()
}

fn run(program: &Path, input: Option<&[u8]>, limit: Duration) -> Ended {
    output_within(
        program.as_os_str(),
        &[] as &[&str],
        program.parent().expect("a stand-in stands in a directory"),
        &caller(),
        input,
        limit,
    )
    .expect("the start returns an outcome")
}

fn exited(ended: Ended) -> std::process::Output {
    match ended {
        Ended::Exited(output) => output,
        other => panic!("the child exited, not {other:?}"),
    }
}

fn unreaped(pid: u32) -> bool {
    let id = libc::id_t::try_from(pid).expect("a process id fits id_t");
    // SAFETY: all-zero bytes are a valid `siginfo_t`, which `waitid` overwrites; the pointer outlives the
    // call.
    let found = unsafe {
        let mut info: libc::siginfo_t = std::mem::zeroed();
        libc::waitid(
            libc::P_PID,
            id,
            &mut info,
            libc::WEXITED | libc::WNOHANG | libc::WNOWAIT,
        )
    };
    if found == 0 {
        return true;
    }
    let error = io::Error::last_os_error();
    assert_eq!(error.raw_os_error(), Some(libc::ECHILD), "waitid: {error}");
    false
}

fn exited_unreaped(pid: u32) {
    let id = libc::id_t::try_from(pid).expect("a process id fits id_t");
    // SAFETY: all-zero bytes are a valid `siginfo_t`, which `waitid` overwrites; the pointer outlives the
    // call.
    let found = unsafe {
        let mut info: libc::siginfo_t = std::mem::zeroed();
        libc::waitid(libc::P_PID, id, &mut info, libc::WEXITED | libc::WNOWAIT)
    };
    assert_eq!(found, 0, "waitid: {}", io::Error::last_os_error());
}

fn read_pid(path: &Path) -> u32 {
    let deadline = Instant::now() + Duration::from_secs(10);
    loop {
        if let Ok(text) = fs::read_to_string(path)
            && let Ok(pid) = text.trim().parse()
        {
            return pid;
        }
        assert!(
            Instant::now() < deadline,
            "{} names a process",
            path.display()
        );
        thread::sleep(Duration::from_millis(10));
    }
}

#[test]
fn a_missing_program_is_a_failed_start_beside_one_that_runs() {
    let scratch = Scratch::new("child-missing");
    let missing = scratch.0.join("absent");
    match run(&missing, None, LONG) {
        Ended::Unstarted(error) => assert_eq!(error.kind(), io::ErrorKind::NotFound),
        other => panic!("the start failed, not {other:?}"),
    }
    script(&missing, "#!/bin/sh\nexit 0\n");
    assert!(exited(run(&missing, None, LONG)).status.success());
}

#[test]
fn a_program_without_the_execute_bit_is_a_failed_start_beside_one_with_it() {
    let scratch = Scratch::new("child-mode");
    let program = scratch.0.join("program");
    script(&program, "#!/bin/sh\nexit 0\n");
    fs::set_permissions(&program, fs::Permissions::from_mode(0o644)).expect("the mode is set");
    match run(&program, None, LONG) {
        Ended::Unstarted(error) => assert_eq!(error.kind(), io::ErrorKind::PermissionDenied),
        other => panic!("the start failed, not {other:?}"),
    }
    fs::set_permissions(&program, fs::Permissions::from_mode(0o755)).expect("the mode is set");
    assert!(exited(run(&program, None, LONG)).status.success());
}

#[test]
fn an_exit_other_than_0_returns_its_code_and_both_streams_with_or_without_standard_error() {
    let scratch = Scratch::new("child-exit");
    let program = scratch.0.join("program");
    for (text, code, stdout, stderr) in [
        ("echo out; echo err >&2; exit 3", 3, "out\n", "err\n"),
        ("echo out; exit 4", 4, "out\n", ""),
        ("echo out; echo err >&2; exit 0", 0, "out\n", "err\n"),
    ] {
        script(&program, &format!("#!/bin/sh\n{text}\n"));
        let output = exited(run(&program, None, LONG));
        assert_eq!(output.status.code(), Some(code), "{text}");
        assert_eq!(output.stdout, stdout.as_bytes(), "{text}");
        assert_eq!(output.stderr, stderr.as_bytes(), "{text}");
    }
}

#[test]
fn a_child_past_its_limit_ends_by_signal_9_and_is_reaped_beside_one_that_exits_in_time() {
    let scratch = Scratch::new("child-limit");
    let program = scratch.0.join("program");
    let recorded = scratch.0.join("pid");
    script(
        &program,
        &format!(
            "#!/bin/sh\necho $$ > '{}'\nexec /usr/bin/sleep 30\n",
            recorded.display()
        ),
    );
    let limit = Duration::from_secs(1);
    let start = Instant::now();
    let ended = run(&program, None, limit);
    let elapsed = start.elapsed();
    match ended {
        Ended::Passed(status) => assert_eq!(status.signal(), Some(libc::SIGKILL)),
        other => panic!("the limit passed, not {other:?}"),
    }
    assert!(elapsed >= limit, "the call returned after {elapsed:?}");
    assert!(
        elapsed < Duration::from_secs(20),
        "the call returned after {elapsed:?}"
    );
    assert!(
        !unreaped(read_pid(&recorded)),
        "the killed child was reaped"
    );

    let mut held = std::process::Command::new("/usr/bin/sleep")
        .arg("30")
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .spawn()
        .expect("the held child starts");
    held.kill().expect("the held child is killed");
    exited_unreaped(held.id());
    assert!(
        unreaped(held.id()),
        "a killed child that no wait has reaped reads as unreaped"
    );
    held.wait().expect("the held child is reaped");
    assert!(!unreaped(held.id()), "the reaped child reads as reaped");

    script(&program, "#!/bin/sh\nexec /usr/bin/sleep 0.05\n");
    assert!(exited(run(&program, None, LONG)).status.success());
}

#[test]
fn a_child_that_waits_on_its_descendant_is_killed_at_the_limit_and_the_descendant_lives() {
    let scratch = Scratch::new("child-descendant");
    let program = scratch.0.join("program");
    let marker = scratch.0.join("marker");
    script(
        &program,
        &format!(
            "#!/bin/sh\n(/usr/bin/sleep 3; echo lived > '{}') &\nwait\n",
            marker.display()
        ),
    );
    let limit = Duration::from_millis(500);
    let start = Instant::now();
    let ended = run(&program, None, limit);
    let elapsed = start.elapsed();
    match ended {
        Ended::Passed(status) => assert_eq!(status.signal(), Some(libc::SIGKILL)),
        other => panic!("the limit passed, not {other:?}"),
    }
    assert!(elapsed >= limit, "the call returned after {elapsed:?}");
    assert!(
        elapsed < Duration::from_secs(3),
        "the call returned after {elapsed:?}, at its limit"
    );
    assert!(
        !marker.exists(),
        "the descendant still sleeps when the call returns"
    );
    let deadline = Instant::now() + Duration::from_secs(20);
    while !marker.exists() {
        assert!(
            Instant::now() < deadline,
            "the descendant ends by itself and writes its marker"
        );
        thread::sleep(Duration::from_millis(20));
    }
}

#[test]
fn the_input_reaches_the_child_and_no_input_is_the_null_device() {
    let scratch = Scratch::new("child-input");
    let program = scratch.0.join("program");
    script(&program, "#!/bin/sh\nexec /usr/bin/cat\n");
    let input: Vec<u8> = (0..1 << 20).map(|at: u32| (at % 251) as u8).collect();
    assert_eq!(exited(run(&program, Some(&input), LONG)).stdout, input);
    assert_eq!(exited(run(&program, Some(b""), LONG)).stdout, b"");
    script(
        &program,
        "#!/bin/sh\nexec /usr/bin/readlink /proc/self/fd/0\n",
    );
    assert_eq!(exited(run(&program, None, LONG)).stdout, b"/dev/null\n");
    assert_ne!(
        exited(run(&program, Some(b"x"), LONG)).stdout,
        b"/dev/null\n"
    );
}

#[test]
fn a_child_that_exits_without_reading_an_input_past_a_pipe_buffer_exits_without_a_fault() {
    let scratch = Scratch::new("child-unread");
    let program = scratch.0.join("program");
    script(&program, "#!/bin/sh\necho done\nexit 0\n");
    let input = vec![b'x'; 1 << 20];
    let output = exited(run(&program, Some(&input), LONG));
    assert!(output.status.success());
    assert_eq!(output.stdout, b"done\n");
}

#[test]
fn the_limit_covers_the_write_of_an_input_the_child_never_reads() {
    let scratch = Scratch::new("child-blocked");
    let program = scratch.0.join("program");
    script(&program, "#!/bin/sh\nexec /usr/bin/sleep 30\n");
    let input = vec![b'x'; 1 << 20];
    let limit = Duration::from_millis(300);
    let start = Instant::now();
    let ended = run(&program, Some(&input), limit);
    let elapsed = start.elapsed();
    assert!(
        matches!(ended, Ended::Passed(_)),
        "the limit passed, not {ended:?}"
    );
    assert!(
        elapsed >= limit && elapsed < Duration::from_secs(20),
        "{elapsed:?}"
    );
}

fn children_past_exec() -> Vec<u32> {
    let listed =
        fs::read_to_string("/proc/thread-self/children").expect("the thread's children are listed");
    let this = fs::read_link("/proc/self/exe").expect("this process's executable is named");
    listed
        .split_whitespace()
        .map(|pid| pid.parse().expect("a listed child is a process id"))
        .filter(|pid: &u32| fs::read_link(format!("/proc/{pid}/exe")).is_ok_and(|exe| exe != this))
        .collect()
}

#[test]
fn the_limit_counts_from_a_clock_first_read_once_the_child_has_executed_its_program() {
    let scratch = Scratch::new("child-clock");
    let program = scratch.0.join("program");
    let recorded = scratch.0.join("pid");
    script(
        &program,
        &format!(
            "#!/bin/sh\necho $$ > '{}'\nexec /usr/bin/sleep 30\n",
            recorded.display()
        ),
    );
    assert!(
        children_past_exec().is_empty(),
        "no child of this thread runs before the call"
    );
    let mut readings: Vec<(Instant, Vec<u32>)> = Vec::new();
    let limit = Duration::from_secs(1);
    let ended = within(
        program.as_os_str(),
        &[] as &[&OsStr],
        &scratch.0,
        &caller(),
        None,
        limit,
        || {
            let now = Instant::now();
            if readings.is_empty() {
                readings.push((now, children_past_exec()));
            }
            now
        },
    )
    .expect("the start returns an outcome");
    let returned = Instant::now();
    assert!(
        matches!(ended, Ended::Passed(_)),
        "the limit passed, not {ended:?}"
    );
    let (first, running) = &readings[0];
    assert_eq!(
        running,
        &[read_pid(&recorded)],
        "the child has left this executable for its program at the first reading"
    );
    assert!(
        returned.duration_since(*first) >= limit,
        "the limit counts from the first reading"
    );
}

fn listed_environ(environ: &Environ) -> Vec<String> {
    let output = exited(
        output_within(
            OsStr::new("/usr/bin/env"),
            &[] as &[&str],
            Path::new("/"),
            environ,
            None,
            LONG,
        )
        .expect("the start returns an outcome"),
    );
    let text = String::from_utf8(output.stdout).expect("the listing is UTF-8");
    text.lines().map(str::to_owned).collect()
}

#[test]
fn the_child_gets_the_given_environment_alone_with_the_first_of_a_repeated_name() {
    let given: Environ = [("ONE", "1"), ("TWO", "2"), ("ONE", "3")]
        .map(|(name, value)| (OsString::from(name), OsString::from(value)))
        .to_vec();
    let mut listed = listed_environ(&given);
    listed.sort();
    assert_eq!(listed, ["ONE=1", "TWO=2"]);
    let mut wider = given.clone();
    wider.push(("HOME".into(), "/case-home".into()));
    assert!(listed_environ(&wider).contains(&"HOME=/case-home".to_owned()));
}

#[test]
fn the_child_starts_in_the_given_directory() {
    let scratch = Scratch::new("child-directory");
    let output = exited(
        output_within(
            OsStr::new("/usr/bin/pwd"),
            &["-P"],
            &scratch.0,
            &caller(),
            None,
            LONG,
        )
        .expect("the start returns an outcome"),
    );
    let expected = format!("{}\n", scratch.0.display());
    assert_eq!(String::from_utf8_lossy(&output.stdout), expected);
}

#[test]
fn a_child_that_exits_while_its_descendant_holds_a_stream_is_reaped_at_the_limit() {
    let scratch = Scratch::new("child-held-stream");
    let program = scratch.0.join("program");
    let marker = scratch.0.join("marker");
    let status = scratch.0.join("status");
    script(
        &program,
        &format!(
            "#!/bin/sh\n(trap '' PIPE; /usr/bin/sleep 2; echo late; echo $? > '{}'; echo lived > '{}') &\nexit 0\n",
            status.display(),
            marker.display()
        ),
    );
    let limit = Duration::from_millis(500);
    let start = Instant::now();
    let ended = run(&program, None, limit);
    let elapsed = start.elapsed();
    match ended {
        Ended::Passed(status) => assert_eq!(status.code(), Some(0)),
        other => panic!("the limit passed, not {other:?}"),
    }
    assert!(elapsed >= limit, "the call returned after {elapsed:?}");
    assert!(
        elapsed < Duration::from_secs(2),
        "the call returned after {elapsed:?}, at its limit"
    );
    assert!(
        !marker.exists(),
        "the descendant still sleeps when the call returns"
    );
    let deadline = Instant::now() + Duration::from_secs(20);
    while !marker.exists() {
        assert!(
            Instant::now() < deadline,
            "the descendant ends by itself and writes its marker"
        );
        thread::sleep(Duration::from_millis(20));
    }
    let written = fs::read_to_string(&status).expect("the descendant records its write");
    assert_ne!(written.trim(), "0", "the call's end of the pipe is closed");

    let early = scratch.0.join("early");
    script(
        &program,
        &format!(
            "#!/bin/sh\n(trap '' PIPE; echo early; echo $? > '{}') &\nexit 0\n",
            early.display()
        ),
    );
    let output = exited(run(&program, None, LONG));
    assert_eq!(output.stdout, b"early\n");
    let written = fs::read_to_string(&early).expect("the descendant records its write");
    assert_eq!(written.trim(), "0", "a write the call still reads succeeds");
}

#[test]
fn a_child_that_closes_both_streams_and_outlives_its_limit_is_killed_and_reaped() {
    let scratch = Scratch::new("child-closed");
    let program = scratch.0.join("program");
    let recorded = scratch.0.join("pid");
    script(
        &program,
        &format!(
            "#!/bin/sh\necho $$ > '{}'\nexec </dev/null >/dev/null 2>/dev/null\nexec /usr/bin/sleep 30\n",
            recorded.display()
        ),
    );
    let limit = Duration::from_secs(1);
    let start = Instant::now();
    let ended = run(&program, None, limit);
    let elapsed = start.elapsed();
    match ended {
        Ended::Passed(status) => assert_eq!(status.signal(), Some(libc::SIGKILL)),
        other => panic!("the limit passed, not {other:?}"),
    }
    assert!(
        elapsed >= limit && elapsed < Duration::from_secs(20),
        "{elapsed:?}"
    );
    assert!(
        !unreaped(read_pid(&recorded)),
        "the killed child was reaped"
    );
}

#[test]
fn the_limit_ends_the_call_at_the_clock_reading_that_reaches_it() {
    let scratch = Scratch::new("child-fake-clock");
    let program = scratch.0.join("program");
    script(&program, "#!/bin/sh\nexec /usr/bin/sleep 30\n");
    let limit = Duration::from_secs(60);
    let origin = Instant::now();
    let mut readings = 0_u32;
    let start = Instant::now();
    let ended = within(
        program.as_os_str(),
        &[] as &[&OsStr],
        &scratch.0,
        &caller(),
        None,
        limit,
        || {
            readings += 1;
            match readings {
                1 => origin,
                2..=4 => origin + limit - Duration::from_nanos(1),
                _ => origin + limit,
            }
        },
    )
    .expect("the start returns an outcome");
    assert!(
        matches!(ended, Ended::Passed(_)),
        "the limit passed, not {ended:?}"
    );
    assert!(
        readings >= 5,
        "the call read the clock until it reached the limit: {readings}"
    );
    assert!(
        start.elapsed() < Duration::from_secs(20),
        "{:?}",
        start.elapsed()
    );
}
