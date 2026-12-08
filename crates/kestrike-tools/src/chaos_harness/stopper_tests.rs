use std::ffi::OsString;
use std::fs;
use std::os::unix::fs::PermissionsExt as _;
use std::path::PathBuf;
use std::time::{Duration, Instant};

use super::*;
use crate::chaos_harness::tests::wait_gone;
use crate::fixtures::tests::script;
use crate::paths::tests::Scratch;

struct Bench(Scratch);

impl Bench {
    fn new(body: &str) -> Self {
        let bench = Self(Scratch::new("chaos-harness-stopper"));
        script(&bench.path("campaign"), &format!("#!/bin/sh\n{body}\n"));
        bench
    }

    fn path(&self, name: &str) -> PathBuf {
        self.0.0.join(name)
    }

    fn file(&self, name: &str) -> String {
        fs::read_to_string(self.path(name)).unwrap_or_default()
    }

    fn run(&self, stopper: &mut Stopper<'_>, name: &str) -> Result<Option<i32>, Fault> {
        let argv = [self.path("campaign").into_os_string(), OsString::from(name)];
        let environ = vec![(OsString::from("KEPT"), OsString::from("kept"))];
        let out = self.path(&format!("{name}.out"));
        let err = self.path(&format!("{name}.err"));
        stopper.run(&argv, &environ, &self.0.0, &out, &err)
    }

    fn ready(&self) -> bool {
        let cutoff = Instant::now() + Duration::from_secs(30);
        while !self.path("ready").exists() && Instant::now() < cutoff {
            std::thread::sleep(Duration::from_millis(10));
        }
        self.path("ready").exists()
    }
}

fn seconds(seconds: u64) -> Integer {
    Integer::from(seconds)
}

/// The command records each SIGTERM it gets in `terms`, and a member of its group records each one
/// it gets in `group-terms`. Both run until SIGKILL. The command writes `ready` once both traps
/// stand.
const SLEEPER: &str = r#"trap 'echo term >> "$PWD/terms"' TERM
(trap 'echo term >> "$PWD/group-terms"' TERM; : > "$PWD/member"
 while :; do /usr/bin/sleep 0.05; done) &
echo "$!" > "$PWD/sleeper"
while [ ! -f "$PWD/member" ]; do /usr/bin/sleep 0.02; done
: > "$PWD/ready"
while :; do /usr/bin/sleep 0.05; done"#;

#[test]
fn a_command_runs_in_its_own_session_with_the_given_variables_and_its_output_in_new_files() {
    let bench = Bench::new(
        r#"echo "$1 ${KEPT-unset} ${HOME-unset} $PWD"; echo warned >&2
/usr/bin/readlink /proc/$$/fd/0; /usr/bin/cut -d' ' -f5,6 /proc/$$/stat; echo "$$"; exit 7"#,
    );
    let interrupt = Interrupt::new();
    let mut stopper = Stopper::new(&interrupt, &seconds(3600));
    assert_eq!(bench.run(&mut stopper, "listing"), Ok(Some(7)));
    let out = bench.file("listing.out");
    let lines: Vec<&str> = out.lines().collect();
    let here = fs::canonicalize(&bench.0.0).expect("the scratch directory");
    assert_eq!(lines[0], format!("listing kept unset {}", here.display()));
    assert_eq!(lines[1], "/dev/null");
    assert_eq!(
        lines[2],
        format!("{0} {0}", lines[3]),
        "the command leads its group and session"
    );
    assert_eq!(bench.file("listing.err"), "warned\n");
    for name in ["listing.out", "listing.err"] {
        let mode = fs::metadata(bench.path(name)).expect("the capture file");
        assert_eq!(
            mode.permissions().mode() & 0o177,
            0,
            "{name} is made with mode 0600"
        );
    }
    assert!(!stopper.stopped() && stopper.reason().is_none());
}

#[test]
fn a_signal_that_ends_a_command_is_its_negative_exit() {
    let bench = Bench::new("kill -KILL $$");
    let interrupt = Interrupt::new();
    let mut stopper = Stopper::new(&interrupt, &seconds(3600));
    assert_eq!(bench.run(&mut stopper, "sweep"), Ok(Some(-9)));
}

#[test]
fn a_capture_file_that_stands_and_a_program_that_cannot_start_are_refused_by_the_commands_word() {
    let bench = Bench::new(r#"echo ran > "$PWD/ran""#);
    let interrupt = Interrupt::new();
    let mut stopper = Stopper::new(&interrupt, &seconds(3600));
    fs::write(bench.path("sweep.out"), b"earlier").expect("an earlier capture file");
    let refused = bench
        .run(&mut stopper, "sweep")
        .expect_err("the capture file stands");
    assert!(
        refused.to_string().starts_with("cannot start sweep: "),
        "{refused}"
    );
    assert_eq!(bench.file("sweep.out"), "earlier");
    assert!(
        !bench.path("sweep.err").exists(),
        "the second capture file is made behind the first"
    );
    assert_eq!(
        bench.file("ran"),
        "",
        "the command started beside a standing capture file"
    );
    let program = bench.path("campaign");
    fs::remove_file(&program).expect("the stand-in");
    let refused = bench.run(&mut stopper, "confirm").expect_err("no program");
    assert_eq!(
        refused.to_string(),
        format!(
            "cannot start confirm: [Errno 2] No such file or directory: '{}'",
            program.display()
        )
    );
    let (out, err) = (bench.path("none.out"), bench.path("none.err"));
    let mut stopper = Stopper::new(&interrupt, &seconds(3600));
    let refused = stopper.run(&[], &Vec::new(), &bench.0.0, &out, &err);
    refused.expect_err("no program and no word");
    assert!(
        stopper.deadline.is_none(),
        "an empty argument vector starts no deadline"
    );
    assert!(
        !out.exists() && !err.exists(),
        "an empty argument vector makes no capture file"
    );
}

#[test]
fn the_deadline_sends_sigterm_to_the_command_alone_and_later_sigkill_to_its_group() {
    let bench = Bench::new(SLEEPER);
    let interrupt = Interrupt::new();
    let mut stopper = Stopper::within(&interrupt, &seconds(1), Duration::from_millis(400));
    let started = Instant::now();
    assert_eq!(bench.run(&mut stopper, "sweep"), Ok(Some(-9)));
    let elapsed = started.elapsed();
    assert!(
        elapsed >= Duration::from_millis(1400),
        "SIGKILL came {elapsed:?} after the start"
    );
    assert!(bench.path("ready").exists(), "both traps stood at the stop");
    assert_eq!(
        bench.file("terms"),
        "term\n",
        "the deadline sends SIGTERM once"
    );
    assert!(
        wait_gone(&bench.file("sleeper")),
        "the command's group got SIGKILL"
    );
    assert_eq!(
        bench.file("group-terms"),
        "",
        "SIGTERM goes to the command, not to its group"
    );
    assert!(stopper.deadline_fired() && stopper.stopped() && stopper.signal().is_none());
    let reason = "run_scenario: the run passed its deadline of 1 s";
    assert_eq!(stopper.reason().as_deref(), Some(reason));
    assert_eq!(bench.run(&mut stopper, "sweep-status"), Ok(None));
    assert!(
        !bench.path("sweep-status.out").exists(),
        "a stopped run makes no capture file"
    );
}

#[test]
fn the_deadline_bounds_the_commands_together_from_the_first_ones_start() {
    let body = r#"case "$1" in listing) /usr/bin/sleep 0.7;; *) exec /usr/bin/sleep 600;; esac"#;
    let bench = Bench::new(body);
    let interrupt = Interrupt::new();
    let mut stopper = Stopper::within(&interrupt, &seconds(2), Duration::from_millis(400));
    let started = Instant::now();
    assert_eq!(bench.run(&mut stopper, "listing"), Ok(Some(0)));
    assert!(!stopper.stopped());
    assert_eq!(bench.run(&mut stopper, "sweep"), Ok(Some(-15)));
    let elapsed = started.elapsed();
    assert!(
        elapsed < Duration::from_millis(2650),
        "the second command ran {elapsed:?} in all, past the 2 s both share"
    );
    assert!(stopper.deadline_fired());
}

#[test]
fn a_command_that_ends_by_itself_past_the_deadline_ends_the_run_late() {
    let bench = Bench::new("exec /usr/bin/sleep 1.3");
    let interrupt = Interrupt::new();
    let mut stopper = Stopper::within(&interrupt, &seconds(1), Duration::from_secs(30));
    // A stop wait that stands keeps the poll from reading the deadline, so the read behind the
    // command's end is the one that fires it.
    stopper.kill_at = Instant::now().checked_add(Duration::from_secs(3600));
    assert_eq!(bench.run(&mut stopper, "sweep"), Ok(Some(0)));
    assert!(
        stopper.deadline_fired(),
        "the deadline is read at the command's end"
    );
}

#[test]
fn a_deadline_that_passes_ahead_of_a_start_starts_no_command() {
    let bench = Bench::new(r#"echo ran > "$PWD/ran""#);
    let interrupt = Interrupt::new();
    let mut stopper = Stopper::new(&interrupt, &seconds(0));
    assert_eq!(bench.run(&mut stopper, "listing"), Ok(None));
    assert!(
        bench.path("listing.out").exists() && bench.path("listing.err").exists(),
        "the deadline is read once more behind the capture files"
    );
    assert!(stopper.deadline_fired() && !bench.path("ran").exists());
    let mut stopper = Stopper::new(&interrupt, &seconds(3600));
    assert_eq!(bench.run(&mut stopper, "sweep"), Ok(Some(0)));
    stopper.deadline = Some(Instant::now());
    assert_eq!(bench.run(&mut stopper, "sweep-status"), Ok(None));
    assert!(
        !bench.path("sweep-status.out").exists(),
        "a deadline that passed between two commands is read ahead of the capture files"
    );
    assert!(stopper.deadline_fired());
    assert_eq!(bench.file("ran"), "ran\n", "one command ran");
}

#[test]
fn each_stop_signal_sends_sigterm_and_sigkill_follows_the_first_one_by_the_stop_wait() {
    let bench = Bench::new(SLEEPER);
    let interrupt = Interrupt::new();
    let mut stopper = Stopper::within(&interrupt, &seconds(1), Duration::from_millis(1200));
    let (exit, first, ended) = std::thread::scope(|scope| {
        let signals = scope.spawn(|| {
            assert!(bench.ready(), "the stand-in's traps stand");
            let first = Instant::now();
            for _ in 0..400 {
                interrupt.record(libc::SIGINT);
                std::thread::sleep(Duration::from_millis(5));
            }
            first
        });
        let exit = bench.run(&mut stopper, "sweep");
        let ended = Instant::now();
        (exit, signals.join().expect("the signals"), ended)
    });
    let waited = ended.saturating_duration_since(first);
    assert_eq!(exit, Ok(Some(-9)));
    assert!(
        waited >= Duration::from_millis(1200) && waited < Duration::from_millis(1900),
        "SIGKILL came {waited:?} behind the first signal, while signals went on for 2 s"
    );
    assert!(
        bench.file("terms").lines().count() >= 2,
        "each stop signal sends SIGTERM"
    );
    assert!(wait_gone(&bench.file("sleeper")));
    assert_eq!(
        bench.file("group-terms"),
        "",
        "SIGTERM goes to the command, not to its group"
    );
    assert_eq!(stopper.signal(), Some(libc::SIGINT));
    assert!(
        !stopper.deadline_fired(),
        "a run a signal stopped fires no deadline behind it"
    );
    assert_eq!(
        stopper.reason().as_deref(),
        Some("run_scenario: stopped by signal 2")
    );
}

#[test]
fn a_signal_behind_the_deadline_is_the_runs_reason_and_leaves_the_deadline_fired() {
    let bench = Bench::new(SLEEPER);
    let interrupt = Interrupt::new();
    let mut stopper = Stopper::within(&interrupt, &seconds(1), Duration::from_millis(1200));
    let exit = std::thread::scope(|scope| {
        scope.spawn(|| {
            let cutoff = Instant::now() + Duration::from_secs(30);
            while bench.file("terms").is_empty() && Instant::now() < cutoff {
                std::thread::sleep(Duration::from_millis(10));
            }
            interrupt.record(libc::SIGTERM);
        });
        bench.run(&mut stopper, "sweep")
    });
    assert_eq!(exit, Ok(Some(-9)));
    assert!(wait_gone(&bench.file("sleeper")));
    assert!(
        stopper.deadline_fired(),
        "the deadline sent the first SIGTERM"
    );
    assert_eq!(stopper.signal(), Some(libc::SIGTERM));
    assert_eq!(
        stopper.reason().as_deref(),
        Some("run_scenario: stopped by signal 15")
    );
    let terms = bench.file("terms").lines().count();
    assert_eq!(terms, 2, "the deadline and the signal each send SIGTERM");
}

#[test]
fn a_signal_ahead_of_a_command_starts_none_and_makes_no_file() {
    let bench = Bench::new(r#"echo ran > "$PWD/ran""#);
    let interrupt = Interrupt::new();
    interrupt.record(libc::SIGTERM);
    let mut stopper = Stopper::new(&interrupt, &seconds(3600));
    assert_eq!(bench.run(&mut stopper, "listing"), Ok(None));
    assert!(!bench.path("listing.out").exists() && !bench.path("ran").exists());
    assert_eq!(
        stopper.reason().as_deref(),
        Some("run_scenario: stopped by signal 15")
    );
}

#[test]
fn a_deadline_past_the_clocks_range_names_its_seconds_and_sets_no_timer() {
    let bench = Bench::new("exit 0");
    let interrupt = Interrupt::new();
    let wide = Integer::from_digits(false, "36893488147419103232").expect("2^65");
    let mut stopper = Stopper::new(&interrupt, &wide);
    assert_eq!(bench.run(&mut stopper, "listing"), Ok(Some(0)));
    assert!(!stopper.late() && stopper.deadline.is_none());
    let under = Integer::from_digits(true, "5").expect("-5");
    let mut stopper = Stopper::new(&interrupt, &under);
    assert_eq!(bench.run(&mut stopper, "sweep"), Ok(None));
    assert!(
        stopper.deadline_fired(),
        "a deadline under zero has passed at the first command"
    );
}
