use std::path::PathBuf;
use std::sync::Arc;

use super::*;

pub use crate::tests::{Scratch, fresh};

fn stand_in(
    script: &str,
    seconds: u64,
    grace: u64,
    stop: &AtomicI32,
) -> (Status, Duration, Scratch) {
    let scratch = fresh();
    let argv: Vec<String> = ["sh", "-c", script]
        .iter()
        .map(|word| word.to_string())
        .collect();
    let phase = Phase {
        name: "stand-in",
        argv: &argv,
        cwd: scratch.path(),
        env: &[],
        seconds,
    };
    let context = Context {
        dir: scratch.path(),
        grace,
        stop,
    };
    let began = Instant::now();
    let status = run(&phase, &context, &mut Clock::default()).expect("the phase runs");
    (status, began.elapsed(), scratch)
}

/// `stand-in.pgid` can be empty when `pgid` reads it, so `pgid` waits up to ten seconds for a
/// trailing newline before parsing.
fn pgid(scratch: &Scratch) -> libc::pid_t {
    let written = scratch.path().join("stand-in.pgid");
    let until = Instant::now() + Duration::from_secs(10);
    loop {
        let text = std::fs::read_to_string(&written).unwrap_or_default();
        if text.ends_with('\n') {
            return text.trim().parse().expect("a group id");
        }
        assert!(Instant::now() < until, "the group id is recorded");
        thread::sleep(POLL);
    }
}

fn members(group: libc::pid_t) -> Option<usize> {
    let mut live = 0;
    for entry in std::fs::read_dir("/proc").ok()? {
        let entry = entry.ok()?;
        let numbered = entry
            .file_name()
            .to_str()
            .is_some_and(|name| name.bytes().all(|b| b.is_ascii_digit()));
        if !numbered {
            continue;
        }
        let stat = match std::fs::read_to_string(entry.path().join("stat")) {
            Ok(stat) => stat,
            Err(error) if error.raw_os_error() == Some(libc::ESRCH) => continue,
            Err(error) if error.kind() == io::ErrorKind::NotFound => continue,
            Err(_) => return None,
        };
        let (_, fields) = stat.rsplit_once(')')?;
        let mut fields = fields.split_whitespace();
        let (state, pgrp) = (fields.next(), fields.nth(1));
        if state != Some("Z") && pgrp == Some(group.to_string().as_str()) {
            live += 1;
        }
    }
    Some(live)
}

fn gone(group: libc::pid_t) -> bool {
    let until = Instant::now() + Duration::from_secs(2);
    loop {
        if members(group) == Some(0) {
            return true;
        }
        if Instant::now() >= until {
            return false;
        }
        thread::sleep(POLL);
    }
}

fn group_gone(scratch: &Scratch) -> bool {
    gone(pgid(scratch))
}

fn owned(child: Child) -> Owned {
    let pid = child.id() as libc::pid_t;
    Owned::pinned(pid, signalled).expect("the child's descriptor")
}

fn recorded(scratch: &Scratch, suffix: &str) -> String {
    std::fs::read_to_string(scratch.path().join(format!("stand-in.{suffix}")))
        .expect("a recorded file")
}

#[test]
fn a_group_of_zombies_alone_is_gone_and_a_live_member_is_not() {
    let mut exited = Command::new("true")
        .process_group(0)
        .spawn()
        .expect("a child");
    let group = exited.id() as libc::pid_t;
    assert!(gone(group), "an unreaped, exited leader is a zombie");
    exited.wait().expect("the child is reaped");
    let mut live = Command::new("sleep")
        .arg("30")
        .process_group(0)
        .spawn()
        .expect("a child");
    let group = live.id() as libc::pid_t;
    assert_eq!(members(group), Some(1));
    live.kill().expect("the child is killed");
    live.wait().expect("the child is reaped");
}

#[test]
fn a_stand_in_that_outlives_its_deadline_is_stopped_at_it() {
    let (status, took, scratch) = stand_in("sleep 30", 1, 10, &AtomicI32::new(0));
    assert_eq!(status, Status::Sent(124));
    // The deadline plus the grace is 11 seconds; 6 leaves room for a loaded host.
    assert!(
        took >= Duration::from_secs(1) && took < Duration::from_secs(6),
        "{took:?}"
    );
    assert_eq!(recorded(&scratch, "status"), "sent 124\n");
    assert!(group_gone(&scratch));
}

#[test]
fn a_stand_in_deaf_to_sigterm_takes_sigkill_a_grace_later() {
    let (status, took, scratch) = stand_in(
        "trap '' TERM; sleep 30 & wait; sleep 30",
        1,
        5,
        &AtomicI32::new(0),
    );
    assert_eq!(status, Status::Sent(124));
    // SIGKILL is due at 6 seconds; a second grace would end the phase at 11.
    assert!(
        took >= Duration::from_secs(6) && took < Duration::from_secs(10),
        "{took:?}"
    );
    assert!(group_gone(&scratch));
}

#[test]
fn a_grandchild_holding_the_streams_holds_the_phase_to_its_deadline() {
    let (status, took, scratch) = stand_in("sleep 30 & exit 0", 1, 10, &AtomicI32::new(0));
    assert_eq!(status, Status::Sent(124));
    assert!(
        took >= Duration::from_secs(1) && took < Duration::from_secs(6),
        "{took:?}"
    );
    assert!(group_gone(&scratch));
}

#[test]
fn the_judges_interrupt_and_termination_stop_the_group() {
    for (signal, code) in [(libc::SIGINT, 130), (libc::SIGTERM, 143)] {
        let stop = Arc::new(AtomicI32::new(0));
        let sender = Arc::clone(&stop);
        let raised = thread::spawn(move || {
            thread::sleep(Duration::from_millis(300));
            sender.store(signal, Ordering::SeqCst);
        });
        let (status, took, scratch) = stand_in("sleep 30", 60, 10, &stop);
        raised.join().expect("the stop is raised");
        assert_eq!(status, Status::Sent(code));
        assert!(took < Duration::from_secs(8), "{took:?}");
        assert!(group_gone(&scratch));
    }
}

#[test]
fn a_signal_the_judge_did_not_send_is_recorded_as_the_childs() {
    for (script, signal) in [
        ("kill -SEGV $$", libc::SIGSEGV),
        ("kill -KILL $$", libc::SIGKILL),
    ] {
        let (status, _, scratch) = stand_in(script, 60, 10, &AtomicI32::new(0));
        assert_eq!(status, Status::Signaled(signal));
        assert_eq!(recorded(&scratch, "status"), format!("signal {signal}\n"));
    }
}

#[test]
fn an_ended_phase_records_both_streams_and_its_exit() {
    let (status, _, scratch) =
        stand_in("echo out; echo err >&2; exit 3", 60, 10, &AtomicI32::new(0));
    assert_eq!(status, Status::Exited(3));
    assert_eq!(recorded(&scratch, "out"), "out\n");
    assert_eq!(recorded(&scratch, "err"), "err\n");
    assert_eq!(recorded(&scratch, "status"), "exit 3\n");
}

#[test]
fn a_program_that_cannot_start_is_unstarted() {
    let scratch = fresh();
    let argv = vec![scratch.path().join("absent").display().to_string()];
    let phase = Phase {
        name: "stand-in",
        argv: &argv,
        cwd: scratch.path(),
        env: &[],
        seconds: 60,
    };
    let stop = AtomicI32::new(0);
    let context = Context {
        dir: scratch.path(),
        grace: 10,
        stop: &stop,
    };
    let status = run(&phase, &context, &mut Clock::default()).expect("the phase is recorded");
    assert_eq!(status, Status::Unstarted);
    assert_eq!(recorded(&scratch, "status"), "unstarted\n");
    assert!(recorded(&scratch, "err").contains("absent"));
}

#[test]
fn a_phase_sees_the_passed_variables_and_its_own_alone() {
    let scratch = fresh();
    let argv = vec!["env".to_owned()];
    let env = [("KESTRIKE_REQUIRE_BODY".to_owned(), "1".to_owned())];
    let phase = Phase {
        name: "stand-in",
        argv: &argv,
        cwd: scratch.path(),
        env: &env,
        seconds: 60,
    };
    let stop = AtomicI32::new(0);
    let context = Context {
        dir: scratch.path(),
        grace: 10,
        stop: &stop,
    };
    let status = run(&phase, &context, &mut Clock::default()).expect("the phase runs");
    assert_eq!(status, Status::Exited(0));
    let printed = recorded(&scratch, "out");
    let passed = [
        "PATH",
        "HOME",
        "TMPDIR",
        "RUSTUP_HOME",
        "CARGO_HOME",
        "SPDK_PKG_CONFIG_PATH",
    ];
    for line in printed.lines() {
        let (key, _) = line.split_once('=').expect("an environment line");
        assert!(
            passed.contains(&key) || key == "KESTRIKE_REQUIRE_BODY",
            "{line}"
        );
    }
    for key in ["PATH", "HOME"] {
        let value = std::env::var(key).expect("the test's own variable");
        assert!(
            printed.lines().any(|line| line == format!("{key}={value}")),
            "{key}"
        );
    }
    assert!(
        printed
            .lines()
            .any(|line| line == "KESTRIKE_REQUIRE_BODY=1")
    );
}

fn refused_with(
    name: &str,
    argv: &[&str],
    seconds: u64,
    grace: u64,
    stop: i32,
) -> (String, Scratch) {
    let scratch = fresh();
    let argv: Vec<String> = argv.iter().map(|word| word.to_string()).collect();
    let phase = Phase {
        name,
        argv: &argv,
        cwd: scratch.path(),
        env: &[],
        seconds,
    };
    let stop = AtomicI32::new(stop);
    let context = Context {
        dir: scratch.path(),
        grace,
        stop: &stop,
    };
    let verdict = run(&phase, &context, &mut Clock::default()).expect_err("a refused phase");
    assert_eq!(
        verdict.outcome,
        crate::Outcome::ToolFailure,
        "{}",
        verdict.detail
    );
    (verdict.detail, scratch)
}

fn entries(scratch: &Scratch) -> usize {
    std::fs::read_dir(scratch.path())
        .expect("the directory")
        .count()
}

#[test]
fn a_phase_with_no_program_or_a_name_that_leaves_its_directory_is_refused_unrun() {
    let (detail, scratch) = refused_with("stand-in", &[], 60, 10, 0);
    assert!(detail.contains("no program"), "{detail}");
    assert_eq!(entries(&scratch), 0);
    for name in ["../stand-in", "a/b", "", ".", ".."] {
        let (detail, scratch) = refused_with(name, &["true"], 60, 10, 0);
        assert!(detail.contains("one path component"), "{name}: {detail}");
        assert_eq!(entries(&scratch), 0, "{name}");
    }
}

#[test]
fn a_deadline_or_a_grace_out_of_range_is_refused_before_the_spawn() {
    let touch = ["sh", "-c", "touch ran"];
    for (seconds, grace) in [(u64::MAX, 10), (60, u64::MAX), (u64::MAX / 2, u64::MAX / 4)] {
        let (detail, scratch) = refused_with("stand-in", &touch, seconds, grace, 0);
        assert!(
            detail.contains("out of range"),
            "{seconds} {grace}: {detail}"
        );
        assert_eq!(entries(&scratch), 0, "{seconds} {grace}");
    }
}

#[test]
fn a_grace_of_zero_sends_sigkill_with_sigterm_and_lets_an_ended_phase_settle() {
    let (status, _, scratch) = stand_in("echo out; exit 0", 60, 0, &AtomicI32::new(0));
    assert_eq!(status, Status::Exited(0));
    assert_eq!(recorded(&scratch, "status"), "exit 0\n");
    let script = "trap '' TERM; sleep 30 & wait; sleep 30";
    let (status, took, scratch) = stand_in(script, 1, 0, &AtomicI32::new(0));
    assert_eq!(status, Status::Sent(124));
    assert!(took < Duration::from_secs(4), "{took:?}");
    assert!(group_gone(&scratch));
}

#[test]
fn a_stop_flag_of_another_signal_is_refused_before_the_spawn_and_stops_a_running_group() {
    let (detail, scratch) = refused_with("stand-in", &["sleep", "30"], 60, 10, libc::SIGHUP);
    assert!(detail.contains("neither SIGINT nor SIGTERM"), "{detail}");
    assert_eq!(entries(&scratch), 0);
    let scratch = fresh();
    let argv: Vec<String> = ["sleep", "30"]
        .iter()
        .map(|word| word.to_string())
        .collect();
    let stop = Arc::new(AtomicI32::new(0));
    let sender = Arc::clone(&stop);
    let raised = thread::spawn(move || {
        thread::sleep(Duration::from_millis(300));
        sender.store(libc::SIGHUP, Ordering::SeqCst);
    });
    let phase = Phase {
        name: "stand-in",
        argv: &argv,
        cwd: scratch.path(),
        env: &[],
        seconds: 60,
    };
    let context = Context {
        dir: scratch.path(),
        grace: 10,
        stop: &stop,
    };
    let detail = run(&phase, &context, &mut Clock::default())
        .expect_err("a refused phase")
        .detail;
    raised.join().expect("the stop is raised");
    assert!(detail.contains("neither SIGINT nor SIGTERM"), "{detail}");
    assert!(!scratch.path().join("stand-in.status").exists());
    assert!(group_gone(&scratch));
}

#[test]
fn a_stream_over_the_limit_stops_the_group_and_records_its_cut() {
    let over = crate::ledger::READ_LIMIT + 4096;
    for (stream, redirect, cut) in [("out", "", Stream::Out), ("err", " >&2", Stream::Err)] {
        let script = format!("head -c {over} /dev/zero{redirect}; exec sleep 30");
        let (status, took, scratch) = stand_in(&script, 20, 10, &AtomicI32::new(0));
        assert!(took < Duration::from_secs(15), "{stream}: {took:?}");
        assert_eq!(status, Status::Cut(cut), "{stream}");
        assert_eq!(recorded(&scratch, "status"), format!("cut {stream}\n"));
        assert_eq!(Status::parse(&recorded(&scratch, "status")), Some(status));
        let kept = std::fs::metadata(scratch.path().join(format!("stand-in.{stream}")))
            .expect("the stream file")
            .len();
        assert_eq!(kept, crate::ledger::READ_LIMIT + 1, "{stream}");
        let path = scratch.path().join(format!("stand-in.{stream}"));
        let refused = crate::ledger::read(&path).expect_err("a stream file over the limit");
        assert!(refused.detail.contains("holds more than"), "{stream}");
        assert!(group_gone(&scratch), "{stream}");
    }
}

#[test]
fn a_cut_after_the_deadline_keeps_the_deadlines_code() {
    let over = crate::ledger::READ_LIMIT + 4096;
    let script = format!("trap '' TERM; sleep 2; head -c {over} /dev/zero; exec sleep 30");
    let (status, _, scratch) = stand_in(&script, 1, 3, &AtomicI32::new(0));
    assert_eq!(status, Status::Sent(124));
    assert_eq!(recorded(&scratch, "status"), "sent 124\n");
}

const HELPER: &str = "KESTRIKE_JUDGES_PHASE_HELPER";

#[test]
fn helper() {
    let Ok(case) = std::env::var(HELPER) else {
        return;
    };
    let dir = PathBuf::from(std::env::var_os("KESTRIKE_JUDGES_PHASE_DIR").expect("a directory"));
    // SAFETY: an all-zero `sigaction` is SIG_DFL with no flags and an empty mask.
    let mut action: libc::sigaction = unsafe { std::mem::zeroed() };
    match case.as_str() {
        "ignored" => action.sa_sigaction = libc::SIG_IGN,
        "nocldwait" => action.sa_flags = libc::SA_NOCLDWAIT,
        _ => {}
    }
    // SAFETY: `action` is a valid SIGCHLD disposition, and each helper process runs a single case.
    assert_eq!(
        unsafe { libc::sigaction(libc::SIGCHLD, &action, std::ptr::null_mut()) },
        0
    );
    if case == "fsize" {
        let limit = libc::rlimit {
            rlim_cur: 1 << 20,
            rlim_max: libc::RLIM_INFINITY,
        };
        // SAFETY: `limit` stays valid through the call. An unprivileged process can lower its own
        // soft limit.
        let lowered = unsafe { libc::setrlimit(libc::RLIMIT_FSIZE, &limit) };
        assert_eq!(lowered, 0, "{}", io::Error::last_os_error());
    }
    if case == "xfsz" {
        // SAFETY: `SIG_IGN` is a valid disposition for `SIGXFSZ`.
        unsafe { libc::signal(libc::SIGXFSZ, libc::SIG_IGN) };
    }
    let storm = (case == "interrupted").then(interrupting);
    let gated = "touch ran; sleep 30 & exec sleep 30";
    let released = "cat stand-in.pgid > seen; cut -d ' ' -f 5 /proc/$$/stat > group";
    let words: &[&str] = match case.as_str() {
        "environment" => &["env"],
        "fsize" => &["sh", "-c", "head -c 2097152 /dev/zero"],
        "interrupted" => &[
            "sh",
            "-c",
            "for i in 1 2 3 4 5 6 7 8; do echo x; sleep 0.3; done",
        ],
        "xfsz" => &["sh", "-c", "grep SigIgn /proc/$$/status"],
        "relative" => &["tool"],
        "held" | "held-stop" | "noting" | "gated" => &["sh", "-c", gated],
        "released" => &["sh", "-c", released],
        _ => &["sleep", "30"],
    };
    let argv: Vec<String> = words.iter().map(|word| word.to_string()).collect();
    let (key, value, cwd) = match case.as_str() {
        "relative" => ("PATH", "bin", Path::new("work")),
        _ => ("KESTRIKE_REQUIRE_BODY", "1", dir.as_path()),
    };
    let env = [(key.to_owned(), value.to_owned())];
    let seconds = match case.as_str() {
        "held" | "noting" => 1,
        _ => 60,
    };
    let phase = Phase {
        name: "stand-in",
        argv: &argv,
        cwd,
        env: &env,
        seconds,
    };
    let stop = &HELPER_STOP;
    let context = Context {
        dir: &dir,
        grace: 10,
        stop,
    };
    fn stall() {
        // SAFETY: `sleep` is async-signal-safe, so the forked child may call it.
        unsafe { libc::sleep(30) };
    }
    fn three() {
        thread::sleep(Duration::from_secs(3));
    }
    fn thirty() {
        thread::sleep(Duration::from_secs(30));
    }
    fn half() {
        thread::sleep(Duration::from_millis(500));
    }
    let seams = match case.as_str() {
        "held" | "held-stop" => Seams {
            held: stall,
            ..SEAMS
        },
        "noting" => Seams {
            noting: three,
            ..SEAMS
        },
        "gated" => Seams {
            noting: thirty,
            ..SEAMS
        },
        "released" => Seams {
            noting: half,
            ..SEAMS
        },
        _ => SEAMS,
    };
    let raiser = (case == "held-stop").then(|| {
        thread::spawn(|| {
            thread::sleep(Duration::from_millis(300));
            HELPER_STOP.store(libc::SIGINT, Ordering::SeqCst);
        })
    });
    let began = Instant::now();
    let ran = run_with(&phase, &context, &mut Clock::default(), seams);
    println!("helper: took {} ms", began.elapsed().as_millis());
    if let Some(raiser) = raiser {
        raiser.join().expect("the stop is raised");
    }
    if let Some((halt, storm)) = storm {
        halt.store(true, Ordering::SeqCst);
        let sent = storm.join().expect("the storm thread");
        println!("helper: sent {sent} signals");
    }
    match ran {
        Ok(status) => println!("helper: ran: {status:?}"),
        Err(verdict) => println!("helper: refused: {}", verdict.detail),
    }
}

extern "C" fn noted(_: libc::c_int) {}

static HELPER_STOP: AtomicI32 = AtomicI32::new(0);

fn interrupting() -> (
    Arc<std::sync::atomic::AtomicBool>,
    thread::JoinHandle<usize>,
) {
    // SAFETY: an all-zero `sigaction` is SIG_DFL with no flags and an empty mask.
    let mut action: libc::sigaction = unsafe { std::mem::zeroed() };
    action.sa_sigaction = noted as *const () as libc::sighandler_t;
    let set = unsafe { libc::sigaction(libc::SIGUSR1, &action, std::ptr::null_mut()) };
    assert_eq!(set, 0);
    let halt = Arc::new(std::sync::atomic::AtomicBool::new(false));
    let seen = Arc::clone(&halt);
    let storm = thread::spawn(move || {
        // SAFETY: Any thread may call `getpid` and `gettid` to query its own process and thread IDs.
        let (process, own) = unsafe { (libc::getpid(), libc::gettid()) };
        let (mut sent, began) = (0, Instant::now());
        while !seen.load(Ordering::SeqCst) {
            if began.elapsed() >= Duration::from_secs(1) {
                HELPER_STOP.store(libc::SIGTERM, Ordering::SeqCst);
            }
            for task in std::fs::read_dir("/proc/self/task").expect("the thread list") {
                let tid: libc::pid_t = task
                    .expect("a thread")
                    .file_name()
                    .to_str()
                    .and_then(|name| name.parse().ok())
                    .expect("a thread id");
                // SAFETY: `tgkill` takes integer arguments. If `(process, tid)` identifies no thread,
                // `tgkill` returns -1 and sets `errno` to `ESRCH`.
                if tid != own && unsafe { libc::tgkill(process, tid, libc::SIGUSR1) } == 0 {
                    sent += 1;
                }
            }
            thread::sleep(Duration::from_millis(1));
        }
        sent
    });
    (halt, storm)
}

fn helper_process(case: &str, dir: &Path) -> std::process::Command {
    let mut command = Command::new(std::env::current_exe().expect("the test binary"));
    command
        .args([
            "--exact",
            "phase::tests::helper",
            "--nocapture",
            "--test-threads=1",
        ])
        .env(HELPER, case)
        .env("KESTRIKE_JUDGES_PHASE_DIR", dir)
        .stdin(Stdio::null());
    command
}

#[test]
fn a_judge_whose_children_are_reaped_unseen_runs_no_phase() {
    for case in ["ignored", "nocldwait"] {
        let scratch = fresh();
        let output = helper_process(case, scratch.path())
            .output()
            .expect("the helper");
        let printed = String::from_utf8_lossy(&output.stdout);
        assert!(output.status.success(), "{case}: {printed}");
        assert!(
            printed.contains("helper: refused: SIGCHLD"),
            "{case}: {printed}"
        );
        assert_eq!(entries(&scratch), 0, "{case}");
    }
}

#[test]
fn a_phase_passes_each_of_the_six_variables_and_clears_the_rest() {
    let scratch = fresh();
    let mut helper = helper_process("environment", scratch.path());
    let seeded = |key: &str| match key {
        "PATH" => std::env::var("PATH").expect("the test's own PATH"),
        key => format!("/seeded/{key}"),
    };
    for key in PASSED {
        helper.env(key, seeded(key));
    }
    let output = helper
        .env("RUSTFLAGS", "--cfg sentinel")
        .output()
        .expect("the helper");
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stdout)
    );
    let printed = recorded(&scratch, "out");
    let mut lines: Vec<&str> = printed.lines().collect();
    lines.sort_unstable();
    let mut wanted: Vec<String> = PASSED
        .iter()
        .map(|key| format!("{key}={}", seeded(key)))
        .collect();
    wanted.push("KESTRIKE_REQUIRE_BODY=1".to_owned());
    wanted.sort_unstable();
    assert_eq!(lines, wanted);
}

#[test]
fn a_killed_judge_takes_its_phase_with_it() {
    let scratch = fresh();
    let mut helper = helper_process("parent-death", scratch.path())
        .stdout(Stdio::null())
        .spawn()
        .expect("the helper");
    let until = Instant::now() + Duration::from_secs(20);
    let written = scratch.path().join("stand-in.pgid");
    while !std::fs::read_to_string(&written).is_ok_and(|text| text.ends_with('\n')) {
        assert!(Instant::now() < until, "the helper's phase started");
        thread::sleep(POLL);
    }
    let group = pgid(&scratch);
    assert_eq!(members(group), Some(1));
    helper.kill().expect("the helper is killed");
    helper.wait().expect("the helper is reaped");
    assert!(gone(group), "the phase's child outlived its killed judge");
}

#[test]
fn a_child_event_reads_only_its_terminal_codes() {
    assert_eq!(
        decode(libc::CLD_EXITED, 3).ok(),
        Some(Some(Status::Exited(3)))
    );
    assert_eq!(
        decode(libc::CLD_KILLED, 9).ok(),
        Some(Some(Status::Signaled(9)))
    );
    assert_eq!(
        decode(libc::CLD_DUMPED, 11).ok(),
        Some(Some(Status::Signaled(11)))
    );
    for code in [libc::CLD_TRAPPED, libc::CLD_STOPPED, libc::CLD_CONTINUED] {
        assert_eq!(decode(code, libc::SIGTRAP).ok(), Some(None), "{code}");
    }
    assert!(decode(99, 0).is_err());
}

#[test]
fn a_capture_keeps_one_byte_past_its_limit() {
    let scratch = fresh();
    for (bytes, kept, cut) in [
        (&b"abc"[..], 3, false),
        (b"abcd", 4, false),
        (b"abcdefgh", 5, true),
    ] {
        let path = scratch.path().join(format!("capture-{kept}"));
        let file = File::create_new(&path).expect("a file");
        let (reader, mut writer) = io::pipe().expect("a pipe");
        writer.write_all(bytes).expect("the bytes");
        drop(writer);
        let from = File::from(OwnedFd::from(reader));
        nonblocking(&from).expect("a reader without blocking");
        let (done, events) = mpsc::channel();
        let copied = capture(0, &from, &file, 4, &AtomicBool::new(false), &done);
        assert_eq!(copied, Copied::Ended, "{bytes:?}");
        let seen = events
            .try_iter()
            .any(|event| matches!(event, Event::Cut(0)));
        assert_eq!(seen, cut, "{bytes:?}");
        assert_eq!(std::fs::metadata(&path).expect("the file").len(), kept);
    }
}

#[test]
fn an_owned_child_dropped_early_takes_its_group_and_is_reaped() {
    let child = Command::new("sh")
        .args(["-c", "sleep 30 & exec sleep 30"])
        .process_group(0)
        .spawn()
        .expect("a child");
    let pid = child.id() as libc::pid_t;
    let until = Instant::now() + Duration::from_secs(10);
    while members(pid) != Some(2) {
        assert!(Instant::now() < until, "the group holds two members");
        thread::sleep(POLL);
    }
    drop(owned(child));
    assert!(gone(pid));
    // SAFETY: an all-zero `siginfo_t` is a valid value for `waitid` to fill.
    let mut info: libc::siginfo_t = unsafe { std::mem::zeroed() };
    let flags = libc::WEXITED | libc::WNOHANG;
    // SAFETY: `info` is a live, writable `siginfo_t`.
    let waited = unsafe { libc::waitid(libc::P_PID, pid as libc::id_t, &mut info, flags) };
    let error = io::Error::last_os_error();
    assert_eq!((waited, error.raw_os_error()), (-1, Some(libc::ECHILD)));
}

fn with_seams(script: &str, seconds: u64, seams: Seams) -> (Judged<Status>, Duration, Scratch) {
    let scratch = fresh();
    let (status, took) = with_seams_in(&scratch, script, seconds, seams, 0);
    (status, took, scratch)
}

fn with_seams_in(
    scratch: &Scratch,
    script: &str,
    seconds: u64,
    seams: Seams,
    stop: i32,
) -> (Judged<Status>, Duration) {
    let argv: Vec<String> = ["sh", "-c", script]
        .iter()
        .map(|word| word.to_string())
        .collect();
    let phase = Phase {
        name: "stand-in",
        argv: &argv,
        cwd: scratch.path(),
        env: &[],
        seconds,
    };
    let stop = AtomicI32::new(stop);
    let context = Context {
        dir: scratch.path(),
        grace: 10,
        stop: &stop,
    };
    let began = Instant::now();
    let status = run_with(&phase, &context, &mut Clock::default(), seams);
    (status, began.elapsed())
}

#[test]
fn a_sync_slower_than_the_deadline_keeps_the_childs_own_end() {
    fn slow(file: &File) -> io::Result<()> {
        thread::sleep(Duration::from_millis(1500));
        file.sync_all()
    }
    let (status, took, scratch) = with_seams(
        "echo out; exit 0",
        1,
        Seams {
            stream: slow,
            ..SEAMS
        },
    );
    assert_eq!(status.expect("the phase runs"), Status::Exited(0));
    assert!(took >= Duration::from_millis(1500), "{took:?}");
    assert_eq!(recorded(&scratch, "status"), "exit 0\n");
}

#[test]
fn a_failed_sync_of_a_stream_leaves_no_status() {
    fn failing(_: &File) -> io::Result<()> {
        Err(io::Error::other("a failed sync"))
    }
    let (status, _, scratch) = with_seams(
        "echo out; exit 0",
        60,
        Seams {
            stream: failing,
            ..SEAMS
        },
    );
    let detail = status.expect_err("a refused phase").detail;
    assert!(detail.contains("a failed sync"), "{detail}");
    assert!(!scratch.path().join("stand-in.status").exists());
}

#[test]
fn a_deadline_already_passed_stops_the_group_at_the_first_poll() {
    let scratch = fresh();
    let child = Command::new("sleep")
        .arg("30")
        .process_group(0)
        .spawn()
        .expect("a child");
    let mut owned = owned(child);
    let (done, events) = mpsc::channel();
    let ended = |index: usize| {
        let done = done.clone();
        thread::spawn(move || {
            let _ = done.send(Event::Ended(index, Ok(())));
        })
    };
    let readers = [ended(0), ended(1)];
    let stop = AtomicI32::new(0);
    let context = Context {
        dir: scratch.path(),
        grace: 10,
        stop: &stop,
    };
    let past = Instant::now()
        .checked_sub(Duration::from_secs(5))
        .unwrap_or_else(Instant::now);
    let began = Instant::now();
    let (status, _) = watch(&mut owned, past, &context, "stand-in", &events, &readers)
        .expect("the phase is watched");
    assert_eq!(status, Status::Sent(124));
    assert!(
        began.elapsed() < Duration::from_secs(2),
        "{:?}",
        began.elapsed()
    );
}

#[test]
fn a_stop_or_a_deadline_seen_with_the_childs_end_is_recorded_as_the_stop() {
    for (script, seconds, signal, code) in [
        ("kill -TERM $$", 60, libc::SIGTERM, 143),
        ("exit 0", 60, libc::SIGINT, 130),
        ("exit 0", 0, 0, 124),
    ] {
        let (status, _, scratch) = stand_in(script, seconds, 10, &AtomicI32::new(signal));
        assert_eq!(status, Status::Sent(code), "{script}");
        assert_eq!(recorded(&scratch, "status"), format!("sent {code}\n"));
    }
}

#[test]
fn a_member_left_behind_by_an_ended_child_takes_the_last_sigkill() {
    let (status, took, scratch) = stand_in(
        "sleep 30 >/dev/null 2>&1 & exit 0",
        60,
        10,
        &AtomicI32::new(0),
    );
    assert_eq!(status, Status::Exited(0));
    assert!(took < Duration::from_secs(5), "{took:?}");
    assert_eq!(recorded(&scratch, "status"), "exit 0\n");
    assert!(group_gone(&scratch));
}

#[test]
fn a_stream_held_outside_the_group_ends_the_phase_two_graces_after_its_deadline() {
    let script = "setsid sh -c 'echo $$ > held.pid; exec sleep 30' & exit 0";
    let (status, took, scratch) = stand_in(script, 1, 1, &AtomicI32::new(0));
    let held = std::fs::read_to_string(scratch.path().join("held.pid")).expect("the holder's id");
    let held: libc::pid_t = held.trim().parse().expect("a process id");
    // SAFETY: `kill` takes integer arguments; `held` is the holder this case started.
    unsafe { libc::kill(held, libc::SIGKILL) };
    assert_eq!(status, Status::Sent(124));
    assert!(
        took >= Duration::from_secs(3) && took < Duration::from_secs(8),
        "{took:?}"
    );
    assert_eq!(recorded(&scratch, "status"), "sent 124\n");
}

fn state(pid: libc::pid_t) -> Option<String> {
    let stat = std::fs::read_to_string(format!("/proc/{pid}/stat")).ok()?;
    let (_, fields) = stat.rsplit_once(')')?;
    fields.split_whitespace().next().map(str::to_owned)
}

#[test]
fn an_exited_child_stays_unreaped_until_the_last_signal_to_its_group() {
    let scratch = fresh();
    let argv: Vec<String> = ["sh", "-c", "sleep 30 & exit 0"]
        .iter()
        .map(|word| word.to_string())
        .collect();
    let stop = AtomicI32::new(0);
    thread::scope(|scope| {
        let phase = Phase {
            name: "stand-in",
            argv: &argv,
            cwd: scratch.path(),
            env: &[],
            seconds: 2,
        };
        let context = Context {
            dir: scratch.path(),
            grace: 1,
            stop: &stop,
        };
        let began = Instant::now();
        let ran = scope.spawn(move || run(&phase, &context, &mut Clock::default()));
        let written = scratch.path().join("stand-in.pgid");
        while !std::fs::read_to_string(&written).is_ok_and(|text| text.ends_with('\n')) {
            assert!(
                !ran.is_finished(),
                "the phase returned before it recorded its group id"
            );
            assert!(
                began.elapsed() < Duration::from_secs(10),
                "the group id is recorded"
            );
            thread::sleep(POLL);
        }
        let leader = pgid(&scratch);
        while state(leader).as_deref() != Some("Z") {
            assert!(
                began.elapsed() < Duration::from_millis(1500),
                "the leader exits"
            );
            thread::sleep(POLL);
        }
        while began.elapsed() < Duration::from_millis(1800) {
            assert_eq!(
                state(leader).as_deref(),
                Some("Z"),
                "the leader stays unreaped"
            );
            thread::sleep(POLL);
        }
        assert_eq!(
            ran.join().expect("the phase").expect("the phase runs"),
            Status::Sent(124)
        );
        assert_eq!(state(leader), None, "the leader is reaped");
    });
}

#[test]
fn a_phase_runs_in_its_directory_and_the_clock_spans_the_phases() {
    let scratch = fresh();
    let stop = AtomicI32::new(0);
    let context = Context {
        dir: scratch.path(),
        grace: 10,
        stop: &stop,
    };
    let mut clock = Clock::default();
    let argv = vec!["pwd".to_owned()];
    for name in ["first", "second"] {
        let phase = Phase {
            name,
            argv: &argv,
            cwd: scratch.path(),
            env: &[],
            seconds: 60,
        };
        let before = clock.first;
        let last = clock.last;
        assert_eq!(
            run(&phase, &context, &mut clock).expect("the phase runs"),
            Status::Exited(0)
        );
        if let Some(before) = before {
            assert_eq!(clock.first, Some(before));
        }
        assert!(clock.last > last && clock.last >= clock.first.map(|(at, _)| at));
    }
    let printed = std::fs::read_to_string(scratch.path().join("first.out")).expect("the output");
    let canonical = scratch.path().canonicalize().expect("the directory");
    assert_eq!(printed, format!("{}\n", canonical.display()));
}

fn wait_for_group(scratch: &Scratch, began: Instant) -> libc::pid_t {
    let written = scratch.path().join("stand-in.pgid");
    while !std::fs::read_to_string(&written).is_ok_and(|text| text.ends_with('\n')) {
        assert!(
            began.elapsed() < Duration::from_secs(10),
            "the group id is recorded"
        );
        thread::sleep(POLL);
    }
    pgid(scratch)
}

#[test]
fn a_leader_another_waiter_reaps_leaves_no_member_of_its_group_running() {
    let scratch = fresh();
    let argv: Vec<String> = ["sh", "-c", "sleep 30 & sleep 1; exit 0"]
        .iter()
        .map(|word| word.to_string())
        .collect();
    let stop = AtomicI32::new(0);
    thread::scope(|scope| {
        let phase = Phase {
            name: "stand-in",
            argv: &argv,
            cwd: scratch.path(),
            env: &[],
            seconds: 20,
        };
        let context = Context {
            dir: scratch.path(),
            grace: 10,
            stop: &stop,
        };
        let began = Instant::now();
        let ran = scope.spawn(move || run(&phase, &context, &mut Clock::default()));
        let leader = wait_for_group(&scratch, began);
        let mut status = 0;
        // SAFETY: `status` remains live and writable throughout `waitpid`.
        let reaped = unsafe { libc::waitpid(leader, &mut status, 0) };
        assert_eq!(reaped, leader);
        let detail = ran
            .join()
            .expect("the phase")
            .expect_err("a phase whose leader another waiter reaped")
            .detail;
        assert!(detail.contains("another waiter reaped it"), "{detail}");
        assert!(
            began.elapsed() < Duration::from_secs(10),
            "{:?}",
            began.elapsed()
        );
        assert!(
            gone(leader),
            "a member of the reaped leader's group outlived the phase"
        );
    });
}

#[test]
fn a_stream_copy_that_cannot_start_stops_and_reaps_the_group() {
    fn first(index: usize) -> io::Result<()> {
        thread::sleep(Duration::from_millis(300));
        match index {
            0 => Err(io::Error::other("no thread for stdout")),
            _ => Ok(()),
        }
    }
    fn second(index: usize) -> io::Result<()> {
        thread::sleep(Duration::from_millis(300));
        match index {
            1 => Err(io::Error::other("no thread for stderr")),
            _ => Ok(()),
        }
    }
    type Start = fn(usize) -> io::Result<()>;
    let starts: [(Start, &str); 2] = [(first, "stdout"), (second, "stderr")];
    for (start, why) in starts {
        let seams = Seams { start, ..SEAMS };
        let script = "echo $$ > leader.pid; sleep 30 & exec sleep 30";
        let (status, took, scratch) = with_seams(script, 60, seams);
        let detail = status.expect_err("a refused phase").detail;
        assert!(detail.contains(&format!("no thread for {why}")), "{detail}");
        assert!(took < Duration::from_secs(5), "{took:?}");
        assert!(!scratch.path().join("stand-in.status").exists(), "{why}");
        let leader = std::fs::read_to_string(scratch.path().join("leader.pid")).expect("the id");
        let leader: libc::pid_t = leader.trim().parse().expect("a process id");
        assert!(
            gone(leader),
            "{why}: a member of the group outlived the phase"
        );
        let until = Instant::now() + Duration::from_secs(5);
        while state(leader).is_some() {
            assert!(Instant::now() < until, "{why}: the leader stays unreaped");
            thread::sleep(POLL);
        }
    }
}

#[test]
fn a_status_that_cannot_sync_is_removed() {
    fn second(file: &File) -> io::Result<()> {
        static CALLS: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
        match CALLS.fetch_add(1, Ordering::SeqCst) {
            0 => file.sync_all(),
            _ => Err(io::Error::other("a failed sync of the status")),
        }
    }
    let (status, _, scratch) = with_seams(
        "exit 0",
        60,
        Seams {
            record: second,
            ..SEAMS
        },
    );
    let detail = status.expect_err("a refused phase").detail;
    assert!(detail.contains("a failed sync of the status"), "{detail}");
    assert!(!scratch.path().join("stand-in.status").exists());
    assert!(!scratch.path().join("stand-in.status.partial").exists());
}

fn helper_lines(case: &str, scratch: &Scratch) -> String {
    let output = helper_process(case, scratch.path())
        .output()
        .expect("the helper");
    let printed = String::from_utf8_lossy(&output.stdout).into_owned();
    assert!(output.status.success(), "{case}: {printed}");
    printed
}

fn took_ms(printed: &str) -> u64 {
    printed
        .lines()
        .find_map(|line| line.split_once("helper: took ").map(|(_, rest)| rest))
        .and_then(|line| line.strip_suffix(" ms"))
        .and_then(|ms| ms.parse().ok())
        .expect("the phase's time")
}

#[test]
fn a_slow_record_of_the_group_id_holds_the_program_and_the_deadline_still_stops_it() {
    let scratch = fresh();
    let printed = helper_lines("noting", &scratch);
    assert!(printed.contains("helper: ran: Sent(124)"), "{printed}");
    let took = took_ms(&printed);
    assert!((3000..9000).contains(&took), "{printed}");
    assert!(!scratch.path().join("ran").exists(), "the program ran");
    assert_eq!(recorded(&scratch, "status"), "sent 124\n");
    assert!(group_gone(&scratch));
}

#[test]
fn a_launch_held_before_exec_is_stopped_at_its_deadline_or_stop() {
    for (case, line, code) in [
        ("held", "helper: ran: Sent(124)", 124),
        ("held-stop", "helper: ran: Sent(130)", 130),
    ] {
        let scratch = fresh();
        let printed = helper_lines(case, &scratch);
        assert!(printed.contains(line), "{case}: {printed}");
        assert!(took_ms(&printed) < 6000, "{case}: {printed}");
        assert!(
            !scratch.path().join("ran").exists(),
            "{case}: the program ran"
        );
        assert_eq!(recorded(&scratch, "status"), format!("sent {code}\n"));
        assert!(group_gone(&scratch), "{case}");
    }
}

fn children(parent: u32) -> Vec<libc::pid_t> {
    let mut found = Vec::new();
    for entry in std::fs::read_dir("/proc").expect("the process list") {
        let Ok(entry) = entry else { continue };
        let Some(pid) = entry
            .file_name()
            .to_str()
            .and_then(|name| name.parse().ok())
        else {
            continue;
        };
        let Ok(stat) = std::fs::read_to_string(entry.path().join("stat")) else {
            continue;
        };
        let Some((_, fields)) = stat.rsplit_once(')') else {
            continue;
        };
        let ppid = fields.split_whitespace().nth(1);
        if ppid == Some(parent.to_string().as_str()) {
            found.push(pid);
        }
    }
    found
}

#[test]
fn a_judge_killed_while_its_launch_is_held_starts_no_program() {
    let scratch = fresh();
    let mut helper = helper_process("gated", scratch.path())
        .stdout(Stdio::null())
        .spawn()
        .expect("the helper");
    let until = Instant::now() + Duration::from_secs(20);
    let held = loop {
        if let Some(&pid) = children(helper.id()).first() {
            break pid;
        }
        assert!(Instant::now() < until, "the helper's launch started");
        thread::sleep(POLL);
    };
    thread::sleep(Duration::from_millis(500));
    assert!(!scratch.path().join("ran").exists(), "the program ran");
    helper.kill().expect("the helper is killed");
    helper.wait().expect("the helper is reaped");
    assert!(gone(held), "the held child outlived its killed judge");
    thread::sleep(Duration::from_millis(500));
    assert!(!scratch.path().join("ran").exists(), "the program ran");
}

#[test]
fn a_released_program_reads_its_whole_group_id() {
    let scratch = fresh();
    let printed = helper_lines("released", &scratch);
    assert!(printed.contains("helper: ran: Exited(0)"), "{printed}");
    let group = recorded(&scratch, "pgid");
    let seen = std::fs::read_to_string(scratch.path().join("seen")).expect("the read record");
    let own = std::fs::read_to_string(scratch.path().join("group")).expect("the own group");
    assert_eq!(seen, group);
    assert_eq!(own, group);
}

#[test]
fn a_stream_holder_outside_the_group_changes_no_file_after_the_status() {
    let script = "setsid sh -c 'trap \"\" PIPE; echo $$ > held.pid; sleep 6; \
                  if echo late; then echo wrote > fate; else echo refused > fate; fi; \
                  exec sleep 30' & exit 0";
    let (status, took, scratch) = stand_in(script, 1, 1, &AtomicI32::new(0));
    assert_eq!(status, Status::Sent(124));
    assert!(took < Duration::from_secs(6), "{took:?}");
    let kept = recorded(&scratch, "out");
    let until = Instant::now() + Duration::from_secs(15);
    let fate = loop {
        if let Ok(fate) = std::fs::read_to_string(scratch.path().join("fate")) {
            break fate;
        }
        assert!(Instant::now() < until, "the holder wrote");
        thread::sleep(POLL);
    };
    let held = std::fs::read_to_string(scratch.path().join("held.pid")).expect("the holder's id");
    let held: libc::pid_t = held.trim().parse().expect("a process id");
    // SAFETY: `kill` takes integer arguments; `held` is the holder this case started.
    unsafe { libc::kill(held, libc::SIGKILL) };
    assert_eq!(fate, "refused\n", "the holder's write reached a copy");
    assert_eq!(recorded(&scratch, "out"), kept);
    assert_eq!(recorded(&scratch, "status"), "sent 124\n");
}

#[test]
fn a_spawn_diagnostic_that_cannot_sync_is_refused() {
    fn failing(file: &File) -> io::Result<()> {
        let named = std::fs::read_link(format!("/proc/self/fd/{}", file.as_raw_fd()))?;
        match named.ends_with("stand-in.err") {
            true => Err(io::Error::other("a failed sync of the diagnostic")),
            false => file.sync_all(),
        }
    }
    let scratch = fresh();
    let argv = vec![scratch.path().join("absent").display().to_string()];
    let phase = Phase {
        name: "stand-in",
        argv: &argv,
        cwd: scratch.path(),
        env: &[],
        seconds: 60,
    };
    let stop = AtomicI32::new(0);
    let context = Context {
        dir: scratch.path(),
        grace: 10,
        stop: &stop,
    };
    let seams = Seams {
        record: failing,
        ..SEAMS
    };
    let detail = run_with(&phase, &context, &mut Clock::default(), seams)
        .expect_err("a refused phase")
        .detail;
    assert!(
        detail.contains("a failed sync of the diagnostic"),
        "{detail}"
    );
    assert!(!scratch.path().join("stand-in.status").exists());
}

#[test]
fn the_deadline_starts_at_the_spawn_after_the_files_are_created() {
    fn slow() {
        thread::sleep(Duration::from_millis(1500));
    }
    let (status, took, scratch) = with_seams(
        "exit 0",
        1,
        Seams {
            opened: slow,
            ..SEAMS
        },
    );
    assert_eq!(status.expect("the phase runs"), Status::Exited(0));
    assert!(took >= Duration::from_millis(1500), "{took:?}");
    assert_eq!(recorded(&scratch, "status"), "exit 0\n");
}

#[test]
fn a_stop_keeps_its_code_when_the_child_outlives_its_sigkill() {
    let concluded = |sent, end, fault: Option<&str>| {
        concluded(sent, end, fault.map(str::to_owned), 7).map_err(|verdict| verdict.detail)
    };
    assert_eq!(
        concluded(Some(Ok(Status::Sent(124))), None, None),
        Ok(Status::Sent(124))
    );
    assert_eq!(
        concluded(Some(Ok(Status::Sent(130))), None, None),
        Ok(Status::Sent(130))
    );
    assert_eq!(
        concluded(Some(Ok(Status::Sent(143))), Some(Status::Exited(0)), None),
        Ok(Status::Sent(143))
    );
    assert_eq!(
        concluded(None, Some(Status::Exited(3)), None),
        Ok(Status::Exited(3))
    );
    assert_eq!(
        concluded(None, None, None),
        Err("process 7 outlived its SIGKILL".to_owned())
    );
    assert_eq!(
        concluded(
            Some(Ok(Status::Sent(124))),
            Some(Status::Exited(0)),
            Some("syncing x.out: no")
        ),
        Err("syncing x.out: no".to_owned())
    );
    assert_eq!(
        concluded(Some(Err("the stream x.out".to_owned())), None, None),
        Err("the stream x.out".to_owned())
    );
    assert_eq!(
        concluded(
            Some(Err("syncing x.out: no".to_owned())),
            Some(Status::Exited(0)),
            Some("syncing x.err: no")
        ),
        Err("syncing x.out: no".to_owned())
    );
}

fn ended_streams() -> (mpsc::Receiver<Event>, [thread::JoinHandle<()>; 2]) {
    let (done, events) = mpsc::channel();
    let ended = |index: usize| {
        let done = done.clone();
        thread::spawn(move || {
            let _ = done.send(Event::Ended(index, Ok(())));
        })
    };
    let readers = [ended(0), ended(1)];
    while !readers.iter().all(thread::JoinHandle::is_finished) {
        thread::sleep(POLL);
    }
    (events, readers)
}

#[test]
fn a_stop_or_deadline_at_the_first_look_at_an_ended_child_is_recorded_as_the_stop() {
    let scratch = fresh();
    for (signal, ahead, code) in [(libc::SIGINT, 60, 130), (0, 0, 124)] {
        let child = Command::new("true")
            .process_group(0)
            .spawn()
            .expect("a child");
        let pid = child.id() as libc::pid_t;
        let mut owned = owned(child);
        let until = Instant::now() + Duration::from_secs(5);
        while !zombie(pid) {
            assert!(Instant::now() < until, "the child exits");
            thread::sleep(POLL);
        }
        let (events, readers) = ended_streams();
        let stop = AtomicI32::new(signal);
        let context = Context {
            dir: scratch.path(),
            grace: 10,
            stop: &stop,
        };
        let deadline = Instant::now() + Duration::from_secs(ahead);
        let (status, _) = watch(
            &mut owned, deadline, &context, "stand-in", &events, &readers,
        )
        .expect("the phase is watched");
        assert_eq!(status, Status::Sent(code));
    }
}

fn zombie(pid: libc::pid_t) -> bool {
    state(pid).as_deref() == Some("Z")
}

#[test]
fn a_traced_childs_stop_is_no_end() {
    let mut command = Command::new("sh");
    command
        .args(["-c", "exec sleep 30"])
        .process_group(0)
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    // SAFETY: the hook runs in the forked child ahead of `exec` and makes only the system call
    // `ptrace`, which allocates nothing.
    unsafe {
        command.pre_exec(|| {
            let null = std::ptr::null_mut::<libc::c_void>();
            if libc::ptrace(libc::PTRACE_TRACEME, 0, null, null) != 0 {
                return Err(io::Error::last_os_error());
            }
            Ok(())
        });
    }
    let child = command.spawn().expect("a traced child");
    let pid = child.id() as libc::pid_t;
    let mut owned = owned(child);
    let until = Instant::now() + Duration::from_secs(5);
    while state(pid).as_deref() != Some("t") {
        assert!(Instant::now() < until, "the child stops at its exec");
        thread::sleep(POLL);
    }
    let (events, readers) = ended_streams();
    let stop = AtomicI32::new(0);
    let scratch = fresh();
    let context = Context {
        dir: scratch.path(),
        grace: 1,
        stop: &stop,
    };
    let deadline = Instant::now() + Duration::from_secs(1);
    let (status, _) = watch(
        &mut owned, deadline, &context, "stand-in", &events, &readers,
    )
    .expect("the phase is watched");
    assert_eq!(status, Status::Sent(124));
    assert_eq!(state(pid), None, "the traced child is reaped");
}

#[test]
fn the_reader_takes_a_stream_file_up_to_the_limit_and_refuses_one_byte_more() {
    for (stream, redirect) in [("out", ""), ("err", " >&2")] {
        for size in [READ_LIMIT - 1, READ_LIMIT] {
            let script = format!("head -c {size} /dev/zero{redirect}");
            let (status, _, scratch) = stand_in(&script, 60, 10, &AtomicI32::new(0));
            assert_eq!(status, Status::Exited(0), "{stream} {size}");
            let path = scratch.path().join(format!("stand-in.{stream}"));
            let kept = crate::ledger::read(&path).expect("a stream file within the limit");
            assert_eq!(kept.len() as u64, size, "{stream}");
        }
        let script = format!("head -c {} /dev/zero{redirect}", READ_LIMIT + 1);
        let (status, _, scratch) = stand_in(&script, 60, 10, &AtomicI32::new(0));
        assert_eq!(
            status,
            Status::Cut(Stream::at(usize::from(stream == "err")))
        );
        let path = scratch.path().join(format!("stand-in.{stream}"));
        let detail = crate::ledger::read(&path)
            .expect_err("a stream file over the limit")
            .detail;
        assert!(detail.contains("holds more than"), "{stream}: {detail}");
    }
}

#[test]
fn a_sync_failure_while_the_child_runs_stops_the_phase_and_is_refused() {
    fn failing(_: &File) -> io::Result<()> {
        Err(io::Error::other("a failed sync"))
    }
    let seams = Seams {
        stream: failing,
        ..SEAMS
    };
    let (status, took, scratch) = with_seams("exec >&-; exec sleep 30", 5, seams);
    let detail = status.expect_err("a refused phase").detail;
    assert!(
        detail.contains("syncing stand-in.out: a failed sync"),
        "{detail}"
    );
    assert!(took < Duration::from_secs(5), "{took:?}");
    assert!(!scratch.path().join("stand-in.status").exists());
    assert!(group_gone(&scratch));
}

#[test]
fn a_stop_pending_before_the_spawn_records_the_stop_and_starts_nothing() {
    for (signal, code) in [(libc::SIGINT, 130), (libc::SIGTERM, 143)] {
        let (status, _, scratch) = stand_in("touch ran", 60, 10, &AtomicI32::new(signal));
        assert_eq!(status, Status::Sent(code));
        assert_eq!(recorded(&scratch, "status"), format!("sent {code}\n"));
        assert_eq!(entries(&scratch), 1, "{code}");
    }
}

static RAISED: AtomicI32 = AtomicI32::new(0);

#[test]
fn a_stop_raised_while_the_files_are_created_starts_nothing() {
    fn raise() {
        RAISED.store(libc::SIGINT, Ordering::SeqCst);
    }
    let scratch = fresh();
    let argv: Vec<String> = ["sh", "-c", "touch ran"]
        .iter()
        .map(|word| word.to_string())
        .collect();
    let phase = Phase {
        name: "stand-in",
        argv: &argv,
        cwd: scratch.path(),
        env: &[],
        seconds: 60,
    };
    let context = Context {
        dir: scratch.path(),
        grace: 10,
        stop: &RAISED,
    };
    let seams = Seams {
        opened: raise,
        ..SEAMS
    };
    let status = run_with(&phase, &context, &mut Clock::default(), seams);
    assert_eq!(status.expect("the phase is recorded"), Status::Sent(130));
    assert_eq!(recorded(&scratch, "status"), "sent 130\n");
    assert_eq!(recorded(&scratch, "pgid"), "", "no program started");
}

#[test]
fn a_copy_error_that_reaches_the_settling_phase_is_refused() {
    let finished = || {
        let handles = [thread::spawn(|| ()), thread::spawn(|| ())];
        while !handles.iter().all(thread::JoinHandle::is_finished) {
            thread::sleep(POLL);
        }
        handles
    };
    let (done, events) = mpsc::channel();
    done.send(Event::Ended(0, Err(io::Error::other("a cut copy"))))
        .expect("an event");
    done.send(Event::Noted(Ok(()))).expect("an event");
    let detail = settled(&events, Streams::default(), &finished(), 1, "stand-in")
        .expect_err("a refused phase")
        .detail;
    assert!(
        detail.contains("the stream stand-in.out: a cut copy"),
        "{detail}"
    );
    let (done, events) = mpsc::channel();
    done.send(Event::Ended(1, Err(io::Error::other("a late cut"))))
        .expect("an event");
    let noted = Streams {
        noted: Some(Ok(())),
        ..Streams::default()
    };
    let detail = settled(&events, noted, &finished(), 1, "stand-in")
        .expect_err("a refused phase")
        .detail;
    assert!(
        detail.contains("the stream stand-in.err: a late cut"),
        "{detail}"
    );
    let (done, events) = mpsc::channel();
    done.send(Event::Synced(0, Ok(()))).expect("an event");
    let detail = settled(&events, Streams::default(), &finished(), 1, "stand-in")
        .expect_err("a refused phase")
        .detail;
    assert!(
        detail.contains("the copy of stand-in.err ended unsynced"),
        "{detail}"
    );
}

#[test]
fn a_leader_another_waiter_reaps_after_its_exit_was_seen_is_refused() {
    let scratch = fresh();
    let argv: Vec<String> = ["sh", "-c", "sleep 30 & exit 0"]
        .iter()
        .map(|word| word.to_string())
        .collect();
    let stop = AtomicI32::new(0);
    thread::scope(|scope| {
        let phase = Phase {
            name: "stand-in",
            argv: &argv,
            cwd: scratch.path(),
            env: &[],
            seconds: 2,
        };
        let context = Context {
            dir: scratch.path(),
            grace: 1,
            stop: &stop,
        };
        let began = Instant::now();
        let ran = scope.spawn(move || run(&phase, &context, &mut Clock::default()));
        let leader = wait_for_group(&scratch, began);
        while !zombie(leader) {
            assert!(began.elapsed() < Duration::from_secs(2), "the leader exits");
            thread::sleep(POLL);
        }
        thread::sleep(Duration::from_millis(300));
        let mut status = 0;
        // SAFETY: `status` remains live and writable throughout `waitpid`.
        let reaped = unsafe { libc::waitpid(leader, &mut status, 0) };
        assert_eq!(reaped, leader);
        let detail = ran
            .join()
            .expect("the phase")
            .expect_err("a phase whose leader another waiter reaped")
            .detail;
        assert!(detail.contains("another waiter reaped it"), "{detail}");
        assert!(gone(leader));
    });
}

#[test]
fn a_handled_signal_on_the_runners_threads_leaves_the_copies_whole() {
    let scratch = fresh();
    let output = helper_process("interrupted", scratch.path())
        .output()
        .expect("the helper");
    let printed = String::from_utf8_lossy(&output.stdout);
    assert!(printed.contains("helper: ran: Sent(143)"), "{printed}");
    let out = std::fs::read_to_string(scratch.path().join("stand-in.out")).expect("the stream");
    assert!(
        !out.is_empty() && out.lines().all(|line| line == "x"),
        "{out:?}"
    );
}

#[test]
fn a_program_starts_with_sigxfsz_at_its_default_where_the_judge_ignores_it() {
    let scratch = fresh();
    let output = helper_process("xfsz", scratch.path())
        .output()
        .expect("the helper");
    let printed = String::from_utf8_lossy(&output.stdout);
    assert!(printed.contains("helper: ran: Exited(0)"), "{printed}");
    let out = std::fs::read_to_string(scratch.path().join("stand-in.out")).expect("the stream");
    let mask = out
        .strip_prefix("SigIgn:")
        .and_then(|mask| u64::from_str_radix(mask.trim(), 16).ok())
        .expect("the ignored signals");
    assert_eq!(mask & 1 << (libc::SIGXFSZ - 1), 0, "{out}");
}

#[test]
fn a_file_size_limit_below_a_stream_file_is_refused_before_any_file() {
    let scratch = fresh();
    let output = helper_process("fsize", scratch.path())
        .output()
        .expect("the helper");
    let printed = String::from_utf8_lossy(&output.stdout);
    assert!(
        printed.contains("helper: refused: the judge's file-size limit of 1048576 bytes"),
        "{:?}: {printed}",
        output.status
    );
    assert_eq!(entries(&scratch), 0);
}

#[test]
fn an_existing_status_is_refused_before_any_file_or_program() {
    let scratch = fresh();
    std::fs::write(scratch.path().join("stand-in.status"), "exit 0\n").expect("a status");
    let (status, _) = with_seams_in(&scratch, "touch ran", 60, SEAMS, 0);
    let detail = status.expect_err("a refused phase").detail;
    assert!(
        detail.ends_with("stand-in.status already exists"),
        "{detail}"
    );
    assert!(!scratch.path().join("ran").exists());
    assert_eq!(entries(&scratch), 1);
}

#[test]
fn a_status_appears_only_once_its_text_is_synced() {
    fn unseen(file: &File) -> io::Result<()> {
        let named = std::fs::read_link(format!("/proc/self/fd/{}", file.as_raw_fd()))?;
        if named.to_string_lossy().ends_with("stand-in.status") {
            return Err(io::Error::other("the status is named before its sync"));
        }
        file.sync_all()
    }
    let (status, _, scratch) = with_seams(
        "exit 0",
        60,
        Seams {
            record: unseen,
            ..SEAMS
        },
    );
    assert_eq!(status.expect("the phase runs"), Status::Exited(0));
    assert_eq!(recorded(&scratch, "status"), "exit 0\n");
    assert!(!scratch.path().join("stand-in.status.partial").exists());
    let detail = write(&scratch.path().join("stand-in.status"), "exit 1\n")
        .expect_err("a second status")
        .detail;
    assert!(detail.contains("File exists"), "{detail}");
    assert_eq!(recorded(&scratch, "status"), "exit 0\n");
    assert!(!scratch.path().join("stand-in.status.partial").exists());
}

fn old_kernel(pin: &OwnedFd, signal: libc::c_int, flags: libc::c_uint) -> io::Result<()> {
    if signal == 0 && flags & libc::PIDFD_SIGNAL_PROCESS_GROUP != 0 {
        return Err(io::Error::from_raw_os_error(libc::EINVAL));
    }
    signalled(pin, signal, flags)
}

#[test]
fn a_kernel_that_cannot_signal_a_group_through_a_descriptor_runs_no_phase() {
    let (status, _, scratch) = with_seams(
        "touch ran",
        60,
        Seams {
            signal: old_kernel,
            ..SEAMS
        },
    );
    let detail = status.expect_err("a refused phase").detail;
    assert!(detail.contains("which takes Linux 6.9"), "{detail}");
    assert!(!scratch.path().join("ran").exists());
    assert_eq!(entries(&scratch), 0);
}

fn refusing_sigterm(pin: &OwnedFd, signal: libc::c_int, flags: libc::c_uint) -> io::Result<()> {
    if signal == libc::SIGTERM {
        return Err(io::Error::from_raw_os_error(libc::EPERM));
    }
    signalled(pin, signal, flags)
}

#[test]
fn a_group_signal_the_kernel_refuses_refuses_the_phase() {
    let (status, took, scratch) = with_seams(
        "sleep 30",
        1,
        Seams {
            signal: refusing_sigterm,
            ..SEAMS
        },
    );
    let detail = status.expect_err("a refused phase").detail;
    assert!(
        detail.contains(&format!("sending signal {}", libc::SIGTERM)),
        "{detail}"
    );
    assert!(took < Duration::from_secs(6), "{took:?}");
    assert!(!scratch.path().join("stand-in.status").exists());
    assert!(group_gone(&scratch));
}

#[test]
fn a_late_sync_failure_of_an_ended_stream_refuses_a_stopped_phase() {
    fn late(_: &File) -> io::Result<()> {
        thread::sleep(Duration::from_millis(2500));
        Err(io::Error::other("a late failed sync"))
    }
    let (status, _, scratch) = with_seams(
        "exec >/dev/null 2>&1; sleep 30",
        1,
        Seams {
            stream: late,
            ..SEAMS
        },
    );
    let detail = status.expect_err("a refused phase").detail;
    assert!(detail.contains("a late failed sync"), "{detail}");
    assert!(!scratch.path().join("stand-in.status").exists());
}

#[test]
fn a_descriptor_the_judge_holds_without_cloexec_stays_out_of_the_phase() {
    let scratch = fresh();
    let held = scratch.path().join("held");
    std::fs::write(&held, "x").expect("a file");
    let named = CString::new(held.as_os_str().as_bytes()).expect("a path");
    // SAFETY: `named` is a NUL-terminated path that lives through the call.
    let fd = unsafe { libc::open(named.as_ptr(), libc::O_RDONLY) };
    assert!(fd > 2, "{}", io::Error::last_os_error());
    // SAFETY: `open` returned a new descriptor, and this `OwnedFd` is its only owner.
    let kept = unsafe { OwnedFd::from_raw_fd(fd) };
    let script = format!(
        "if [ \"$(readlink /proc/$$/fd/{fd})\" = '{}' ]; then echo leaked; else echo closed; fi",
        held.display()
    );
    let (leaked, _, _) = stand_in(
        &format!("readlink /proc/{}/fd/{fd}", std::process::id()),
        60,
        10,
        &AtomicI32::new(0),
    );
    assert_eq!(leaked, Status::Exited(0), "the judge holds the descriptor");
    let (status, _, ran) = stand_in(&script, 60, 10, &AtomicI32::new(0));
    drop(kept);
    assert_eq!(status, Status::Exited(0));
    assert_eq!(recorded(&ran, "out"), "closed\n");
}

#[test]
fn a_program_with_no_interpreter_line_is_unstarted_and_runs_no_shell() {
    let scratch = fresh();
    program(scratch.path(), "plain", "touch ran\n");
    let argv = vec!["./plain".to_owned()];
    let phase = Phase {
        name: "stand-in",
        argv: &argv,
        cwd: scratch.path(),
        env: &[],
        seconds: 60,
    };
    let stop = AtomicI32::new(0);
    let context = Context {
        dir: scratch.path(),
        grace: 10,
        stop: &stop,
    };
    let status = run(&phase, &context, &mut Clock::default()).expect("the phase runs");
    assert_eq!(status, Status::Unstarted);
    assert!(!scratch.path().join("ran").exists());
    let err = recorded(&scratch, "err");
    assert!(err.starts_with("./plain: Exec format error"), "{err}");
}

const LEAVER: &str = "KESTRIKE_JUDGES_PHASE_LEAVER";

#[test]
fn leaver() {
    if std::env::var_os(LEAVER).is_none() {
        return;
    }
    let mut other = Command::new("sleep")
        .arg("60")
        .process_group(0)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .expect("a process of another group");
    let group = other.id() as libc::pid_t;
    unsafe {
        assert_eq!(libc::setpgid(0, group), 0);
        libc::signal(libc::SIGTERM, libc::SIG_IGN);
    }
    println!("other {group}");
    let _ = other.wait();
}

#[test]
fn a_leader_that_leaves_its_group_takes_the_sigkill_itself() {
    let scratch = fresh();
    let exe = std::env::current_exe().expect("the test binary");
    let argv: Vec<String> = [
        exe.to_str().expect("a UTF-8 path"),
        "--exact",
        "phase::tests::leaver",
        "--nocapture",
        "--test-threads=1",
    ]
    .iter()
    .map(|word| word.to_string())
    .collect();
    let env = [(LEAVER.to_owned(), "1".to_owned())];
    let phase = Phase {
        name: "stand-in",
        argv: &argv,
        cwd: scratch.path(),
        env: &env,
        seconds: 2,
    };
    let stop = AtomicI32::new(0);
    let context = Context {
        dir: scratch.path(),
        grace: 1,
        stop: &stop,
    };
    let status = run(&phase, &context, &mut Clock::default()).expect("the phase runs");
    let leader = pgid(&scratch);
    let out = recorded(&scratch, "out");
    let other: libc::pid_t = out
        .lines()
        .find_map(|line| line.rsplit_once("other ").map(|(_, group)| group.trim()))
        .and_then(|group| group.parse().ok())
        .unwrap_or_else(|| panic!("the other group: {out} {}", recorded(&scratch, "err")));
    // SAFETY: the other group's sleep outlives this case by tens of seconds, so its group id
    // names it here.
    unsafe { libc::kill(-other, libc::SIGKILL) };
    assert_eq!(status, Status::Sent(124));
    assert_eq!(state(leader), None, "the leader is reaped");
}

#[test]
fn a_stale_stream_file_is_refused_before_a_pending_stop_is_recorded() {
    for suffix in ["out", "err", "pgid", "status.partial"] {
        let scratch = fresh();
        std::fs::write(scratch.path().join(format!("stand-in.{suffix}")), "").expect("a file");
        let (status, _) = with_seams_in(&scratch, "touch ran", 60, SEAMS, libc::SIGINT);
        let detail = status.expect_err("a refused phase").detail;
        assert!(
            detail.ends_with(&format!("stand-in.{suffix} already exists")),
            "{detail}"
        );
        assert!(!scratch.path().join("stand-in.status").exists());
        assert_eq!(entries(&scratch), 1);
    }
}

#[test]
fn a_pending_stop_is_recorded_on_a_kernel_that_cannot_signal_a_group() {
    let scratch = fresh();
    let seams = Seams {
        signal: old_kernel,
        ..SEAMS
    };
    let (status, _) = with_seams_in(&scratch, "touch ran", 60, seams, libc::SIGINT);
    assert_eq!(status.expect("the stop"), Status::Sent(130));
    assert_eq!(recorded(&scratch, "status"), "sent 130\n");
    assert!(!scratch.path().join("ran").exists());
}

fn refusing_group_sigkill(
    pin: &OwnedFd,
    signal: libc::c_int,
    flags: libc::c_uint,
) -> io::Result<()> {
    if signal == libc::SIGKILL && flags & libc::PIDFD_SIGNAL_PROCESS_GROUP != 0 {
        return Err(io::Error::from_raw_os_error(libc::EPERM));
    }
    signalled(pin, signal, flags)
}

#[test]
fn a_last_group_sigkill_the_kernel_refuses_refuses_an_ended_phase() {
    let (status, _, scratch) = with_seams(
        "echo out; exit 0",
        60,
        Seams {
            signal: refusing_group_sigkill,
            ..SEAMS
        },
    );
    let detail = status.expect_err("a refused phase").detail;
    assert!(
        detail.contains(&format!("sending signal {}", libc::SIGKILL)),
        "{detail}"
    );
    assert!(!scratch.path().join("stand-in.status").exists());
}

fn program(dir: &Path, name: &str, text: &str) {
    std::fs::create_dir_all(dir).expect("a directory");
    let path = dir.join(name);
    let mut writer = Command::new("sh")
        .args(["-c", "cat > \"$1\" && chmod 755 \"$1\"", "sh"])
        .arg(&path)
        .stdin(Stdio::piped())
        .spawn()
        .expect("a writer");
    writer
        .stdin
        .take()
        .expect("the writer's input")
        .write_all(text.as_bytes())
        .expect("the program's text");
    assert!(writer.wait().expect("the writer").success());
}

fn named_run(scratch: &Scratch, cwd: &Path, program: &str, path: &str) -> Status {
    let argv = vec![program.to_owned()];
    let env = [("PATH".to_owned(), path.to_owned())];
    let phase = Phase {
        name: "stand-in",
        argv: &argv,
        cwd,
        env: &env,
        seconds: 60,
    };
    let stop = AtomicI32::new(0);
    let context = Context {
        dir: scratch.path(),
        grace: 10,
        stop: &stop,
    };
    run(&phase, &context, &mut Clock::default()).expect("the phase runs")
}

#[test]
fn a_program_is_looked_up_in_each_directory_of_path_as_execvp_does() {
    let scratch = fresh();
    let (first, second) = (scratch.path().join("first"), scratch.path().join("second"));
    program(&first, "tool", "#!/nonexistent/interpreter\necho first\n");
    program(&second, "tool", "#!/bin/sh\necho second\n");
    let path = format!("{}:{}", first.display(), second.display());
    let status = named_run(&scratch, scratch.path(), "tool", &path);
    assert_eq!(status, Status::Exited(0));
    assert_eq!(recorded(&scratch, "out"), "second\n");
}

#[test]
fn a_relative_path_entry_under_a_relative_phase_directory_is_found_once() {
    let scratch = fresh();
    program(
        &scratch.path().join("work/bin"),
        "tool",
        "#!/bin/sh\necho found\n",
    );
    let output = helper_process("relative", scratch.path())
        .current_dir(scratch.path())
        .output()
        .expect("the helper");
    let printed = String::from_utf8_lossy(&output.stdout);
    assert!(printed.contains("helper: ran: Exited(0)"), "{printed}");
    assert_eq!(recorded(&scratch, "out"), "found\n");
}

#[test]
fn a_named_path_below_a_file_reports_the_kernels_error() {
    let scratch = fresh();
    std::fs::write(scratch.path().join("file"), "").expect("a file");
    let status = named_run(&scratch, scratch.path(), "./file/tool", "/usr/bin:/bin");
    assert_eq!(status, Status::Unstarted);
    let err = recorded(&scratch, "err");
    assert!(err.starts_with("./file/tool: Not a directory"), "{err}");
}
