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
//! refusal and pass. The `workspace` lane's hold refuses `mount`, so a held run of the suite
//! passes these five without their bodies; the tests whose programs run in the host's namespace
//! read the script's log of its kills under the hold too.
//!
//! The three functions have six limits when identifying a process group by number:
//!
//! - The kernel can reuse a number between a read of the process table and the `kill` behind it.
//! - A group at the number whose own leader has already ended, formed between the reap and the
//!   fork that takes the function's cutoff, passes the function's age check: the kernel must reuse
//!   the number inside that gap.
//! - A start tick is 10 ms wide, and the comparison is "at or before": a member started in the
//!   cutoff's own tick counts, which a stop right behind a reap needs, and so does such a group
//!   started in that tick.
//! - A later child of the lane's own shell that took the reaped leader's number reads as the
//!   leader by its parent ID, and a `TERM` by its process ID can reach it.
//! - A process that joined the leader's group after the cutoff and outlives every earlier member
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
const NAMES: [&str; 6] = [
    "absent",
    "reap",
    "stop_group",
    "drain_group",
    "on_signal",
    "deadline",
];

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

/// `kills` reads `evidence/kills` of `lane`. Each call has the form `[SIGNAL [--]] TARGET`.
/// `kills` treats `-` followed by ASCII digits as a group target. Between an explicit signal and
/// its target, `kills` accepts only ` ` or ` -- `. It panics if a status is missing or invalid,
/// if a call has another form, or if two groups are named.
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
    let digits = |text: &str| !text.is_empty() && text.bytes().all(|byte| byte.is_ascii_digit());
    for line in text.lines() {
        let (code, call) = line
            .split_once(' ')
            .unwrap_or_else(|| panic!("{line:?} holds a status and arguments"));
        let code: i32 = code
            .parse()
            .unwrap_or_else(|error| panic!("{line:?}: {error}"));
        let (signal, target) = match call.split(' ').collect::<Vec<_>>()[..] {
            [target] => ("-TERM", target),
            [signal, target] | [signal, "--", target] => (signal, target),
            _ => panic!("{line:?} is no call of one signal to one target"),
        };
        match target.strip_prefix('-') {
            Some(number) if digits(number) => {
                let named = read.number.get_or_insert_with(|| number.to_owned());
                assert_eq!(named, number, "the log names two groups: {text}");
                read.group.push((code, signal.to_owned()));
            }
            None if digits(target) => read.single.push((code, call.to_owned())),
            _ => panic!("{line:?} names no process and no group"),
        }
    }
    read
}

fn signals(group: &[(i32, String)]) -> Vec<&str> {
    group.iter().map(|(_, signal)| signal.as_str()).collect()
}

/// `sent_to` is each logged call to the single ID `number`, a probe included.
fn sent_to<'a>(log: &'a Kills, number: &str) -> Vec<&'a String> {
    let named = |call: &String| call.rsplit(' ').next() == Some(number);
    log.single
        .iter()
        .map(|(_, call)| call)
        .filter(|call| named(call))
        .collect()
}

/// `untracked` looks every [`LOOK`] until two scans in a row find no process with `lane`'s
/// marker or [`HANG`] has passed from its first look, and returns the last scan. A process sent
/// `KILL` can stand in `/proc` until the host has run it once, and a process inside `execve`
/// shows one scan an empty environment.
fn untracked(lane: &Lane) -> Vec<libc::pid_t> {
    let begun = Instant::now();
    let mut clear = 0;
    loop {
        let found = scanned(lane.marker()).expect("/proc lists");
        clear = if found.is_empty() { clear + 1 } else { 0 };
        if clear == 2 || begun.elapsed() >= HANG {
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
            "setsid true &\nCHILD=$!\necho \"$CHILD\" > \"$EVIDENCE/leader\"\nwait \"$CHILD\" || true\n\
             kill -TERM $$\nsleep 600\n",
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
        let written = fs::read_to_string(lane.path("evidence/leader")).ok();
        let leader = log.number.clone().or(written);
        if let Some(leader) = leader {
            assert_eq!(
                sent_to(&log, leader.trim()),
                Vec::<&String>::new(),
                "{function}: a call to the leader's own ID"
            );
        }
        assert_eq!(untracked(&lane), [], "{function}: a process remains");
    }
}

/// To count drain waits, a `sleep` call directly from `drain_group` with `BASHPID == $$` appends
/// its argument to `evidence/sleeps` and returns at once, and a background call replaces its
/// subshell with the host's `sleep`.
const COUNTED: &str = concat!(
    "sleep() { if [ \"$BASHPID\" != \"$$\" ]; then exec sleep \"$@\"; ",
    "elif [ \"${FUNCNAME[1]-}\" = drain_group ]; then echo \"$1\" >> \"$EVIDENCE/sleeps\"; ",
    "else command sleep \"$@\"; fi; }\n",
);

/// The member is a `sleep` that its leader starts while the leader ignores `TERM`, so it ignores
/// `TERM` from its start, and it stands before the shell reaps the leader: a `KILL` to the group
/// is the one signal that ends it. The third row's drain makes its 300 waits through
/// [`COUNTED`], so its `KILL` follows the last of them. The fourth row's stop follows a drain of
/// an earlier leader in the same shell by more than a clock tick, so a cutoff kept from that
/// drain would leave the member out. The fifth row runs the leader and the member through a link
/// to `sleep` whose name holds a line feed, which their `stat` records carry.
#[test]
fn a_member_left_behind_a_reaped_leader_is_still_ended() {
    let member = "trap '' TERM; sleep 600 > /dev/null 2>&1 &";
    let stop = format!(
        "setsid bash -c \"{member}\" &\nCHILD=$!\nwait \"$CHILD\" || true\n\
         kill -TERM $$\nsleep 600\n"
    );
    let rows = [
        ("a stop behind the reap", stop.clone(), 143, vec!["-KILL"]),
        (
            "the limit's stop",
            format!(
                "code=0\ndeadline 1 bash -c \"{member} trap - TERM; while :; do sleep 0.05; done\" \
                 || code=$?\nexit \"$code\"\n"
            ),
            124,
            vec!["-TERM", "-KILL"],
        ),
        (
            "the drain's limit",
            format!(
                "{COUNTED}code=0\ndeadline --drain 600 bash -c \"{member}\" || code=$?\n\
                 exit \"$code\"\n"
            ),
            0,
            vec!["-TERM", "-KILL"],
        ),
        (
            "a stop behind an earlier leader's drain",
            format!("deadline --drain 600 true\nsleep 0.05\n{stop}"),
            143,
            vec!["-KILL"],
        ),
        (
            "a leader and a member whose names hold a line feed",
            concat!(
                "link=\"$EVIDENCE/two\"$'\\n'\"lines\"\nexport link\n",
                "ln -s \"$(command -v sleep)\" \"$link\"\ncode=0\n",
                "deadline 1 bash -c 'trap \"\" TERM; \"$link\" 600 > /dev/null 2>&1 & ",
                "trap - TERM; exec \"$link\" 600' || code=$?\nexit \"$code\"\n",
            )
            .to_owned(),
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
        assert!(
            log.group.iter().all(|(status, _)| *status == 0),
            "{row}: {:?}",
            log.group
        );
        if row == "the drain's limit" {
            let waits = lane.read("evidence/sleeps");
            assert_eq!(waits, "0.1\n".repeat(300), "{row}: the drain's waits");
        }
        assert_eq!(untracked(&lane), [], "{row}: the member survived");
    }
}

/// The glob by which `drain_group` and `stop_group` list the process table.
const TABLE: &str = "/proc/[0-9]*/stat";

/// `probed` appends a command substitution with empty output to each [`TABLE`] glob in
/// `program`. Each evaluation of such a glob then appends `scan` to `evidence/sleeps` and expands
/// to the paths the glob alone names. The probe records an enumeration by that glob only. It
/// panics if `program` holds no such glob.
fn probed(program: &str) -> String {
    assert!(program.contains(TABLE), "a function scans by {TABLE}");
    let marked = format!("{TABLE}$(echo scan >> \"$EVIDENCE/sleeps\")");
    program.replace(TABLE, &marked)
}

/// Each `kill` of `drain_group` appends `kill` to `evidence/sleeps` and raises `marked`, through
/// the `held` that [`LOGGED`] runs ahead of the builtin.
const MARKED: &str = concat!(
    "marked=0\nheld() { [ \"${FUNCNAME[2]-}\" != drain_group ] || ",
    "{ echo kill >> \"$EVIDENCE/sleeps\"; marked=$((marked + 1)); }; }\n",
);

/// Every `read` call of the program appends `read` to `evidence/sleeps` and runs the builtin,
/// and `last` holds the process ID that opens the record the builtin read. Bash performs a
/// call's redirections before it starts the function, so the log holds a `read` only for a call
/// whose input opened. Where `last` names one of the two members whose IDs the leader wrote to
/// `evidence/first` and `evidence/second`, the function appends `member` behind the builtin's
/// read. On the first `read` behind the third such read that follows the drain's first `kill`,
/// the function logs `read`, sends the member `last` names `KILL` and waits for `/proc/$last` to
/// disappear before it runs the builtin.
const FIRST_ENDS: &str = r#"behind=0
read() {
  local code=0 named=${!#}
  echo read >> "$EVIDENCE/sleeps"
  : "${first:=$(< "$EVIDENCE/first")}" "${second:=$(< "$EVIDENCE/second")}"
  if [ "$behind" -eq 3 ]; then
    behind=4
    builtin kill -KILL "$last"
    while [ -e "/proc/$last" ]; do :; done
  fi
  builtin read "$@" || code=$?
  last=${!named%% *}
  if [ "$last" = "$first" ] || [ "$last" = "$second" ]; then
    echo member >> "$EVIDENCE/sleeps"
    [ "$marked" -eq 0 ] || behind=$((behind + 1))
  fi
  return "$code"
}
"#;

/// The leader leaves two members that ignore `TERM`, and the drain's 300 waits go through
/// [`COUNTED`]. Ahead of the `TERM` the log holds the shell's two reads of its own record and
/// one scan with a `read` for each table record the shell opens up to the first member's, whose
/// `member` line the `TERM` follows. Behind the `TERM` the scan reads the table's other records,
/// the second member's among them. The next two turns each read the first listed record. On the
/// fourth turn, [`FIRST_ENDS`] logs `read`, kills the first listed member and waits for its
/// `/proc` entry to disappear before the builtin runs. The same turn reads the second member's
/// record, which the first turn's scan listed, and each later turn reads that record once. The
/// last turn's `read` stands directly ahead of the `KILL`. The log holds one `scan`.
#[test]
fn a_drain_scans_the_table_once_and_reads_one_listed_record_a_turn_while_a_member_stands() {
    let lane = Lane::new();
    let members = concat!(
        "trap \"\" TERM; sleep 600 > /dev/null 2>&1 & echo \"$!\" > \"$EVIDENCE/first\"; ",
        "sleep 600 > /dev/null 2>&1 & echo \"$!\" > \"$EVIDENCE/second\"",
    );
    let body = format!(
        "{COUNTED}{MARKED}{FIRST_ENDS}code=0\ndeadline --drain 600 bash -c '{members}' \
         || code=$?\nexit \"$code\"\n"
    );
    let step = ran(&lane, &probed(&program(&body)));
    let log = kills(&lane);
    assert_eq!(step.code, Some(0), "{}", out(&lane));
    assert_eq!(signals(&log.group), ["-TERM", "-KILL"], "{:?}", log.group);
    let turns = lane.read("evidence/sleeps");
    let (ahead, behind) = turns
        .split_once("kill\n")
        .expect("the drain sends a signal");
    let (own, table) = ahead.split_once("scan\n").expect("the first turn scans");
    assert_eq!(own, "read\nread\n", "the shell's reads of its own record");
    let reads = table.lines().count().saturating_sub(1);
    assert_eq!(
        table,
        format!("{}member\n", "read\n".repeat(reads)),
        "the TERM follows the read of the scan's first member"
    );
    let (scanned, behind) = behind
        .split_once("0.1\n")
        .expect("the drain waits behind the TERM");
    let listing = scanned
        .strip_suffix("read\nmember\n")
        .expect("the second turn reads the first listed record");
    let others = listing.lines().filter(|line| *line == "read").count();
    assert_eq!(
        listing.replacen("member\n", "", 1),
        "read\n".repeat(others),
        "the scan reads on behind the TERM and meets the second member"
    );
    let turn = "read\nmember\n0.1\n";
    let rest = format!("{turn}read\n{turn}{}read\nmember\nkill\n", turn.repeat(297));
    assert_eq!(behind, rest, "the reads, waits and scans behind the TERM");
    assert_eq!(untracked(&lane), [], "a member survived");
}

/// The leader writes the IDs of its two members to `evidence/first` and `evidence/second`. While
/// `hidden` is 1, when the builtin reads the second member's record, `read` empties the caller's
/// variable and fails, so the first scan lists the first member alone, as it would for a member
/// that joins the group behind the scan's read of its record. At the second `read` of the first
/// member's record, `read` sets `hidden` to 0, sends that member `KILL`, waits until
/// `/proc/$first` disappears, empties the caller's variable and fails.
const LATE: &str = r#"hidden=1 seen=0
read() {
  local code=0 named=${!#} opened
  : "${first:=$(< "$EVIDENCE/first")}" "${second:=$(< "$EVIDENCE/second")}"
  builtin read "$@" || code=$?
  opened=${!named%% *}
  [ "$hidden" -eq 1 ] && [ -n "$opened" ] || return "$code"
  if [ "$opened" = "$first" ]; then
    seen=$((seen + 1))
    [ "$seen" -eq 2 ] || return "$code"
    hidden=0
    builtin kill -KILL "$first"
    while [ -e "/proc/$first" ]; do :; done
  elif [ "$opened" != "$second" ]; then
    return "$code"
  fi
  printf -v "$named" ''
  return 1
}
"#;

/// Both members ignore `TERM`. [`LATE`] keeps the second member out of the first scan, whose
/// `TERM` follows the read of the first member's record, and ends the first member at the next
/// read of its record, on the second turn, so that turn finds no listed record matching, scans
/// the table and lists the second member. The test expects `evidence/sleeps` to hold a scan, the
/// `TERM`, a second scan, the 300 waits of [`COUNTED`] and the `KILL`.
#[test]
fn a_member_the_first_scan_left_out_is_listed_by_the_scan_behind_the_listed_member_s_end() {
    let lane = Lane::new();
    let members = concat!(
        "trap \"\" TERM; sleep 600 > /dev/null 2>&1 & echo \"$!\" > \"$EVIDENCE/first\"; ",
        "sleep 600 > /dev/null 2>&1 & echo \"$!\" > \"$EVIDENCE/second\"",
    );
    let body = format!(
        "{COUNTED}{MARKED}{LATE}code=0\ndeadline --drain 600 bash -c '{members}' || code=$?\n\
         exit \"$code\"\n"
    );
    let step = ran(&lane, &probed(&program(&body)));
    let log = kills(&lane);
    assert_eq!(step.code, Some(0), "{}", out(&lane));
    assert_eq!(signals(&log.group), ["-TERM", "-KILL"], "{:?}", log.group);
    assert!(
        log.group.iter().all(|(status, _)| *status == 0),
        "{:?}",
        log.group
    );
    let turns = format!("scan\nkill\nscan\n{}kill\n", "0.1\n".repeat(300));
    assert_eq!(lane.read("evidence/sleeps"), turns, "the drain's turns");
    assert_eq!(untracked(&lane), [], "the second member survived");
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
/// exits 70 to 74 where a step fails, and leaves once `released` is made. A background subshell
/// sleeps for 150 seconds, then sends the planter `TERM` once, and the planter's trap exits 75;
/// the exit of a namespace's first process ends every process of the namespace.
const PLANTER: &str = r#"trap 'exit 75' TERM
(sleep 150; kill -TERM $$) > /dev/null 2>&1 &
mkdir -p "$EVIDENCE" && mkfifo "$EVIDENCE/go" "$EVIDENCE/ask" || exit 70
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
    if let Some(refusal) = refusal(&lane) {
        eprintln!(
            "not run: this host refuses a PID namespace whose next ID the test sets: {refusal}"
        );
        return None;
    }
    let bystanders = Lane::new();
    let mut command = unshared(&lane, PLANTER);
    command
        .env_remove("MEMBER")
        .env_remove("STOP")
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
/// at a `kill` of `drain_group` or at its `sleep` between two turns, and the planter ends the
/// listed member meanwhile. A drain that takes its next turn finds no listed record matching,
/// scans the table and reads the bystander's record there, which fails the match by its start
/// time. A background `sleep` replaces its subshell with the host's `sleep`. With `STOP`
/// nonempty `held` sends the shell `TERM` after the bystander starts.
const IN_THE_DRAIN: &str = r#"held() {
  [ "${FUNCNAME[2]-}" != drain_group ] || [ ! -e "$EVIDENCE/pause" ] || [ -e "$EVIDENCE/freed" ] || {
    echo "$leader" > "$EVIDENCE/freed"
    builtin read -r _ < "$EVIDENCE/go"
    [ -z "${STOP-}" ] || builtin kill -TERM $$
  }
}
sleep() { if [ "$BASHPID" != "$$" ]; then exec sleep "$@"; fi; held; command sleep "$@"; }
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
    assert_eq!(
        sent_to(&planted.log, &planted.number),
        Vec::<&String>::new(),
        "a call to the leader's own ID behind its reap"
    );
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

/// The grace timer of the limit's stop is a subshell that writes its ID to `evidence/grace` and
/// exits at once, so `wait -n` reaps it while the leader, which ignores `TERM`, runs on. The
/// group gets its `TERM` and its `KILL`, and the log holds no call to the timer's ID.
#[test]
fn a_grace_timer_the_shell_has_reaped_gets_no_signal_by_its_number() {
    let lane = Lane::new();
    let body = concat!(
        "sleep() { if [ \"$BASHPID\" = \"$$\" ]; then command sleep \"$@\"; ",
        "elif [ \"$1\" = 30 ]; then echo \"$BASHPID\" > \"$EVIDENCE/grace\"; exit 0; ",
        "else exec sleep \"$@\"; fi; }\ncode=0\n",
        "deadline 1 bash -c \"trap '' TERM; while :; do sleep 0.05; done\" || code=$?\n",
        "exit \"$code\"\n",
    );
    let step = ran(&lane, &program(body));
    let log = kills(&lane);
    assert_eq!(step.code, Some(124), "{}", out(&lane));
    assert_eq!(signals(&log.group), ["-TERM", "-KILL"], "{:?}", log.group);
    assert_eq!(
        sent_to(&log, lane.read("evidence/grace").trim()),
        Vec::<&String>::new(),
        "a call to the reaped timer's ID"
    );
    assert_eq!(untracked(&lane), [], "a process remains");
}

/// The shell is the first process of its namespace. Its first batch drains with no member left,
/// which leaves REAPED naming that leader's number; the shell then sets the namespace's last
/// process ID so that the next leader takes the same number, more than a clock tick later. The
/// limit's `TERM` ends the second leader and leaves a member that ignores it, and the log holds
/// the `KILL` for that member: the first leader's cutoff would leave the member out. On a host
/// that refuses the namespace the test prints `not run` and passes.
#[test]
fn a_later_leader_at_an_earlier_leader_s_number_is_judged_by_its_own_cutoff() {
    let lane = Lane::new();
    if let Some(refusal) = refusal(&lane) {
        eprintln!(
            "not run: this host refuses a PID namespace whose next ID the test sets: {refusal}"
        );
        return;
    }
    let body = concat!(
        "deadline --drain 600 true\nfirst=${REAPED%%:*}\necho \"$first\" > \"$EVIDENCE/first\"\n",
        "sleep 0.05\necho \"$((first - 1))\" > /proc/sys/kernel/ns_last_pid\ncode=0\n",
        "deadline 1 bash -c \"trap '' TERM; sleep 600 > /dev/null 2>&1 & trap - TERM; ",
        "while :; do sleep 0.05; done\" || code=$?\nexit \"$code\"\n",
    );
    let step = lane.run_within(unshared(&lane, &program(body)), HANG);
    let log = kills(&lane);
    assert_eq!(step.code, Some(124), "{}", out(&lane));
    assert_eq!(
        log.number.as_deref(),
        Some(lane.read("evidence/first").trim()),
        "the second leader took the first leader's number"
    );
    assert_eq!(signals(&log.group), ["-TERM", "-KILL"], "{:?}", log.group);
    assert!(
        log.group.iter().all(|(status, _)| *status == 0),
        "{:?}",
        log.group
    );
}

/// The shell is the first process of a PID namespace that keeps the host's `/proc`, so
/// `/proc/self/stat` shows it under its host number and `$BASHPID` is 1. The limit's stop prints
/// the PID-mismatch diagnostic and leaves `log.group` empty; the leader ends with the namespace.
/// On a host that refuses the namespace the test prints `not run` and passes.
#[test]
fn a_proc_of_another_pid_namespace_gets_a_line_and_no_signal() {
    let lane = Lane::new();
    let start = "exec unshare --user --map-root-user --pid --fork \
                 env --default-signal=TERM,INT bash -c \"$1\"";
    let foreign = |text: &str| {
        let mut command = lane.command("bash");
        command.args(["-c", start, "bash", text]);
        lane.run_within(command, HANG)
    };
    let probe = foreign("[ \"$BASHPID\" = 1 ]");
    if probe.code != Some(0) {
        eprintln!(
            "not run: this host refuses a PID namespace: exit {:?}: {}",
            probe.code,
            probe.stderr.trim()
        );
        return;
    }
    let body = "code=0\ndeadline 1 sleep 600 || code=$?\nexit \"$code\"\n";
    let step = foreign(&program(body));
    let (log, printed) = (kills(&lane), out(&lane));
    assert_eq!(step.code, Some(124), "{printed}");
    assert!(
        printed.contains(
            "stop_group: /proc does not show this shell as 1 in one PID namespace; the group of "
        ),
        "{printed}"
    );
    assert_eq!(log.group, [], "{:?}", log.single);
    assert_eq!(untracked(&lane), [], "a process remains");
}

/// `nested` is [`program`] over `body` with every read of `/proc/self/status` taking the file
/// `evidence/status`, which the program writes first: an `NStgid` line that holds the shell's ID
/// twice, as the `/proc` of a parent PID namespace shows a shell whose ID is the same number in
/// both. `/proc/self/stat` stays the host's, whose first field is that ID.
fn nested(body: &str) -> String {
    let planted = "printf 'Name:\\tbash\\nTgid:\\t%s\\nNStgid:\\t%s\\t%s\\nNSpid:\\t%s\\t%s\\n' \
                   \"$BASHPID\" \"$BASHPID\" \"$BASHPID\" \"$BASHPID\" \"$BASHPID\" \
                   > \"$EVIDENCE/status\"\n";
    let whole = program(&format!("{planted}{body}"));
    whole.replace("/proc/self/status", "\"$EVIDENCE/status\"")
}

/// The shell's ID is the same number at two levels of PID namespaces, so `/proc/self/stat` opens
/// with `$BASHPID` while `/proc` numbers the processes of the outer namespace. `stop_group` and
/// `drain_group` each print their line and send the group no signal. The stop handler signals
/// its timer without the read of the timer's record, which here names another parent, as the
/// record of an outer namespace's process at that number does.
#[test]
fn a_shell_whose_id_is_equal_in_two_pid_namespaces_reads_no_record_of_that_proc() {
    let member = "sleep 600 > /dev/null 2>&1 &";
    let rows = [
        (
            "stop_group",
            "code=0\ndeadline 1 sleep 600 || code=$?\nexit \"$code\"\n".to_owned(),
            124,
            "stop_group: /proc does not show this shell as ",
        ),
        (
            "drain_group",
            format!("code=0\ndeadline --drain 600 bash -c '{member}' || code=$?\nexit \"$code\"\n"),
            0,
            "drain_group: /proc does not show this shell as ",
        ),
    ];
    for (function, body, code, line) in rows {
        let lane = Lane::new();
        let step = ran(&lane, &nested(&body));
        let (log, printed) = (kills(&lane), out(&lane));
        assert_eq!(step.code, Some(code), "{function}: {printed}");
        assert!(
            printed.contains(line) && printed.contains(" in one PID namespace; the group of "),
            "{function}: {printed}"
        );
        assert_eq!(log.group, [], "{function}: {:?}", log.single);
    }
    let lane = Lane::new();
    let record =
        "printf '7 (x) S 1 7 7 0 -1 0 0 0 0 0 0 0 0 20 0 1 0 1 0 0\\n' > \"$EVIDENCE/timer\"\n";
    let body = format!(
        "{record}sleep 600 &\nTIMER=$!\necho \"$TIMER\" > \"$EVIDENCE/leader\"\nkill -TERM $$\nsleep 600\n"
    );
    let whole = nested(&body);
    let read = "\"/proc/$TIMER/stat\"";
    assert_eq!(whole.matches(read).count(), 2, "{whole}");
    let step = ran(&lane, &whole.replace(read, "\"$EVIDENCE/timer\""));
    let log = kills(&lane);
    assert_eq!(step.code, Some(143), "{}", out(&lane));
    let timer = lane.read("evidence/leader");
    assert_eq!(
        log.single,
        [(0, timer.trim().to_owned())],
        "the stop handler signals its timer without a read of that /proc"
    );
    assert_eq!(untracked(&lane), [], "the timer remains");
}
