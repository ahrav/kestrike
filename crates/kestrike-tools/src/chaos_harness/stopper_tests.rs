use std::ffi::OsString;
use std::fs;
use std::os::unix::fs::PermissionsExt as _;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use super::*;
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

    fn run(&self, stopper: &mut Stopper<'_>, name: &str) -> Result<Option<i32>, RunError> {
        let argv = [self.path("campaign").into_os_string(), OsString::from(name)];
        let environ = vec![(OsString::from("KEPT"), OsString::from("kept"))];
        let (out, err) = (
            self.path(&format!("{name}.out")),
            self.path(&format!("{name}.err")),
        );
        stopper.run(&argv, &environ, &self.0.0, &out, &err)
    }
}

fn gone(pid: &str) -> bool {
    let stat = fs::read_to_string(Path::new("/proc").join(pid.trim()).join("stat"));
    stat.map_or(true, |stat| {
        stat.rsplit(") ")
            .next()
            .is_some_and(|rest| rest.starts_with('Z'))
    })
}

fn wait_gone(pid: &str) -> bool {
    let cutoff = Instant::now() + Duration::from_secs(30);
    while !gone(pid) && Instant::now() < cutoff {
        std::thread::sleep(Duration::from_millis(20));
    }
    gone(pid)
}

const SLEEPER: &str = r#"/usr/bin/sleep 600 & echo "$!" > "$PWD/sleeper"
trap 'echo term >> "$PWD/terms"' TERM
while :; do /usr/bin/sleep 0.05; done"#;

#[test]
fn a_command_runs_in_its_own_session_with_the_given_variables_and_its_output_in_new_files() {
    let bench = Bench::new(
        r#"echo "$1 ${KEPT-unset} ${HOME-unset} $PWD"; echo warned >&2
/usr/bin/readlink /proc/$$/fd/0; /usr/bin/cut -d' ' -f5,6 /proc/$$/stat; echo "$$"; exit 7"#,
    );
    let interrupt = Interrupt::new();
    let mut stopper = Stopper::new(&interrupt, 3600);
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
        let mode = fs::metadata(bench.path(name))
            .expect("the capture file")
            .permissions()
            .mode();
        assert_eq!(mode & 0o177, 0, "{name} is made with mode 0600");
    }
    assert!(!stopper.stopped() && stopper.reason().is_none());
}

#[test]
fn a_signal_that_ends_a_command_is_its_negative_exit() {
    let bench = Bench::new("kill -KILL $$");
    let interrupt = Interrupt::new();
    assert_eq!(
        bench.run(&mut Stopper::new(&interrupt, 3600), "sweep"),
        Ok(Some(-9))
    );
}

#[test]
fn a_capture_file_that_stands_and_a_program_that_cannot_start_are_refused_by_the_commands_word() {
    let bench = Bench::new(r#"echo ran > "$PWD/ran""#);
    let interrupt = Interrupt::new();
    let mut stopper = Stopper::new(&interrupt, 3600);
    fs::write(bench.path("sweep.err"), b"earlier").expect("an earlier capture file");
    let refused = bench
        .run(&mut stopper, "sweep")
        .expect_err("the capture file stands");
    assert!(
        refused.to_string().starts_with("cannot start sweep: "),
        "{refused}"
    );
    assert_eq!(bench.file("sweep.err"), "earlier");
    assert_eq!(
        bench.file("ran"),
        "",
        "the command started beside a standing capture file"
    );
    fs::remove_file(bench.path("campaign")).expect("the stand-in");
    let refused = bench.run(&mut stopper, "confirm").expect_err("no program");
    assert!(
        refused.to_string().starts_with("cannot start confirm: "),
        "{refused}"
    );
}

#[test]
fn the_deadline_sends_sigterm_and_later_sigkill_to_the_group_and_no_later_command_starts() {
    let bench = Bench::new(SLEEPER);
    let interrupt = Interrupt::new();
    let mut stopper = Stopper::within(&interrupt, 1, Duration::from_millis(400));
    let started = Instant::now();
    assert_eq!(bench.run(&mut stopper, "sweep"), Ok(Some(-9)));
    let elapsed = started.elapsed();
    assert!(
        elapsed >= Duration::from_millis(1400),
        "SIGKILL came {elapsed:?} after the start"
    );
    assert_eq!(
        bench.file("terms"),
        "term\n",
        "the deadline sends SIGTERM once"
    );
    assert!(
        wait_gone(&bench.file("sleeper")),
        "the command's group got SIGKILL"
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
    let bench =
        Bench::new(r#"case "$1" in listing) /usr/bin/sleep 0.7;; *) /usr/bin/sleep 600;; esac"#);
    let interrupt = Interrupt::new();
    let mut stopper = Stopper::within(&interrupt, 1, Duration::from_millis(400));
    let started = Instant::now();
    assert_eq!(bench.run(&mut stopper, "listing"), Ok(Some(0)));
    assert!(!stopper.stopped());
    assert_eq!(bench.run(&mut stopper, "sweep"), Ok(Some(-15)));
    let elapsed = started.elapsed();
    assert!(
        elapsed < Duration::from_millis(1600),
        "the second command ran {elapsed:?} in all"
    );
    assert!(stopper.deadline_fired());
}

#[test]
fn a_command_that_ends_by_itself_past_the_deadline_ends_the_run_late() {
    let bench = Bench::new("/usr/bin/sleep 1.3");
    let interrupt = Interrupt::new();
    let mut stopper = Stopper::within(&interrupt, 1, Duration::from_secs(30));
    let exit = bench.run(&mut stopper, "sweep").expect("the command ends");
    assert!(matches!(exit, Some(0 | -15)), "{exit:?}");
    assert!(
        stopper.deadline_fired(),
        "the deadline is seen at the command's end"
    );
}

#[test]
fn each_stop_signal_sends_sigterm_and_the_first_one_is_the_runs_signal() {
    let bench = Bench::new(SLEEPER);
    let interrupt = Interrupt::new();
    let mut stopper = Stopper::within(&interrupt, 3600, Duration::from_millis(1500));
    let exit = std::thread::scope(|scope| {
        scope.spawn(|| {
            std::thread::sleep(Duration::from_millis(300));
            interrupt.record(libc::SIGINT);
            std::thread::sleep(Duration::from_millis(500));
            interrupt.record(libc::SIGHUP);
        });
        bench.run(&mut stopper, "sweep")
    });
    assert_eq!(exit, Ok(Some(-9)));
    assert_eq!(
        bench.file("terms"),
        "term\nterm\n",
        "each stop signal sends SIGTERM"
    );
    assert!(wait_gone(&bench.file("sleeper")));
    assert_eq!(stopper.signal(), Some(libc::SIGINT));
    assert!(!stopper.deadline_fired());
    assert_eq!(
        stopper.reason().as_deref(),
        Some("run_scenario: stopped by signal 2")
    );
}

#[test]
fn a_signal_ahead_of_a_command_starts_none_and_makes_no_file() {
    let bench = Bench::new(r#"echo ran > "$PWD/ran""#);
    let interrupt = Interrupt::new();
    interrupt.record(libc::SIGTERM);
    let mut stopper = Stopper::new(&interrupt, 3600);
    assert_eq!(bench.run(&mut stopper, "listing"), Ok(None));
    assert!(!bench.path("listing.out").exists() && !bench.path("ran").exists());
    assert_eq!(
        stopper.reason().as_deref(),
        Some("run_scenario: stopped by signal 15")
    );
}
