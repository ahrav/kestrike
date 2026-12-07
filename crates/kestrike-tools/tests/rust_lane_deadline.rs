//! The cases of the lane script's `step`, `deadline`, `stop_group`, `drain_group` and
//! `on_signal`. Five cases cut those functions out of `scripts/rust-lane.sh`, join them into a
//! program for `bash -c` and start that shell under the environment [`Lane::command`] gives it;
//! each signal those cases log is one their shell sends. The [`Lane`] of a case lives until its
//! last assertion, and its drop ends each process that still carries the case's marker. The
//! other cases drive this file's helpers on planted inputs, and one starts the `toolchains` lane
//! with `COPY_PID` naming an unmarked bystander that the case holds and ends itself.

#![cfg(target_os = "linux")]

use std::ffi::OsString;
use std::fs::{self, DirBuilder};
use std::io::{self, Read};
use std::os::unix::fs::DirBuilderExt;
use std::os::unix::process::{CommandExt, ExitStatusExt};
use std::panic::{self, AssertUnwindSafe};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

use kestrike_tools::shell;
use kestrike_tools::text::Text;

use crate::pre_push_checks::push::{Run, signal, top, which};
use crate::process_support::Pinned;
use crate::restart::{executable, waitable};
use crate::rust_lane::{Lane, led_by, scanned};

/// The bound of a stopped shell's run and of [`await_untracked`], on the monotonic clock. Each
/// passes or fails by the event it waits for, and the bound ends a hang.
const HANG: Duration = Duration::from_secs(120);

/// The bound of the steps' shell, on the monotonic clock from a reading before its start.
const STEPS: Duration = Duration::from_secs(120);

/// The bound of each shell of the drained deadline's case, on the monotonic clock from a reading
/// before its start.
const DRAINED: Duration = Duration::from_secs(90);

/// The pause between two looks at a shell or at the scan.
const LOOK: Duration = Duration::from_millis(10);

/// Where a shell's standard output and standard error go.
#[derive(Clone, Copy)]
enum Streams {
    Piped,
    Null,
}

fn lane_script() -> String {
    let path = top().join("scripts/rust-lane.sh");
    fs::read_to_string(&path).unwrap_or_else(|error| panic!("{}: {error}", path.display()))
}

/// `cut` returns each function `names` lists, in that order, from the text `\nNAME() {` of
/// `script` through the next `\n}\n`. It panics if either delimiter is missing.
fn cut(script: &str, names: &[&str]) -> String {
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
        assert!(
            begun.elapsed() < limit,
            "{reason}: the shell's run passed {limit:?}"
        );
        if let (Some(status), true) = (status, read) {
            return Run {
                code: status.code(),
                stdout: joined(stdout),
                stderr: joined(stderr),
            };
        }
        thread::sleep(LOOK);
    }
}

/// `HeldChild` is the waiter of a child the case starts. On drop it sends `SIGKILL` where
/// `try_wait` returns `Ok(None)`, then calls `wait` whatever `try_wait` or `kill` returned.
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
/// shell reaps a member of a group whose leader it reaped and a probe of that group finds it
/// empty once its last member has exited.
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
/// arguments joined by spaces and trimmed by the rules of Python's `str.strip`. `tracked` skips
/// an id whose `cmdline` read fails with `ENOENT` or `ESRCH`, the errors of a process that has
/// left, and panics on any other read error.
pub(crate) fn tracked(lane: &Lane) -> Vec<(libc::pid_t, String)> {
    let found = scanned(lane.marker()).expect("/proc lists");
    found
        .into_iter()
        .filter_map(|pid| {
            let path = format!("/proc/{pid}/cmdline");
            let listed = match fs::read(&path) {
                Ok(listed) => listed,
                Err(error)
                    if error.kind() == io::ErrorKind::NotFound
                        || error.raw_os_error() == Some(libc::ESRCH) =>
                {
                    return None;
                }
                Err(error) => panic!("{path}: {error}"),
            };
            let spaced: Vec<u8> = listed
                .iter()
                .map(|&byte| if byte == 0 { b' ' } else { byte })
                .collect();
            let text = String::from_utf8(spaced).expect("a command line is UTF-8");
            Some((pid, Text::from(text).strip().to_string()))
        })
        .collect()
}

/// `await_untracked` looks every [`LOOK`] until [`scanned`] finds no process with `lane`'s marker
/// or [`HANG`] has passed on the monotonic clock from its first look. A process sent `TERM` or
/// `KILL` can stand in `/proc` for as long as the host takes to run it once, so the caller judges
/// the processes that remain behind this wait.
pub(crate) fn await_untracked(lane: &Lane) {
    let begun = Instant::now();
    while !scanned(lane.marker()).expect("/proc lists").is_empty() && begun.elapsed() < HANG {
        thread::sleep(LOOK);
    }
}

fn took(line: &str, name: &str, limit: Option<&str>) -> Option<u64> {
    let rest = line.strip_prefix(name)?.strip_prefix(" took ")?;
    let figure = match limit {
        None => rest.strip_suffix(" s")?,
        Some(limit) => rest.strip_suffix(&format!(" s of its {limit} deadline"))?,
    };
    let digits = !figure.is_empty() && figure.bytes().all(|byte| byte.is_ascii_digit());
    digits.then(|| figure.parse().ok()).flatten()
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
            let digits = !figure.is_empty() && figure.bytes().all(|byte| byte.is_ascii_digit());
            (digits && pair[1] == "  grace=$!").then(|| figure.to_owned())
        })
        .expect("the lane script starts a grace timer")
}

/// `stopped_lane` runs the shell program `window` with the stand-in `grace/sleep` first on its
/// `PATH`. When its first argument is `grace`, the stand-in sleeps ten times [`HANG`]; for any
/// other it runs the host's `sleep`. A stop that waits for the grace then holds the shell past
/// [`HANG`], which fails the case with `reason`.
fn stopped_lane(lane: &Lane, grace: &str, window: &str, reason: &str) -> Run {
    let stand_in = directory(lane, "grace");
    let sleep = quoted_path(&which("sleep"));
    let long = 10 * HANG.as_secs();
    executable(
        &stand_in.join("sleep"),
        &format!(
            "#!/usr/bin/env bash\n[ \"$1\" != {grace} ] || exec {sleep} {long}\nexec {sleep} \"$@\"\n"
        ),
    );
    let mut command = bash(lane, window);
    command.env("PATH", ahead(&stand_in, led_by(&lane.bin())));
    waited(command, Streams::Piped, HANG, reason)
}

/// `deadline` reaps a batch's leader with `wait -n` and then drains its group. A stop right after
/// the reap finds no process at the leader's id and sends what remains of the group `KILL` at
/// once. The shell's `wait` here takes the place of that `wait -n`, and its `TERM` follows the
/// reap.
#[test]
fn a_stop_between_a_leader_s_reap_and_its_drain_kills_the_group_at_once() {
    let lane = Lane::new();
    let script = lane_script();
    let bodies = cut(&script, &["stop_group", "on_signal"]);
    let evidence = quoted_path(lane.dir());
    let window = format!(
        "EVIDENCE={evidence}\nCHILD= TIMER= STARTING=\n{bodies}trap on_signal TERM INT\n\
         setsid bash -c \"trap '' TERM; sleep 60 &\" &\nCHILD=$!\nwait \"$CHILD\" || true\n\
         kill -TERM $$\nsleep 60\n"
    );
    let begun = Instant::now();
    let ran = stopped_lane(
        &lane,
        &grace(&script),
        &window,
        "the stop waited for a leader already reaped",
    );
    assert_eq!(ran.code, Some(143), "{}", ran.stderr);
    // The member `sleep 60` holds the shell's pipes, so `stopped_lane` returns no sooner than the
    // member's end.
    assert!(
        begun.elapsed() < Duration::from_secs(60),
        "the group's member ran its sixty seconds: the stop sent its group no KILL"
    );
    await_untracked(&lane);
    assert_eq!(lane.read("exit.txt"), "143\n");
    assert_eq!(tracked(&lane), [], "the group's member survived the stop");
}

/// `stop_group` sends the leader's group `TERM`, starts its grace timer and waits with `wait -n`
/// for the leader or the grace timer to exit. If the shell reaps the leader after `TERM` but
/// before that wait, `kill -0` takes the handler to the `KILL` at once. The `DEBUG` trap pauses
/// the first `stop_group` command after the grace timer starts until the leader exits, then runs
/// `eval :`. Once `kill -0` finds the leader reaped, `eval :` makes bash read a new command
/// string, at which bash drops the leader's finished job from its table ahead of the handler's
/// `wait -n`. The case expects exit status 143, an empty `tracked` result and a standard error
/// free of `no such job`; bash may still report the grace timer that the handler killed.
#[test]
fn a_stop_whose_term_ends_the_leader_ahead_of_the_wait_for_it_sits_out_no_grace() {
    let lane = Lane::new();
    let script = lane_script();
    let bodies = cut(&script, &["stop_group", "on_signal"]);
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
        &grace(&script),
        &window,
        "the stop sat out the grace for a leader that had left",
    );
    assert_eq!(ran.code, Some(143), "{}", ran.stderr);
    assert!(
        !ran.stderr.contains("no such job"),
        "the handler waited for a process ID that named no job"
    );
    await_untracked(&lane);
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
/// has exited. Each row has a [`Lane`] of its own, whose drop ends the row's processes before the
/// next row starts.
#[test]
fn a_stop_while_a_deadline_starts_its_command_and_its_timer_leaves_neither() {
    let script = lane_script();
    let bodies = cut(&script, &["stop_group", "on_signal", "deadline"]);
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
        await_untracked(&lane);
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
/// orphans, and its streams go to the null device: a stop inside `stop_group` leaves its grace
/// timer running. `deadline_kills` panics if the log names two groups.
fn deadline_kills(lane: &Lane, command: &str, stop_in_limit: bool) -> Kills {
    let bodies = cut(
        &lane_script(),
        &["stop_group", "drain_group", "on_signal", "deadline"],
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
/// group, which the digits behind its last ` -` name. `parsed` panics on a line with no status,
/// on a group named by anything but a positive process id, and where two groups are named.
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
            let digits = !target.is_empty() && target.bytes().all(|byte| byte.is_ascii_digit());
            digits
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

/// When the limit passes, `deadline --drain` stops the batch's group with one `TERM` and one
/// `KILL`, and the leader's reap ends the group's cleanup. When the leader exits first, the drain
/// stops the remaining members and finishes when a probe finds the group empty. If the lane
/// stops during the limit's stop, it sends the group a second `TERM` ahead of its `KILL`, and no
/// call to a single id fails: the fired timer, which the shell has reaped, gets no signal.
#[test]
fn each_arm_of_a_drained_deadline_cleans_the_group_once_and_sends_nothing_to_it_once_it_is_empty() {
    let lane = Lane::new();
    let (code, group, single) = deadline_kills(&lane, "1 bash -c 'sleep 60'", false);
    assert_eq!(
        (code, signals(&group)),
        (Some(124), vec!["-TERM", "-KILL"]),
        "{group:?} {single:?}"
    );
    let member = "bash -c 'trap \"exit 0\" TERM; while :; do sleep 0.05; done'";
    let leader = format!("600 bash -c {}", quoted(&format!("{member} & sleep 0.3")));
    let (code, group, single) = deadline_kills(&lane, &leader, false);
    assert_eq!(code, Some(0), "{group:?} {single:?}");
    let probed = [(0, "-0".to_owned()), (0, "-TERM".to_owned())];
    assert_eq!(group[..group.len().min(2)], probed, "{group:?}");
    let empty = group
        .iter()
        .position(|(status, signal)| signal == "-0" && *status != 0)
        .unwrap_or_else(|| panic!("the drain never found the group empty: {group:?}"));
    assert_eq!(
        group[empty + 1..],
        [],
        "the drain signalled a group it had found empty"
    );
    // `deadline` sends the timer `TERM` and returns at once, so the scan can still list the timer
    // here; the timer's limit is longer than the wait.
    await_untracked(&lane);
    assert_eq!(
        tracked(&lane),
        [],
        "a member of the drained group, or the timer, survived"
    );
    // The leader takes two seconds to exit on a `TERM`: the limit passes at one second, and the
    // lane's stop comes once the limit's `TERM` is logged, so the group gets a second `TERM`
    // ahead of its `KILL`.
    let slow = "1 bash -c \"trap 'sleep 2; exit 0' TERM; while :; do sleep 0.05; done\"";
    let (code, group, single) = deadline_kills(&lane, slow, true);
    assert_eq!(code, Some(143), "{group:?} {single:?}");
    assert_eq!(
        signals(&group),
        ["-TERM", "-TERM", "-KILL"],
        "{group:?} {single:?}"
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
    let mut timer = started(&mut command);
    let pid = libc::pid_t::try_from(timer.0.id()).expect("a process id fits pid_t");
    let begun = Instant::now();
    let running = |timer: &mut HeldChild| {
        timer
            .0
            .try_wait()
            .expect("the timer is waited for")
            .is_none()
    };
    while !present(&lane.path("timing")) {
        assert!(running(&mut timer), "the timer ended ahead of `timing`");
        assert!(begun.elapsed() < HANG, "the timer wrote `timing`");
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
/// `mark`/`go` handshake lets the case send `TERM` during `toolchains`. The case sends the
/// bystander `TERM` through the pidfd and requires its reaped status to name `SIGTERM`: a
/// `SIGKILL` the stop sent first fixes that status, since the kernel drops a later `TERM` to a
/// process a fatal signal already ends.
#[test]
fn a_stop_kills_no_process_an_inherited_copy_pid_names() {
    let lane = Lane::new();
    let mut sleeper = Command::new(which("sleep"));
    sleeper
        .arg("600")
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    let mut bystander = started(&mut sleeper);
    let pinned = Pinned::child(&bystander.0);
    executable(
        &lane.bin().join("rustup"),
        "#!/usr/bin/env bash\ntouch \"$LANE_MARK\"\n\
         for _ in $(seq 600); do [ -e \"$LANE_GO\" ] && break; sleep 0.05; done\n",
    );
    let root = directory(&lane, "root");
    let mut command = lane.lane(&root, &top().join("scripts/rust-lane.sh"), &["toolchains"]);
    command
        .env("COPY_PID", pinned.pid.to_string())
        .env("LANE_MARK", lane.path("mark"))
        .env("LANE_GO", lane.path("go"));
    let begun = Instant::now();
    let running = lane.start(command);
    let mark = lane.path("mark");
    loop {
        let ended = running.ended();
        if present(&mark) {
            break;
        }
        if ended {
            let (status, stdout, stderr) = running.wait(HANG.saturating_sub(begun.elapsed()));
            panic!("the lane ended at {status} ahead of its stand-in rustup: {stdout}{stderr}");
        }
        assert!(begun.elapsed() < HANG, "the stand-in rustup started");
        thread::sleep(LOOK);
    }
    signal(running.pid(), libc::SIGTERM);
    fs::File::create_new(lane.path("go")).expect("go is made");
    let (status, stdout, stderr) = running.wait(HANG.saturating_sub(begun.elapsed()));
    assert_eq!(status.code(), Some(143), "{stdout}{stderr}");
    assert_eq!(lane.read("evidence/exit.txt"), "143\n");
    assert!(
        !pinned.ended(),
        "the stop killed the process COPY_PID named"
    );
    assert_eq!(pinned.signal(libc::SIGTERM).ok(), Some(true));
    let ended = loop {
        if let Some(ended) = bystander.0.try_wait().expect("the bystander is waited for") {
            break ended;
        }
        assert!(begun.elapsed() < HANG, "the bystander ended on its TERM");
        thread::sleep(LOOK);
    };
    assert_eq!(
        ended.signal(),
        Some(libc::SIGTERM),
        "the stop killed the process COPY_PID named"
    );
    pinned.released();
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
