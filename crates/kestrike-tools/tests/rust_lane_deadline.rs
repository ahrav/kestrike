//! The cases of the lane script's `step`, `deadline`, `stop_group`, `drain_group` and
//! `on_signal`. Five cases cut those functions out of `scripts/rust-lane.sh`, join them into a
//! program for `bash -c` and start that shell under the environment [`Lane::command`] gives it.
//! Each signal those five log is one their shell sends, and past its bound a shell gets `SIGKILL`
//! by its own id alone. The [`Lane`] of a case lives until its last assertion, and its drop ends
//! each process its scans find and pin with the case's marker. The other cases drive this file's
//! helpers on planted inputs, and one starts the `toolchains` lane through [`Lane::start`], whose
//! runner sends the lane's group `SIGKILL` once the lane has ended, with `COPY_PID` naming an
//! unmarked bystander that the case holds, releases and reaps itself.

#![cfg(target_os = "linux")]

use std::ffi::OsString;
use std::fs::{self, DirBuilder, File};
use std::io::{self, Read, Write};
use std::os::fd::AsRawFd;
use std::os::unix::fs::DirBuilderExt;
use std::os::unix::process::CommandExt;
use std::panic::{self, AssertUnwindSafe};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

use kestrike_tools::shell;
use kestrike_tools::text::Text;

use crate::pre_push_checks::push::{Run, signal, top, which};
use crate::restart::{executable, waitable};
use crate::rust_lane::{Lane, led_by, scanned};

/// The bound, on the monotonic clock, of a stopped shell's run, of each row of the starting case,
/// of [`await_untracked`], of the timer control's wait for `timing`, and of the `COPY_PID` case
/// from one reading before the lane's start through the bystander's end. Each wait passes or
/// fails by the event it waits for, and the bound ends a hang.
const HANG: Duration = Duration::from_secs(120);

/// The bound of the steps' shell, on the monotonic clock from a reading before its start.
const STEPS: Duration = Duration::from_secs(120);

/// The bound of each shell of the drained deadline's case, on the monotonic clock from a reading
/// before its start.
const DRAINED: Duration = Duration::from_secs(90);

/// The pause between two looks of this file's polls: at a shell, a child, a file or the scan.
const LOOK: Duration = Duration::from_millis(10);

/// Where a shell's standard output and standard error go.
#[derive(Clone, Copy)]
enum Streams {
    Piped,
    Null,
}

pub(crate) fn lane_script() -> String {
    let path = top().join("scripts/rust-lane.sh");
    fs::read_to_string(&path).unwrap_or_else(|error| panic!("{}: {error}", path.display()))
}

/// `cut` returns each function `names` lists, in that order, from the text `\nNAME() {` of
/// `script` through the next `\n}\n`. It panics if either delimiter is missing.
pub(crate) fn cut(script: &str, names: &[&str]) -> String {
    names
        .iter()
        .map(|name| {
            let opening = format!("\n{name}() {{");
            let (_, after) = script
                .split_once(&opening)
                .unwrap_or_else(|| panic!("the lane script defines {name}"));
            let (body, _) = after
                .split_once("\n}\n")
                .unwrap_or_else(|| panic!("{name} of the lane script ends at a line `}}` alone"));
            format!("{name}() {{{body}\n}}\n")
        })
        .collect()
}

/// `quoted` writes `word` as one word of a shell program, inside `'...'` where it holds a code
/// point outside `_@%+=:,./-`, ASCII letters and digits.
fn quoted(word: &str) -> String {
    shell::join(&[Text::from(word)]).to_string()
}

/// `quoted_path` writes `path` as one word of a shell program. It panics where `path` is not
/// UTF-8, since the program it joins is a `String`.
fn quoted_path(path: &Path) -> String {
    let text = path
        .to_str()
        .unwrap_or_else(|| panic!("{} is not UTF-8", path.display()));
    quoted(text)
}

/// `lines_of` splits `text` at each line boundary that Python's `str.splitlines` names.
fn lines_of(text: &str) -> Vec<String> {
    Text::from(text)
        .splitlines()
        .iter()
        .map(Text::to_string)
        .collect()
}

fn directory(lane: &Lane, name: &str) -> PathBuf {
    let path = lane.path(name);
    DirBuilder::new()
        .mode(0o700)
        .create(&path)
        .unwrap_or_else(|error| panic!("{}: {error}", path.display()));
    path
}

/// `ahead` puts `directory` in front of the search path `rest`. It panics where `directory`
/// holds a `:`, which would split it into two entries.
fn ahead(directory: &Path, rest: OsString) -> OsString {
    assert!(
        !directory.as_os_str().as_encoded_bytes().contains(&b':'),
        "{} holds a colon",
        directory.display()
    );
    let mut path = OsString::from(directory);
    path.push(":");
    path.push(rest);
    path
}

fn bash(lane: &Lane, program: &str) -> Command {
    let mut command = lane.command("bash");
    command.args(["-c", program]).stdin(Stdio::null());
    command
}

fn drained(stream: Option<impl Read + Send + 'static>) -> Option<JoinHandle<Vec<u8>>> {
    stream.map(|mut stream| {
        thread::spawn(move || {
            let mut bytes = Vec::new();
            stream
                .read_to_end(&mut bytes)
                .expect("the shell's stream reads");
            bytes
        })
    })
}

fn joined(reader: Option<JoinHandle<Vec<u8>>>) -> String {
    let bytes = reader.map_or_else(Vec::new, |reader| {
        reader.join().expect("the stream's reader ends")
    });
    String::from_utf8(bytes).expect("the shell's stream is UTF-8")
}

/// `waited` starts `command` and returns once the shell has exited and both stream readers have
/// finished. Each poll reads the shell's status and the readers' state and then compares the time
/// elapsed since a reading taken before the start with `limit`. When a poll reads `limit` as
/// elapsed, `waited` panics with `reason`, a run that poll found complete included, and the
/// unwinding drops the [`HeldChild`].
///
/// # Panics
///
/// `waited` panics where [`waitable`] fails, where the shell cannot start or be waited for, where
/// a stream contains invalid UTF-8, and when a poll reads `limit` as elapsed.
fn waited(mut command: Command, streams: Streams, limit: Duration, reason: &str) -> Run {
    let (out, err) = match streams {
        Streams::Piped => (Stdio::piped(), Stdio::piped()),
        Streams::Null => (Stdio::null(), Stdio::null()),
    };
    let begun = Instant::now();
    let mut shell = started(command.stdout(out).stderr(err));
    let child = &mut shell.0;
    let stdout = drained(child.stdout.take());
    let stderr = drained(child.stderr.take());
    loop {
        let status = child.try_wait().expect("the shell is waited for");
        let read = [&stdout, &stderr]
            .iter()
            .all(|reader| reader.as_ref().is_none_or(JoinHandle::is_finished));
        let complete = status.filter(|_| read);
        if let Some(status) = settled(complete, begun.elapsed(), limit, reason) {
            return Run {
                code: status.code(),
                stdout: joined(stdout),
                stderr: joined(stderr),
            };
        }
        thread::sleep(LOOK);
    }
}

/// `settled` returns `sample`, a poll's reading, where `elapsed`, measured after that reading, is
/// under `limit`, and panics with `reason` otherwise. A poll that calls it accepts an event only
/// when it observes the event inside the bound.
fn settled<T>(sample: Option<T>, elapsed: Duration, limit: Duration, reason: &str) -> Option<T> {
    assert!(elapsed < limit, "{reason}: the wait passed {limit:?}");
    sample
}

/// `HeldChild` is the waiter of a child the case starts. On drop it tries `SIGKILL` where
/// `try_wait` returns `Ok(None)`. It always calls `wait` and ignores the results of `kill` and
/// `wait`.
struct HeldChild(Child);

impl Drop for HeldChild {
    fn drop(&mut self) {
        if matches!(self.0.try_wait(), Ok(None)) {
            let _ = self.0.kill();
        }
        let _ = self.0.wait();
    }
}

/// `started` checks [`waitable`] ahead of the spawn, so the child stays unreaped until its
/// [`HeldChild`] waits for it.
fn started(command: &mut Command) -> HeldChild {
    waitable().unwrap_or_else(|why| panic!("the child is not started: {why}"));
    HeldChild(command.spawn().expect("the child starts"))
}

/// `adopting` makes the shell `command` starts the reaper of its orphaned descendants, so the
/// shell reaps a member of a group whose leader it reaped and a scan of the process table finds
/// the group empty once its last member has exited.
fn adopting(command: &mut Command) {
    let (on, unused): (libc::c_ulong, libc::c_ulong) = (1, 0);
    // SAFETY: between fork and exec the closure calls `prctl`, which is async-signal-safe, reads
    // its four variadic operands as `unsigned long` values, touches no memory of the parent and
    // sets one flag of the child; `last_os_error` reads `errno` alone.
    unsafe {
        command.pre_exec(move || {
            if libc::prctl(libc::PR_SET_CHILD_SUBREAPER, on, unused, unused, unused) != 0 {
                return Err(io::Error::last_os_error());
            }
            Ok(())
        });
    }
}

/// `tracked` is each process [`scanned`] finds with `lane`'s marker, with its command line: the
/// arguments joined by spaces and trimmed by the rules of Python's `str.strip`. For each id it
/// opens `/proc/<id>` once and reads `environ` and `cmdline` through that descriptor, which keeps
/// naming the process the open found when the kernel gives its id to another, so [`listed`] judges
/// the marker and the command line of one process. An open that fails with an error [`left`]
/// names skips the id; any other failed open panics.
pub(crate) fn tracked(lane: &Lane) -> Vec<(libc::pid_t, String)> {
    let token = format!("RUNNER_TRACKING_ID={}", lane.marker()).into_bytes();
    let found = scanned(lane.marker()).expect("/proc lists");
    found
        .into_iter()
        .filter_map(|pid| {
            let path = format!("/proc/{pid}");
            let held = match File::open(&path) {
                Ok(held) => held,
                Err(error) if left(&error) => return None,
                Err(error) => panic!("{path}: {error}"),
            };
            let through =
                |name: &str| fs::read(format!("/proc/self/fd/{}/{name}", held.as_raw_fd()));
            listed(&path, through("environ"), || through("cmdline"), &token)
                .map(|listed| (pid, listed))
        })
        .collect()
}

/// `left` is true for `ENOENT` and `ESRCH`, the errors of a read of a process that has left.
fn left(error: &io::Error) -> bool {
    error.kind() == io::ErrorKind::NotFound || error.raw_os_error() == Some(libc::ESRCH)
}

/// `listed` is the command line of the process at `path` from its `environ` read and its
/// `cmdline` read, where `environ` holds the whole entry `token`. It calls `cmdline` only behind
/// a found `token`. It returns `None` for an `environ` without `token`, for a read error [`left`]
/// names, and for `EACCES` or `EPERM` on `environ`, the errors a process of another user gives;
/// it panics on any other read error.
fn listed(
    path: &str,
    environ: io::Result<Vec<u8>>,
    cmdline: impl FnOnce() -> io::Result<Vec<u8>>,
    token: &[u8],
) -> Option<String> {
    let environ = match environ {
        Ok(environ) => environ,
        Err(error)
            if left(&error) || matches!(error.raw_os_error(), Some(libc::EACCES | libc::EPERM)) =>
        {
            return None;
        }
        Err(error) => panic!("{path}/environ: {error}"),
    };
    if !environ.split(|&byte| byte == 0).any(|entry| entry == token) {
        return None;
    }
    let listed = match cmdline() {
        Ok(listed) => listed,
        Err(error) if left(&error) => return None,
        Err(error) => panic!("{path}/cmdline: {error}"),
    };
    let spaced: Vec<u8> = listed
        .iter()
        .map(|&byte| if byte == 0 { b' ' } else { byte })
        .collect();
    let text = String::from_utf8(spaced).expect("a command line is UTF-8");
    Some(Text::from(text).strip().to_string())
}

/// `await_untracked` looks every [`LOOK`] until [`scanned`] finds at most `left` processes with
/// `lane`'s marker or [`HANG`] has passed on the monotonic clock from its first look. A process sent
/// `TERM` or `KILL` can stand in `/proc` for as long as the host takes to run it once, so the caller
/// judges the processes that remain behind this wait.
pub(crate) fn await_untracked(lane: &Lane, left: usize) {
    let begun = Instant::now();
    while scanned(lane.marker()).expect("/proc lists").len() > left && begun.elapsed() < HANG {
        thread::sleep(LOOK);
    }
}

fn took(line: &str, name: &str, limit: Option<&str>) -> Option<u64> {
    let rest = line.strip_prefix(name)?.strip_prefix(" took ")?;
    let figure = match limit {
        None => rest.strip_suffix(" s")?,
        Some(limit) => rest.strip_suffix(&format!(" s of its {limit} deadline"))?,
    };
    let digits = digits(figure);
    digits.then(|| figure.parse().ok()).flatten()
}

fn digits(text: &str) -> bool {
    !text.is_empty() && text.bytes().all(|byte| byte.is_ascii_digit())
}

/// Each step prints its own whole seconds, with its deadline where its command is `deadline`, and
/// the step whose deadline passes fails the shell with `124` in `exit.txt`. The `EXIT` trap prints
/// the shell's own `$SECONDS`, so the five figures, read from the same counter, sum to no more
/// than that last figure, which the case takes as the bound of the sum.
#[test]
fn a_step_states_the_seconds_it_took_beside_its_deadline() {
    let lane = Lane::new();
    let functions = cut(
        &lane_script(),
        &[
            "absent",
            "reap",
            "stop_group",
            "drain_group",
            "on_signal",
            "deadline",
            "fail",
            "step",
        ],
    );
    let program = format!(
        "set -Eeuo pipefail\nmkdir -p \"$EVIDENCE\"\nCHILD= TIMER= STARTING=\n{functions}trap on_signal TERM INT\n\
         trap 'echo \"lines took $SECONDS s\"' EXIT\n\
         step slept sleep 5\nstep bounded deadline 20s true\nstep plain true\n\
         step drained deadline --drain 30s true\nstep stopped deadline 1s sleep 60\n"
    );
    let mut command = bash(&lane, &program);
    command.current_dir(top());
    let ran = waited(command, Streams::Piped, STEPS, "the steps' shell");
    assert_eq!(
        (ran.code, ran.stderr.as_str()),
        (Some(1), ""),
        "{}",
        ran.stdout
    );
    let lines = lines_of(&ran.stdout);
    assert_eq!(lines.len(), 8, "{}", ran.stdout);
    let forms = [
        ("slept", None),
        ("bounded", Some("20s")),
        ("plain", None),
        ("drained", Some("30s")),
        ("stopped", Some("1s")),
    ];
    let seconds: Vec<u64> = forms
        .iter()
        .zip(&lines)
        .map(|(&(name, limit), line)| {
            took(line, name, limit).unwrap_or_else(|| panic!("{line:?}: {}", ran.stdout))
        })
        .collect();
    assert!(
        seconds[0] >= 5,
        "the step's figure holds its command's five seconds"
    );
    let whole =
        took(&lines[7], "lines", None).unwrap_or_else(|| panic!("{:?}: {}", lines[7], ran.stdout));
    let sum = seconds
        .iter()
        .try_fold(0u64, |sum, &figure| sum.checked_add(figure))
        .expect("the figures' sum fits");
    assert!(sum <= whole, "a step states its own seconds");
    assert!(
        seconds[4] >= 1,
        "the stopped step's figure holds its deadline"
    );
    assert_eq!(
        lines[5..7],
        [
            "deadline: sleep passed 1s; stopping it",
            "::error::stopped failed; see stopped.txt in the evidence",
        ]
    );
    assert_eq!(lane.read("evidence/exit.txt"), "124\n");
}

/// `grace` is the figure of the first line `  sleep N &` of `stop_group` in `script` that a line
/// `  grace=$!` follows: the seconds `stop_group` gives its leader.
fn grace(script: &str) -> String {
    let body = cut(script, &["stop_group"]);
    let lines: Vec<&str> = body.split('\n').collect();
    lines
        .windows(2)
        .find_map(|pair| {
            let figure = pair[0].strip_prefix("  sleep ")?.strip_suffix(" &")?;
            (digits(figure) && pair[1] == "  grace=$!").then(|| figure.to_owned())
        })
        .expect("the lane script starts a grace timer")
}

/// `stopped_lane` runs the shell program `window` with the stand-in `grace/sleep` first on its
/// `PATH`. When its first argument is one that `stretched` lists, the stand-in sleeps ten times
/// [`HANG`]; for any other it runs the host's `sleep`. A stop that waits for the grace, or a
/// stretched process that holds the shell's pipes past the stop, then holds the run past
/// [`HANG`], which fails the case with `reason`.
fn stopped_lane(lane: &Lane, stretched: &[&str], window: &str, reason: &str) -> Run {
    let stand_in = directory(lane, "grace");
    let sleep = quoted_path(&which("sleep"));
    let long = 10 * HANG.as_secs();
    let stretches: String = stretched
        .iter()
        .map(|figure| format!("[ \"$1\" != {} ] || exec {sleep} {long}\n", quoted(figure)))
        .collect();
    executable(
        &stand_in.join("sleep"),
        &format!("#!/usr/bin/env bash\n{stretches}exec {sleep} \"$@\"\n"),
    );
    let mut command = bash(lane, window);
    command.env("PATH", ahead(&stand_in, led_by(&lane.bin())));
    waited(command, Streams::Piped, HANG, reason)
}

/// `deadline` reaps a batch's leader with `wait -n` and then drains its group. A stop right after
/// the reap finds no process at the leader's id and sends what remains of the group `KILL` at
/// once. The shell's `wait` here takes the place of that `wait -n`, and its `TERM` follows the
/// reap. The stand-in stretches the member's `sleep 60` along with the grace, so a member the stop
/// leaves alive outlives every wait of the case: it holds the shell's pipes past [`HANG`], or
/// [`tracked`] lists it behind [`await_untracked`].
#[test]
fn a_stop_between_a_leader_s_reap_and_its_drain_kills_the_group_at_once() {
    let lane = Lane::new();
    let script = lane_script();
    let bodies = cut(&script, &["absent", "reap", "stop_group", "on_signal"]);
    let evidence = quoted_path(lane.dir());
    let member = "60";
    let window = format!(
        "EVIDENCE={evidence}\nCHILD= TIMER= STARTING=\n{bodies}trap on_signal TERM INT\n\
         setsid bash -c \"trap '' TERM; sleep {member} &\" &\nCHILD=$!\nwait \"$CHILD\" || true\n\
         kill -TERM $$\nsleep 60\n"
    );
    let ran = stopped_lane(
        &lane,
        &[&grace(&script), member],
        &window,
        "the stop waited for a leader already reaped, or left the group's member running",
    );
    assert_eq!(ran.code, Some(143), "{}", ran.stderr);
    await_untracked(&lane, 0);
    assert_eq!(lane.read("exit.txt"), "143\n");
    assert_eq!(tracked(&lane), [], "the group's member survived the stop");
}

/// `stop_group` sends the leader's group `TERM`, starts its grace timer and waits with `wait -n`
/// for the leader or the grace timer to exit. If the shell reaps the leader after `TERM` but
/// before that wait, `stop_group` reads an empty record for the leader and goes past the wait.
/// The `DEBUG` trap pauses
/// the first `stop_group` command after the grace timer starts until the leader exits, then runs
/// `eval :`. Once `kill -0` finds the leader reaped, `eval :` makes bash read a new command
/// string, at which bash drops the leader's finished job from its table ahead of the handler's
/// `wait -n`. The case expects exit status 143, an empty `tracked` result and a standard error
/// free of `no such job`; bash may still report the grace timer that the handler killed.
#[test]
fn a_stop_whose_term_ends_the_leader_ahead_of_the_wait_for_it_sits_out_no_grace() {
    let lane = Lane::new();
    let script = lane_script();
    let bodies = cut(&script, &["absent", "reap", "stop_group", "on_signal"]);
    let left = quoted(
        "[ \"${FUNCNAME[0]-}\" != stop_group ] || [ -z \"${grace-}\" ] || \
         { while kill -0 \"$leader\" 2>/dev/null; do :; done; eval :; }",
    );
    let evidence = quoted_path(lane.dir());
    let window = format!(
        "EVIDENCE={evidence}\nCHILD= TIMER= STARTING=\n{bodies}trap on_signal TERM INT\n\
         setsid sleep 600 &\nCHILD=$!\nset -o functrace\ntrap {left} DEBUG\n\
         kill -TERM $$\nsleep 60\n"
    );
    let ran = stopped_lane(
        &lane,
        &[&grace(&script)],
        &window,
        "the stop sat out the grace for a leader that had left",
    );
    assert_eq!(ran.code, Some(143), "{}", ran.stderr);
    assert!(
        !ran.stderr.contains("no such job"),
        "the handler waited for a process ID that named no job"
    );
    await_untracked(&lane, 0);
    assert_eq!(lane.read("exit.txt"), "143\n");
    assert_eq!(tracked(&lane), [], "a process of the stopped lane remains");
}

/// While `deadline` starts its command and timer, the shell stops itself after the `nth`
/// background start, once the files in `written` exist. When `held` is true, the stand-in
/// `setsid` delays the command's process group until the grace timer writes `grace`.
struct Starting {
    nth: u32,
    started: &'static str,
    written: &'static [&'static str],
    held: bool,
}

const STARTINGS: [Starting; 3] = [
    Starting {
        nth: 1,
        started: "the command",
        written: &["ready"],
        held: false,
    },
    Starting {
        nth: 2,
        started: "the timer",
        written: &["ready", "timing"],
        held: false,
    },
    Starting {
        nth: 1,
        started: "the command ahead of its own process group",
        written: &["holding"],
        held: true,
    },
];

/// `slow_sleep` writes at `path` the stand-in `sleep` of the starting case. For the argument
/// `grace` it touches `grace`; for any argument but `600` it runs the host's `sleep`, whose path
/// `sleep` holds as a shell word. For `600` it is the deadline's timer: it touches `timing`, waits
/// for `TERM`, then exits two seconds later.
fn slow_sleep(path: &Path, sleep: &str, grace: &str) {
    let trap = quoted(&format!("{sleep} 2; exit 143"));
    executable(
        path,
        &format!(
            "#!/usr/bin/env bash\n[ \"$1\" != {grace} ] || touch \"$EVIDENCE/grace\"\n\
             [ \"$1\" = 600 ] || exec {sleep} \"$@\"\n\
             trap {trap} TERM\ntouch \"$EVIDENCE/timing\"\n\
             while :; do {sleep} 0.1; done\n"
        ),
    );
}

/// Bash runs a trap between two commands, so a stop can reach the shell behind the start of
/// `deadline`'s command or of its timer and ahead of the line that names that process to the
/// handler. The `DEBUG` trap sends the stop behind the first background start, the command's,
/// and in the second row behind the second, the timer's, once the command has written `ready`
/// and the timer `timing`. The command writes `stopped` on `TERM` and takes a second to leave;
/// the timer is a stand-in `sleep 600` that takes two seconds to leave on `TERM`. In the third
/// row the stand-in `setsid` writes `holding` and runs the host's `setsid` once the handler's
/// grace timer has written `grace`, so the command's group exists only behind the handler's
/// `TERM`, and the stand-in itself writes `stopped` on a `TERM`. Each row ends at 143 with
/// `exit.txt`, a `stopped` file and no process of its marker, and lists no timer once the shell
/// has exited. Each row has a [`Lane`] of its own, whose drop ends the processes its scans find
/// and pin with the row's marker before the next row starts.
#[test]
fn a_stop_while_a_deadline_starts_its_command_and_its_timer_leaves_neither() {
    let script = lane_script();
    let bodies = cut(
        &script,
        &["absent", "reap", "stop_group", "on_signal", "deadline"],
    );
    let grace = grace(&script);
    assert_ne!(
        grace, "600",
        "the stand-in sleep tells the grace from the timer by its seconds"
    );
    let sleep = quoted_path(&which("sleep"));
    let setsid = quoted_path(&which("setsid"));
    let stopping = quoted(&format!("touch \"$EVIDENCE/stopped\"; {sleep} 1; exit 143"));
    for row in &STARTINGS {
        let lane = Lane::new();
        let command = lane.path("command");
        executable(
            &command,
            "#!/usr/bin/env bash\ntrap 'touch \"$EVIDENCE/stopped\"; sleep 1; exit 143' TERM\n\
             touch \"$EVIDENCE/ready\"\nwhile :; do sleep 0.1; done\n",
        );
        let slow = directory(&lane, "slow");
        slow_sleep(&slow.join("sleep"), &sleep, &grace);
        let held = directory(&lane, "held");
        executable(
            &held.join("setsid"),
            &format!(
                "#!/usr/bin/env bash\ntrap {stopping} TERM\n\
                 touch \"$EVIDENCE/holding\"\nuntil [ -e \"$EVIDENCE/grace\" ]; do {sleep} 0.05; done\n\
                 exec {setsid} \"$@\"\n"
            ),
        );
        let standins = ahead(&slow, led_by(&lane.bin()));
        let path = if row.held {
            ahead(&held, standins)
        } else {
            standins
        };
        let waits: Vec<String> = row
            .written
            .iter()
            .map(|name| format!("[ -e \"$EVIDENCE/{name}\" ]"))
            .collect();
        let stop = format!(
            "[ \"${{!-}}\" = \"$last\" ] || {{ last=$!; starts=$((starts + 1)); [ \"$starts\" != {} ] || \
             {{ until {}; do sleep 0.05; done; kill -TERM $$; }}; }}",
            row.nth,
            waits.join(" && ")
        );
        let window = format!(
            "EVIDENCE={}\nexport EVIDENCE\nCHILD= TIMER= STARTING=\n{bodies}\
             trap on_signal TERM INT\nset -o functrace\nstarts=0 last=${{!-}}\ntrap {} DEBUG\n\
             deadline 600 {}\n",
            quoted_path(lane.dir()),
            quoted(&stop),
            quoted_path(&command)
        );
        let mut shell = bash(&lane, &window);
        shell.env("PATH", path);
        let started = row.started;
        // A process the lane left would hold a pipe of this case open, so the shell's streams go
        // to the null device.
        let ran = waited(shell, Streams::Null, HANG, started);
        let timers: Vec<String> = tracked(&lane)
            .into_iter()
            .map(|(_, listed)| listed)
            .filter(|listed| listed.ends_with("/sleep 600"))
            .collect();
        assert_eq!(
            timers,
            Vec::<String>::new(),
            "{started}: the lane exited ahead of the timer it had ended"
        );
        assert_eq!(ran.code, Some(143), "{started}");
        assert_eq!(lane.read("exit.txt"), "143\n", "{started}");
        assert!(
            lane.path("stopped").exists(),
            "{started}: the stop handler sent the command no TERM"
        );
        await_untracked(&lane, 0);
        assert_eq!(
            tracked(&lane),
            [],
            "{started} outlived a stop that arrived behind its start"
        );
    }
}

/// The shell's exit, the logged signals to the batch's group in order as (status, signal), and
/// those to a single id as (status, arguments).
type Kills = (Option<i32>, Vec<(i32, String)>, Vec<(i32, String)>);

/// `deadline_kills` runs `deadline --drain` on `command` and logs each `kill` from `deadline`,
/// its cleanup routines and the stop handler as `<status> <arguments>` in `kills`. With
/// `stop_in_limit`, a background loop checks `kills` up to 200 times, sleeping 50 ms after each
/// miss, and sends the shell `TERM` when the log records the group `TERM`. The shell reaps its
/// orphans, and its streams go to the null device. `deadline_kills` panics if the log names two
/// groups.
fn deadline_kills(lane: &Lane, command: &str, stop_in_limit: bool) -> Kills {
    let bodies = cut(
        &lane_script(),
        &[
            "absent",
            "reap",
            "stop_group",
            "drain_group",
            "on_signal",
            "deadline",
        ],
    );
    let log = lane.path("kills");
    match fs::remove_file(&log) {
        Err(error) if error.kind() != io::ErrorKind::NotFound => {
            panic!("{}: {error}", log.display())
        }
        _ => {}
    }
    let logged = quoted_path(&log);
    let stop = if stop_in_limit {
        format!(
            "(for _ in {{1..200}}; do grep -qFe ' -TERM -- -' {logged} 2>/dev/null && \
             {{ builtin kill -TERM $$; break; }}; sleep 0.05; done) &\n"
        )
    } else {
        String::new()
    };
    let run = format!(
        "EVIDENCE={}\nCHILD= TIMER= STARTING=\n{bodies}\
         kill() {{ local code=0; builtin kill \"$@\" 2>/dev/null || code=$?; echo \"$code $*\" >> {logged}; return \"$code\"; }}\n\
         trap on_signal TERM INT\n{stop}code=0\ndeadline --drain {command} || code=$?\nexit \"$code\"\n",
        quoted_path(lane.dir())
    );
    let mut shell = bash(lane, &run);
    adopting(&mut shell);
    // The stopper is a member of the shell's own group, so while it can still send `TERM` to
    // `$$`, that id stays the group's id and names the shell alone.
    shell.process_group(0);
    let ran = waited(
        shell,
        Streams::Null,
        DRAINED,
        "the drained deadline's shell",
    );
    let text = match fs::read_to_string(&log) {
        Ok(text) => text,
        Err(error) if error.kind() == io::ErrorKind::NotFound => String::new(),
        Err(error) => panic!("{}: {error}", log.display()),
    };
    let (group, single) = parsed(&text);
    (ran.code, group, single)
}

/// The calls to the batch's group, as (status, signal), and those to a single id, as (status,
/// arguments).
type Calls = (Vec<(i32, String)>, Vec<(i32, String)>);

/// `parsed` splits the kill log `text` by target. A call whose arguments hold ` -- -` goes to a
/// group, which the digits behind its last ` -` name, written without a leading `0` as the shell
/// writes `$!`. `parsed` panics on a line with no status, on a group named by anything but such a
/// positive process id, and where two groups are named.
fn parsed(text: &str) -> Calls {
    let calls: Vec<(i32, String)> = lines_of(text)
        .into_iter()
        .map(|line| {
            let (code, call) = line
                .split_once(' ')
                .unwrap_or_else(|| panic!("{line:?} holds a status and arguments"));
            let code = code
                .parse()
                .unwrap_or_else(|error| panic!("{line:?}: {error}"));
            (code, call.to_owned())
        })
        .collect();
    let grouped = |call: &String| call.contains(" -- -");
    let named: std::collections::BTreeSet<libc::pid_t> = calls
        .iter()
        .filter(|(_, call)| grouped(call))
        .map(|(_, call)| {
            let target = call.rsplit_once(" -").map_or("", |(_, group)| group);
            (digits(target) && !target.starts_with('0'))
                .then(|| target.parse::<libc::pid_t>().ok())
                .flatten()
                .filter(|&id| id > 0)
                .unwrap_or_else(|| panic!("{call:?} names no process group"))
        })
        .collect();
    assert!(named.len() <= 1, "the log names two groups: {calls:?}");
    let group = calls
        .iter()
        .filter(|(_, call)| grouped(call))
        .map(|(code, call)| (*code, call.split(' ').next().unwrap_or_default().to_owned()))
        .collect();
    let single = calls
        .iter()
        .filter(|(_, call)| !grouped(call))
        .cloned()
        .collect();
    (group, single)
}

fn signals(group: &[(i32, String)]) -> Vec<&str> {
    group.iter().map(|(_, signal)| signal.as_str()).collect()
}

/// When the limit passes, `deadline --drain` sends the batch's group one `TERM` while the leader
/// is alive; the leader is the group's only member, so that `TERM` is the only group call in the
/// log. When the leader exits first and leaves a member that exits on `TERM`, the drain sends the
/// group one `TERM`, the only group call in the log. Every call to a
/// single id succeeds: the fired timer, which the shell has reaped, gets no signal.
#[test]
fn each_arm_of_a_drained_deadline_cleans_the_group_once_and_sends_nothing_to_it_once_it_is_empty() {
    let lane = Lane::new();
    let (code, group, single) = deadline_kills(&lane, "1 bash -c 'sleep 60'", false);
    assert_eq!(
        (code, signals(&group)),
        (Some(124), vec!["-TERM"]),
        "{group:?} {single:?}"
    );
    let member = "bash -c 'trap \"exit 0\" TERM; while :; do sleep 0.05; done'";
    let leader = format!("600 bash -c {}", quoted(&format!("{member} & sleep 0.3")));
    let (code, group, single) = deadline_kills(&lane, &leader, false);
    assert_eq!(code, Some(0), "{group:?} {single:?}");
    assert_eq!(
        group,
        [(0, "-TERM".to_owned())],
        "the drain sends the group one TERM and nothing once it is empty"
    );
    // `deadline` sends the timer `TERM` and returns at once, so the scan can still list the timer
    // here; the timer's limit is longer than the wait.
    await_untracked(&lane, 0);
    assert_eq!(
        tracked(&lane),
        [],
        "a member of the drained group, or the timer, survived"
    );
    let slow = "1 bash -c \"trap 'sleep 2; exit 0' TERM; while :; do sleep 0.05; done\"";
    let (code, group, single) = deadline_kills(&lane, slow, true);
    let exited = Instant::now();
    assert_eq!(code, Some(143), "{group:?} {single:?}");
    assert_eq!(signals(&group), ["-TERM"], "{group:?} {single:?}");
    while !tracked(&lane).is_empty() && exited.elapsed() < Duration::from_secs(5) {
        thread::sleep(LOOK);
    }
    assert_eq!(
        tracked(&lane),
        [],
        "the grace timer of the limit's stop outlived the lane"
    );
    let failed: Vec<&String> = single
        .iter()
        .filter(|(status, _)| *status != 0)
        .map(|(_, call)| call)
        .collect();
    assert_eq!(
        failed,
        Vec::<&String>::new(),
        "the stop signalled a process ID already reaped"
    );
}

fn present(path: &Path) -> bool {
    path.try_exists()
        .unwrap_or_else(|error| panic!("{}: {error}", path.display()))
}

/// The starting case's `slow/sleep 600` stand-in appears in [`tracked`]'s list under its own
/// `Lane`'s marker with a command line ending in `/sleep 600`, the suffix the starting case
/// checks. A second `Lane` checks marker isolation. The case waits for `timing`, which the
/// stand-in writes once its script runs, and requires the timer unreaped behind both scans, so
/// both scans read one live process.
#[test]
fn tracked_lists_a_marked_timer_by_its_command_line() {
    let lane = Lane::new();
    let control = Lane::new();
    let stand_in = directory(&lane, "slow").join("sleep");
    slow_sleep(
        &stand_in,
        &quoted_path(&which("sleep")),
        &grace(&lane_script()),
    );
    let mut command = lane.command(&stand_in);
    command
        .arg("600")
        .env("EVIDENCE", lane.dir())
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    let begun = Instant::now();
    let mut timer = started(&mut command);
    let pid = libc::pid_t::try_from(timer.0.id()).expect("a process id fits pid_t");
    let running = |timer: &mut HeldChild| {
        timer
            .0
            .try_wait()
            .expect("the timer is waited for")
            .is_none()
    };
    loop {
        let alive = running(&mut timer);
        let ready = present(&lane.path("timing")).then_some(());
        if settled(ready, begun.elapsed(), HANG, "the timer wrote `timing`").is_some() {
            break;
        }
        assert!(alive, "the timer ended ahead of `timing`");
        thread::sleep(LOOK);
    }
    let listed = tracked(&lane)
        .into_iter()
        .find(|&(id, _)| id == pid)
        .map(|(_, listed)| listed)
        .unwrap_or_else(|| panic!("the scan lists {pid}"));
    assert!(listed.ends_with("/sleep 600"), "{listed:?}");
    assert!(
        tracked(&control).iter().all(|&(id, _)| id != pid),
        "the second marker lists {pid}"
    );
    assert!(running(&mut timer), "the timer runs through both scans");
    drop(timer);
}

/// A lane started with `COPY_PID` naming a process of the case's own and stopped by `TERM` during
/// its `toolchains` step ends at 143, and that process still runs. The lane clears an inherited
/// `COPY_PID` at startup, so the stop handler targets only a copier the lane started. The
/// `mark`/`go` handshake lets the case send `TERM` during `toolchains`; the stand-in `rustup`
/// waits for `go` until the runner's bound ends the lane. The bystander is one `bash` blocked in
/// its `read` builtin on a pipe the case holds, and it exits 0 once it reads `go`, which the case
/// writes behind the lane's end; a `TERM` or a `KILL` from the lane ends it with a signal status
/// instead.
#[test]
fn a_stop_kills_no_process_an_inherited_copy_pid_names() {
    let lane = Lane::new();
    let mut waiting = Command::new(which("bash"));
    waiting
        .args(["-c", "read -r word && [ \"$word\" = go ]"])
        .stdin(Stdio::piped())
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    let mut bystander = started(&mut waiting);
    let mut release = bystander
        .0
        .stdin
        .take()
        .expect("the bystander's input is piped");
    let copied = bystander.0.id().to_string();
    executable(
        &lane.bin().join("rustup"),
        "#!/usr/bin/env bash\ntouch \"$LANE_MARK\"\n\
         until [ -e \"$LANE_GO\" ]; do sleep 0.05; done\n",
    );
    let root = directory(&lane, "root");
    let mut command = lane.lane(&root, &top().join("scripts/rust-lane.sh"), &["toolchains"]);
    command
        .env("COPY_PID", &copied)
        .env("LANE_MARK", lane.path("mark"))
        .env("LANE_GO", lane.path("go"));
    let begun = Instant::now();
    let running = lane.start(command);
    let mark = lane.path("mark");
    loop {
        let ended = running.ended();
        let ready = present(&mark).then_some(());
        let ready = settled(ready, begun.elapsed(), HANG, "the stand-in rustup started");
        if ended {
            let (status, stdout, stderr) = running.wait(HANG.saturating_sub(begun.elapsed()));
            panic!("the lane ended at {status} ahead of its stop: {stdout}{stderr}");
        }
        if ready.is_some() {
            break;
        }
        thread::sleep(LOOK);
    }
    let environ =
        fs::read(format!("/proc/{}/environ", running.pid())).expect("the lane's environment reads");
    let entry = format!("COPY_PID={copied}").into_bytes();
    assert!(
        environ.split(|&byte| byte == 0).any(|held| held == entry),
        "the lane starts with COPY_PID naming the bystander"
    );
    signal(running.pid(), libc::SIGTERM);
    fs::File::create_new(lane.path("go")).expect("go is made");
    let (status, stdout, stderr) = running.wait(HANG.saturating_sub(begun.elapsed()));
    settled(
        Some(()),
        begun.elapsed(),
        HANG,
        "the lane ended on its TERM",
    );
    assert_eq!(status.code(), Some(143), "{stdout}{stderr}");
    assert_eq!(lane.read("evidence/exit.txt"), "143\n");
    let killed = "the stop killed the process COPY_PID named";
    let ended = bystander.0.try_wait().expect("the bystander is waited for");
    assert!(ended.is_none(), "{killed}: {ended:?}");
    release
        .write_all(b"go\n")
        .unwrap_or_else(|error| panic!("{killed}: {error}"));
    drop(release);
    let ended = loop {
        let ended = bystander.0.try_wait().expect("the bystander is waited for");
        if let Some(ended) = settled(ended, begun.elapsed(), HANG, "the bystander read `go`") {
            break ended;
        }
        thread::sleep(LOOK);
    };
    assert_eq!(ended.code(), Some(0), "{killed}: {ended}");
}

/// `/proc/thread-self/children` lists the unreaped children of the test's own thread, a zombie
/// among them, so an equal list behind the panic shows the guard's reap of the shell.
#[test]
fn a_shell_past_its_limit_fails_with_its_reason_and_is_reaped() {
    let lane = Lane::new();
    let children = || {
        fs::read_to_string("/proc/thread-self/children").expect("/proc lists the thread's children")
    };
    let before = children();
    let mut command = lane.command(which("sleep"));
    command.arg("30").stdin(Stdio::null());
    let begun = Instant::now();
    let failed = panic::catch_unwind(AssertUnwindSafe(|| {
        waited(
            command,
            Streams::Null,
            Duration::from_millis(200),
            "the planted hang",
        )
    }));
    let Err(payload) = failed else {
        panic!("the shell past its limit fails the wait");
    };
    let message = payload
        .downcast_ref::<String>()
        .cloned()
        .unwrap_or_default();
    assert!(message.starts_with("the planted hang: "), "{message:?}");
    assert!(
        begun.elapsed() < Duration::from_secs(30),
        "the shell ran to its own end"
    );
    assert_eq!(children(), before, "the shell past its limit is reaped");
}

/// Bash uses `O_CREAT` for `<>` redirections, so opening a missing path for a pause can create a
/// regular file.
#[test]
fn the_pauses_of_deadline_and_stop_group_create_no_file_where_the_pseudoterminal_is_absent() {
    let lane = Lane::new();
    let script = lane_script();
    let swapped = |name: &str, path: &Path| {
        let body = cut(&script, &[name]);
        assert_eq!(body.matches("/dev/ptmx").count(), 1, "{name}");
        body.replace("/dev/ptmx", &quoted_path(path))
    };
    let (stop, limit) = (lane.path("stop-ptmx"), lane.path("deadline-ptmx"));
    let bodies = [
        swapped("stop_group", &stop),
        cut(&script, &["absent", "reap", "drain_group", "on_signal"]),
        swapped("deadline", &limit),
    ]
    .concat();
    let program = format!(
        "EVIDENCE={}\nCHILD= TIMER= STARTING=\n{bodies}trap on_signal TERM INT\n\
         deadline 30 sleep 0.3 || exit 9\n\
         setsid bash -c \"trap '' TERM; : > {ready}; sleep 1\" &\nCHILD=$!\n\
         until [ -e {ready} ]; do sleep 0.01; done\nkill -TERM $$\nsleep 60\n",
        quoted_path(lane.dir()),
        ready = quoted_path(&lane.path("ready"))
    );
    let ran = waited(
        bash(&lane, &program),
        Streams::Piped,
        HANG,
        "the deadline or the stop waited past its command",
    );
    assert_eq!(ran.code, Some(143), "{}", ran.stderr);
    let standing: Vec<&PathBuf> = [&limit, &stop]
        .into_iter()
        .filter(|path| {
            !fs::symlink_metadata(path).is_err_and(|error| error.kind() == io::ErrorKind::NotFound)
        })
        .collect();
    assert_eq!(standing, Vec::<&PathBuf>::new(), "a pause made its path");
}

#[test]
fn cut_takes_each_function_through_its_first_closing_line() {
    let script = "\nfirst() {\n  one\n}\nsecond() {\n  two\n}\n}\n";
    assert_eq!(
        cut(script, &["second", "first"]),
        "second() {\n  two\n}\nfirst() {\n  one\n}\n"
    );
}

#[test]
#[should_panic(expected = "ends at a line")]
fn cut_refuses_a_function_with_no_closing_line() {
    cut("\nfirst() {\n  one\n}\nsecond() {\n  two\n", &["second"]);
}

#[test]
fn took_reads_a_step_line_whole() {
    assert_eq!(took("slept took 5 s", "slept", None), Some(5));
    assert_eq!(
        took(
            "bounded took 0 s of its 20s deadline",
            "bounded",
            Some("20s")
        ),
        Some(0)
    );
    for line in [
        "slept took 5 s ",
        " slept took 5 s",
        "slept took  s",
        "slept took +5 s",
        "slept took \u{0665} s",
        "slept took 5 s of its 20s deadline",
    ] {
        assert_eq!(took(line, "slept", None), None, "{line:?}");
    }
    assert_eq!(took("bounded took 0 s", "bounded", Some("20s")), None);
}

#[test]
fn parsed_splits_the_kill_log_by_its_target() {
    let (group, single) = parsed("0 -0 -- -41\n0 -TERM -- -41\n1 -0 -- -41\n0 -KILL 77\n");
    assert_eq!(
        group,
        [
            (0, "-0".to_owned()),
            (0, "-TERM".to_owned()),
            (1, "-0".to_owned())
        ]
    );
    assert_eq!(single, [(0, "-KILL 77".to_owned())]);
}

#[test]
#[should_panic(expected = "the log names two groups")]
fn parsed_refuses_a_log_that_names_two_groups() {
    parsed("0 -TERM -- -41\n0 -KILL -- -42\n");
}

#[test]
#[should_panic(expected = "names no process group")]
fn parsed_refuses_a_group_named_by_no_process_id() {
    parsed("1 -TERM -- -leader\n");
}

#[test]
#[should_panic(expected = "names no process group")]
fn parsed_refuses_a_group_written_with_a_leading_zero() {
    parsed("0 -TERM -- -41\n0 -KILL -- -041\n");
}

#[test]
#[should_panic(expected = "holds a status and arguments")]
fn parsed_refuses_a_line_with_no_status() {
    parsed("-TERM\n");
}

#[test]
#[should_panic(expected = "the lane script defines absent")]
fn cut_refuses_a_name_the_script_lacks() {
    cut("\nfirst() {\n  one\n}\n", &["absent"]);
}

#[test]
#[should_panic(expected = "is not UTF-8")]
fn quoted_path_refuses_a_path_that_is_not_utf_8() {
    use std::os::unix::ffi::OsStrExt;
    quoted_path(Path::new(std::ffi::OsStr::from_bytes(b"/scratch/\xff")));
}

#[test]
fn grace_reads_the_timer_of_stop_group_alone() {
    let script =
        "\nearlier() {\n  sleep 7 &\n  grace=$!\n}\nstop_group() {\n  sleep 30 &\n  grace=$!\n}\n";
    assert_eq!(grace(script), "30");
    let outside = "\nearlier() {\n  sleep 7 &\n  grace=$!\n}\nstop_group() {\n  true\n}\n";
    let refused = panic::catch_unwind(|| grace(outside));
    assert!(refused.is_err(), "a pair outside stop_group gives no grace");
}

#[test]
fn settled_takes_a_sample_observed_inside_its_limit_alone() {
    let limit = Duration::from_secs(1);
    let inside = limit - Duration::from_millis(1);
    assert_eq!(settled(Some(3), inside, limit, "early"), Some(3));
    assert_eq!(settled(None::<u8>, inside, limit, "early"), None);
    let late = panic::catch_unwind(|| settled(Some(3), limit, limit, "late"));
    assert!(
        late.is_err(),
        "a sample observed at the limit fails the wait"
    );
}

#[test]
fn listed_judges_the_marker_and_the_command_line_of_one_read() {
    let token = b"RUNNER_TRACKING_ID=ours";
    let marked = b"A=1\0RUNNER_TRACKING_ID=ours\0".to_vec();
    let named = || Ok(b"/bin/sleep\x00600\x00".to_vec());
    assert_eq!(
        listed("/proc/1", Ok(marked.clone()), named, token),
        Some("/bin/sleep 600".to_owned())
    );
    let other = b"RUNNER_TRACKING_ID=theirs\0".to_vec();
    let unread = || -> io::Result<Vec<u8>> { panic!("an unmarked process's command line is read") };
    assert_eq!(listed("/proc/1", Ok(other), unread, token), None);
    for code in [libc::ENOENT, libc::ESRCH, libc::EACCES, libc::EPERM] {
        let environ = Err(io::Error::from_raw_os_error(code));
        assert_eq!(listed("/proc/1", environ, unread, token), None, "{code}");
    }
    let failed = panic::catch_unwind(|| {
        listed(
            "/proc/1",
            Ok(marked.clone()),
            || Err(io::Error::from_raw_os_error(libc::EMFILE)),
            token,
        )
    });
    assert!(
        failed.is_err(),
        "a failed read of a marked process fails the scan"
    );
    let failed = panic::catch_unwind(|| {
        listed(
            "/proc/1",
            Err(io::Error::from_raw_os_error(libc::EMFILE)),
            unread,
            token,
        )
    });
    assert!(failed.is_err(), "a failed environment read fails the scan");
}

#[test]
fn a_process_that_leaves_between_two_reads_of_it_is_not_listed() {
    let token = b"RUNNER_TRACKING_ID=ours";
    let marked = b"RUNNER_TRACKING_ID=ours\0";
    for code in [libc::ENOENT, libc::ESRCH] {
        let mut read_cmdline = false;
        let gone = || {
            read_cmdline = true;
            Err(io::Error::from_raw_os_error(code))
        };
        let entry = listed("/proc/1", Ok(marked.to_vec()), gone, token);
        assert!(read_cmdline, "the marker matched before the process left");
        assert_eq!(entry, None, "cmdline failed with {code}");
    }
}

/// The bound of a shell of the pause's cases, on the monotonic clock from a reading before its
/// start.
const PAUSED: Duration = Duration::from_secs(30);

/// `prelude` is the head of a pause case's program: the evidence directory, the lane's three
/// variables, `bodies` and the stop trap.
fn prelude(lane: &Lane, bodies: &str) -> String {
    format!(
        "EVIDENCE={}\nCHILD= TIMER= STARTING=\n{bodies}trap on_signal TERM INT\n",
        quoted_path(lane.dir())
    )
}

/// With the pause of `deadline` at two seconds, the looks fall near 0, 2 and 4 seconds. The timer
/// of three seconds and the command, which exits 7 half a second later, both end between two
/// looks, and the look behind them takes the timer's end: the step returns 124 and states the
/// limit. A command that ends ahead of its timer returns its own code.
#[test]
fn a_command_that_ends_behind_its_timer_inside_one_pause_is_a_timeout() {
    let lane = Lane::new();
    let script = lane_script();
    let body = cut(&script, &["deadline"]);
    assert_eq!(body.matches("-t 0.05").count(), 1, "{body}");
    let bodies = [
        cut(
            &script,
            &["absent", "reap", "stop_group", "drain_group", "on_signal"],
        ),
        body.replace("-t 0.05", "-t 2"),
    ]
    .concat();
    for (limit, command, code, passed) in [
        ("3", "sleep 3.5; exit 7", 124, true),
        ("30", "exit 7", 7, false),
    ] {
        let program = format!(
            "{}code=0\ndeadline {limit} bash -c {} || code=$?\nexit \"$code\"\n",
            prelude(&lane, &bodies),
            quoted(command)
        );
        let ran = waited(
            bash(&lane, &program),
            Streams::Piped,
            PAUSED,
            "the deadline's shell",
        );
        assert_eq!(ran.code, Some(code), "{command}: {}", ran.stderr);
        assert_eq!(
            ran.stderr
                .contains(&format!("deadline: bash passed {limit}; stopping it")),
            passed,
            "{command}: {}",
            ran.stderr
        );
    }
}

/// The command and timer IDs share a fixed stat record that describes a live child of the shell.
/// Polling the fixed stat record would make both children appear live after the command exits and
/// the timer expires.
#[test]
fn a_deadline_polls_no_record_of_a_proc_that_shows_another_process_as_the_shell() {
    let script = lane_script();
    let body = cut(&script, &["deadline"]);
    let polled = "\"/proc/$id/stat\"";
    assert_eq!(body.matches(polled).count(), 1, "{body}");
    let fields = "0 -1 0 0 0 0 0 0 0 0 0 20 0 1 0 1 0 0";
    for status in [
        "printf 'NStgid:\\t1\\n'",
        "printf 'NStgid:\\t%s\\t%s\\n' \"$BASHPID\" \"$BASHPID\"",
    ] {
        let lane = Lane::new();
        let (own, record) = (lane.path("self-status"), lane.path("id-stat"));
        let bodies = [
            cut(
                &script,
                &["absent", "reap", "stop_group", "drain_group", "on_signal"],
            ),
            body.replace(polled, &quoted_path(&record))
                .replace("/proc/self/status", &quoted_path(&own)),
        ]
        .concat();
        let program = format!(
            "{}{status} > {}\n\
             printf '7 (x) S %s 7 7 {fields}\\n' \"$BASHPID\" > {}\n\
             code=0\ndeadline 2 bash -c 'exit 7' || code=$?\nexit \"$code\"\n",
            prelude(&lane, &bodies),
            quoted_path(&own),
            quoted_path(&record)
        );
        let ran = waited(
            bash(&lane, &program),
            Streams::Piped,
            PAUSED,
            "the deadline polled the records of another namespace past its limit",
        );
        assert_eq!(ran.code, Some(7), "{status}: {}", ran.stderr);
    }
}

/// `alive` is true where `/proc` shows a process at `pid` in another state than `Z`.
fn alive(pid: &str) -> bool {
    fs::read_to_string(format!("/proc/{pid}/stat")).is_ok_and(|record| {
        !record
            .rsplit(") ")
            .next()
            .unwrap_or_default()
            .starts_with('Z')
    })
}

/// After `deadline` waits for its command, `SWAP` simulates reuse of the reaped timer's PID.
const SWAP: &str = "wait() {\n  local code=0\n  builtin wait \"$@\" || code=$?\n  \
                    if [ -z \"${swapped-}\" ] && [ \"${FUNCNAME[1]-}\" = deadline ]; then\n    \
                    swapped=1\n    builtin kill \"$TIMER\"\n    builtin wait \"$TIMER\"\n    \
                    TIMER=$bystander\n  fi\n  return \"$code\"\n}\n";

/// `LOST` simulates a `wait -n` that loses the timer's end and returns when the command ends.
const LOST: &str = "wait() {\n  if [ \"${1-}\" = -n ]; then\n    builtin wait \"$TIMER\"\n    \
                    builtin wait \"$CHILD\"\n    return\n  fi\n  builtin wait \"$@\"\n}\n";

/// A bystander is a `sleep` whose parent has exited, so its record names another parent than the
/// shell, as the record of a process does that took a reaped timer's number. In the first program
/// TIMER names the bystander when the stop arrives. In the second a `wait` function ends the
/// timer and puts the bystander's id in TIMER once `deadline` has waited for its command. Neither
/// the stop handler nor `deadline` signals the bystander.
#[test]
fn a_timer_number_that_names_another_process_gets_no_signal() {
    let script = lane_script();
    let started = "bystander=$(bash -c 'sleep 600 > /dev/null 2>&1 & echo $!')\n";
    let rows = [
        (
            "the stop handler",
            "TIMER=$bystander\nkill -TERM $$\nsleep 60\n".to_owned(),
            143,
        ),
        (
            "deadline",
            format!("{SWAP}code=0\ndeadline 30 bash -c 'exit 0' || code=$?\nexit \"$code\"\n"),
            0,
        ),
    ];
    for (name, tail, code) in rows {
        let lane = Lane::new();
        let bodies = cut(
            &script,
            &[
                "absent",
                "reap",
                "stop_group",
                "drain_group",
                "on_signal",
                "deadline",
            ],
        );
        let noted = lane.path("bystander");
        let program = format!(
            "{}{started}echo \"$bystander\" > {}\n{tail}",
            prelude(&lane, &bodies),
            quoted_path(&noted)
        );
        let ran = waited(bash(&lane, &program), Streams::Piped, PAUSED, name);
        assert_eq!(ran.code, Some(code), "{name}: {}", ran.stderr);
        let pid = fs::read_to_string(&noted).expect("the program noted its bystander");
        assert!(alive(pid.trim()), "{name} signalled the bystander {pid}");
    }
}

/// The source of a program whose first thread exits at once and whose second thread ends the
/// process with code 7 after as many milliseconds as its first argument names. With a second
/// argument the program ignores SIGTERM. From the first thread's exit to the process's end, the
/// program's record shows the state `Z` and two threads.
const THREADED: &str = r#"use std::{env, process, thread, time::Duration};

extern "C" {
    fn syscall(number: i64, ...) -> i64;
    fn signal(number: i32, handler: usize) -> usize;
}

fn main() {
    let millis: u64 = env::args().nth(1).expect("a count").parse().expect("a count");
    if env::args().nth(2).is_some() {
        unsafe { signal(15, 1) };
    }
    thread::spawn(move || {
        thread::sleep(Duration::from_millis(millis));
        process::exit(7)
    });
    let exit = if cfg!(target_arch = "x86_64") { 60 } else { 93 };
    unsafe { syscall(exit, 0) };
    unreachable!("the exit call ends the thread")
}
"#;

/// `threaded` compiles [`THREADED`] with the `rustc` beside the test run's `cargo` and returns
/// the program's path.
fn threaded(lane: &Lane) -> PathBuf {
    let (source, program) = (lane.path("threaded.rs"), lane.path("threaded"));
    fs::write(&source, THREADED).expect("the source is written");
    let rustc = crate::plant_runner::roots::pinned_cargo().with_file_name("rustc");
    let built = Command::new(&rustc)
        .args(["--edition", "2021", "-o"])
        .arg(&program)
        .arg(&source)
        .output()
        .unwrap_or_else(|error| panic!("{}: {error}", rustc.display()));
    assert!(
        built.status.success(),
        "{}",
        String::from_utf8_lossy(&built.stderr)
    );
    program
}

/// The `wait` function of each program logs, ahead of the builtin, how many tasks `/proc` lists
/// for the command: two while the command's second thread runs behind its first thread's exit,
/// and one for a command that has ended, whose task directory holds its first thread alone or is
/// gone. `deadline` and `stop_group` read the record's thread count and wait for the command
/// once the whole process has ended, so each logged count is one.
#[test]
fn a_command_whose_first_thread_has_exited_is_waited_for_once_its_last_thread_has() {
    let script = lane_script();
    let logging = |log: &Path| {
        format!(
            "wait() {{\n  local tasks=(/proc/\"$CHILD\"/task/*)\n  echo \"${{#tasks[@]}} $*\" >> {}\n  \
             builtin wait \"$@\"\n}}\n",
            quoted_path(log)
        )
    };
    let rows = [
        (
            "deadline",
            "code=0\ndeadline 30 {program} 1500 || code=$?\nexit \"$code\"\n",
            7,
        ),
        (
            "stop_group",
            "setsid {program} 2000 ignored &\nCHILD=$!\nsleep 0.5\nkill -TERM $$\nsleep 60\n",
            143,
        ),
    ];
    for (name, tail, code) in rows {
        let lane = Lane::new();
        let program = threaded(&lane);
        let bodies = cut(
            &script,
            &[
                "absent",
                "reap",
                "stop_group",
                "drain_group",
                "on_signal",
                "deadline",
            ],
        );
        let log = lane.path("entered");
        let text = format!(
            "{}{}{}",
            prelude(&lane, &bodies),
            logging(&log),
            tail.replace("{program}", &quoted_path(&program))
        );
        let ran = waited(bash(&lane, &text), Streams::Piped, PAUSED, name);
        assert_eq!(ran.code, Some(code), "{name}: {}", ran.stderr);
        let entered = lines_of(&fs::read_to_string(&log).expect("a wait was logged"));
        let early: Vec<&String> = entered
            .iter()
            .filter(|line| !line.starts_with("1 "))
            .collect();
        assert_eq!(early, Vec::<&String>::new(), "{name}: {entered:?}");
    }
}

/// Where `/proc` shows another process as the shell, `deadline` calls `wait -n -p`, and Bash
/// unsets the variable of `-p` where the call finds no job. The `wait` function here reaps both
/// children ahead of the builtin's `wait -n`, which then names no job and returns 127, the code
/// of a command that was not found. The command exited 7, and `deadline` has read neither code:
/// it returns 125 with one line and, under `set -u`, reads no unset variable.
#[test]
fn a_fallback_wait_that_names_no_job_returns_the_lane_s_refusal_under_nounset() {
    let lane = Lane::new();
    let script = lane_script();
    let body = cut(&script, &["deadline"]);
    let (own, record) = (lane.path("self-status"), lane.path("id-stat"));
    assert_eq!(body.matches("/proc/self/status").count(), 1, "{body}");
    let bodies = [
        cut(
            &script,
            &["absent", "reap", "stop_group", "drain_group", "on_signal"],
        ),
        body.replace("\"/proc/$id/stat\"", &quoted_path(&record))
            .replace("/proc/self/status", &quoted_path(&own)),
    ]
    .concat();
    let program = format!(
        "set -u\n{}printf 'NStgid:\\t1\\n' > {}\n\
         wait() {{\n  if [ \"${{1-}}\" = -n ]; then builtin wait \"$CHILD\" \"$TIMER\"; fi\n  \
         builtin wait \"$@\"\n}}\n\
         code=0\ndeadline 1 bash -c 'exit 7' || code=$?\necho \"returned $code\"\n",
        prelude(&lane, &bodies),
        quoted_path(&own)
    );
    let ran = waited(
        bash(&lane, &program),
        Streams::Piped,
        PAUSED,
        "the deadline's shell",
    );
    assert!(!ran.stderr.contains("unbound variable"), "{}", ran.stderr);
    assert_eq!(
        ran.stderr.lines().last(),
        Some("deadline: the wait for bash named no job; its exit is unknown")
    );
    assert_eq!(ran.stdout, "returned 125\n", "{}", ran.stderr);
    assert_eq!(ran.code, Some(0), "{}", ran.stderr);
}

/// `unread` is the shell text of two functions for a case that hides one process from a look.
/// `hidden` prints `absent` for the ID `$who` names and `stat` for any other. `refused` runs the
/// builtin's signal 0, and for the ID `$who` names it fails with the words Bash's `kill` prints
/// for `EPERM` where `eperm` is true.
fn unread(who: &str, eperm: bool) -> String {
    let refusal = if eperm {
        format!(
            "  if [ \"$1\" = \"${who}\" ]; then\n    \
             echo \"bash: line 1: kill: ($1) - Operation not permitted\" >&2\n    return 1\n  fi\n"
        )
    } else {
        String::new()
    };
    format!(
        "hidden() {{ if [ \"$1\" = \"${who}\" ]; then echo absent; else echo stat; fi; }}\n\
         refused() {{\n{refusal}  builtin kill -0 \"$1\"\n}}\n"
    )
}

/// `blind` rewrites the look of `body`, a function cut from the lane script: the record of the
/// ID `variable` names is read at `/proc/ID/$(hidden ID)`.
fn blind(body: &str, variable: &str) -> String {
    let record = format!("\"/proc/${variable}/stat\"");
    assert_eq!(body.matches(&record).count(), 1, "{body}");
    body.replace(
        &record,
        &format!("\"/proc/${variable}/$(hidden \"${variable}\")\""),
    )
}

fn deaf(script: &str) -> String {
    let body = cut(script, &["absent"]);
    let probe = "builtin kill -0 \"$1\"";
    assert_eq!(body.matches(probe).count(), 1, "{body}");
    body.replace(probe, "refused \"$1\"")
}

/// A command with an unreadable record that answers signal 0 with `EPERM` runs until its limit:
/// `deadline` returns 124. A command with an unreadable record that the shell has reaped returns
/// its own code.
#[test]
fn a_command_that_a_look_cannot_read_or_signal_is_held_to_its_limit() {
    let script = lane_script();
    let rows = [
        (true, "2 sleep 600", 124, true),
        (false, "30 bash -c 'exit 7'", 7, false),
    ];
    for (eperm, command, code, passed) in rows {
        let lane = Lane::new();
        let bodies = [
            deaf(&script),
            cut(&script, &["reap", "stop_group", "drain_group", "on_signal"]),
            blind(&cut(&script, &["deadline"]), "id"),
        ]
        .concat();
        let program = format!(
            "{}{}code=0\ndeadline {command} || code=$?\nexit \"$code\"\n",
            prelude(&lane, &bodies),
            unread("CHILD", eperm)
        );
        let ran = waited(
            bash(&lane, &program),
            Streams::Piped,
            PAUSED,
            "the deadline waited past its limit for a command it could not read",
        );
        assert_eq!(ran.code, Some(code), "{command}: {}", ran.stderr);
        assert_eq!(
            ran.stderr.contains("; stopping it"),
            passed,
            "{command}: {}",
            ran.stderr
        );
    }
}
/// In the script `blinded` generates, `deadline` cannot read the timer record, and its signal-0
/// probe of the timer fails with `EPERM`.
fn blinded(lane: &Lane, script: &str) -> String {
    let bodies = [
        deaf(script),
        cut(script, &["reap", "stop_group", "drain_group", "on_signal"]),
        blind(&cut(script, &["deadline"]), "id"),
    ]
    .concat();
    format!("{}{}", prelude(lane, &bodies), unread("TIMER", true))
}

/// With `blinded`, `deadline` reports 20 consecutive unread timer probes and continues monitoring
/// the command.
#[test]
fn a_command_whose_timer_twenty_looks_cannot_read_returns_its_own_code() {
    let lane = Lane::new();
    let program = format!(
        "{}code=0\ndeadline 20 bash -c 'sleep 3; exit 7' || code=$?\nexit \"$code\"\n",
        blinded(&lane, &lane_script())
    );
    let ran = waited(
        bash(&lane, &program),
        Streams::Piped,
        PAUSED,
        "the deadline's shell",
    );
    assert_eq!(ran.code, Some(7), "{}", ran.stderr);
    let line = ran
        .stderr
        .lines()
        .find(|line| line.starts_with("deadline: 20 looks in a row read no record of the timer "))
        .unwrap_or_else(|| panic!("no line of the unread timer: {}", ran.stderr));
    assert!(
        line.contains(" of bash; the shell's clock holds bash (") && line.ends_with(") to 20"),
        "{line}"
    );
    assert!(!ran.stderr.contains("; stopping it"), "{}", ran.stderr);
}

#[test]
fn a_hung_command_whose_timer_cannot_be_read_is_stopped_at_its_limit_by_the_shell_s_clock() {
    let lane = Lane::new();
    let program = format!(
        "{}{LOST}code=0\ndeadline 2 sleep 600 || code=$?\nexit \"$code\"\n",
        blinded(&lane, &lane_script())
    );
    let ran = waited(
        bash(&lane, &program),
        Streams::Piped,
        PAUSED,
        "the deadline waited without a clock for a command whose timer it could not read",
    );
    assert_eq!(ran.code, Some(124), "{}", ran.stderr);
    let line = ran
        .stderr
        .lines()
        .find(|line| line.ends_with(" unread; stopping it"))
        .unwrap_or_else(|| panic!("no line of the clock's cutoff: {}", ran.stderr));
    let (pid, rest) = line
        .strip_prefix("deadline: sleep (")
        .and_then(|rest| rest.split_once(") "))
        .unwrap_or_else(|| panic!("the line names the command and its ID: {line}"));
    assert!(digits(pid), "{line}");
    assert!(
        rest.starts_with("passed 2 by the shell's clock with its timer "),
        "{line}"
    );
    assert!(!alive(pid), "the command {pid} outlived its stop: {line}");
}

/// With `blinded` and `SWAP`, a bystander holds the timer's number when `deadline` cleans up.
#[test]
fn a_timer_number_that_names_another_process_behind_twenty_unread_looks_gets_no_signal() {
    let lane = Lane::new();
    let noted = lane.path("bystander");
    let program = format!(
        "{}{SWAP}bystander=$(bash -c 'sleep 600 > /dev/null 2>&1 & echo $!')\n\
         echo \"$bystander\" > {}\n\
         code=0\ndeadline 30 bash -c 'sleep 2; exit 7' || code=$?\nexit \"$code\"\n",
        blinded(&lane, &lane_script()),
        quoted_path(&noted)
    );
    let ran = waited(
        bash(&lane, &program),
        Streams::Piped,
        PAUSED,
        "the deadline's shell",
    );
    assert_eq!(ran.code, Some(7), "{}", ran.stderr);
    assert!(
        ran.stderr
            .contains("20 looks in a row read no record of the timer "),
        "{}",
        ran.stderr
    );
    let pid = fs::read_to_string(&noted).expect("the program noted its bystander");
    assert!(alive(pid.trim()), "deadline signalled the bystander {pid}");
}

/// The leader ignores `TERM`, its record is unreadable in the grace loop and its signal 0 is
/// refused with `EPERM`. `stop_group` keeps looking until its grace timer ends, sends the group
/// `KILL`, and the lane exits 143. With the grace timer hidden as well and the bound of the looks
/// at 40, `stop_group` prints its line, sends the `KILL`, and the lane exits 143.
#[test]
fn a_leader_that_a_look_cannot_read_or_signal_gets_its_kill_at_the_end_of_the_grace() {
    let script = lane_script();
    let stop = cut(&script, &["stop_group"]);
    let bound = "\"$looks\" -ge 800";
    assert_eq!(stop.matches("  sleep 30 &\n").count(), 1, "{stop}");
    let line = "stop_group: 800 looks read the end of neither ";
    for (who, printed) in [("leader", false), ("entry", true)] {
        let lane = Lane::new();
        let bodies = [
            deaf(&script),
            blind(&stop, "entry")
                .replace("  sleep 30 &\n", "  sleep 2 &\n")
                .replace(bound, "\"$looks\" -ge 40"),
            cut(&script, &["reap", "drain_group", "on_signal", "deadline"]),
        ]
        .concat();
        let program = format!(
            "{}{}setsid bash -c 'trap \"\" TERM; sleep 600' &\nCHILD=$!\nsleep 0.5\n\
             kill -TERM $$\nsleep 60\n",
            prelude(&lane, &bodies),
            unread(who, true)
        );
        let ran = waited(
            bash(&lane, &program),
            Streams::Piped,
            PAUSED,
            "the stop waited without a bound for a leader it could not read",
        );
        assert_eq!(ran.code, Some(143), "{who}: {}", ran.stderr);
        assert_eq!(ran.stderr.contains(line), printed, "{who}: {}", ran.stderr);
        await_untracked(&lane, 0);
        assert_eq!(tracked(&lane), [], "{who}: the leader outlived the stop");
    }
}

/// The stop handler's `KILL` to the copier fails, so the handler exits 143 while the copier, a
/// `sleep 600`, still runs.
#[test]
fn a_stop_whose_kill_misses_the_copier_waits_for_no_copier() {
    let lane = Lane::new();
    let bodies = cut(
        &lane_script(),
        &["absent", "reap", "stop_group", "on_signal"],
    );
    let program = format!(
        "{}kill() {{\n  [ \"$1 $2\" != \"-KILL ${{COPY_PID-}}\" ] || return 1\n  builtin kill \"$@\"\n}}\n\
         sleep 600 > /dev/null 2>&1 &\nCOPY_PID=$!\nkill -TERM $$\nsleep 60\n",
        prelude(&lane, &bodies)
    );
    let ran = waited(
        bash(&lane, &program),
        Streams::Piped,
        PAUSED,
        "the stop waited for a copier its kill did not find",
    );
    assert_eq!(ran.code, Some(143), "{}", ran.stderr);
}

/// `DEAF_KILL` simulates a successful `kill -KILL` call while the target stays alive.
const DEAF_KILL: &str = "kill() {\n  [ \"$1\" != -KILL ] || return 0\n  builtin kill \"$@\"\n}\n";

const COPIER: &str = "sleep 600 > /dev/null 2>&1 &\nCOPY_PID=$!\nkill -TERM $$\nsleep 60\n";

fn unreaped(lane: &Lane, reap: &str, hide: &str, tail: &str, prefix: &str) -> String {
    let script = lane_script();
    let cutoff = "cutoff=$((SECONDS + 11))";
    assert_eq!(reap.matches(cutoff).count(), 1, "{reap}");
    let bodies = [
        deaf(&script),
        reap.replace(cutoff, "cutoff=$((SECONDS + 2))"),
        cut(&script, &["stop_group", "on_signal"]).replace("  sleep 30 &\n", "  sleep 1 &\n"),
    ]
    .concat();
    let program = format!("{}{hide}{DEAF_KILL}{tail}", prelude(lane, &bodies));
    let ran = waited(
        bash(lane, &program),
        Streams::Piped,
        PAUSED,
        "the stop waited without a bound for a process that outlived its kill",
    );
    assert_eq!(ran.code, Some(143), "{tail}: {}", ran.stderr);
    ran.stderr
        .lines()
        .find(|line| line.starts_with(prefix))
        .unwrap_or_else(|| panic!("no line starts with {prefix:?}: {}", ran.stderr))
        .to_owned()
}

#[test]
fn a_process_that_outlives_its_kill_ends_the_stop_s_wait_at_the_cutoff_of_the_shell_s_clock() {
    let reap = cut(&lane_script(), &["reap"]);
    let leader = "setsid bash -c 'trap \"\" TERM; sleep 600' > /dev/null 2>&1 &\nCHILD=$!\n\
                  sleep 0.5\nkill -TERM $$\nsleep 60\n";
    let rows = [
        (
            COPIER,
            "on_signal: the copier ",
            "KILL its record shows state S",
        ),
        (
            leader,
            "stop_group: the leader ",
            "KILL its record shows state S",
        ),
    ];
    for (tail, prefix, state) in rows {
        let lane = Lane::new();
        let line = unreaped(&lane, &reap, &unread("none", false), tail, prefix);
        let rest = line.strip_prefix(prefix).expect("the line starts so");
        let (pid, rest) = rest.split_once(' ').expect("the line names an ID");
        assert!(digits(pid), "{line}");
        assert_eq!(
            rest,
            format!("stays unreaped: 10 seconds behind its {state}"),
            "{line}"
        );
    }
}

/// The leader's first thread has exited and its second runs on, so its record shows state `Z`
/// with two threads after `DEAF_KILL` reports success for `kill -KILL`.
#[test]
fn a_leader_whose_first_thread_has_exited_ends_the_stop_s_wait_at_the_cutoff() {
    let lane = Lane::new();
    let program = threaded(&lane);
    let tail = format!(
        "setsid {} 600000 ignored > /dev/null 2>&1 &\nCHILD=$!\nsleep 0.5\nkill -TERM $$\nsleep 60\n",
        quoted_path(&program)
    );
    let reap = cut(&lane_script(), &["reap"]);
    let prefix = "stop_group: the leader ";
    let line = unreaped(&lane, &reap, &unread("none", false), &tail, prefix);
    assert!(
        line.ends_with(
            " stays unreaped: 10 seconds behind its KILL its record shows state Z with 2 threads"
        ),
        "{line}"
    );
}

#[test]
fn a_copier_whose_record_and_signal_0_tell_nothing_ends_the_stop_s_wait_at_the_cutoff() {
    let lane = Lane::new();
    let reap = blind(&cut(&lane_script(), &["reap"]), "1");
    let prefix = "on_signal: the copier ";
    let line = unreaped(&lane, &reap, &unread("copier", true), COPIER, prefix);
    assert!(
        line.ends_with(
            " stays unreaped: 10 seconds behind its KILL no look read its record or its end"
        ),
        "{line}"
    );
}

#[test]
fn a_copier_behind_a_failed_pause_is_left_unreaped_with_a_line() {
    let lane = Lane::new();
    let reap = cut(&lane_script(), &["reap"]);
    assert_eq!(reap.matches("/dev/ptmx").count(), 1, "{reap}");
    let reap = reap.replace("/dev/ptmx", &quoted_path(&lane.path("no-ptmx")));
    let prefix = "on_signal: the copier ";
    let line = unreaped(&lane, &reap, &unread("none", false), COPIER, prefix);
    assert!(
        line.contains(" stays unreaped: behind its KILL its record shows state ")
            && line.ends_with(", and the pause ahead of the next look failed"),
        "{line}"
    );
}

#[test]
fn a_reap_that_cannot_open_the_shell_s_status_looks_by_signal_0_alone_under_nounset() {
    let lane = Lane::new();
    let reap = cut(&lane_script(), &["reap"]);
    assert_eq!(reap.matches("/proc/self/status").count(), 1, "{reap}");
    let reap = reap.replace("/proc/self/status", &quoted_path(&lane.path("no-status")));
    let hide = format!("set -u\n{}", unread("none", false));
    let prefix = "on_signal: the copier ";
    let line = unreaped(&lane, &reap, &hide, COPIER, prefix);
    assert!(
        line.ends_with(
            " stays unreaped: 10 seconds behind its KILL no look read its record or its end"
        ),
        "{line}"
    );
}

/// `READ` makes a stalled child-status check fail the test before the 20-second command deadline
/// expires.
const READ: Duration = Duration::from_secs(12);

#[test]
fn a_script_path_that_holds_a_line_feed_leaves_a_look_its_read_of_a_reaped_child() {
    let script = lane_script();
    let rows = [
        (
            "deadline",
            [
                cut(
                    &script,
                    &["absent", "reap", "stop_group", "drain_group", "on_signal"],
                ),
                blind(&cut(&script, &["deadline"]), "id"),
            ]
            .concat(),
            unread("CHILD", false),
            "code=0\ndeadline 20 bash -c 'exit 7' || code=$?\nexit \"$code\"\n",
            7,
        ),
        (
            "stop_group",
            [
                cut(&script, &["absent", "reap", "on_signal"]),
                blind(&cut(&script, &["stop_group"]), "entry"),
            ]
            .concat(),
            unread("leader", false),
            "setsid bash -c 'trap \"\" TERM; sleep 1.5' &\nCHILD=$!\nsleep 0.3\n\
             kill -TERM $$\nsleep 60\n",
            143,
        ),
    ];
    for (name, bodies, hide, tail, code) in rows {
        let lane = Lane::new();
        let file = directory(&lane, "with\nfeed").join("program.sh");
        fs::write(&file, format!("{}{hide}{tail}", prelude(&lane, &bodies)))
            .expect("the program is written");
        let mut command = lane.command("bash");
        command.arg(&file).stdin(Stdio::null());
        let ran = waited(
            command,
            Streams::Piped,
            READ,
            "a look did not read the end of a reaped child",
        );
        assert_eq!(ran.code, Some(code), "{name}: {}", ran.stderr);
        assert!(
            !ran.stderr.contains("; stopping it"),
            "{name}: {}",
            ran.stderr
        );
    }
}

#[test]
fn a_look_under_an_uninstalled_locale_writes_no_warning_to_the_command_s_standard_error() {
    let lane = Lane::new();
    let script = lane_script();
    let bodies = [
        cut(
            &script,
            &["absent", "reap", "stop_group", "drain_group", "on_signal"],
        ),
        blind(&cut(&script, &["deadline"]), "id"),
    ]
    .concat();
    let captured = lane.path("deadline.err");
    let program = format!(
        "{}{}code=0\ndeadline 20 sleep 1 2> {} || code=$?\nexit \"$code\"\n",
        prelude(&lane, &bodies),
        unread("CHILD", false),
        quoted_path(&captured)
    );
    let mut command = bash(&lane, &program);
    command.env("LC_ALL", "xx_YY.UTF-8");
    let ran = waited(
        command,
        Streams::Piped,
        READ,
        "a look did not read the end of a reaped child",
    );
    assert_eq!(ran.code, Some(0), "{}", ran.stderr);
    assert!(
        ran.stderr.contains("setlocale"),
        "the shell warned of the locale at its start: {}",
        ran.stderr
    );
    let written = fs::read_to_string(&captured).expect("the capture reads");
    assert_eq!(
        written, "",
        "the look wrote to the command's standard error"
    );
}

#[test]
fn a_limit_that_the_shell_s_clock_cannot_count_starts_no_command() {
    let lane = Lane::new();
    let bodies = cut(
        &lane_script(),
        &[
            "absent",
            "reap",
            "stop_group",
            "drain_group",
            "on_signal",
            "deadline",
        ],
    );
    let started = lane.path("started");
    for limit in ["1e3", "inf", "5x", "-1", ".5", "''"] {
        let program = format!(
            "{}code=0\ndeadline {limit} touch {} || code=$?\nexit \"$code\"\n",
            prelude(&lane, &bodies),
            quoted_path(&started)
        );
        let ran = waited(
            bash(&lane, &program),
            Streams::Piped,
            PAUSED,
            "the deadline's shell",
        );
        assert_eq!(ran.code, Some(125), "{limit}: {}", ran.stderr);
        assert!(
            ran.stderr.contains(
                " of touch is no count of seconds, minutes, hours or days; touch is not started"
            ),
            "{limit}: {}",
            ran.stderr
        );
        assert!(!present(&started), "{limit}: the command started");
    }
}

type Started<'a> = &'a [(&'a str, &'a str)];

fn started_lane(lane: &Lane, env: Started) -> (Run, Option<Vec<String>>) {
    let dump = lane.path("rustup-env");
    executable(
        &lane.bin().join("rustup"),
        "#!/usr/bin/env bash\n[ -e \"$LANE_ENV\" ] || env > \"$LANE_ENV\"\n",
    );
    let root = directory(lane, "root");
    let mut command = lane.lane(&root, &top().join("scripts/rust-lane.sh"), &["toolchains"]);
    command.envs(env.iter().copied()).env("LANE_ENV", &dump);
    let ran = lane.run(command);
    let lines = present(&dump)
        .then(|| lines_of(&fs::read_to_string(&dump).expect("the stand-in's environment reads")));
    fs::remove_dir_all(&root).expect("the lane's starting directory is removed");
    let _ = fs::remove_file(&dump);
    (ran, lines)
}

#[test]
fn a_lane_started_in_posix_mode_runs_its_commands_outside_it() {
    let lane = Lane::new();
    let rows: [Started; 2] = [
        &[("POSIXLY_CORRECT", "y"), ("SHELLOPTS", "braceexpand")],
        &[("SHELLOPTS", "posix")],
    ];
    for env in rows {
        let (ran, lines) = started_lane(&lane, env);
        assert_eq!(ran.code, Some(0), "{env:?}: {}", ran.stderr);
        let lines = lines.unwrap_or_else(|| panic!("{env:?}: the stand-in rustup did not run"));
        let options = lines
            .iter()
            .find_map(|line| line.strip_prefix("SHELLOPTS="))
            .unwrap_or_else(|| panic!("{env:?}: the lane exports SHELLOPTS: {lines:?}"));
        assert!(
            options.split(':').any(|option| option == "errexit"),
            "{env:?}: {options}"
        );
        assert!(
            !options.split(':').any(|option| option == "posix"),
            "{env:?}: {options}"
        );
        let exported: Vec<&String> = lines
            .iter()
            .filter(|line| line.starts_with("POSIXLY_CORRECT="))
            .collect();
        assert_eq!(exported, Vec::<&String>::new(), "{env:?}");
    }
}

#[test]
fn a_lane_whose_posix_mode_stays_on_refuses_to_run() {
    let lane = Lane::new();
    let script = lane_script();
    let (head, _) = script
        .split_once("\nset -Eeuo pipefail\n")
        .expect("the lane script sets its options");
    assert_eq!(head.matches("\nset +o posix\n").count(), 1, "{head}");
    let rows = [
        (head.to_owned(), 0, "posix 1\n", ""),
        (
            head.replace("\nset +o posix\n", "\n:\n"),
            2,
            "",
            "rust-lane.sh: POSIX mode stays on behind `set +o posix`; \
             a timed read of the lane can lose its timeout there\n",
        ),
    ];
    for (head, code, stdout, stderr) in rows {
        let program = format!("{head}\nshopt -qo posix\necho \"posix $?\"\n");
        let mut command = bash(&lane, &program);
        command.env("POSIXLY_CORRECT", "y");
        let ran = waited(
            command,
            Streams::Piped,
            PAUSED,
            "the head of the lane script",
        );
        assert_eq!(ran.code, Some(code), "{}", ran.stderr);
        assert_eq!(ran.stdout, stdout, "{}", ran.stderr);
        assert_eq!(ran.stderr, stderr);
    }
}

#[test]
fn a_lane_started_at_a_compatibility_level_of_5_0_or_lower_refuses_to_run() {
    let lane = Lane::new();
    let startup = lane.path("startup.sh");
    fs::write(&startup, "shopt -s compat44\n").expect("the startup file is written");
    let startup = startup.to_str().expect("the scratch path is UTF-8");
    let rows: [(Started, Option<&str>); 9] = [
        (&[("BASH_COMPAT", "5.0")], Some("5.0")),
        (&[("BASH_COMPAT", "50")], Some("50")),
        (&[("BASH_COMPAT", "4.4")], Some("4.4")),
        (&[("BASH_COMPAT", "3.1")], Some("3.1")),
        (&[("BASHOPTS", "compat44")], Some("44")),
        (&[("BASH_ENV", startup)], Some("44")),
        (&[("BASH_COMPAT", "5.1")], None),
        (&[("BASH_COMPAT", "52")], None),
        (&[], None),
    ];
    for (env, refused) in rows {
        let (ran, lines) = started_lane(&lane, env);
        let Some(level) = refused else {
            assert_eq!(ran.code, Some(0), "{env:?}: {}", ran.stderr);
            assert!(lines.is_some(), "{env:?}: the stand-in rustup did not run");
            continue;
        };
        assert_eq!(ran.code, Some(2), "{env:?}: {}", ran.stderr);
        assert_eq!(
            ran.stderr,
            format!(
                "rust-lane.sh: BASH_COMPAT={level} backs a here-string with a temporary file, \
                 and the lane reads the end of a child through a here-string on a pipe; \
                 unset BASH_COMPAT or set it to 5.1 or higher\n"
            ),
            "{env:?}"
        );
        assert!(lines.is_none(), "{env:?}: the lane started its command");
        assert!(
            !present(&lane.path("evidence")),
            "{env:?}: the lane made its evidence directory"
        );
    }
}
