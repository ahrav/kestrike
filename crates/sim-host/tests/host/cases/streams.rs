//! The `sim-host` cases test each condition on stdout and stderr separately: `/dev/full`, which fails each
//! write with `ENOSPC`; a pipe whose read end is closed, which fails each write with `EPIPE`; a
//! descriptor closed at the start, which the program's runtime opens on the null device; a descriptor opened
//! for reading alone; and a regular file whose length is the child's soft file size limit, with SIGXFSZ at
//! its default action in the child.

use std::fs;
use std::io::Write as _;
use std::os::unix::process::CommandExt as _;
use std::process::{Command, Output};
use std::sync::atomic::{AtomicU32, Ordering};
use std::time::{Duration, Instant};

use serde_json::json;

use super::{Case, Metadata, Running, ended, puts};

#[derive(Clone, Copy, Debug)]
enum Stream {
    Output,
    Errors,
}

const FULL: &str = "/dev/full";
const PIPE: &str = "a closed pipe";
const CLOSED: &str = "a closed descriptor";
const READER: &str = "a descriptor opened for reading alone";
const LIMIT: &str = "a regular file at the file size limit";
const LIMIT_BYTES: u64 = 1 << 20;

fn full() -> fs::File {
    fs::OpenOptions::new()
        .write(true)
        .open(FULL)
        .expect("premise: /dev/full opens for writing")
}

/// `closed_pipe` returns the write end of a pipe whose read end is closed, after a probe write fails with
/// `EPIPE`. A child that another case forks while both ends are open holds a copy of the read end until its
/// `execve`.
fn closed_pipe() -> fs::File {
    let (reader, writer) = std::io::pipe().expect("premise: a pipe");
    drop(reader);
    let mut writer = fs::File::from(std::os::fd::OwnedFd::from(writer));
    let until = Instant::now() + Duration::from_secs(10);
    let refusal = loop {
        match writer.write(b"x") {
            Err(refusal) => break refusal,
            Ok(_) => assert!(
                Instant::now() < until,
                "premise: the pipe's read end stayed open for ten seconds"
            ),
        }
        std::thread::sleep(Duration::from_millis(10));
    };
    assert_eq!(
        refusal.raw_os_error(),
        Some(libc::EPIPE),
        "premise: a pipe whose reader has gone"
    );
    writer
}

fn at_limit() -> fs::File {
    static NEXT: AtomicU32 = AtomicU32::new(0);
    let name = format!(
        "sim-host-streams-limit-{}-{}",
        std::process::id(),
        NEXT.fetch_add(1, Ordering::Relaxed)
    );
    let path = std::path::PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join(name);
    let file = fs::OpenOptions::new()
        .append(true)
        .create_new(true)
        .open(&path)
        .expect("premise: a new file");
    file.set_len(LIMIT_BYTES)
        .expect("premise: the file's length");
    fs::remove_file(&path).expect("premise: the file's name is removed");
    file
}

fn cap(command: &mut Command) {
    let cap = || {
        let done = |done: bool| match done {
            true => Ok(()),
            false => Err(std::io::Error::last_os_error()),
        };
        // SAFETY: `SIG_DFL` selects the default signal action. `signal` is a zeroed set that `sigemptyset` and
        // `sigaddset` fill before `sigprocmask` reads it, and a null old mask is valid. `held` is writable
        // storage for one `rlimit`, which each `getrlimit` fills before `setrlimit` reads the changed copy.
        unsafe {
            let mut signal: libc::sigset_t = std::mem::zeroed();
            done(libc::sigemptyset(&mut signal) == 0)?;
            done(libc::sigaddset(&mut signal, libc::SIGXFSZ) == 0)?;
            done(libc::signal(libc::SIGXFSZ, libc::SIG_DFL) != libc::SIG_ERR)?;
            done(libc::sigprocmask(libc::SIG_UNBLOCK, &signal, std::ptr::null_mut()) == 0)?;
            let mut held: libc::rlimit = std::mem::zeroed();
            done(libc::getrlimit(libc::RLIMIT_FSIZE, &mut held) == 0)?;
            held.rlim_cur = LIMIT_BYTES;
            done(libc::setrlimit(libc::RLIMIT_FSIZE, &held) == 0)?;
            done(libc::getrlimit(libc::RLIMIT_CORE, &mut held) == 0)?;
            held.rlim_cur = 0;
            done(libc::setrlimit(libc::RLIMIT_CORE, &held) == 0)
        }
    };
    // SAFETY: Between fork and exec, `cap` uses stack storage, async-signal-safe signal calls, and `getrlimit`
    // and `setrlimit`, which glibc documents as AS-Safe.
    unsafe {
        command.pre_exec(cap);
    }
}

fn refuse(command: &mut Command, stream: Stream, what: &str) {
    let descriptor = match stream {
        Stream::Output => 1,
        Stream::Errors => 2,
    };
    let sink = match what {
        FULL => full(),
        PIPE => closed_pipe(),
        READER => fs::File::open("/dev/null").expect("premise: the null device opens for reading"),
        LIMIT => {
            cap(command);
            at_limit()
        }
        _ => {
            // SAFETY: The hook calls the async-signal-safe `close` between fork and exec.
            unsafe {
                command.pre_exec(move || match libc::close(descriptor) {
                    0 => Ok(()),
                    _ => Err(std::io::Error::last_os_error()),
                });
            }
            return;
        }
    };
    match stream {
        Stream::Output => command.stdout(sink),
        Stream::Errors => command.stderr(sink),
    };
}

fn over(make: &dyn Fn() -> Command, stream: Stream) -> [(&'static str, Output); 5] {
    [FULL, PIPE, CLOSED, READER, LIMIT].map(|what| {
        let mut command = make();
        refuse(&mut command, stream, what);
        (what, command.output().expect("the program runs"))
    })
}

fn healthy(case: &Case, alarm: bool) -> std::path::PathBuf {
    let state = case.dir.join(format!("state-alarm-{alarm}"));
    fs::create_dir_all(&state).expect("the state directory");
    let record = json!({
        "format": 1, "written": sim_host::host::now_s(), "stint_seconds": 3600, "phase": "sweeping",
        "alarm": alarm, "confirmation": "idle",
        "stint_cpu_usec": 648_000_000_000u64, "stint_capacity_usec": 691_200_000_000u64,
    });
    fs::write(state.join("health.json"), record.to_string()).expect("a health record");
    state
}

fn text(path: &std::path::Path) -> &str {
    path.to_str().expect("a text path")
}

/// Each command retains its expected exit status when a diagnostic write to stderr fails.
pub(super) fn a_line_that_standard_error_refuses_leaves_each_word_the_status_of_its_table() {
    let case = Case::new("refused-errors");
    let unidentified = Case {
        metadata: Metadata::serve(None),
        ..Case::new("refused-errors-no-instance")
    };
    let build = unidentified.build("one");
    unidentified.assign(&build, &["a"], 1);
    let (sound, alarmed) = (healthy(&case, false), healthy(&case, true));
    let file = case.dir.join("state-file");
    fs::write(&file, b"").expect("a file where a state directory belongs");
    let absent = case.dir.join("absent");
    let digest = "a".repeat(64);
    type Word<'w> = (&'w str, Box<dyn Fn() -> Command + 'w>, i32, bool);
    let words: [Word<'_>; 9] = [
        (
            "a refused command line",
            Box::new(|| case.command(&["--nope"])),
            64,
            true,
        ),
        (
            "status of a sound record",
            Box::new(|| case.command(&["status", "--state", text(&sound)])),
            0,
            false,
        ),
        (
            "status of an alarmed record",
            Box::new(|| case.command(&["status", "--state", text(&alarmed)])),
            2,
            false,
        ),
        (
            "check with no assignment in the bucket",
            Box::new(|| case.command(&["check", "--bucket", "sims"])),
            2,
            true,
        ),
        (
            "run with no instance id",
            Box::new(|| unidentified.run_command()),
            2,
            true,
        ),
        (
            "watch over a file at its state",
            Box::new(|| case.command(&["watch", "--bucket", "sims", "--state", text(&file)])),
            2,
            true,
        ),
        (
            "publish over a file at its state",
            Box::new(|| {
                let checkout = case.dir.join("checkout");
                case.command(&[
                    "publish",
                    "--checkout",
                    text(&checkout),
                    "--state",
                    text(&file),
                    "--bucket",
                    "sims",
                ])
            }),
            2,
            true,
        ),
        (
            "retire with no state directory",
            Box::new(|| case.command(&["retire", "--state", text(&absent), "--build", &digest])),
            2,
            true,
        ),
        (
            "report with no temporary directory",
            Box::new(|| {
                let mut command = case.command(&["report", "--bucket", "sims"]);
                command.env("TMPDIR", &absent);
                command
            }),
            3,
            true,
        ),
    ];
    for (word, make, status, owed) in &words {
        let open = make().output().expect("the program runs");
        assert_eq!(
            (open.status.code(), !open.stderr.is_empty()),
            (Some(*status), *owed),
            "premise: {word} over open streams: {open:?}"
        );
        for (what, run) in over(make, Stream::Errors) {
            assert_eq!(
                run.status.code(),
                Some(*status),
                "{word} with standard error on {what}: {run:?}"
            );
            assert_eq!(
                run.stdout.is_empty(),
                open.stdout.is_empty(),
                "{word} with standard error on {what}: {run:?}"
            );
        }
    }
}

fn one_line(run: &Output, opening: &str, what: &str) {
    let printed = String::from_utf8_lossy(&run.stderr);
    assert!(
        printed.starts_with(opening) && printed.ends_with('\n') && printed.lines().count() == 1,
        "{what}: one line on standard error that names standard output: {printed:?}"
    );
}

/// `cycled` returns true once `done` holds, and false once `running` has exited or the cases' wait has passed.
fn cycled(running: &mut Running, done: &dyn Fn() -> bool) -> bool {
    let until = Instant::now() + super::WAIT;
    loop {
        if done() {
            return true;
        }
        let child = running.0.as_mut().expect("a running child");
        if child.try_wait().expect("the child's status").is_some() || Instant::now() >= until {
            return false;
        }
        std::thread::sleep(Duration::from_millis(50));
    }
}

/// When a write to stdout fails, `status` exits 3 for a sound record and preserves verdict 2 for an alarmed
/// record, and `check` exits 2.
pub(super) fn a_report_that_standard_output_refuses_ends_status_and_check_unsuccessfully() {
    let case = Case::new("refused-output");
    let (sound, alarmed) = (healthy(&case, false), healthy(&case, true));
    let build = case.build("one");
    case.assign(&build, &["a"], 1);
    let cgroup = case.dir.join("cgroup");
    let status = |state: &std::path::Path| case.command(&["status", "--state", text(state)]);
    for (state, verdict, refused) in [(&sound, 0, 3), (&alarmed, 2, 2)] {
        let open = status(state).output().expect("status runs");
        assert_eq!(
            (open.status.code(), open.stderr.as_slice()),
            (Some(verdict), &[][..]),
            "premise: the record's verdict over open streams: {open:?}"
        );
        for (what, run) in over(&|| status(state), Stream::Output) {
            let lost = what != CLOSED;
            assert_eq!(
                run.status.code(),
                Some(if lost { refused } else { verdict }),
                "status of verdict {verdict} with standard output on {what}: {run:?}"
            );
            match lost {
                true => one_line(&run, "sim-host status: standard output: ", what),
                false => assert!(run.stderr.is_empty(), "{what}: {run:?}"),
            }
        }
    }
    let mut silent = status(&sound);
    let both = silent.stdout(full()).stderr(full()).status();
    assert_eq!(
        both.expect("status runs").code(),
        Some(3),
        "a sound record with both streams on {FULL}"
    );
    let check = || {
        case.command(&[
            "check",
            "--bucket",
            "sims",
            "--cgroup",
            text(&cgroup),
            "--confirm-slots",
            "1",
            "--system-cores",
            "0",
            "--system-memory",
            "0",
        ])
    };
    let open = check().output().expect("check runs");
    assert!(
        matches!(open.status.code(), Some(0 | 2)) && !open.stdout.is_empty(),
        "premise: check prints a partition over open streams: {open:?}"
    );
    for (what, run) in over(&check, Stream::Output) {
        let lost = what != CLOSED;
        assert_eq!(
            run.status.code(),
            if lost { Some(2) } else { open.status.code() },
            "check with standard output on {what}: {run:?}"
        );
        if lost {
            one_line(&run, "sim-host check: standard output: ", what);
        }
    }
}

/// When a write of the usage to stdout fails, `--help` exits 2 behind one line that names standard output. Over
/// a descriptor closed at the start, which the runtime opens on the null device, it exits 0.
pub(super) fn help_exits_2_where_standard_output_does_not_take_the_usage() {
    let case = Case::new("refused-usage");
    let help = || case.command(&["--help"]);
    let open = help().output().expect("help runs");
    assert_eq!(
        (open.status.code(), open.stderr.as_slice()),
        (Some(0), &[][..]),
        "premise: the usage over open streams: {open:?}"
    );
    for (what, run) in over(&help, Stream::Output) {
        let lost = what != CLOSED;
        assert_eq!(
            run.status.code(),
            Some(if lost { 2 } else { 0 }),
            "an exit 0 would report the usage printed to a reader that got none, on {what}: {run:?}"
        );
        match lost {
            true => one_line(&run, "sim-host: standard output: ", what),
            false => assert!(run.stderr.is_empty(), "{what}: {run:?}"),
        }
    }
}

/// With stdout on `/dev/full`, a watch stores a second report and a publisher stores the record of a
/// published head, and each exits 0 at SIGTERM.
pub(super) fn a_watch_and_a_publisher_cycle_on_behind_a_line_that_standard_output_refuses() {
    let case = Case::new("refused-cycle-lines");
    for what in [FULL, LIMIT] {
        let state = case.dir.join(format!("watch-{}", what == FULL));
        let mut watch = case.command(&[
            "watch",
            "--bucket",
            "sims",
            "--state",
            text(&state),
            "--interval",
            "1",
        ]);
        refuse(&mut watch, Stream::Output, what);
        let stored = puts(&case, "reports/latest.json");
        let mut watch = Running(Some(watch.spawn().expect("the watch starts")));
        assert!(
            cycled(&mut watch, &|| puts(&case, "reports/latest.json")
                >= stored + 2),
            "the watch ended, or stored no second report within the wait, with standard output on {what}"
        );
        let (output, _) = ended(watch, libc::SIGTERM);
        assert!(
            output.status.success(),
            "the watch cycles on and stops cleanly with standard output on {what}: {output:?}"
        );
    }
    let head = "a".repeat(40);
    fs::write(case.dir.join("git.head"), &head).expect("the head");
    fs::create_dir_all(case.dir.join("checkout")).expect("the checkout");
    let (checkout, publisher) = (case.dir.join("checkout"), case.dir.join("publisher"));
    let mut publish = case.command(&[
        "publish",
        "--checkout",
        text(&checkout),
        "--state",
        text(&publisher),
        "--bucket",
        "sims",
        "--interval",
        "1",
    ]);
    publish.current_dir(&case.dir).stdout(full());
    let mut publish = Running(Some(publish.spawn().expect("the publisher starts")));
    let recorded = || {
        super::publisher_records(&case)
            .iter()
            .any(|(_, record)| record["outcome"] == "published")
    };
    assert!(
        cycled(&mut publish, &recorded),
        "the publisher ended, or stored no record of the published head within the wait"
    );
    let (output, _) = ended(publish, libc::SIGTERM);
    assert!(
        output.status.success(),
        "the publisher stops cleanly: {output:?}"
    );
}

pub(super) fn a_document_that_standard_output_refuses_ends_retire_at_2_and_report_at_3() {
    let case = Case::new("refused-listing");
    let (first, _, _) = super::moved_state(&case);
    let listing = || super::retire_command(&case, &first, None);
    let stored = Case::new("refused-report");
    let healthy = super::envelope(
        "sim.i-0000000a.aa",
        &"6".repeat(64),
        "i-0000000a",
        sim_host::host::now_s(),
        super::swept(1, 1, json!({})),
    );
    super::stored_root(&stored, &healthy, &[], &super::no_findings());
    fs::create_dir_all(stored.dir.join("tmp")).expect("a temporary directory");
    let report = || stored.command(&["report", "--bucket", "sims"]);
    type Word<'w> = (&'w str, &'w dyn Fn() -> Command, i32);
    let words: [Word<'_>; 2] = [("retire", &listing, 2), ("report", &report, 3)];
    for (word, make, refused) in words {
        let open = make().output().expect("the program runs");
        assert_eq!(
            (open.status.code(), open.stdout.is_empty()),
            (Some(0), false),
            "premise: {word} prints its document over open streams: {open:?}"
        );
        for (what, run) in over(make, Stream::Output) {
            let lost = what != CLOSED;
            assert_eq!(
                run.status.code(),
                Some(if lost { refused } else { 0 }),
                "{word} with standard output on {what}: {run:?}"
            );
            if lost {
                let opening = format!("sim-host {word}: standard output: ");
                one_line(&run, &opening, what);
            }
        }
    }
}
