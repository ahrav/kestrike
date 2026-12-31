use std::ffi::OsString;
use std::fs;
use std::os::unix::fs::PermissionsExt as _;
use std::path::{Path, PathBuf};
use std::sync::atomic::AtomicBool;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use super::*;
use crate::chaos_harness::tests::{
    childless, occupied, occupied_in, up, uptime, vacated, wait_gone,
};
use crate::fixtures::tests::script;
use crate::paths::tests::Scratch;
use crate::process_support::{continued, reporting};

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

    /// `live_deadline` runs the command with the word `sweep` under `stopper`, whose run has a
    /// deadline of 1 s, and returns what the run returns wherever the run starts the command.
    /// A host that takes that second between the arming of the deadline and the start gets
    /// `Ok(None)` from a correct stopper, and no command to stop. `live_deadline` then requires
    /// that the expiry is one: the deadline was armed inside the run and has passed and fired,
    /// no signal and no instant of SIGKILL stand, both capture files stand, `ready` does not,
    /// and `sent`, the record of [`watched`], is empty. It then starts the command itself, puts
    /// in `stopper`'s place a stopper of the same interrupt, deadline and stop wait, sets that
    /// stopper's deadline 1 s ahead, behind the start, and returns the exit of `followed`. The
    /// case's assertions so hold a stopper to the stop of a running command on any host, and an
    /// `Ok(None)` passes none of them.
    fn live_deadline(
        &self,
        stopper: &mut Stopper<'_>,
        sent: &Mutex<Vec<Sent>>,
    ) -> Result<Option<i32>, Fault> {
        let before = Instant::now();
        let exit = self.run(stopper, "sweep");
        if exit != Ok(None) {
            return exit;
        }
        let second = Duration::from_secs(1);
        let armed = stopper.deadline.expect("the run arms its deadline");
        assert!(
            armed >= before + second && armed <= Instant::now(),
            "a run that starts no command armed its deadline inside the run and saw it pass"
        );
        assert!(
            stopper.deadline_fired() && stopper.signal().is_none() && stopper.kill_at.is_none(),
            "a run that starts no command stops at its deadline alone"
        );
        assert!(
            self.path("sweep.out").is_file() && self.path("sweep.err").is_file(),
            "the deadline passed behind the capture files, ahead of the start"
        );
        assert!(
            !self.path("ready").exists() && sent.lock().expect("the record").is_empty(),
            "a run that starts no command sends no signal"
        );
        let mut command = Command::new(self.path("campaign"));
        command.arg("sweep").current_dir(&self.0.0);
        command.stdin(Stdio::null()).stdout(Stdio::null());
        command.stderr(Stdio::null());
        let environ = vec![(OsString::from("KEPT"), OsString::from("kept"))];
        let mut command = started(command, &environ, true).expect("the start");
        *stopper = Stopper::within(stopper.interrupt, &stopper.deadline_s, stopper.stop_wait);
        stopper.deadline = Some(Instant::now() + second);
        match stopper.followed(&mut command) {
            Ok(exit) => Ok(Some(exit)),
            Err(error) => {
                ended(&command, Reach::Group).expect("the command is killed and reaped");
                Err(Fault::Os(error))
            }
        }
    }
}

fn seconds(seconds: u64) -> Integer {
    Integer::from(seconds)
}

/// `met` polls `holds` until it is true or 20 seconds have passed, and returns its last answer.
fn met(mut holds: impl FnMut() -> bool) -> bool {
    let cutoff = Instant::now() + Duration::from_secs(20);
    while !holds() && Instant::now() < cutoff {
        std::thread::sleep(Duration::from_millis(5));
    }
    holds()
}

/// One `pidfd_send_signal` of a watched thread: its signal, the instant at which the listener's
/// thread took the report while the kernel held the watched thread ahead of the send, and the
/// instant at which that thread answered and the send went on.
type Sent = (i32, Instant, Instant);

/// `watched` reports each `pidfd_send_signal` the calling thread makes from here on to a
/// listener and returns the record that the listener's thread keeps of them. The stopper sends
/// each SIGTERM, and the command's own SIGKILL, through that call on the thread that runs it, so
/// the record counts what the stopper sent whatever the stand-in had the time to write. The
/// listener's thread starts with SIGINT, SIGTERM and SIGHUP blocked, so a stop signal of the
/// case ends none of its calls.
///
/// The kernel holds the calling thread ahead of a reported send until the listener's thread has
/// answered, and that thread answers a SIGTERM behind a wait. At the first one it waits until
/// the stand-in of `bench` has written `ready`, its trap standing, and then runs `first` with
/// the instant of the report: what `first` lays down is in place before the stopper looks again.
/// At each later one it waits until `answered` holds a line for each SIGTERM reported ahead of
/// it. The stand-in's loop copies `terms` to `answered` outside its trap, and a shell runs no
/// trap while that copy, a foreground command, runs: so `answered` holds no line of a trap that
/// has not ended. A wait on `terms` itself would let the next SIGTERM go behind the last command
/// of the trap and ahead of the trap's end, where bash drops it. The stand-in therefore answers
/// each SIGTERM but the last before the next one goes: two that went together would be one
/// pending SIGTERM to the kernel and one run of the trap to the shell. SIGKILL can cut the last
/// line alone.
///
/// Each wait ends after 20 seconds, and the send then goes on: the case reads what the record
/// and the stand-in's files then hold. The listener answers for 30 seconds from here, and the
/// kernel refuses a send behind that. The stopper returns that error for a SIGTERM, and the
/// case fails at its exit. It drops that error for the command's own SIGKILL, which it sends
/// behind the SIGKILL of the command's group, a call the listener does not see: the record
/// then holds no SIGKILL, and the case fails at its read of the record.
fn watched(bench: &Bench, first: impl FnOnce(Instant) + Send + 'static) -> Arc<Mutex<Vec<Sent>>> {
    let (ready, answered) = (bench.path("ready"), bench.path("answered"));
    let sent: Arc<Mutex<Vec<Sent>>> = Arc::default();
    let record = Arc::clone(&sent);
    let mut first = Some(first);
    let blocked = Blocked::new().expect("the stop signals are blocked");
    let answers = reporting(libc::SYS_pidfd_send_signal, move |_, words| {
        let signal = i32::try_from(words[1]).unwrap_or(0);
        let at = Instant::now();
        let sigterm = |sent: &&Sent| sent.0 == libc::SIGTERM;
        let ahead = record
            .lock()
            .expect("the record")
            .iter()
            .filter(sigterm)
            .count();
        if signal == libc::SIGTERM {
            if let Some(first) = first.take() {
                met(|| ready.exists());
                first(at);
            } else {
                let lines = || fs::read_to_string(&answered).map(|lines| lines.lines().count());
                met(|| lines().is_ok_and(|lines| lines >= ahead));
            }
        }
        let answered = (signal, at, Instant::now());
        record.lock().expect("the record").push(answered);
        continued()
    });
    drop((blocked, answers));
    sent
}

/// `sequence` gives the instants at which a record's SIGTERMs were reported, the instant at
/// which the last of them went on, and the instant at which its first SIGKILL was reported.
///
/// # Panics
///
/// `sequence` panics unless the record holds one SIGTERM or more and, behind them, SIGKILL
/// alone, once or more: the stopper sends SIGKILL again at each look that still finds the
/// command.
fn sequence(sent: &[Sent]) -> (Vec<Instant>, Instant, Instant) {
    let signals: Vec<i32> = sent.iter().map(|sent| sent.0).collect();
    let terms = signals
        .iter()
        .take_while(|signal| **signal == libc::SIGTERM);
    let (terms, kills) = sent.split_at(terms.count());
    let (Some(last), Some(kill)) = (terms.last(), kills.first()) else {
        panic!(
            "the stopper sent the signals {signals:?}, with no SIGTERM ahead or no SIGKILL behind"
        );
    };
    assert!(
        kills.iter().all(|sent| sent.0 == libc::SIGKILL),
        "the stopper sent the signals {signals:?}, with another signal behind the first SIGKILL"
    );
    (terms.iter().map(|sent| sent.1).collect(), last.2, kill.1)
}

/// Whether `terms` holds a line for each of `sigterms` SIGTERMs, or for each but the last.
fn written(bench: &Bench, sigterms: usize) -> bool {
    let lines = bench.file("terms").lines().count();
    lines == sigterms || lines + 1 == sigterms
}

/// `kept` asserts that SIGKILL was due one `wait` behind the first SIGTERM and went then.
/// `since` is an instant no later than the first SIGTERM's cause, and `sent` what [`sequence`]
/// gives. The stopper reads its clock for the due instant ahead of the first send, so a later
/// SIGTERM that moved the due instant would leave it more than `wait` behind the first one's
/// report. SIGKILL goes no sooner than due. It goes less than one `wait` behind the later of
/// the due instant and the last SIGTERM's send, which the listener may have held past the due
/// instant: that bound holds the host, to no more than it holds the stopper, as the bound of
/// [`prompt`] does.
fn kept(
    stopper: &Stopper<'_>,
    wait: Duration,
    since: Instant,
    sent: &(Vec<Instant>, Instant, Instant),
) {
    let (terms, released, killed) = sent;
    let due = stopper.kill_at;
    let due = due.expect("the first SIGTERM sets the instant of SIGKILL");
    assert!(
        due >= since + wait,
        "SIGKILL was due less than {wait:?} behind the first SIGTERM's cause"
    );
    assert!(
        due <= terms[0] + wait,
        "SIGKILL was due more than {wait:?} behind the first SIGTERM"
    );
    assert!(
        *killed >= due,
        "SIGKILL went ahead of the instant it was due"
    );
    let late = killed.saturating_duration_since(due.max(*released));
    assert!(
        late < wait,
        "SIGKILL went {late:?} behind its due instant and the last SIGTERM, under a stop wait of \
         {wait:?}"
    );
}

/// `prompt` asserts that the stopper reported its first SIGTERM less than one `wait` behind
/// `cause`, the instant of the deadline or of the delivery that the SIGTERM answers. `sent` is
/// what [`sequence`] gives. A stopper that looks at its command too seldom fails here; one whose
/// first SIGTERM is late by less than `wait` passes.
fn prompt(wait: Duration, cause: Instant, sent: &(Vec<Instant>, Instant, Instant)) {
    let behind = sent.0[0].saturating_duration_since(cause);
    assert!(
        behind < wait,
        "the first SIGTERM went {behind:?} behind its cause, under a stop wait of {wait:?}"
    );
}

/// The command records each SIGTERM it gets in `terms`, and a member of its group records each one
/// it gets in `group-terms`. Both run until SIGKILL. The command writes `ready` once both traps
/// stand. Its last loop copies `terms` to `answered`, outside the trap, for [`watched`]. The
/// command ends with exit 3 where one of its own pauses or copies fails.
const SLEEPER: &str = r#"trap 'echo term >> "$PWD/terms"' TERM
(trap 'echo term >> "$PWD/group-terms"' TERM; : > "$PWD/member"
 while :; do /usr/bin/sleep 0.05; done) &
echo "$!" > "$PWD/sleeper"
while [ ! -f "$PWD/member" ]; do /usr/bin/sleep 0.02 || exit 3; done
: > "$PWD/ready"
while :; do /usr/bin/sleep 0.05 || exit 3
 [ ! -f "$PWD/terms" ] || /usr/bin/cp "$PWD/terms" "$PWD/answered" || exit 3; done"#;

/// The background subshell inherits the command's SIGTERM disposition, so both ignore SIGTERM.
const STRAYS: &str = r#"trap '' TERM
(i=0; while [ "$i" -lt 2400 ]; do /usr/bin/sleep 0.05; i=$((i+1)); done) &
: > "$PWD/ready"
i=0; while [ "$i" -lt 2400 ]; do /usr/bin/sleep 0.05; i=$((i+1)); done"#;

const STAMPED: &str = r#"trap 'read -r at rest < /proc/uptime; echo "$at" >> "$PWD/term-ups"' TERM
read -r up idle < /proc/uptime; echo "$up" > "$PWD/ready"
i=0; while [ "$i" -lt 2400 ]; do /usr/bin/sleep 0.05 || exit 3; i=$((i+1)); done"#;

/// The uptime that `file` holds as its one line, the line feed included: a stamp of the
/// stand-in of [`STAMPED`] once it is whole.
fn stamp(file: &str) -> Option<Duration> {
    file.strip_suffix('\n').and_then(uptime)
}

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

/// The stopper's SIGKILL of the command's group is held until the stand-in's trap has written
/// its stamp whole, the line with its line feed that the case then reads, so the case reads no
/// half of a stamp whatever the host's pace and however the shell writes the line: a shell runs
/// its trap only behind its foreground command. The case runs in a process of its own, where
/// the listener's filter stays with the case.
#[test]
fn the_deadlines_sigterm_comes_no_sooner_than_the_deadline_to_a_stand_in_whose_trap_stands() {
    let name =
        "the_deadlines_sigterm_comes_no_sooner_than_the_deadline_to_a_stand_in_whose_trap_stands";
    if !crate::chaos_harness::tests::alone(module_path!(), name) {
        return;
    }
    let bench = Bench::new(STAMPED);
    let mut command = Command::new(bench.path("campaign"));
    command.current_dir(&bench.0.0).stdin(Stdio::null());
    command.stdout(Stdio::null()).stderr(Stdio::null());
    let mut command = started(command, &Vec::new(), true).expect("the start");
    let stood = bench.ready();
    let wait = Duration::from_secs(1);
    let interrupt = Interrupt::new();
    let mut stopper = Stopper::within(&interrupt, &seconds(1), wait);
    let stamped = bench.path("term-ups");
    let blocked = Blocked::new().expect("the stop signals are blocked");
    let held = reporting(libc::SYS_kill, move |_, _| {
        met(|| fs::read_to_string(&stamped).is_ok_and(|file| stamp(&file).is_some()));
        continued()
    });
    drop((blocked, held));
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
    let read = |name: &str| {
        let file = bench.file(name);
        stamp(&file).unwrap_or_else(|| panic!("{name} holds {file:?}, which is no one uptime"))
    };
    let (ready, term) = (read("ready"), read("term-ups"));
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
/// SIGKILL ends, and its `killpg` reaches the group of a command that runs. The stopper is held
/// at the deadline's SIGTERM until both traps stand. Where the host uses up the run's deadline
/// ahead of the start, [`Bench::live_deadline`] holds the same on a command started ahead of
/// the arming.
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
    let sent = watched(&bench, |_| ());
    assert_eq!(bench.live_deadline(&mut stopper, &sent), Ok(Some(0)));
    let sends = sequence(&sent.lock().expect("the record"));
    assert_eq!(sends.0.len(), 1, "the deadline sends SIGTERM once");
    assert!(
        written(&bench, 1),
        "the command got no SIGTERM but the deadline's: {:?}",
        bench.file("terms")
    );
    assert!(
        wait_gone(&bench.file("sleeper")),
        "the command's group got SIGKILL"
    );
    let found = action().expect("SIGCHLD's action reads");
    assert_eq!(found.sa_sigaction, libc::SIG_IGN);
    let mut stopper = Stopper::new(&interrupt, &seconds(3600));
    assert_eq!(quick.run(&mut stopper, "listing"), Ok(Some(0)));
}

/// The stopper is held at the deadline's SIGTERM until both traps stand, so the stand-in's
/// start counts against no limit of the case. That wait ends at its bound, and the case
/// requires that both traps stood when the SIGTERM went on: a group's member that does not run
/// yet takes no SIGTERM from a stopper that signals the group, and would record none. The
/// command's fork counts against the run's deadline: where the host uses that second up ahead
/// of the start, the run starts no command, and [`Bench::live_deadline`] holds the case's
/// assertions on a command started ahead of the arming. The case does not bound the deadline's
/// SIGTERM from above: on a loaded host a correct stopper's report of it came later than the
/// stop wait of 0.4 s behind the deadline, while SIGKILL kept its bound. [`prompt`] holds that
/// bound in two cases with a longer stop wait. The case runs in a process of its own, where a
/// fork copies that process's page tables alone.
#[test]
fn the_deadline_sends_sigterm_to_the_command_alone_and_later_sigkill_to_its_group() {
    let name = "the_deadline_sends_sigterm_to_the_command_alone_and_later_sigkill_to_its_group";
    if !crate::chaos_harness::tests::alone(module_path!(), name) {
        return;
    }
    let bench = Bench::new(SLEEPER);
    let interrupt = Interrupt::new();
    let wait = Duration::from_millis(400);
    let mut stopper = Stopper::within(&interrupt, &seconds(1), wait);
    let stood = Arc::new(AtomicBool::new(false));
    let (ready, seen) = (bench.path("ready"), Arc::clone(&stood));
    let sent = watched(&bench, move |_| {
        seen.store(ready.exists(), Ordering::SeqCst)
    });
    assert_eq!(bench.live_deadline(&mut stopper, &sent), Ok(Some(-9)));
    let sends = sequence(&sent.lock().expect("the record"));
    let deadline = stopper.deadline.expect("the run sets its deadline");
    kept(&stopper, wait, deadline, &sends);
    assert!(
        stood.load(Ordering::SeqCst),
        "both traps stood when the deadline's SIGTERM went on"
    );
    assert_eq!(sends.0.len(), 1, "the deadline sends SIGTERM once");
    assert!(
        written(&bench, 1),
        "the command got no SIGTERM but the deadline's: {:?}",
        bench.file("terms")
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

/// The first command starts the deadline's clock, an hour long, so that it ends ahead of the
/// deadline on any host. It writes `listed` and then waits until the case has written
/// `listed-seen`, ahead of its pause. A thread of the case takes an instant only where it saw
/// `listed`, writes `listed-seen` behind it, and gives up where the run returns with no such
/// file: so the instant lies between the first command's start and its end on any host, and
/// the case requires it before it compares. It reads the clock's start against that instant: a
/// clock that started at the command's end would stand behind it. The case then moves the
/// deadline both commands share close ahead: four times as far off as the first command took,
/// no nearer than 1 s and no farther than 5 s, which the second command's pause of 60 s
/// outlasts. It requires that the second command neither moves that deadline nor outlives it:
/// the stopper ends the command by one SIGTERM, no sooner than the shared deadline and less
/// than 5 s behind it, or starts none where the host let the deadline pass first, and then no
/// `ready` of that command stands. A second command that ends by itself fails the case. The
/// case runs in a process of its own, where a fork copies that process's page tables alone.
#[test]
fn the_deadline_bounds_the_commands_together_from_the_first_ones_start() {
    let name = "the_deadline_bounds_the_commands_together_from_the_first_ones_start";
    if !crate::chaos_harness::tests::alone(module_path!(), name) {
        return;
    }
    let body = r#"case "$1" in listing) : > "$PWD/listed"
 while [ ! -f "$PWD/listed-seen" ]; do /usr/bin/sleep 0.02 || exit 3; done
 /usr/bin/sleep 0.3;;
*) : > "$PWD/ready"; exec /usr/bin/sleep 60;; esac"#;
    let bench = Bench::new(body);
    let interrupt = Interrupt::new();
    let hour = Duration::from_secs(3600);
    let mut stopper = Stopper::new(&interrupt, &seconds(3600));
    let returned = AtomicBool::new(false);
    let before = Instant::now();
    let (exit, listed) = std::thread::scope(|scope| {
        let listed = scope.spawn(|| {
            while !bench.path("listed").exists() {
                if returned.load(Ordering::SeqCst) {
                    return None;
                }
                std::thread::sleep(Duration::from_millis(5));
            }
            let seen = Instant::now();
            fs::write(bench.path("listed-seen"), "").expect("the answer to the first command");
            Some(seen)
        });
        let exit = bench.run(&mut stopper, "listing");
        returned.store(true, Ordering::SeqCst);
        (exit, listed.join().expect("the thread that answers"))
    });
    let took = before.elapsed();
    assert_eq!(exit, Ok(Some(0)));
    let listed = listed.expect("the first command wrote its file ahead of its end");
    let armed = stopper.deadline;
    let armed = armed.expect("the first command starts the deadline's clock");
    assert!(
        armed >= before + hour && armed <= listed + hour,
        "the deadline's clock starts with the first command, ahead of that command's work"
    );
    assert!(!stopper.stopped());
    let (near, far) = (Duration::from_secs(1), Duration::from_secs(5));
    let shared = Instant::now() + took.saturating_mul(4).clamp(near, far);
    stopper.deadline = Some(shared);
    let sent = watched(&bench, |_| ());
    let exit = bench.run(&mut stopper, "sweep");
    let sent = sent.lock().expect("the record").clone();
    assert_eq!(
        stopper.deadline,
        Some(shared),
        "the second command moved the deadline both share"
    );
    assert!(stopper.deadline_fired());
    if exit == Ok(None) {
        assert!(
            Instant::now() >= shared && sent.is_empty() && !bench.path("ready").exists(),
            "no command starts past the deadline both share"
        );
        return;
    }
    assert_eq!(exit, Ok(Some(-15)));
    assert!(
        matches!(sent[..], [(libc::SIGTERM, at, _)] if at >= shared && at < shared + far),
        "the second command gets one SIGTERM, no sooner than the deadline both share and less \
         than {far:?} behind it: {sent:?}"
    );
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

/// The case sends its first signal once the stand-in's traps stand, and two more while the
/// stopper is held at the SIGTERM of the first, so the two wait in one look. The run's deadline
/// lies an hour off, and the case reads it behind the run at an instant that has passed: a
/// deadline that passes during the run can pass ahead of the stand-in's readiness, which takes
/// as long as the host gives it. The case runs in a process of its own, where a fork copies
/// that process's page tables alone and the listener's filter stays with the case.
#[test]
fn each_stop_signal_sends_sigterm_and_sigkill_follows_the_first_one_by_the_stop_wait() {
    static SIGNALS: Interrupt = Interrupt::new();
    let name = "each_stop_signal_sends_sigterm_and_sigkill_follows_the_first_one_by_the_stop_wait";
    if !crate::chaos_harness::tests::alone(module_path!(), name) {
        return;
    }
    let bench = Bench::new(SLEEPER);
    let wait = Duration::from_millis(1200);
    let mut stopper = Stopper::within(&SIGNALS, &seconds(3600), wait);
    let sent = watched(&bench, |_| {
        SIGNALS.record(libc::SIGINT);
        SIGNALS.record(libc::SIGINT);
    });
    let (exit, first) = std::thread::scope(|scope| {
        let signal = scope.spawn(|| {
            assert!(bench.ready(), "the stand-in's traps stand");
            let first = Instant::now();
            SIGNALS.record(libc::SIGINT);
            first
        });
        let exit = bench.run(&mut stopper, "sweep");
        (exit, signal.join().expect("the first signal"))
    });
    let sent = sent.lock().expect("the record").clone();
    assert_eq!(exit, Ok(Some(-9)));
    let sends = sequence(&sent);
    assert_eq!(
        (SIGNALS.deliveries(), sends.0.len()),
        (3, 3),
        "each stop signal sends SIGTERM, also two that one look finds"
    );
    assert!(
        written(&bench, 3),
        "the command got each SIGTERM: {:?}",
        bench.file("terms")
    );
    kept(&stopper, wait, first, &sends);
    prompt(wait, first, &sends);
    assert!(wait_gone(&bench.file("sleeper")));
    assert_eq!(
        bench.file("group-terms"),
        "",
        "SIGTERM goes to the command, not to its group"
    );
    assert_eq!(stopper.signal(), Some(libc::SIGINT));
    stopper.deadline = Some(Instant::now());
    assert!(
        !stopper.late(),
        "a run a signal stopped fires no deadline behind it"
    );
    assert_eq!(
        stopper.reason().as_deref(),
        Some("run_scenario: stopped by signal 2")
    );
}

/// The case records its signal while the stopper is held at the deadline's SIGTERM, so the
/// signal stands behind the deadline whatever the host's pace. The command's fork counts
/// against the run's deadline: where the host uses that second up ahead of the start,
/// [`Bench::live_deadline`] holds the case's assertions on a command started ahead of the
/// arming. The case runs in a process of its own, where a fork copies that process's page
/// tables alone.
#[test]
fn a_signal_behind_the_deadline_is_the_runs_reason_and_leaves_the_deadline_fired() {
    static SIGNALS: Interrupt = Interrupt::new();
    let name = "a_signal_behind_the_deadline_is_the_runs_reason_and_leaves_the_deadline_fired";
    if !crate::chaos_harness::tests::alone(module_path!(), name) {
        return;
    }
    let bench = Bench::new(SLEEPER);
    let mut stopper = Stopper::within(&SIGNALS, &seconds(1), Duration::from_millis(1200));
    let sent = watched(&bench, |_| SIGNALS.record(libc::SIGTERM));
    let exit = bench.live_deadline(&mut stopper, &sent);
    let sent = sent.lock().expect("the record").clone();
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
    let sends = sequence(&sent);
    assert_eq!(
        sends.0.len(),
        2,
        "the deadline and the signal each send SIGTERM"
    );
    assert!(
        written(&bench, 2),
        "the command got each SIGTERM: {:?}",
        bench.file("terms")
    );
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

/// The stop wait of the cases of [`stopped_by`].
const STOP: Duration = Duration::from_millis(1500);

/// `stopped_by` runs the command `body` under the handlers a run installs, with a stop wait of
/// [`STOP`], and returns its exit, the stopper, the bench, an instant ahead of the run and the
/// record of [`watched`], to which it hands `first`. The command and `first` send this process
/// its stop signals, so each case runs in a process of its own. `body` stands behind a trap
/// that writes one line into `terms` for each SIGTERM and behind the write of `ready`, and
/// ahead of a loop that runs until SIGKILL, copies `terms` to `answered` for [`watched`] and
/// ends the script with exit 3 where its pause or its copy fails. A run with a deadline of 1 s
/// goes through [`Bench::live_deadline`].
fn stopped_by(
    body: &str,
    deadline_s: u64,
    first: impl FnOnce(Instant) + Send + 'static,
) -> (
    Result<Option<i32>, Fault>,
    Stopper<'static>,
    Bench,
    Instant,
    Vec<Sent>,
) {
    let script = format!(
        "trap 'echo term >> \"$PWD/terms\"' TERM\n: > \"$PWD/ready\"\n{body}\n\
         while :; do /usr/bin/sleep 0.05 || exit 3\n \
         [ ! -f \"$PWD/terms\" ] || /usr/bin/cp \"$PWD/terms\" \"$PWD/answered\" || exit 3; done"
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
    let mut stopper = Stopper::within(&process::INTERRUPT, &seconds(deadline_s), STOP);
    let sent = watched(&bench, first);
    let started = Instant::now();
    let exit = if deadline_s == 1 {
        bench.live_deadline(&mut stopper, &sent)
    } else {
        bench.run(&mut stopper, "sweep")
    };
    let sent = sent.lock().expect("the record").clone();
    (exit, stopper, bench, started, sent)
}

/// `delivered` sends this process `signal` and waits until the handlers have recorded `count`
/// deliveries in all and stored `signal` as the last one. The kernel then holds no pending
/// signal of that number for a later one to be merged with, and no handler stands between its
/// record of the delivery and its store of the signal when the next signal goes or the run
/// returns.
fn delivered(signal: i32, count: usize) -> bool {
    // SAFETY: `kill` and `getpid` take integers alone and read no memory of the caller.
    let sent = unsafe { libc::kill(libc::getpid(), signal) };
    let stored = || LAST.load(Ordering::SeqCst) == signal;
    sent == 0 && met(|| process::INTERRUPT.deliveries() >= count && stored())
}

/// The command sends INT by itself. While the stopper is held at the SIGTERM of that signal,
/// the case sends HUP and TERM, and a second HUP once three quarters of the stop wait have
/// passed behind that SIGTERM's report: so three deliveries wait in one look, the last of them
/// late in the grace, and none of the three stands ahead of the stopper's first look, where the
/// stopper sends one SIGTERM for all that stand. The frozen script's stopper gave for four
/// deliveries: exit -9, signal 1, no deadline fired, one SIGTERM for each delivery and SIGKILL
/// 1.5 s behind the first signal.
#[test]
fn each_delivery_sends_one_sigterm_and_the_last_signal_is_the_runs_as_in_the_script() {
    let name = "each_delivery_sends_one_sigterm_and_the_last_signal_is_the_runs_as_in_the_script";
    if !crate::chaos_harness::tests::alone(module_path!(), name) {
        return;
    }
    let (exit, stopper, bench, started, sent) = stopped_by(r#"kill -INT "$PPID""#, 3600, |first| {
        delivered(libc::SIGHUP, 2);
        delivered(libc::SIGTERM, 3);
        let late = first + STOP * 3 / 4;
        std::thread::sleep(late.saturating_duration_since(Instant::now()));
        delivered(libc::SIGHUP, 4);
    });
    assert_eq!(exit, Ok(Some(-9)));
    assert_eq!(stopper.signal(), Some(libc::SIGHUP));
    assert!(!stopper.deadline_fired());
    let sends = sequence(&sent);
    assert_eq!(
        (process::INTERRUPT.deliveries(), sends.0.len()),
        (4, 4),
        "each delivery sends one SIGTERM, also three that one look finds late in the grace"
    );
    assert!(
        written(&bench, 4),
        "the command got each SIGTERM: {:?}",
        bench.file("terms")
    );
    assert_eq!(
        stopper.reason().as_deref(),
        Some("run_scenario: stopped by signal 1")
    );
    kept(&stopper, STOP, started, &sends);
}

/// The command sends INT by itself. The run's deadline lies an hour off, and the case reads it
/// behind the run at an instant that has passed: a deadline that passes during the run can pass
/// ahead of the command's signal, which comes as soon as the host starts the command. The
/// frozen script's stopper gave for a signal ahead of the deadline: exit -9, signal 2, no
/// deadline fired, one SIGTERM and SIGKILL 1.5 s behind the signal.
#[test]
fn a_signal_ahead_of_the_deadline_keeps_the_deadline_unfired_as_in_the_script() {
    let name = "a_signal_ahead_of_the_deadline_keeps_the_deadline_unfired_as_in_the_script";
    if !crate::chaos_harness::tests::alone(module_path!(), name) {
        return;
    }
    let (exit, mut stopper, bench, started, sent) =
        stopped_by(r#"kill -INT "$PPID""#, 3600, |_| ());
    assert_eq!(exit, Ok(Some(-9)));
    assert_eq!(stopper.signal(), Some(libc::SIGINT));
    assert!(!stopper.deadline_fired());
    let sends = sequence(&sent);
    assert_eq!(sends.0.len(), 1, "the signal sends the one SIGTERM");
    assert!(
        written(&bench, 1),
        "the command got no SIGTERM but the signal's: {:?}",
        bench.file("terms")
    );
    kept(&stopper, STOP, started, &sends);
    stopper.deadline = Some(Instant::now());
    assert!(
        !stopper.late(),
        "a deadline that passes behind the signal stays unfired"
    );
}

/// The case sends HUP while the stopper is held at the deadline's SIGTERM, so the signal stands
/// behind the deadline whatever the host's pace. The frozen script's stopper gave for a signal
/// behind a deadline of 1 s: exit -9, the deadline fired, signal 1, one SIGTERM for the
/// deadline and one for the signal, and SIGKILL 1.5 s behind the deadline.
#[test]
fn a_signal_behind_the_deadline_sends_a_second_sigterm_and_keeps_the_first_grace() {
    let name = "a_signal_behind_the_deadline_sends_a_second_sigterm_and_keeps_the_first_grace";
    if !crate::chaos_harness::tests::alone(module_path!(), name) {
        return;
    }
    let (exit, stopper, bench, _, sent) = stopped_by("", 1, |_| {
        delivered(libc::SIGHUP, 1);
    });
    assert_eq!(exit, Ok(Some(-9)));
    assert_eq!(stopper.signal(), Some(libc::SIGHUP));
    assert!(stopper.deadline_fired());
    let sends = sequence(&sent);
    assert_eq!(
        sends.0.len(),
        2,
        "the deadline and the signal each send SIGTERM"
    );
    assert!(
        written(&bench, 2),
        "the command got each SIGTERM: {:?}",
        bench.file("terms")
    );
    assert_eq!(
        stopper.reason().as_deref(),
        Some("run_scenario: stopped by signal 1")
    );
    let deadline = stopper.deadline.expect("the run sets its deadline");
    kept(&stopper, STOP, deadline, &sends);
    prompt(STOP, deadline, &sends);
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
