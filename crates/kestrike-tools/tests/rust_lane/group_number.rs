//! The tests exercise the signals that `stop_group`, `drain_group` and `on_signal` in
//! `scripts/rust-lane.sh` send to a process group by its number. Each test cuts the three
//! functions and `deadline` out of the script, joins them into a program for `bash -c` and starts
//! that shell under a [`Lane`]. The program logs each `kill` of the functions with its status in
//! `evidence/kills` and writes its streams to `evidence/out`, so descendants that outlive the
//! shell inherit file-backed output streams.
//!
//! Each `a_bystander` test starts the shell in its own PID namespace, whose root sets the next
//! process ID. Its planter starts a bystander at the number a reaped leader left, under a second
//! [`Lane`]'s marker, and the test holds the bystander by a [`Pinned`] and requests a reply after
//! the stop. On a host that refuses the namespace, these tests print `not run` with the host's
//! refusal and pass.
//!
//! The three functions have six limits when identifying a process group by number:
//!
//! - The kernel can reuse a number between a read of the process table and the `kill` behind it.
//! - A group at the number whose own leader has already ended, formed between the reap and the
//!   function's reading of the clock, passes the function's age check: the kernel must reuse the
//!   number inside that gap.
//! - A start tick is 10 ms wide, and the comparison is "at or before": a member started in the
//!   reading's own tick counts, which a stop right behind a reap needs, and so does such a group
//!   started in that tick.
//! - A later child of the lane's own shell that took the reaped leader's number reads as the
//!   leader by its parent ID, and a `TERM` by its process ID can reach it.
//! - A process that joined the leader's group after the reading and outlives every earlier member
//!   gets no signal.
//! - A member that is a zombie whose parent has not reaped it counts as holding the number.

use std::ffi::OsStr;
use std::fs::{self, File, OpenOptions};
use std::io::{self, Write};
use std::os::unix::fs::OpenOptionsExt;
use std::os::unix::process::CommandExt;
use std::process::Command;
use std::thread;
use std::time::{Duration, Instant};

use crate::fis_support::process::Running;
use crate::pre_push_checks::push::{Run, top};
use crate::process_support::Pinned;

use super::{Lane, scanned};

/// The bound of each shell a test starts and of each wait for a file or a process, on the
/// monotonic clock from a reading taken before the start or the wait's first look.
const HANG: Duration = Duration::from_secs(120);

/// The bound of a bystander's reply, on the monotonic clock from the first attempt to ask.
const ANSWER: Duration = Duration::from_secs(20);

/// The pause between two looks of a poll.
const LOOK: Duration = Duration::from_millis(10);

/// The functions every program of this file holds.
const NAMES: [&str; 4] = ["stop_group", "drain_group", "on_signal", "deadline"];

/// The `kill` every program defines over the builtin: it appends `<status> <arguments>` to
/// `evidence/kills` and returns the builtin's status. Where the program defines `held`, each call
/// runs it first.
const LOGGED: &str = concat!(
    "kill() { local code=0; ! declare -F held > /dev/null || held; ",
    "builtin kill \"$@\" 2>/dev/null || code=$?; ",
    "echo \"$code $*\" >> \"$EVIDENCE/kills\"; return \"$code\"; }\n",
);

fn lane_script() -> String {
    let path = top().join("scripts/rust-lane.sh");
    fs::read_to_string(&path).unwrap_or_else(|error| panic!("{}: {error}", path.display()))
}

/// `cut` returns the definitions in `names` order, each from `NAME() {` after a newline in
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

fn program(body: &str) -> String {
    let functions = cut(&lane_script(), &NAMES);
    format!(
        "mkdir -p \"$EVIDENCE\"\nexec > \"$EVIDENCE/out\" 2>&1\nCHILD= TIMER= STARTING= REAPED=\n\
         {functions}{LOGGED}trap on_signal TERM INT\n{body}"
    )
}

/// `adopting` makes the shell that `command` starts the reaper of its orphaned descendants, so a
/// member that outlives its leader leaves the process table once it has exited and the shell's
/// SIGCHLD handler has run.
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

fn ran(lane: &Lane, program: &str) -> Run {
    let mut command = lane.command("bash");
    command.args(["-c", program]);
    adopting(&mut command);
    lane.run_within(command, HANG)
}

/// The calls of one kill log: those to a group as (status, signal), the one number they name,
/// and those to a single ID as (status, arguments).
struct Kills {
    group: Vec<(i32, String)>,
    number: Option<String>,
    single: Vec<(i32, String)>,
}

/// `kills` reads `evidence/kills` of `lane`. A call whose arguments hold ` -- -` goes to a group,
/// which the suffix after the first ` -- -` names. `kills` panics if a status is missing or
/// invalid, or if two groups are named.
fn kills(lane: &Lane) -> Kills {
    let path = lane.path("evidence/kills");
    let text = match fs::read_to_string(&path) {
        Ok(text) => text,
        Err(error) if error.kind() == io::ErrorKind::NotFound => String::new(),
        Err(error) => panic!("{}: {error}", path.display()),
    };
    let mut read = Kills {
        group: Vec::new(),
        number: None,
        single: Vec::new(),
    };
    for line in text.lines() {
        let (code, call) = line
            .split_once(' ')
            .unwrap_or_else(|| panic!("{line:?} holds a status and arguments"));
        let code: i32 = code
            .parse()
            .unwrap_or_else(|error| panic!("{line:?}: {error}"));
        let Some((signal, number)) = call.split_once(" -- -") else {
            read.single.push((code, call.to_owned()));
            continue;
        };
        let named = read.number.get_or_insert_with(|| number.to_owned());
        assert_eq!(named, number, "the log names two groups: {text}");
        read.group.push((code, signal.to_owned()));
    }
    read
}

fn signals(group: &[(i32, String)]) -> Vec<&str> {
    group.iter().map(|(_, signal)| signal.as_str()).collect()
}

/// `untracked` looks every [`LOOK`] until [`scanned`] finds no process with `lane`'s marker or
/// [`HANG`] has passed from its first look, and returns the last scan. A process sent `KILL` can
/// stand in `/proc` until the host has run it once.
fn untracked(lane: &Lane) -> Vec<libc::pid_t> {
    let begun = Instant::now();
    loop {
        let found = scanned(lane.marker()).expect("/proc lists");
        if found.is_empty() || begun.elapsed() >= HANG {
            return found;
        }
        thread::sleep(LOOK);
    }
}

fn out(lane: &Lane) -> String {
    fs::read_to_string(lane.path("evidence/out")).unwrap_or_default()
}

/// The leader of each row is its group's one member, so the group is empty once the shell has
/// reaped it. The log records each `kill` call. At the deadline, `stop_group` sends the group a
/// single `TERM` while the leader is alive. For `drain_group` and `on_signal`, the expected
/// group-call log is empty after the shell reaps the leader.
#[test]
fn a_group_that_emptied_at_its_leader_s_reap_gets_no_signal_by_its_number() {
    let rows = [
        (
            "stop_group",
            "code=0\ndeadline 1 sleep 600 || code=$?\nexit \"$code\"\n",
            124,
            vec!["-TERM"],
        ),
        (
            "drain_group",
            "code=0\ndeadline --drain 600 true || code=$?\nexit \"$code\"\n",
            0,
            Vec::new(),
        ),
        (
            "on_signal",
            "setsid true &\nCHILD=$!\nwait \"$CHILD\" || true\nkill -TERM $$\nsleep 600\n",
            143,
            Vec::new(),
        ),
    ];
    for (function, body, code, sent) in rows {
        let lane = Lane::new();
        let step = ran(&lane, &program(body));
        let log = kills(&lane);
        assert_eq!(step.code, Some(code), "{function}: {}", out(&lane));
        assert_eq!(signals(&log.group), sent, "{function}: {:?}", log.group);
        assert!(
            log.group.iter().all(|(status, _)| *status == 0),
            "{function}: {:?}",
            log.group
        );
        assert_eq!(untracked(&lane), [], "{function}: a process remains");
    }
}

/// `drained` runs `deadline --drain` on `command` in a shell of `lane`. With `stop_in_limit`, a
/// background loop of the shell reads the log up to 200 times, 50 ms apart, and sends the shell
/// `TERM` once the log holds a `TERM` to a group. That loop is a member of the shell's own group,
/// which [`Lane::run_within`] makes the shell lead, so the shell's ID stays the shell's while the
/// loop can still send to it.
fn drained(lane: &Lane, command: &str, stop_in_limit: bool) -> (Option<i32>, Kills) {
    let log = lane.path("evidence/kills");
    match fs::remove_file(&log) {
        Err(error) if error.kind() != io::ErrorKind::NotFound => {
            panic!("{}: {error}", log.display())
        }
        _ => {}
    }
    let stop = if stop_in_limit {
        "(for _ in {1..200}; do grep -qFe ' -TERM -- -' \"$EVIDENCE/kills\" 2>/dev/null && \
         { builtin kill -TERM $$; break; }; sleep 0.05; done) &\n"
    } else {
        ""
    };
    let body = format!("{stop}code=0\ndeadline --drain {command} || code=$?\nexit \"$code\"\n");
    let step = ran(lane, &program(&body));
    (step.code, kills(lane))
}

/// At the limit, `deadline --drain` sends the batch's group one `TERM` while the leader is alive;
/// the leader is the group's only member, and `log.group` contains only that `TERM`. When the
/// leader exits first and leaves a member that exits on `TERM`, the drain sends the group one
/// `TERM`, and `log.group` contains only that call. If the lane stops during the limit's stop
/// while the leader takes two seconds to exit, the group receives a second `TERM`. The leader
/// exits once the `sleep 2` of its trap has ended, which leaves the group empty, and `log.group`
/// records exactly two `TERM` calls. Every call to a single ID succeeds.
#[test]
fn each_arm_of_a_drained_deadline_cleans_the_group_once_and_sends_nothing_to_it_once_it_is_empty() {
    let lane = Lane::new();
    let (code, log) = drained(&lane, "1 bash -c 'sleep 60'", false);
    assert_eq!(
        (code, signals(&log.group)),
        (Some(124), vec!["-TERM"]),
        "{:?} {:?}",
        log.group,
        log.single
    );
    let member = r#"bash -c 'trap \"exit 0\" TERM; while :; do sleep 0.05; done'"#;
    let leader = format!("600 bash -c \"{member} & sleep 0.3\"");
    let (code, log) = drained(&lane, &leader, false);
    assert_eq!(code, Some(0), "{:?} {:?}", log.group, log.single);
    assert_eq!(
        log.group,
        [(0, "-TERM".to_owned())],
        "the drain sends the group one TERM and nothing once it is empty"
    );
    assert_eq!(
        untracked(&lane),
        [],
        "a member of the drained group, or the timer, survived"
    );
    let slow = "1 bash -c \"trap 'sleep 2; exit 0' TERM; while :; do sleep 0.05; done\"";
    let (code, log) = drained(&lane, slow, true);
    assert_eq!(code, Some(143), "{:?} {:?}", log.group, log.single);
    assert_eq!(
        signals(&log.group),
        ["-TERM", "-TERM"],
        "{:?} {:?}",
        log.group,
        log.single
    );
    let failed: Vec<&String> = log
        .single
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

/// The member is a `sleep` that ignores `TERM`, started before the shell reaps its leader, so a
/// `KILL` to the group is the one signal that ends it.
#[test]
fn a_member_left_behind_a_reaped_leader_is_still_ended() {
    let member = "(trap '' TERM; exec sleep 600) > /dev/null 2>&1 &";
    let rows = [
        (
            "a stop behind the reap",
            format!(
                "setsid bash -c \"{member}\" &\nCHILD=$!\nwait \"$CHILD\" || true\n\
                 kill -TERM $$\nsleep 600\n"
            ),
            143,
            vec!["-KILL"],
        ),
        (
            "the limit's stop",
            format!(
                "code=0\ndeadline 1 bash -c \"{member} while :; do sleep 0.05; done\" || code=$?\n\
                 exit \"$code\"\n"
            ),
            124,
            vec!["-TERM", "-KILL"],
        ),
    ];
    for (row, body, code, sent) in rows {
        let lane = Lane::new();
        let step = ran(&lane, &program(&body));
        let log = kills(&lane);
        assert_eq!(step.code, Some(code), "{row}: {}", out(&lane));
        assert_eq!(signals(&log.group), sent, "{row}: {:?}", log.group);
        assert_eq!(untracked(&lane), [], "{row}: the member survived");
    }
}

/// The bystander reads one line at a time from the FIFO `evidence/ask` and writes the value to
/// `evidence/answer` using shell builtins. The bystander retries when `read` fails, including
/// when a writer closes the FIFO without sending a line. The default `TERM` action terminates the
/// bystander.
const ANSWERER: &str = concat!(
    "while :; do if read -r word < \"$EVIDENCE/ask\"; then ",
    "echo \"$word\" > \"$EVIDENCE/answer\"; fi; done",
);

/// The member of the drain tests' batch: on a `TERM` it writes its ID to `evidence/termed` and
/// runs on, and it makes `evidence/ready` once its trap stands.
const MEMBER: &str = concat!(
    "trap 'echo \"$$\" > \"$EVIDENCE/termed\"' TERM\n: > \"$EVIDENCE/ready\"\n",
    "while :; do sleep 0.05; done\n",
);

/// The first process of a bystander test's namespace. It starts the test's shell and waits for
/// `evidence/freed`, the number of a leader that shell has reaped; when `MEMBER` is nonempty, it
/// first reads the member's PID from `termed` and creates `pause`. After reading
/// `evidence/freed`, the planter sends `KILL` to that PID.
/// Once no process stands at the number or holds it as its group or session, the planter waits
/// 50 ms, sets the namespace's last process ID to one below the number and starts the bystander,
/// so its one fork takes the number while the shell waits in an `open` of the FIFO `go`. With an
/// empty `MEMBER`, the bystander is the session leader at the number. When `MEMBER` is nonempty,
/// the process at the number leads a session, starts the bystander in it and exits. The planter
/// makes `planted`, waits for `pinned`, opens `go`, and writes the shell's exit to `ended`. It
/// exits 70 to 74 where a step fails, and leaves once `released` is made.
const PLANTER: &str = r#"mkdir -p "$EVIDENCE" && mkfifo "$EVIDENCE/go" "$EVIDENCE/ask" || exit 70
emptied() {
  local record fields
  [ ! -e "/proc/$1" ] || return 1
  for record in /proc/[0-9]*/stat; do
    read -r record 2>/dev/null < "$record" || continue
    fields=(${record##*) })
    [ "${fields[2]-}" != "$1" ] && [ "${fields[3]-}" != "$1" ] || return 1
  done
  return 0
}
bash -c "$PROGRAM" &
shell=$!
if [ -n "${MEMBER-}" ]; then
  until [ -s "$EVIDENCE/termed" ]; do [ -e "/proc/$shell" ] || exit 71; sleep 0.01; done
  read -r member < "$EVIDENCE/termed"
  : > "$EVIDENCE/pause"
fi
until [ -s "$EVIDENCE/freed" ]; do [ -e "/proc/$shell" ] || exit 71; sleep 0.01; done
read -r number < "$EVIDENCE/freed"
[ -z "${MEMBER-}" ] || kill -KILL "$member" || exit 74
until emptied "$number"; do sleep 0.01; done
sleep 0.05
echo "$((number - 1))" > /proc/sys/kernel/ns_last_pid || exit 72
if [ -n "${MEMBER-}" ]; then
  RUNNER_TRACKING_ID=$BYSTANDER setsid bash -c 'bash -c "$ANSWERER" < /dev/null > /dev/null 2>&1 &' &
  [ "$!" = "$number" ] || exit 73
  wait "$number"
else
  RUNNER_TRACKING_ID=$BYSTANDER setsid bash -c "$ANSWERER" < /dev/null > /dev/null 2>&1 &
  [ "$!" = "$number" ] || exit 73
  until read -r record < "/proc/$number/stat" && fields=(${record##*) }) &&
    [ "${fields[2]}" = "$number" ] && [ "${fields[3]}" = "$number" ]; do :; done
fi
: > "$EVIDENCE/planted"
until [ -e "$EVIDENCE/pinned" ]; do sleep 0.01; done
: > "$EVIDENCE/go"
code=0
wait "$shell" || code=$?
echo "$code" > "$EVIDENCE/ended.new" && mv "$EVIDENCE/ended.new" "$EVIDENCE/ended"
until [ -e "$EVIDENCE/released" ]; do sleep 0.01; done
"#;

/// `unshared` builds a command that runs `bash -c text` as PID 1 in a new PID namespace with its
/// own `/proc`, under a user namespace that maps the caller to root. `unshare --fork` of
/// util-linux 2.37 starts its child with `TERM` and `INT` ignored, so `env` restores both
/// defaults.
fn unshared(lane: &Lane, text: &str) -> Command {
    let mut command = lane.command("bash");
    let start = "exec unshare --user --map-root-user --pid --fork --mount-proc \
                 env --default-signal=TERM,INT bash -c \"$1\"";
    command.args(["-c", start, "bash", text]);
    command
}

fn refusal(lane: &Lane) -> Option<String> {
    let probe = unshared(lane, "echo 300 > /proc/sys/kernel/ns_last_pid");
    let step = lane.run(probe);
    (step.code != Some(0)).then(|| format!("exit {:?}: {}", step.code, step.stderr.trim()))
}

/// What a bystander test reads: the shell's exit, whether the bystander replied after it, the
/// number `evidence/freed` holds, the bystander's process group in its own namespace, and the
/// kill log. `out` holds the shell's captured output.
struct Planted {
    code: String,
    replied: bool,
    number: String,
    group: String,
    log: Kills,
    out: String,
}

/// `made` waits for `file` in `lane`'s scratch directory and returns false once the planter has
/// ended without it. It panics when a look finds [`HANG`] passed since `begun`.
fn made(lane: &Lane, planter: &Running, file: &str, begun: Instant) -> bool {
    let path = lane.path(file);
    loop {
        let ended = planter.ended();
        if path.exists() {
            return true;
        }
        if ended {
            return false;
        }
        assert!(begun.elapsed() < HANG, "{file} is made within {HANG:?}");
        thread::sleep(LOOK);
    }
}

/// `replies` writes `word` to the FIFO `evidence/ask` and waits for the bystander to write it to
/// `evidence/answer`. A process answers only when it runs, and a process with a fatal signal
/// pending ends before it runs again, so a reply shows that no `TERM` or `KILL` sent before the
/// question reached the bystander. The open of the FIFO succeeds only while a reader holds it.
fn replies(lane: &Lane, bystander: &Pinned, word: &str) -> bool {
    let (ask, answer) = (lane.path("evidence/ask"), lane.path("evidence/answer"));
    let line = format!("{word}\n");
    let begun = Instant::now();
    let mut asked = false;
    while begun.elapsed() < ANSWER && !bystander.ended() {
        if !asked {
            let opened = OpenOptions::new()
                .write(true)
                .custom_flags(libc::O_NONBLOCK)
                .open(&ask);
            asked = opened.is_ok_and(|mut fifo| fifo.write_all(line.as_bytes()).is_ok());
        }
        if asked && fs::read_to_string(&answer).is_ok_and(|text| text == line) {
            return true;
        }
        thread::sleep(LOOK);
    }
    false
}

/// `namespaced` is the last value of the line `key` in `/proc/<pid>/status`: the ID as the
/// process's own PID namespace numbers it.
fn namespaced(pid: libc::pid_t, key: &str) -> String {
    let status = fs::read_to_string(format!("/proc/{pid}/status")).expect("the status reads");
    status
        .lines()
        .find_map(|line| line.strip_prefix(key)?.strip_prefix(':'))
        .and_then(|values| values.split_whitespace().last())
        .unwrap_or_else(|| panic!("{key} of {pid}: {status}"))
        .to_owned()
}

/// `planted` runs `body` under [`PLANTER`] with `environment` added, pins the one process that
/// carries the second [`Lane`]'s marker after `evidence/planted` appears, and requires its reply
/// before it makes `pinned`. Behind the shell's end it asks again, sends the bystander `KILL`
/// through the pin, waits for its end and makes `released`. It returns `None`, with a `not run`
/// line on standard error, when the namespace probe exits without status 0.
fn planted(body: &str, environment: &[(&str, &str)]) -> Option<Planted> {
    let lane = Lane::new();
    let bystanders = Lane::new();
    if let Some(refusal) = refusal(&lane) {
        eprintln!(
            "not run: this host refuses a PID namespace whose next ID the test sets: {refusal}"
        );
        return None;
    }
    let mut command = unshared(&lane, PLANTER);
    command
        .env("PROGRAM", program(body))
        .env("ANSWERER", ANSWERER)
        .env("BYSTANDER", bystanders.marker())
        .envs(environment.iter().copied());
    let begun = Instant::now();
    let planter = lane.start(command);
    if !made(&lane, &planter, "evidence/planted", begun) {
        let (status, stdout, stderr) = planter.wait(HANG.saturating_sub(begun.elapsed()));
        panic!(
            "the planter ended at {status} ahead of the bystander: {stdout}{stderr}{}",
            out(&lane)
        );
    }
    // A process inside `execve` shows an empty environment, so the scan repeats until it lists
    // the bystander.
    let pid = loop {
        let found = scanned(bystanders.marker()).expect("/proc lists");
        if let [pid] = found[..] {
            break pid;
        }
        assert!(
            begun.elapsed() < HANG,
            "one process carries the bystander's marker: {found:?}"
        );
        thread::sleep(LOOK);
    };
    let marker = OsStr::new(bystanders.marker());
    let bystander = Pinned::carrying(pid, "RUNNER_TRACKING_ID", marker).expect("the pin holds");
    let group = namespaced(pid, "NSpgid");
    assert!(
        replies(&lane, &bystander, "before"),
        "the bystander replies before the stop"
    );
    File::create_new(lane.path("evidence/pinned")).expect("pinned is made");
    if !made(&lane, &planter, "evidence/ended", begun) {
        let (status, stdout, stderr) = planter.wait(HANG.saturating_sub(begun.elapsed()));
        panic!("the planter ended at {status} ahead of the shell's exit: {stdout}{stderr}");
    }
    let replied = replies(&lane, &bystander, "after");
    let _ = bystander.signal(libc::SIGKILL);
    while !bystander.ended() {
        assert!(begun.elapsed() < HANG, "the bystander ends on its KILL");
        thread::sleep(LOOK);
    }
    File::create_new(lane.path("evidence/released")).expect("released is made");
    let (status, stdout, stderr) = planter.wait(HANG.saturating_sub(begun.elapsed()));
    assert_eq!(status.code(), Some(0), "the planter: {stdout}{stderr}");
    Some(Planted {
        code: lane.read("evidence/ended").trim().to_owned(),
        replied,
        number: lane.read("evidence/freed").trim().to_owned(),
        group,
        log: kills(&lane),
        out: out(&lane),
    })
}

/// `held` runs before each `read` or `kill` in `stop_group`. On the first such call during the
/// grace period, it waits until the shell has reaped the leader the `TERM` ended, writes the
/// leader's number to `freed` and blocks opening `go` while the planter starts the bystander in a
/// group with that number.
const AT_THE_LIMIT: &str = r#"held() {
  [ "${FUNCNAME[2]-}" != stop_group ] || [ -z "${grace-}" ] || [ -e "$EVIDENCE/freed" ] || {
    while [ -e "/proc/$leader" ]; do :; done
    echo "$leader" > "$EVIDENCE/freed"
    builtin read -r _ < "$EVIDENCE/go"
  }
}
read() { held; builtin read "$@"; }
code=0
deadline 1 sleep 600 || code=$?
exit "$code"
"#;

/// `held` holds the shell at the first `read` or `kill` of `drain_group`, whose leader `deadline`
/// has reaped.
const AT_THE_DRAIN: &str = r#"held() {
  [ "${FUNCNAME[2]-}" != drain_group ] || [ -e "$EVIDENCE/freed" ] || {
    echo "$leader" > "$EVIDENCE/freed"
    builtin read -r _ < "$EVIDENCE/go"
  }
}
read() { held; builtin read "$@"; }
code=0
deadline --drain 600 true || code=$?
exit "$code"
"#;

/// The shell's `wait` takes the place of `deadline`'s, and its `TERM` follows the bystander's
/// start.
const AT_A_STOP: &str = r#"setsid true &
CHILD=$!
wait "$CHILD" || true
echo "$CHILD" > "$EVIDENCE/freed"
read -r _ < "$EVIDENCE/go"
kill -TERM $$
sleep 600
"#;

/// The batch's leader starts [`MEMBER`] and exits once the member's trap stands, so the drain's
/// `TERM` reaches a member that runs on. Once the planter has made `pause`, `held` holds the shell
/// at a `kill` of `drain_group` or at its read of the clock into `now`, which precedes the next
/// scan's listing of `/proc`, so that scan lists the bystander. With `STOP` nonempty `held` sends
/// the shell `TERM` after the bystander starts.
const IN_THE_DRAIN: &str = r#"held() {
  [ "${FUNCNAME[2]-}" != drain_group ] || [ ! -e "$EVIDENCE/pause" ] || [ -e "$EVIDENCE/freed" ] || {
    echo "$leader" > "$EVIDENCE/freed"
    builtin read -r _ < "$EVIDENCE/go"
    [ -z "${STOP-}" ] || builtin kill -TERM $$
  }
}
read() { [ "${2-}" != now ] || held; builtin read "$@"; }
code=0
deadline --drain 600 bash -c 'bash -c "$MEMBER" > /dev/null 2>&1 & until [ -e "$EVIDENCE/ready" ]; do sleep 0.01; done' || code=$?
exit "$code"
"#;

/// `unsignalled` checks that the bystander's group ID equals the PID the reaped leader left, that
/// the shell exited `code`, that the bystander replied behind that exit, and that the log's calls
/// to a group are `sent`, each with status 0.
fn unsignalled(planted: &Planted, code: &str, sent: &[&str]) {
    assert_eq!(
        planted.group, planted.number,
        "the bystander's group is the leader's number"
    );
    assert_eq!(planted.code, code, "{}", planted.out);
    assert!(
        planted.replied,
        "the bystander replies behind the stop: {:?} {:?} {}",
        planted.log.group, planted.log.single, planted.out
    );
    assert_eq!(signals(&planted.log.group), sent, "{:?}", planted.log.group);
    assert!(
        planted.log.group.iter().all(|(status, _)| *status == 0),
        "{:?}",
        planted.log.group
    );
}

#[test]
fn a_bystander_at_a_reaped_leader_s_number_gets_no_signal_from_stop_group() {
    if let Some(planted) = planted(AT_THE_LIMIT, &[]) {
        unsignalled(&planted, "124", &["-TERM"]);
    }
}

#[test]
fn a_bystander_at_a_reaped_leader_s_number_gets_no_signal_from_drain_group() {
    if let Some(planted) = planted(AT_THE_DRAIN, &[]) {
        unsignalled(&planted, "0", &[]);
    }
}

#[test]
fn a_bystander_at_a_reaped_leader_s_number_gets_no_signal_from_a_stop_behind_the_reap() {
    if let Some(planted) = planted(AT_A_STOP, &[]) {
        unsignalled(&planted, "143", &[]);
    }
}

/// The drain has sent its `TERM` to a member that runs on. The member ends, a process takes the
/// leader's number, leads a session, starts the bystander in it and exits, so no process stands
/// at the number and the bystander's start follows the drain's reading of the clock. The drain's
/// next check recognizes the newer group and returns.
#[test]
fn a_bystander_group_formed_during_a_drain_gets_no_signal_from_drain_group() {
    if let Some(planted) = planted(IN_THE_DRAIN, &[("MEMBER", MEMBER)]) {
        unsignalled(&planted, "0", &["-TERM"]);
    }
}

/// The stop arrives inside the drain, behind the bystander's start: `stop_group` judges the
/// bystander's start by the reading the drain took.
#[test]
fn a_bystander_group_formed_during_a_drain_gets_no_signal_from_on_signal() {
    if let Some(planted) = planted(IN_THE_DRAIN, &[("MEMBER", MEMBER), ("STOP", "1")]) {
        unsignalled(&planted, "143", &["-TERM"]);
    }
}
