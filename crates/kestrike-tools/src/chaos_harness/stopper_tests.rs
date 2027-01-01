use std::ffi::OsString;
use std::fs;
use std::os::unix::fs::PermissionsExt as _;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use super::*;
use crate::chaos_harness::tests::{
    childless, occupied, occupied_in, up, uptime, vacated, wait_gone,
};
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

/// The background subshell inherits the command's SIGTERM disposition, so both ignore SIGTERM.
const STRAYS: &str = r#"trap '' TERM
(i=0; while [ "$i" -lt 2400 ]; do /usr/bin/sleep 0.05; i=$((i+1)); done) &
: > "$PWD/ready"
i=0; while [ "$i" -lt 2400 ]; do /usr/bin/sleep 0.05; i=$((i+1)); done"#;

const STAMPED: &str = r#"trap 'read -r at rest < /proc/uptime; echo "$at" >> "$PWD/term-ups"' TERM
read -r up idle < /proc/uptime; echo "$up" > "$PWD/ready"
i=0; while [ "$i" -lt 2400 ]; do /usr/bin/sleep 0.05; i=$((i+1)); done"#;

/// The nested path makes `read_link` on `/proc/<pid>/cwd` return `ENAMETOOLONG`.
const DEEP: &str = r#"name=$(printf '%0250d' 0)
i=0
while [ "$i" -lt 20 ]; do /usr/bin/mkdir "$name" && cd -P "$name" || exit 3; i=$((i+1)); done
: > "$1"
exec /usr/bin/sleep 30"#;

#[test]
fn a_stop_leaves_no_process_in_the_benchs_directory() {
    let name = "a_stop_leaves_no_process_in_the_benchs_directory";
    if !crate::chaos_harness::tests::alone(module_path!(), name) {
        return;
    }
    let bench = Bench::new(STRAYS);
    let interrupt = Interrupt::new();
    let mut stopper = Stopper::within(&interrupt, &seconds(60), Duration::from_millis(200));
    let exit = std::thread::scope(|scope| {
        scope.spawn(|| {
            assert!(bench.ready(), "the command and its member run");
            assert!(
                occupied(&bench.0.0),
                "the scan finds the running command in the bench's directory"
            );
            interrupt.record(libc::SIGTERM);
        });
        bench.run(&mut stopper, "sweep")
    });
    assert_eq!(exit, Ok(Some(-9)));
    assert!(childless(), "the stopper left the command unreaped");
    assert_eq!(stopper.signal(), Some(libc::SIGTERM));
    assert!(
        vacated(&bench.0.0),
        "a process of the command's group runs on in the bench's directory"
    );
}

#[test]
fn the_deadlines_sigterm_comes_no_sooner_than_the_deadline_to_a_stand_in_whose_trap_stands() {
    let bench = Bench::new(STAMPED);
    let mut command = Command::new(bench.path("campaign"));
    command.current_dir(&bench.0.0).stdin(Stdio::null());
    command.stdout(Stdio::null()).stderr(Stdio::null());
    let mut command = started(command, &Vec::new(), true).expect("the start");
    let stood = bench.ready();
    let wait = Duration::from_secs(1);
    let interrupt = Interrupt::new();
    let mut stopper = Stopper::within(&interrupt, &seconds(1), wait);
    let armed = up();
    let deadline = Instant::now() + Duration::from_secs(1);
    stopper.deadline = Some(deadline);
    let exit = stopper.followed(&mut command);
    if exit.is_err() {
        ended(&command, Reach::Group).expect("the command is killed and reaped");
    }
    assert!(stood, "the stand-in's trap stands");
    assert_eq!(exit.map_err(|error| error.to_string()), Ok(-9));
    assert!(childless(), "the stopper left the command unreaped");
    assert!(stopper.deadline_fired() && stopper.signal().is_none());
    let stamp = |name: &str| {
        let file = bench.file(name);
        let stamp = file.strip_suffix('\n').and_then(uptime);
        stamp.unwrap_or_else(|| panic!("{name} holds {file:?}, which is no one uptime"))
    };
    let (ready, term) = (stamp("ready"), stamp("term-ups"));
    assert!(
        ready < term,
        "the trap stood {ready:?} into the kernel's uptime, and SIGTERM came at {term:?}"
    );
    let sent = stopper
        .kill_at
        .and_then(|kill_at| kill_at.checked_sub(wait));
    assert!(
        sent.is_some_and(|sent| sent >= deadline),
        "the first SIGTERM was due ahead of the deadline"
    );
    let waited = term.checked_sub(armed);
    assert!(
        waited.is_some_and(|waited| waited >= Duration::from_secs(1)),
        "SIGTERM came {waited:?} of the kernel's uptime behind the deadline's start, under a \
         deadline of 1 s"
    );
}

#[test]
fn childless_reads_a_running_command_and_an_unreaped_one_as_a_child() {
    let command = sleeping("30");
    let running = childless();
    let sent = signalled(&command, libc::SIGKILL, Reach::Child);
    let unreaped = wait_gone(&command.child.id().to_string()).then(childless);
    ended(&command, Reach::Group).expect("the command is killed and reaped");
    assert_eq!(sent.ok(), Some(true));
    assert!(!running, "a running command reads as no child");
    assert_eq!(
        unreaped,
        Some(false),
        "an ended command that stands unreaped reads as no child"
    );
    assert!(childless(), "a reaped command reads as a child");
}

#[test]
fn the_scan_finds_a_command_by_its_working_directory_and_passes_over_a_path_too_long_to_read() {
    let place = Scratch::new("chaos-harness-scan");
    assert!(!occupied(&place.0), "a new directory holds no process");
    let deep = Bench::new(DEEP);
    let mut below = Command::new(deep.path("campaign"));
    below.arg(deep.path("ready")).current_dir(&deep.0.0);
    below.stdin(Stdio::null());
    let below = started(below, &Vec::new(), true).expect("the start");
    let stood = deep.ready();
    let link = format!("/proc/{}/cwd", below.child.id());
    let unread = fs::read_link(link).map_err(|error| error.raw_os_error());
    let passed = stood.then(|| occupied(&place.0));
    let mut inside = Command::new("/usr/bin/sleep");
    inside.arg("30").current_dir(&place.0);
    inside.stdin(Stdio::null());
    let inside = started(inside, &Vec::new(), true).expect("the start");
    let found = occupied(&place.0);
    ended(&inside, Reach::Group).expect("the command is killed and reaped");
    let left = occupied(&place.0);
    ended(&below, Reach::Group).expect("the command is killed and reaped");
    assert!(stood, "the command stands below its nested directories");
    assert_eq!(
        unread,
        Err(Some(libc::ENAMETOOLONG)),
        "the kernel refuses the text of the command's working directory"
    );
    assert_eq!(passed, Some(false), "the scan passes over that command");
    assert!(
        found,
        "the scan finds the command in the directory, beside the one it passes over"
    );
    assert!(!left, "the scan finds no process behind the reap");
}

#[test]
fn the_scan_follows_a_link_only_where_its_text_names_the_directory() {
    use std::os::unix::fs::symlink;
    let place = Scratch::new("chaos-harness-scan");
    let table = Scratch::new("chaos-harness-table");
    let entry = |id: &str, target: &Path| {
        fs::create_dir(table.0.join(id)).expect("the entry's directory");
        symlink(target, table.0.join(id).join("cwd")).expect("the entry's link");
    };
    let alias = table.0.join("alias");
    symlink(&place.0, &alias).expect("a second name of the directory");
    entry("6", &alias);
    entry("7", Path::new("cwd"));
    entry("self", &place.0);
    let looped = fs::metadata(table.0.join("7").join("cwd")).map_err(|error| error.raw_os_error());
    assert_eq!(
        looped.map(drop),
        Err(Some(libc::ELOOP)),
        "a link that names itself cannot be followed"
    );
    assert!(
        !occupied_in(&table.0, &place.0),
        "the scan counts a link whose text is another name, or reads an entry with no number"
    );
    entry(
        "8",
        &fs::canonicalize(&place.0).expect("the directory's path"),
    );
    assert!(
        occupied_in(&table.0, &place.0),
        "the scan finds the link whose text names the directory"
    );
}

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
}

/// With fresh capture paths, `Stopper.run` sets the deadline and creates both files even when
/// `argv` is empty. An expired deadline returns `Ok(None)`; reaching program startup with empty
/// `argv` produces `IndexError: list index out of range`. With an `argv` of one word, a capture
/// file that stands and a program that cannot start produce the same fault.
#[test]
fn a_vector_of_no_word_or_one_is_the_scripts_index_error_behind_the_deadline_and_the_files() {
    let bench = Bench::new("exit 0");
    let interrupt = Interrupt::new();
    let fault = "IndexError: list index out of range";
    let (out, err) = (bench.path("none.out"), bench.path("none.err"));
    let mut stopper = Stopper::new(&interrupt, &seconds(3600));
    let refused = stopper.run(&[], &Vec::new(), &bench.0.0, &out, &err);
    assert_eq!(refused.expect_err("no program").shown().to_string(), fault);
    assert!(
        stopper.deadline.is_some(),
        "an empty argument vector starts the deadline"
    );
    assert_eq!(
        (bench.file("none.out"), bench.file("none.err")),
        Default::default()
    );
    for path in [&out, &err] {
        let mode = fs::metadata(path)
            .expect("a capture file")
            .permissions()
            .mode();
        assert_eq!(mode & 0o7777, 0o600, "{}", path.display());
    }
    let refused = stopper.run(&[], &Vec::new(), &bench.0.0, &out, &err);
    assert_eq!(
        refused.expect_err("a standing file").shown().to_string(),
        fault
    );
    let one = [bench.path("campaign").into_os_string()];
    let refused = stopper.run(&one, &Vec::new(), &bench.0.0, &out, &err);
    assert_eq!(
        refused.expect_err("a standing file").shown().to_string(),
        fault
    );
    let absent = [bench.path("absent").into_os_string()];
    let (out, err) = (bench.path("one.out"), bench.path("one.err"));
    let refused = stopper.run(&absent, &Vec::new(), &bench.0.0, &out, &err);
    assert_eq!(refused.expect_err("no program").shown().to_string(), fault);
    assert!(out.exists() && err.exists());
    let (out, err) = (bench.path("ran.out"), bench.path("ran.err"));
    let ran = stopper.run(&one, &Vec::new(), &bench.0.0, &out, &err);
    assert_eq!(ran, Ok(Some(0)), "a vector of one word runs its program");
    let mut stopper = Stopper::new(&interrupt, &seconds(0));
    let (out, err) = (bench.path("late.out"), bench.path("late.err"));
    let late = stopper.run(&[], &Vec::new(), &bench.0.0, &out, &err);
    assert_eq!(late, Ok(None), "the deadline passed behind the files");
    assert!(stopper.deadline_fired() && out.exists() && err.exists());
}

/// `sleeping` starts `sleep` for `seconds` as the leader of a session of its own.
fn sleeping(seconds: &str) -> Started {
    let mut command = Command::new("/usr/bin/sleep");
    command.arg(seconds).stdin(Stdio::null());
    started(command, &Vec::new(), true).expect("the start")
}

#[test]
fn ended_waits_behind_failing_signals_and_returns_a_signal_error() {
    let began = Instant::now();
    let mut command = sleeping("0.5");
    let id = command.child.id();
    command.descriptor = File::open("/dev/null").expect("a descriptor").into();
    let refused = ended(&command, Reach::Group).expect_err("no signal went");
    assert_eq!(refused.raw_os_error(), Some(libc::EBADF), "{refused}");
    assert!(
        began.elapsed() >= Duration::from_millis(500),
        "the wait lasted to the command's own end"
    );
    assert_eq!(
        process::held(id).ok(),
        Some(Held::Gone),
        "the command is reaped behind the failed signals"
    );
}

#[test]
fn a_signal_behind_the_commands_reap_is_sent_to_no_process() {
    let command = sleeping("30");
    assert_eq!(signalled(&command, 0, Reach::Child).ok(), Some(true));
    assert_eq!(signalled(&command, 0, Reach::Group).ok(), Some(true));
    ended(&command, Reach::Group).expect("the command is killed and reaped");
    for reach in [Reach::Child, Reach::Group] {
        let sent = signalled(&command, libc::SIGKILL, reach);
        assert_eq!(sent.ok(), Some(false), "{reach:?}");
    }
}

/// A reaped command's descriptor beside the id of a live session leader stands for an id the
/// kernel gave to another process: the signal 0 finds no process to reach in either form.
#[test]
fn a_reaped_commands_descriptor_reaches_no_process_that_holds_its_id() {
    let reaped = sleeping("30");
    ended(&reaped, Reach::Group).expect("the command is killed and reaped");
    let mut live = sleeping("30");
    let own = std::mem::replace(&mut live.descriptor, reaped.descriptor);
    let sent = [Reach::Child, Reach::Group].map(|reach| signalled(&live, 0, reach).ok());
    live.descriptor = own;
    let both = [Reach::Child, Reach::Group].map(|reach| signalled(&live, 0, reach).ok());
    ended(&live, Reach::Group).expect("the live command is killed and reaped");
    assert_eq!(sent, [Some(false), Some(false)]);
    assert_eq!(both, [Some(true), Some(true)]);
}

#[test]
fn a_kept_status_reads_as_exit_0_and_a_stop_as_its_negated_signal() {
    use std::os::unix::process::ExitStatusExt as _;
    let command = sleeping("30");
    let statuses = [7 << 8, libc::SIGKILL, (libc::SIGSTOP << 8) | 0x7f].map(ExitStatus::from_raw);
    assert_eq!(statuses.map(|status| command.exit(status)), [7, -9, -19]);
    command.kept.set(true);
    assert_eq!(statuses.map(|status| command.exit(status)), [0, 0, -19]);
    ended(&command, Reach::Group).expect("the command is killed and reaped");
}

#[test]
fn the_first_sigterm_sets_sigkill_one_stop_wait_ahead_and_a_later_sigterm_keeps_that_instant() {
    let wait = Duration::from_millis(1200);
    let interrupt = Interrupt::new();
    let mut stopper = Stopper::within(&interrupt, &seconds(3600), wait);
    let command = sleeping("30");
    let before = Instant::now();
    let first = stopper.terminate(&command);
    let (after, set) = (Instant::now(), stopper.kill_at);
    let second = stopper.terminate(&command);
    let kept = stopper.kill_at;
    ended(&command, Reach::Group).expect("the command is killed and reaped");
    assert!(first.is_ok() && second.is_ok(), "{first:?} {second:?}");
    let set = set.expect("the first SIGTERM sets the instant of SIGKILL");
    assert!(
        set >= before + wait && set <= after + wait,
        "SIGKILL is due {wait:?} behind the first SIGTERM"
    );
    assert_eq!(kept, Some(set), "a later SIGTERM keeps that instant");
}

/// Under an ignored SIGCHLD the frozen script's `Stopper.run` reads exit 0 for a command its
/// SIGKILL ends, and its `killpg` reaches the group of a command that runs.
#[test]
fn under_an_ignored_sigchld_the_stop_kills_the_group_reads_exit_0_and_keeps_the_action() {
    let name =
        "under_an_ignored_sigchld_the_stop_kills_the_group_reads_exit_0_and_keeps_the_action";
    if !crate::chaos_harness::tests::alone(module_path!(), name) {
        return;
    }
    let (bench, quick) = (Bench::new(SLEEPER), Bench::new("exit 7"));
    // SAFETY: this process runs the case alone, and the call sets one disposition.
    assert_ne!(
        unsafe { libc::signal(libc::SIGCHLD, libc::SIG_IGN) },
        libc::SIG_ERR
    );
    let interrupt = Interrupt::new();
    let mut stopper = Stopper::within(&interrupt, &seconds(1), Duration::from_millis(400));
    assert_eq!(bench.run(&mut stopper, "sweep"), Ok(Some(0)));
    assert_eq!(bench.file("terms"), "term\n");
    assert!(
        wait_gone(&bench.file("sleeper")),
        "the command's group got SIGKILL"
    );
    let found = action().expect("SIGCHLD's action reads");
    assert_eq!(found.sa_sigaction, libc::SIG_IGN);
    let mut stopper = Stopper::new(&interrupt, &seconds(3600));
    assert_eq!(quick.run(&mut stopper, "listing"), Ok(Some(0)));
}

/// The command's fork counts against the run's deadline. The case runs in a process of its
/// own, where a fork copies that process's page tables alone.
#[test]
fn the_deadline_sends_sigterm_to_the_command_alone_and_later_sigkill_to_its_group() {
    let name = "the_deadline_sends_sigterm_to_the_command_alone_and_later_sigkill_to_its_group";
    if !crate::chaos_harness::tests::alone(module_path!(), name) {
        return;
    }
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

/// Each command's fork counts against the run's deadline. The case runs in a process of its
/// own, where a fork copies that process's page tables alone.
#[test]
fn the_deadline_bounds_the_commands_together_from_the_first_ones_start() {
    let name = "the_deadline_bounds_the_commands_together_from_the_first_ones_start";
    if !crate::chaos_harness::tests::alone(module_path!(), name) {
        return;
    }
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

/// The command's fork counts against the run's deadline. The case runs in a process of its
/// own, where a fork copies that process's page tables alone.
#[test]
fn each_stop_signal_sends_sigterm_and_sigkill_follows_the_first_one_by_the_stop_wait() {
    let name = "each_stop_signal_sends_sigterm_and_sigkill_follows_the_first_one_by_the_stop_wait";
    if !crate::chaos_harness::tests::alone(module_path!(), name) {
        return;
    }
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

/// The command's fork counts against the run's deadline. The case runs in a process of its
/// own, where a fork copies that process's page tables alone.
#[test]
fn a_signal_behind_the_deadline_is_the_runs_reason_and_leaves_the_deadline_fired() {
    let name = "a_signal_behind_the_deadline_is_the_runs_reason_and_leaves_the_deadline_fired";
    if !crate::chaos_harness::tests::alone(module_path!(), name) {
        return;
    }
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

/// `stopped_by` runs the command `body` under the handlers a run installs and returns its exit,
/// the stopper, the bench, and the elapsed time for `bench.run`. The command sends this process
/// its stop signals,
/// so each case runs in a process of its own. `body` stands behind a trap that writes one line
/// into `terms` for each SIGTERM and ahead of a loop that runs until SIGKILL.
fn stopped_by(
    body: &str,
    deadline_s: u64,
) -> (
    Result<Option<i32>, Fault>,
    Stopper<'static>,
    Bench,
    Duration,
) {
    let script = format!(
        "trap 'echo term >> \"$PWD/terms\"' TERM\n{body}\nwhile :; do /usr/bin/sleep 0.05; done"
    );
    let bench = Bench::new(&script);
    // SAFETY: this process runs the case alone, and `SIG_DFL` is a valid disposition. A stop
    // signal the test's caller ignores would stay ignored under the handlers.
    for signal in process::SIGNALS {
        assert_ne!(
            unsafe { libc::signal(signal, libc::SIG_DFL) },
            libc::SIG_ERR
        );
    }
    process::install_handlers().expect("the handlers");
    record_last().expect("the last signal's action");
    let wait = Duration::from_millis(1500);
    let mut stopper = Stopper::within(&process::INTERRUPT, &seconds(deadline_s), wait);
    let started = Instant::now();
    let exit = bench.run(&mut stopper, "sweep");
    (exit, stopper, bench, started.elapsed())
}

fn near(took: Duration, millis: u64) -> bool {
    took >= Duration::from_millis(millis) && took < Duration::from_millis(millis + 1500)
}

/// What the listener of [`fed`] keeps of one run.
#[derive(Default)]
struct Feed {
    /// Each `pidfd_send_signal` of the stopper's thread: its signal, the instant of its report
    /// and the count of deliveries the handlers had recorded by then.
    heard: Vec<(i32, Instant, usize)>,
    /// Whether the command's own signal stood stored as the last one ahead of the first send.
    stored: Option<bool>,
    /// Whether `terms` held a line at the second SIGTERM's report.
    reached: Option<bool>,
    /// For each send of the listener: what `kill` returned, and whether the handlers recorded
    /// the delivery and stored its signal as the last one inside the wait's budget.
    sends: Vec<(libc::c_int, bool)>,
}

/// `met` polls `holds` until it is true or 20 seconds have passed, and returns its last answer.
fn met(mut holds: impl FnMut() -> bool) -> bool {
    let cutoff = Instant::now() + Duration::from_secs(20);
    while !holds() && Instant::now() < cutoff {
        std::thread::sleep(Duration::from_millis(5));
    }
    holds()
}

/// `fed` runs one command under the handlers a run installs and a stop wait of `wait`, and
/// returns the run's exit, the stopper, the bench, an instant taken ahead of the run and the
/// listener's record. The command installs a trap that writes one line into `terms` for each
/// SIGTERM, sends this process SIGINT by itself and loops until SIGKILL, so the case runs in a
/// process of its own.
///
/// The calling thread, which runs the stopper, reports each `pidfd_send_signal` it makes to a
/// listener: the stopper sends each SIGTERM, and the command's own SIGKILL, through that call.
/// The command inherits the filter and makes no such call. The listener's thread starts with
/// SIGINT, SIGTERM and SIGHUP blocked, as the stopper's thread holds them while it follows a
/// command, so a handler runs on neither of the two while the kernel holds the stopper inside
/// a reported call.
///
/// The listener makes each delivery behind the command's own. At the report of the first, the
/// second and the third SIGTERM it sends this process SIGHUP, SIGTERM and SIGHUP, in that
/// order, and answers only once the handlers have counted the delivery and stored its signal as
/// the last one: the stopper's next look finds that delivery and no other, and no handler
/// stands between its count and its store when the next signal goes or the run returns. Ahead
/// of the first send it waits until the command's SIGINT stands stored, and ahead of the second
/// until `terms` holds a line, which the command's trap writes for the first SIGTERM. Each
/// wait is [`met`]'s poll; one that runs out lets the send and the answer go on, and the record
/// holds its result, so the case fails at an assertion and does not hang.
fn fed(
    wait: Duration,
) -> (
    Result<Option<i32>, Fault>,
    Stopper<'static>,
    Bench,
    Instant,
    Feed,
) {
    use crate::process_support::{continued, hearing};
    use std::sync::{Arc, Mutex};
    let bench = Bench::new(
        "trap 'echo term >> \"$PWD/terms\"' TERM\nkill -INT \"$PPID\"\n\
         while :; do /usr/bin/sleep 0.05; done",
    );
    // SAFETY: this process runs the case alone, and `SIG_DFL` is a valid disposition. A stop
    // signal the test's caller ignores would stay ignored under the handlers.
    for signal in process::SIGNALS {
        assert_ne!(
            unsafe { libc::signal(signal, libc::SIG_DFL) },
            libc::SIG_ERR
        );
    }
    process::install_handlers().expect("the handlers");
    record_last().expect("the last signal's action");
    let feed: Arc<Mutex<Feed>> = Arc::default();
    let (record, terms) = (Arc::clone(&feed), bench.path("terms"));
    let blocked = Blocked::new().expect("the stop signals are blocked");
    let answers = hearing(libc::SYS_pidfd_send_signal, move |_, [_, signal], _| {
        let at = Instant::now();
        let seen = process::INTERRUPT.deliveries();
        let signal = i32::try_from(signal).unwrap_or(0);
        let nth = {
            let mut feed = record.lock().expect("the record");
            feed.heard.push((signal, at, seen));
            let sigterm = |heard: &&(i32, Instant, usize)| heard.0 == libc::SIGTERM;
            feed.heard.iter().filter(sigterm).count()
        };
        if signal != libc::SIGTERM {
            return continued();
        }
        let last = |signal: i32| LAST.load(Ordering::SeqCst) == signal;
        let stored = (nth == 1).then(|| met(|| last(libc::SIGINT)));
        let line = || fs::read_to_string(&terms).is_ok_and(|lines| lines.contains('\n'));
        let reached = (nth == 2).then(|| met(line));
        let next = [libc::SIGHUP, libc::SIGTERM, libc::SIGHUP].get(nth - 1);
        let sent = next.map(|&next| {
            // SAFETY: `kill` and `getpid` take integers alone and read no memory of the caller.
            let sent = unsafe { libc::kill(libc::getpid(), next) };
            let counted = || process::INTERRUPT.deliveries() > seen;
            (sent, met(|| counted() && last(next)))
        });
        let mut feed = record.lock().expect("the record");
        feed.stored = feed.stored.or(stored);
        feed.reached = feed.reached.or(reached);
        feed.sends.extend(sent);
        continued()
    });
    drop((blocked, answers));
    let mut stopper = Stopper::within(&process::INTERRUPT, &seconds(3600), wait);
    let before = Instant::now();
    let exit = bench.run(&mut stopper, "sweep");
    let feed = std::mem::take(&mut *feed.lock().expect("the record"));
    (exit, stopper, bench, before, feed)
}

/// The frozen script's stopper gave for four deliveries: exit -9, signal 1, no deadline fired,
/// one SIGTERM for each delivery and SIGKILL one stop wait behind the first signal.
///
/// The case reads the stopper's sends where the stopper makes them, and [`fed`] makes each
/// delivery behind the command's own while the kernel holds the stopper inside the SIGTERM that
/// answers the delivery ahead of it. Three orderings of instants hold the stop wait: SIGKILL is
/// due no less than the stop wait behind an instant taken ahead of the run and no more than the
/// stop wait behind the first SIGTERM's report, and the first SIGKILL's report stands no sooner
/// than SIGKILL is due. A report stands behind its send by the listener's own delay, so the
/// last ordering passes a SIGKILL that goes early by less than that delay.
///
/// Three things the case does not hold. It requires no line in `terms` for each SIGTERM: two
/// SIGTERMs that stand pending together are one run of the command's trap, and SIGKILL can cut
/// the last line, so it requires one line at the second report and four at most at the end. It
/// sets no upper bound on how late SIGKILL goes;
/// `each_stop_signal_sends_sigterm_and_sigkill_follows_the_first_one_by_the_stop_wait` sets one.
/// And no look of its stopper finds more than one delivery. The instant of SIGKILL that a
/// later SIGTERM keeps is held as well, with no listener, by
/// `the_first_sigterm_sets_sigkill_one_stop_wait_ahead_and_a_later_sigterm_keeps_that_instant`.
///
/// Four budgets bound the case, and it fails a right stopper on a host that overruns one. Each
/// poll of the listener ends after 20 seconds. The listener answers for 30 seconds from its
/// start, and the kernel refuses each reported call behind that. The process that runs the
/// case alone has its limit. And the stop wait of this case is 4 seconds: the case fails a
/// right stopper whose host holds the feed of the deliveries longer than that wait, since a
/// look that begins at or behind the instant SIGKILL is due sends SIGKILL behind the SIGTERM it
/// owes, and so ahead of the SIGTERM for the delivery fed inside that look. The case asserts
/// that the third SIGTERM's report stands ahead of that instant: behind it, the record of
/// signals does not tell a right stopper from one that sends a SIGTERM for a delivery that none
/// of its looks found.
#[test]
fn each_delivery_sends_one_sigterm_and_the_last_signal_is_the_runs_as_in_the_script() {
    let name = "each_delivery_sends_one_sigterm_and_the_last_signal_is_the_runs_as_in_the_script";
    if !crate::chaos_harness::tests::alone(module_path!(), name) {
        return;
    }
    let wait = Duration::from_secs(4);
    let (exit, stopper, bench, before, feed) = fed(wait);
    assert_eq!(exit, Ok(Some(-9)));
    assert_eq!(stopper.signal(), Some(libc::SIGHUP));
    assert_eq!(
        stopper.reason().as_deref(),
        Some("run_scenario: stopped by signal 1")
    );
    assert!(!stopper.deadline_fired());
    assert_eq!(
        feed.stored,
        Some(true),
        "the command's signal stood stored ahead of the first send"
    );
    assert_eq!(
        feed.sends,
        [(0, true); 3],
        "each send returned 0 and was counted and stored inside its budget"
    );
    assert_eq!(
        feed.reached,
        Some(true),
        "the first SIGTERM reached the command: `terms` held a line at the second report"
    );
    assert_eq!(process::INTERRUPT.deliveries(), 4);
    let signals: Vec<i32> = feed.heard.iter().map(|heard| heard.0).collect();
    let (terms, kills) = signals.split_at(signals.len().min(4));
    assert!(
        terms == [libc::SIGTERM; 4]
            && !kills.is_empty()
            && kills.iter().all(|&kill| kill == libc::SIGKILL),
        "four SIGTERMs and, behind them, SIGKILL alone: {signals:?}"
    );
    let counted: Vec<usize> = feed.heard[..4].iter().map(|heard| heard.2).collect();
    assert_eq!(
        counted,
        [1, 2, 3, 4],
        "each SIGTERM's report finds one delivery for each SIGTERM so far"
    );
    assert!(bench.file("terms").lines().count() <= 4);
    let due = stopper
        .kill_at
        .expect("the first SIGTERM sets the instant of SIGKILL");
    let (first, killed) = (feed.heard[0].1, feed.heard[4].1);
    assert!(
        feed.heard[2].1 < due,
        "the third SIGTERM's report stands ahead of the instant SIGKILL is due"
    );
    assert!(
        due >= before + wait,
        "SIGKILL is due no less than {wait:?} behind the run's start"
    );
    assert!(
        due <= first + wait,
        "SIGKILL is due no more than {wait:?} behind the first SIGTERM's report"
    );
    assert!(killed >= due, "SIGKILL goes no sooner than it is due");
}

/// The frozen script's stopper gave for this command under a deadline of 1 s: exit -9, signal 2,
/// no deadline fired, one line in `terms` and SIGKILL 1.5 s behind the signal, 1.8 s behind the
/// start.
#[test]
fn a_signal_ahead_of_the_deadline_keeps_the_deadline_unfired_as_in_the_script() {
    let name = "a_signal_ahead_of_the_deadline_keeps_the_deadline_unfired_as_in_the_script";
    if !crate::chaos_harness::tests::alone(module_path!(), name) {
        return;
    }
    let (exit, stopper, bench, took) = stopped_by(r#"/usr/bin/sleep 0.3; kill -INT "$PPID""#, 1);
    assert_eq!(exit, Ok(Some(-9)));
    assert_eq!(stopper.signal(), Some(libc::SIGINT));
    assert!(!stopper.deadline_fired());
    assert_eq!(bench.file("terms").lines().count(), 1);
    assert!(near(took, 1800), "SIGKILL came {took:?} behind the start");
}

/// The frozen script's stopper gave for this command under a deadline of 1 s: exit -9, the
/// deadline fired, signal 1, two lines in `terms` and SIGKILL 1.5 s behind the deadline, 2.5 s
/// behind the start.
#[test]
fn a_signal_behind_the_deadline_sends_a_second_sigterm_and_keeps_the_first_grace() {
    let name = "a_signal_behind_the_deadline_sends_a_second_sigterm_and_keeps_the_first_grace";
    if !crate::chaos_harness::tests::alone(module_path!(), name) {
        return;
    }
    let (exit, stopper, bench, took) = stopped_by(r#"/usr/bin/sleep 1.3; kill -HUP "$PPID""#, 1);
    assert_eq!(exit, Ok(Some(-9)));
    assert_eq!(stopper.signal(), Some(libc::SIGHUP));
    assert!(stopper.deadline_fired());
    assert_eq!(bench.file("terms").lines().count(), 2);
    assert_eq!(
        stopper.reason().as_deref(),
        Some("run_scenario: stopped by signal 1")
    );
    assert!(near(took, 2500), "SIGKILL came {took:?} behind the start");
}

/// Started with SIGUSR1 blocked, SIGUSR2, SIGPIPE and SIGXFSZ ignored and an inheritable
/// descriptor 3 open, the frozen script's `Stopper.run` and its judge start gave a child the
/// caller's blocked set, the caller's ignored set less SIGPIPE and SIGXFSZ, and the descriptors
/// 0, 1 and 2 beside the listing's own, 3. A child of the standard library's start holds each
/// inheritable descriptor of the caller as well.
#[test]
fn a_child_starts_with_the_callers_mask_the_default_pipe_and_file_size_actions_and_three_streams() {
    let name = "a_child_starts_with_the_callers_mask_the_default_pipe_and_file_size_actions_and_three_streams";
    if !crate::chaos_harness::tests::alone(module_path!(), name) {
        return;
    }
    let bench = Bench::new(
        "if [ \"$1\" = fds ]; then exec /usr/bin/ls /proc/self/fd; fi\n\
         exec /usr/bin/grep -E '^Sig(Ign|Blk)' /proc/self/status",
    );
    let extra = File::open("/dev/null").expect("a descriptor");
    let inherited = std::os::fd::AsRawFd::as_raw_fd(&extra).to_string();
    let held = |listing: &str| {
        let numbers: Vec<&str> = listing.lines().collect();
        numbers.starts_with(&["0", "1", "2"]) && numbers.contains(&inherited.as_str())
    };
    // SAFETY: this process runs the case alone. The calls set dispositions and the calling
    // thread's mask, clear one descriptor's close-on-exec flag and read no other memory.
    unsafe {
        let mut blocked: libc::sigset_t = std::mem::zeroed();
        libc::sigemptyset(&mut blocked);
        libc::sigaddset(&mut blocked, libc::SIGUSR1);
        assert_eq!(
            libc::pthread_sigmask(libc::SIG_BLOCK, &blocked, std::ptr::null_mut()),
            0
        );
        for signal in [libc::SIGUSR2, libc::SIGXFSZ, libc::SIGPIPE] {
            assert_ne!(libc::signal(signal, libc::SIG_IGN), libc::SIG_ERR);
        }
        let descriptor = std::os::fd::AsRawFd::as_raw_fd(&extra);
        assert_eq!(
            libc::fcntl(descriptor, libc::F_SETFD, 0 as libc::c_ulong),
            0
        );
    }
    let sets = |status: &str| {
        let set = |name: &str| {
            let line = status.lines().find_map(|line| line.strip_prefix(name));
            u64::from_str_radix(line.expect("the set's line").trim(), 16).expect("a hex set")
        };
        (set("SigBlk:"), set("SigIgn:"))
    };
    let bit = |signal: i32| 1_u64 << (signal - 1);
    let own = fs::read_to_string("/proc/thread-self/status").expect("this thread's status");
    let (blocked, ignored) = sets(&own);
    assert_eq!(blocked & bit(libc::SIGUSR1), bit(libc::SIGUSR1));
    let reset = bit(libc::SIGPIPE) | bit(libc::SIGXFSZ);
    assert_eq!(
        ignored & (reset | bit(libc::SIGUSR2)),
        reset | bit(libc::SIGUSR2)
    );
    let recorded = (blocked, ignored & !reset);
    let interrupt = Interrupt::new();
    let mut stopper = Stopper::new(&interrupt, &seconds(3600));
    assert_eq!(bench.run(&mut stopper, "signals"), Ok(Some(0)));
    assert_eq!(sets(&bench.file("signals.out")), recorded);
    assert_eq!(bench.run(&mut stopper, "fds"), Ok(Some(0)));
    assert!(held(&bench.file("fds.out")), "{}", bench.file("fds.out"));
    for word in ["signals", "fds"] {
        let mut command = Command::new(bench.path("campaign"));
        command
            .arg(word)
            .stdin(Stdio::null())
            .stdout(Stdio::piped());
        let judge = started(command, &Vec::new(), false).expect("the start");
        let output = judge.child.wait_with_output().expect("the child ends");
        let output = String::from_utf8_lossy(&output.stdout).into_owned();
        match word {
            "fds" => assert!(held(&output), "{output}"),
            _ => assert_eq!(sets(&output), recorded),
        }
    }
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

/// For a command stopped by SIGSTOP under its parent's trace, the frozen script's `Stopper.run`
/// returned -19 under `python3 -I -B` with `stopped` false. The stopper kills the command's
/// process group and reaps the command.
#[test]
fn a_command_stopped_under_a_tracer_is_the_scripts_negative_exit_and_is_killed_and_reaped() {
    let bench = Bench::new("echo $$ > \"$PWD/pid\"\nexec /usr/bin/sleep 30");
    let tracer = crate::chaos_harness::tests::Tracer::attach(bench.path("pid"));
    let interrupt = Interrupt::new();
    let mut stopper = Stopper::new(&interrupt, &seconds(3600));
    let exit = bench.run(&mut stopper, "sweep");
    let pid = tracer.release();
    assert_eq!(exit, Ok(Some(-19)));
    assert!(!stopper.stopped());
    assert!(
        crate::chaos_harness::tests::absent(&pid),
        "the stopper reaped the command"
    );
}
