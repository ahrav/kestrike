use std::path::PathBuf;
use std::sync::Arc;

use super::*;

pub struct Scratch(PathBuf);

impl Scratch {
    pub fn path(&self) -> &Path {
        &self.0
    }
}

impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

pub fn fresh() -> Scratch {
    use std::os::unix::fs::DirBuilderExt;
    static TAKEN: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);
    let base = std::env::var_os("TMPDIR").map_or_else(|| PathBuf::from("/tmp"), PathBuf::from);
    let taken = TAKEN.fetch_add(1, Ordering::SeqCst);
    let nanos = SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap_or_default()
        .subsec_nanos();
    let dir = base.join(format!(
        "kestrike-judges-case.{}.{taken}.{nanos:x}",
        std::process::id()
    ));
    std::fs::DirBuilder::new()
        .mode(0o700)
        .create(&dir)
        .expect("a fresh scratch directory");
    Scratch(dir)
}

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

fn group_gone(scratch: &Scratch) -> bool {
    let text = std::fs::read_to_string(scratch.path().join("stand-in.pgid")).expect("the group id");
    let group: libc::pid_t = text.trim().parse().expect("a group id");
    let until = Instant::now() + Duration::from_secs(2);
    loop {
        // SAFETY: Signal 0 makes `kill(-group, 0)` a read-only probe. `ESRCH` means the group is empty.
        let sent = unsafe { libc::kill(-group, 0) };
        if sent == -1 && io::Error::last_os_error().raw_os_error() == Some(libc::ESRCH) {
            return true;
        }
        if Instant::now() >= until {
            return false;
        }
        thread::sleep(POLL);
    }
}

fn recorded(scratch: &Scratch, suffix: &str) -> String {
    std::fs::read_to_string(scratch.path().join(format!("stand-in.{suffix}")))
        .expect("a recorded file")
}

#[test]
fn a_stand_in_that_outlives_its_deadline_is_stopped_at_it() {
    let (status, took, scratch) = stand_in("sleep 30", 1, 10, &AtomicI32::new(0));
    assert_eq!(status, Status::Sent(124));
    assert!(
        took >= Duration::from_secs(1) && took < Duration::from_millis(2500),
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
        3,
        &AtomicI32::new(0),
    );
    assert_eq!(status, Status::Sent(124));
    assert!(
        took >= Duration::from_secs(4) && took < Duration::from_millis(6500),
        "{took:?}"
    );
    assert!(group_gone(&scratch));
}

#[test]
fn a_grandchild_holding_the_streams_holds_the_phase_to_its_deadline() {
    let (status, took, scratch) = stand_in("sleep 30 & exit 0", 1, 10, &AtomicI32::new(0));
    assert_eq!(status, Status::Sent(124));
    assert!(
        took >= Duration::from_secs(1) && took < Duration::from_millis(2500),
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
