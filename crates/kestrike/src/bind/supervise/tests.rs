//! The shell's cases, over stub children: each child is `sh` under one script, which marks itself as the
//! volume's holder, prints what its act says and ends as its act says. A child writes its line of `starts`
//! last: once its lines stand written and, where it serves, its trap of `SIGTERM` stands, so a script that
//! waits for that line signals or stops a child that is ready for it. A case that starts a child runs in a
//! fresh process of the test executable (`exact_child`), on whose one test thread the shell runs, so the
//! parent-death request of a child is tied to that thread and no other case's descriptors or locks stand in
//! the process.
//!
//! The holder mark is the lock the children show one at a time by: a child reads the process ID the mark
//! holds and, where the process table still shows that process as a child of the case's process, running or
//! ended and unreaped, writes that it stands beside it; then it writes its own ID as the mark. The mark is
//! read once the next child runs. The kill case also judges the reap at the start itself: it holds a
//! descriptor of the first child and, when the shell asks for the second start's words, requires a wait
//! that consumes nothing to read that child as reaped.

use std::cell::{Cell, RefCell};
use std::ffi::OsString;
use std::fs::{self, DirBuilder};
use std::io;
use std::os::fd::{AsRawFd, OwnedFd};
use std::os::unix::fs::DirBuilderExt;
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use super::super::descriptor;
use super::super::fixture::{make_fifo, temp_base};
use super::super::mappings::STAGING_SUFFIX;
use super::super::tool_tests::refuse;
use super::child::{Child, Launch, launch};
use super::record::{Record, label_form};
use super::shell::{DRAIN, LEFT, PLANT, Plant, reading};
use super::{
    EndLabel, Exited, Failed, LABELS, OPEN_NAME, POLICY, Program, RECORD_NAME, Stopped,
    Supervision, Waited, newest, supervise, word, word_of_eight,
};
use crate::exact_child;
use crate::failover::records::VolumeId;
use crate::failover::report::Ended;
use crate::host::agent::RESTART_GRACE_US;
use crate::host::link::Incarnation;
use crate::host::supervise::{Policy, Terms};
use crate::host::time_namespace::Source;
use crate::oracle::guard_tests::tokens;
use crate::storage::{BootClock, ServingClock};

/// Bounds each case's fresh process from its spawn.
const CHILD_DEADLINE: Duration = Duration::from_secs(60);
/// How long a case waits for a state its children reach.
const REACHED: Duration = Duration::from_secs(30);
/// The first backoff of the cases' policy, 10 ms.
const BACKOFF_US: u64 = 10_000;

/// The stub child: `sh -c STUB stub <directory> <incarnation> <label> <act>`.
const STUB: &str = r#"
dir=$1 n=$2 label=$3 act=$4
held=
[ -r "$dir/holder" ] && read -r held < "$dir/holder"
[ -n "$held" ] && grep -qs "^PPid:[[:space:]]*$PPID\$" "/proc/$held/status" && echo "$n beside $held" >> "$dir/beside"
echo $$ > "$dir/holder"
began() { echo "$n $label $$" >> "$dir/starts"; }
serve() { trap "$1" TERM; began; while :; do sleep 0.01; done; }
case $act in
  serve) echo "open volume=vol-0a incarnation=$n opened-cold tenure=1.1"; serve 'exit 0' ;;
  linger) serve 'sleep 1; exit 0' ;;
  lines)
    echo "open volume=vol-0a incarnation=$n opened-warm tenure=1.1"
    echo "registrant volume=vol-0a key=7"
    echo "open volume=vol-0a incarnation=$n opened-cold tenure=2.1"
    serve 'exit 0' ;;
  exit-*) began; exit "${act#exit-}" ;;
esac
"#;

/// One case's directory: the stub's files, and the state directory below it.
struct Stage {
    dir: PathBuf,
    state: PathBuf,
}

/// One line of the stub's `starts` file: the incarnation and the label its command line gave it, and its
/// process ID.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Began {
    incarnation: u64,
    label: String,
    pid: u32,
}

impl Stage {
    fn new(tag: &str) -> Self {
        let dir = crate::scratch::own_dir(&temp_base(), tag, 0o700);
        let state = dir.join("state");
        DirBuilder::new().mode(0o700).create(&state).unwrap();
        Self { dir, state }
    }

    fn text(&self, name: &str) -> String {
        match fs::read_to_string(self.dir.join(name)) {
            Ok(text) => text,
            Err(absent) if absent.kind() == std::io::ErrorKind::NotFound => String::new(),
            Err(error) => panic!("read {name}: {error}"),
        }
    }

    fn starts(&self) -> Vec<Began> {
        let began = |line: &str| {
            let mut fields = line.split(' ');
            let mut field = || fields.next().expect("a field of a start").to_owned();
            Began {
                incarnation: field().parse().unwrap(),
                label: field(),
                pid: field().parse().unwrap(),
            }
        };
        self.text("starts").lines().map(began).collect()
    }

    /// The record's lines.
    fn record(&self) -> Vec<String> {
        let record = fs::read_to_string(self.state.join(RECORD_NAME)).unwrap();
        assert!(
            record.is_empty() || record.ends_with('\n'),
            "the record ends in a whole line"
        );
        record.lines().map(str::to_owned).collect()
    }
}

impl Drop for Stage {
    fn drop(&mut self) {
        if !std::thread::panicking() {
            fs::remove_dir_all(&self.dir).unwrap();
        }
    }
}

/// The record of `stage`'s state directory for `volume`, with the supervisor's lock taken.
fn record_of(stage: &Stage, volume: VolumeId) -> Record {
    let opened = Record::open(&stage.state, volume).expect("the record's open");
    opened.expect("the supervisor's lock")
}

/// The value of `field` in a line of the record, to the next space.
fn field<'l>(line: &'l str, field: &str) -> &'l str {
    let (_, behind) = line
        .split_once(field)
        .unwrap_or_else(|| panic!("{field} in {line:?}"));
    behind.split(' ').next().unwrap_or_default()
}

/// Waits for `reached` to return a value, up to [`REACHED`].
fn until<T>(what: &str, mut reached: impl FnMut() -> Option<T>) -> T {
    let bound = Instant::now() + REACHED;
    loop {
        if let Some(value) = reached() {
            return value;
        }
        assert!(Instant::now() < bound, "{what}: not reached in {REACHED:?}");
        std::thread::sleep(Duration::from_millis(2));
    }
}

/// The cases' policy: a 10 ms backoff that doubles to 80 ms.
fn policy() -> Policy {
    let terms = Terms {
        backoff_us: BACKOFF_US,
        cap_us: 8 * BACKOFF_US,
        run_behind_us: 1_000_000,
        start_us: 1_000_000,
        tries: 3,
    };
    Policy::new(terms, None).unwrap()
}

fn exited(code: i32, carried: Option<Ended>) -> Exited {
    let label = match code {
        0 => Some(Ended::Stopped),
        1 => carried,
        4 => Some(Ended::Held),
        9 => Some(Ended::Fault),
        11 => Some(Ended::Rerun),
        _ => None,
    };
    Exited {
        label,
        planned: code == 11,
        last: code == 9,
    }
}

/// Sets the stop flag when it drops, so a script that panics still ends the supervision it drives.
struct Stops<'s>(&'s AtomicBool);

impl Drop for Stops<'_> {
    fn drop(&mut self) {
        self.0.store(true, Ordering::Release);
    }
}

/// An error stream that keeps each write apart.
#[derive(Default)]
struct Writes(Vec<Vec<u8>>);

impl io::Write for Writes {
    fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
        self.0.push(bytes.to_vec());
        Ok(bytes.len())
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

/// Runs one supervision over `stage` on the calling thread, each start's child taking the next act of `acts`
/// and the last act again behind them, while `script` runs on a second thread and the supervision stops at
/// the script's end. Returns how the supervision ended and what the shell printed.
fn supervised(
    stage: &Stage,
    acts: &[&str],
    script: impl FnOnce(&Stage) + Send,
) -> (Result<Stopped, Failed>, String) {
    supervised_with(stage, acts, &|_| (), script)
}

/// [`supervised`], with `ahead` called on the shell's thread each time the shell asks for a start's words,
/// which is ahead of that start's launch, with the count of the starts before it.
fn supervised_with(
    stage: &Stage,
    acts: &[&str],
    ahead: &dyn Fn(usize),
    script: impl FnOnce(&Stage) + Send,
) -> (Result<Stopped, Failed>, String) {
    let stop = AtomicBool::new(false);
    let mut err = Vec::new();
    let started = Cell::new(0);
    let words = |incarnation: Incarnation, ended: Option<Ended>, _: bool| {
        ahead(started.get());
        let act = acts[started.get().min(acts.len() - 1)];
        started.set(started.get() + 1);
        let incarnation = incarnation.get().to_string();
        let dir = stage.dir.as_os_str().to_owned();
        let words = ["-c", STUB, "stub"].map(OsString::from).into_iter();
        let own = [&incarnation, word(ended), act].map(OsString::from);
        words.chain([dir]).chain(own).collect()
    };
    let ended = std::thread::scope(|scope| {
        scope.spawn(|| {
            let _stops = Stops(&stop);
            script(stage);
        });
        supervise(Supervision {
            state: &stage.state,
            volume: VolumeId::new("vol-0a").unwrap(),
            program: Program {
                path: Path::new("/bin/sh"),
                words: &words,
                exited: &exited,
            },
            policy: policy(),
            time: &Source::INITIAL,
            stop: &stop,
            err: &mut err,
        })
    });
    (ended, String::from_utf8(err).unwrap())
}

/// The judge of a reap ahead of a start: a wait through `process` that consumes nothing answers `ECHILD`,
/// as it does once the child was reaped. A child that still runs, or that has ended and stands unreaped, is
/// told.
fn reaped(process: &OwnedFd) -> Result<(), String> {
    // SAFETY: all-zero bytes are a value of `siginfo_t`.
    let mut info: libc::siginfo_t = unsafe { std::mem::zeroed() };
    let id = libc::id_t::try_from(process.as_raw_fd()).expect("a descriptor's number");
    let options = libc::WEXITED | libc::WNOHANG | libc::WNOWAIT;
    // SAFETY: `waitid` writes only to `info`, which outlives the call, and `process` stays open across it.
    let waited = unsafe { libc::waitid(libc::P_PIDFD, id, &raw mut info, options) };
    let refused = io::Error::last_os_error();
    // SAFETY: a `waitid` for `WEXITED` that returned 0 wrote the record's child fields.
    let reported = waited == 0 && unsafe { info.si_pid() } != 0;
    match waited {
        -1 if refused.raw_os_error() == Some(libc::ECHILD) => Ok(()),
        0 if reported => Err("the earlier child stood unreaped at the next start".to_owned()),
        0 => Err("the earlier child still ran at the next start".to_owned()),
        _ => Err(format!("the wait that consumes nothing: {refused}")),
    }
}

/// Reaps the children a planted shell left, each through the descriptor the shell held of it.
fn reap_left() {
    for left in LEFT.take() {
        let _ended = descriptor::wait(&left, true);
    }
}

/// The judge of one child at a time: no child of the stage wrote that it stood beside an earlier holder.
fn one_at_a_time(stage: &Stage) -> Result<(), String> {
    match stage.text("beside") {
        beside if beside.is_empty() => Ok(()),
        beside => Err(format!(
            "one child of a volume at a time: {}",
            beside.trim_end()
        )),
    }
}

/// The judge of a stop: the process table shows no child of this process among those the stage started. A
/// process ID that another process took since is no child of this one.
fn no_child_stands(stage: &Stage) -> Result<(), String> {
    let own = format!("PPid:\t{}", std::process::id());
    let stands = |began: &Began| {
        let status = fs::read_to_string(format!("/proc/{}/status", began.pid));
        status.is_ok_and(|status| status.lines().any(|line| line == own))
    };
    match stage.starts().iter().find(|began| stands(began)) {
        None => Ok(()),
        Some(began) => Err(format!(
            "a stop leaves no child: the child {} still stands",
            began.pid
        )),
    }
}

/// The history of a kill: the first child serves, the script kills it with `SIGKILL` through a descriptor of
/// its own and waits for the second start, and the supervision stops. The third value is the judge of the
/// reap ([`reaped`]) over that descriptor, taken on the shell's thread when the shell asks for the second
/// start's words, ahead of that start's launch.
fn killed(stage: &Stage) -> (Result<Stopped, Failed>, String, Result<(), String>) {
    let first = Mutex::new(None);
    let judged = Mutex::new(Err("no second start asked for its words".to_owned()));
    let ahead = |starts: usize| {
        if starts == 1 {
            let held = first.lock().unwrap();
            let process = held.as_ref().expect("a descriptor of the first child");
            *judged.lock().unwrap() = reaped(process);
        }
    };
    let (ended, said) = supervised_with(stage, &["serve"], &ahead, |stage| {
        let began = until("the first start", || stage.starts().first().cloned());
        let mut held = first.lock().unwrap();
        let process = held.insert(kept_threads::descriptor::of_process(began.pid).unwrap());
        descriptor::signal(process, libc::SIGKILL).unwrap();
        drop(held);
        until("the second start", || stage.starts().get(1).cloned());
    });
    (ended, said, judged.into_inner().unwrap())
}

/// A clock of the tree's trait for the shell's reading: it reads `at_us`, refuses while it stands suspended,
/// counts each acknowledgement, and stays suspended behind one where it is `stuck`.
struct Scripted {
    at_us: u64,
    suspended: bool,
    stuck: bool,
    acknowledged: u32,
}

impl ServingClock for Scripted {
    fn now_us(&self) -> Option<u64> {
        (!self.suspended).then_some(self.at_us)
    }

    fn clear_suspend(&mut self) {
        self.acknowledged += 1;
        self.suspended = self.stuck;
    }
}

/// The shell's reading of its clock goes on behind a suspend. A clock that refuses until it is acknowledged
/// is acknowledged once and read again; a clock that reads is not acknowledged; and a clock that refuses
/// behind the acknowledgement as well repeats the last reading. A reading that repeated the last one at a
/// refusal and acknowledged nothing would stand still behind one suspend, so that no backoff ended.
#[test]
fn the_shell_s_reading_acknowledges_a_suspend_and_reads_again() {
    let mut clock = Scripted {
        at_us: 70,
        suspended: true,
        stuck: false,
        acknowledged: 0,
    };
    assert_eq!((reading(&mut clock, 50), clock.acknowledged), (70, 1));
    assert_eq!((reading(&mut clock, 70), clock.acknowledged), (70, 1));
    let mut failed = Scripted {
        at_us: 90,
        suspended: true,
        stuck: true,
        acknowledged: 0,
    };
    assert_eq!((reading(&mut failed, 50), failed.acknowledged), (50, 1));
}

/// The shell's policy holds the core's backoff of 1 s, its cap of 8 s and its three publish tries, with 42 s
/// behind an incarnation's last status and 10 s for a start, which sum to the restart grace of 60 s, so the
/// policy names no wait.
#[test]
fn the_shell_s_policy_states_the_two_bounds_and_sums_to_the_restart_grace() {
    let terms = POLICY.terms();
    let stated = Terms {
        backoff_us: 1_000_000,
        cap_us: 8_000_000,
        run_behind_us: 42_000_000,
        start_us: 10_000_000,
        tries: 3,
    };
    assert_eq!(terms, stated);
    assert_eq!(terms.sum_us(), Some(60_000_000));
    assert_eq!(terms.sum_us(), Some(RESTART_GRACE_US));
    assert_eq!(POLICY.wait(), None);
}

/// A child killed with `SIGKILL` is read through its descriptor as a death by signal 9 with no label, and
/// behind the backoff one child starts with a greater incarnation and no label of a last end, while the
/// holder mark shows one child at a time and the first child reads as reaped when the shell asks for the
/// second start's words. The stop then ends the second child, whose exit names its label, and the record's
/// reader returns that start and that end as the newest. The first start's
/// line holds the tick its process started in and its command line. A shell that started the second child
/// and reaped the first right behind it would pass the holder mark and fail the read at the start.
#[test]
fn a_killed_child_s_end_is_read_as_signal_9_and_one_child_starts_with_the_next_incarnation() {
    exact_child::run(
        "bind::supervise::tests::a_killed_child_s_end_is_read_as_signal_9_and_one_child_starts_with_the_next_incarnation",
        CHILD_DEADLINE,
        || {
            let stage = Stage::new("supervise-kill");
            let clock = BootClock::default();
            let before_us = clock.now_us().expect("a reading ahead of the supervision");
            let (ended, said, reaped_first) = killed(&stage);
            let behind_us = clock.now_us().expect("a reading behind the supervision");
            assert!(matches!(ended, Ok(Stopped::Requested)), "{ended:?}");
            assert_eq!(said, "");
            let starts = stage.starts();
            let [first, second] = &starts[..] else {
                panic!("two starts: {starts:?}");
            };
            assert!(first.incarnation < second.incarnation, "{starts:?}");
            assert_eq!(
                (first.label.as_str(), second.label.as_str()),
                ("none", "none")
            );
            let record = stage.record();
            let [start, end, restart, stopped] = &record[..] else {
                panic!("four lines: {record:#?}");
            };
            let head = |kind: &str, began: &Began| {
                format!(
                    "{kind} volume=vol-0a incarnation={} at_us=",
                    began.incarnation
                )
            };
            assert!(start.starts_with(&head("start", first)), "{start}");
            assert_eq!(field(start, "pid="), first.pid.to_string());
            let tick = field(start, "started=");
            assert!(tick.parse::<u64>().is_ok(), "{start}");
            assert!(start.contains(" command=/bin/sh -c "), "{start}");
            let words = format!(
                " stub {} {} none serve",
                stage.dir.display(),
                first.incarnation
            );
            assert!(start.ends_with(&words), "{start}");
            assert!(end.starts_with(&head("end", first)), "{end}");
            assert!(end.ends_with(" signal=9 label=none"), "{end}");
            assert!(restart.starts_with(&head("start", second)), "{restart}");
            assert_eq!(field(restart, "pid="), second.pid.to_string());
            assert!(stopped.starts_with(&head("end", second)), "{stopped}");
            assert!(stopped.ends_with(" exit=0 label=stopped"), "{stopped}");
            // The restart stands a backoff behind the end: the second incarnation is the reading of the tick
            // that started it.
            let at_us = |line: &str| field(line, "at_us=").parse::<u64>().unwrap();
            assert!(second.incarnation >= at_us(end) + BACKOFF_US, "{record:#?}");
            assert!(second.incarnation <= at_us(restart), "{record:#?}");
            // The record's times stand, in their order, between two readings of the case's own clock.
            let times = [
                before_us,
                first.incarnation,
                at_us(start),
                at_us(end),
                at_us(restart),
                at_us(stopped),
                behind_us,
            ];
            assert!(times.is_sorted(), "{times:?}");
            assert_eq!(one_at_a_time(&stage), Ok(()));
            assert_eq!(reaped_first, Ok(()), "the first child at the second start");
            assert_eq!(no_child_stands(&stage), Ok(()));
            // The reader takes the same record for its newest start and its newest end.
            let reading = newest(&stage.state).unwrap();
            let started = reading
                .start
                .map(|start| (start.incarnation.get(), start.pid));
            assert_eq!(started, Some((second.incarnation, second.pid)));
            let ended = (reading.end).map(|end| (end.incarnation.get(), end.waited, end.label));
            let stopped = EndLabel::Known(Some(Ended::Stopped));
            let stop = (second.incarnation, Waited::Exit(0), stopped);
            assert_eq!(ended, Some(stop));
            let opened = fs::read_to_string(stage.state.join(OPEN_NAME)).unwrap();
            let line = format!(
                "open volume=vol-0a incarnation={} opened-cold tenure=1.1\n",
                second.incarnation
            );
            assert_eq!(opened, line);
        },
    );
}

/// Control: a shell that gives the core a child's end ahead of the wait that reaps it starts the next child
/// while the killed one still stands in the process table, and both judges refuse the run: the holder mark,
/// and the read of the first child at the second start, which finds it ended and unreaped.
#[test]
fn control_a_shell_that_starts_ahead_of_the_wait_fails_one_child_at_a_time() {
    exact_child::run(
        "bind::supervise::tests::control_a_shell_that_starts_ahead_of_the_wait_fails_one_child_at_a_time",
        CHILD_DEADLINE,
        || {
            let stage = Stage::new("supervise-unreaped");
            PLANT.set(Some(Plant::StartsUnreaped));
            let (ended, _, reaped_first) = killed(&stage);
            PLANT.set(None);
            reap_left();
            assert!(matches!(ended, Ok(Stopped::Requested)), "{ended:?}");
            let starts = stage.starts();
            let [first, second] = &starts[..] else {
                panic!("two starts: {starts:?}");
            };
            let refusal = format!(
                "one child of a volume at a time: {} beside {}",
                second.incarnation, first.pid
            );
            assert_eq!(one_at_a_time(&stage), Err(refusal));
            let unreaped = "the earlier child stood unreaped at the next start".to_owned();
            assert_eq!(reaped_first, Err(unreaped));
        },
    );
}

/// A stop reaches a child whatever state of `SIGTERM` the supervisor's process handed down: with the signal
/// ignored in the case's process, and then blocked on its thread as well, the stub takes the forwarded stop
/// by its trap and exits 0. A launch that left the child the inherited action would give `sh` a signal it
/// cannot trap, and one that left the mask would leave the signal pending: the child would not end, and the
/// case's process would run into its deadline.
#[test]
fn a_stop_reaches_a_child_whatever_state_of_sigterm_its_starter_handed_down() {
    exact_child::run(
        "bind::supervise::tests::a_stop_reaches_a_child_whatever_state_of_sigterm_its_starter_handed_down",
        Duration::from_secs(20),
        || {
            // SAFETY: `signal` takes its arguments by value and changes this process's action for `SIGTERM`.
            let ignored = unsafe { libc::signal(libc::SIGTERM, libc::SIG_IGN) };
            assert_ne!(ignored, libc::SIG_ERR);
            for (tag, blocked) in [("supervise-ignored", false), ("supervise-blocked", true)] {
                if blocked {
                    let term = crate::net::serving::only(libc::SIGTERM);
                    // SAFETY: `pthread_sigmask` reads `term`, which outlives the call, and writes no earlier
                    // mask through its null third argument.
                    let masked = unsafe {
                        libc::pthread_sigmask(
                            libc::SIG_BLOCK,
                            &raw const term,
                            std::ptr::null_mut(),
                        )
                    };
                    assert_eq!(masked, 0);
                }
                let stage = Stage::new(tag);
                let (ended, said) = supervised(&stage, &["serve"], |stage| {
                    until("the start", || stage.starts().first().cloned());
                });
                assert!(matches!(ended, Ok(Stopped::Requested)), "{ended:?}");
                assert_eq!(said, "");
                let record = stage.record();
                let stopped = record.last().expect("the record's end line");
                assert!(stopped.ends_with(" exit=0 label=stopped"), "{stopped}");
                assert_eq!(no_child_stands(&stage), Ok(()));
            }
        },
    );
}

/// A stop is forwarded to the running child, the child is reaped, and the shell returns with no process
/// left: the child takes a second to end behind its stop request, and the shell's return follows that end.
#[test]
fn a_stop_is_forwarded_the_child_is_reaped_and_the_shell_leaves_no_process() {
    exact_child::run(
        "bind::supervise::tests::a_stop_is_forwarded_the_child_is_reaped_and_the_shell_leaves_no_process",
        CHILD_DEADLINE,
        || {
            let stage = Stage::new("supervise-stop");
            let (ended, said) = supervised(&stage, &["linger"], |stage| {
                until("the start", || stage.starts().first().cloned());
            });
            assert!(matches!(ended, Ok(Stopped::Requested)), "{ended:?}");
            assert_eq!(said, "");
            assert_eq!(no_child_stands(&stage), Ok(()));
            let (starts, record) = (stage.starts(), stage.record());
            assert_eq!(starts.len(), 1, "{starts:?}");
            let [_, stopped] = &record[..] else {
                panic!("two lines: {record:#?}");
            };
            assert!(stopped.ends_with(" exit=0 label=stopped"), "{stopped}");
        },
    );
}

/// Control: a shell that exits on the forwarded stop, ahead of its child's end, leaves that child standing,
/// and the judge of a stop refuses the run.
#[test]
fn control_a_shell_that_exits_ahead_of_its_child_s_end_fails_a_stop_leaves_no_child() {
    exact_child::run(
        "bind::supervise::tests::control_a_shell_that_exits_ahead_of_its_child_s_end_fails_a_stop_leaves_no_child",
        CHILD_DEADLINE,
        || {
            let stage = Stage::new("supervise-left");
            PLANT.set(Some(Plant::ExitsAheadOfTheEnd));
            let (ended, _) = supervised(&stage, &["linger"], |stage| {
                until("the start", || stage.starts().first().cloned());
            });
            PLANT.set(None);
            let judged = no_child_stands(&stage);
            reap_left();
            assert!(matches!(ended, Ok(Stopped::Requested)), "{ended:?}");
            let pid = stage.starts()[0].pid;
            let refusal = format!("a stop leaves no child: the child {pid} still stands");
            assert_eq!(judged, Err(refusal));
        },
    );
}

/// The judge of a child at its starter's end (ORPHAN-ENDS): inside `bound`, `child` ends with exit 0, the
/// stub's answer to `SIGTERM`, and is reaped here. A child that still runs at the bound is sent its
/// `SIGTERM` through its descriptor, so that no stub is left, and is told.
fn ended_with_its_starter(child: &Child, bound: Duration) -> Result<(), String> {
    let process = [(Some(child.descriptor.as_raw_fd()), libc::POLLIN)];
    let until = Instant::now() + bound;
    let ended = loop {
        let left = until.saturating_duration_since(Instant::now());
        let polled = descriptor::poll(process, left);
        let [ended] = polled.map_err(|error| format!("the poll of the child: {error}"))?;
        if ended || left.is_zero() {
            break ended;
        }
    };
    if !ended {
        let sent = descriptor::signal(&child.descriptor, libc::SIGTERM);
        sent.map_err(|error| format!("the stop of a child that outlived its starter: {error}"))?;
    }
    let waited = descriptor::wait(&child.descriptor, true);
    let status = waited.map_err(|error| format!("the wait for the child's end: {error}"))?;
    match (ended, status.and_then(|status| status.code())) {
        (false, _) => Err("the child outlived the thread that started it".to_owned()),
        (true, Some(0)) => Ok(()),
        (true, _) => Err(format!(
            "the child ended otherwise than by its answer to `SIGTERM`: {status:?}"
        )),
    }
}

/// The history of a starter's end: a second thread launches the stub with its serving act, under `plant`,
/// lives until the stub's start line stands, which the stub writes behind its trap of `SIGTERM`, and ends
/// with the child handed back. The case's thread then judges the child's end inside `bound`
/// ([`ended_with_its_starter`]).
fn orphaned(stage: &Stage, plant: Option<Plant>, bound: Duration) -> Result<(), String> {
    let dir = stage.dir.as_os_str().to_owned();
    let words = ["-c", STUB, "stub"].map(OsString::from).into_iter();
    let own = ["1", "none", "serve"].map(OsString::from);
    let words: Vec<OsString> = words.chain([dir]).chain(own).collect();
    let child = std::thread::scope(|scope| {
        let starter = scope.spawn(|| {
            PLANT.set(plant);
            let first = Incarnation::new(1).unwrap();
            let launched = launch(Path::new("/bin/sh"), &words, first, None);
            let Launch::Started(child) = launched else {
                panic!("the stub's launch: {launched:?}");
            };
            until("the start", || stage.starts().first().cloned());
            child
        });
        starter.join().expect("the thread that started the child")
    });
    ended_with_its_starter(&child, bound)
}

/// A child takes `SIGTERM` at the end of the thread that started it (ORPHAN-ENDS): a thread launches the
/// stub, which serves until it is stopped, and ends once the stub's trap stands; no stop is forwarded and
/// no descriptor is signalled, and the wait through the child's descriptor returns exit 0, the stub's answer
/// to `SIGTERM`. A launch whose hook asked the kernel for no signal would leave the stub serving behind its
/// starter.
#[test]
fn a_child_takes_sigterm_at_the_end_of_the_thread_that_started_it() {
    exact_child::run(
        "bind::supervise::tests::a_child_takes_sigterm_at_the_end_of_the_thread_that_started_it",
        CHILD_DEADLINE,
        || {
            let stage = Stage::new("supervise-orphan");
            assert_eq!(orphaned(&stage, None, REACHED), Ok(()));
            assert_eq!(no_child_stands(&stage), Ok(()));
        },
    );
}

/// Control: a launch whose hook leaves out the request for a signal at its starter's end starts a child
/// that serves on behind the thread that started it, and the judge refuses the run at its bound. The judge
/// then stops the stub itself, so the control leaves no process either.
#[test]
fn control_a_hook_that_asks_for_no_signal_leaves_its_child_behind_its_starter_s_end() {
    exact_child::run(
        "bind::supervise::tests::control_a_hook_that_asks_for_no_signal_leaves_its_child_behind_its_starter_s_end",
        CHILD_DEADLINE,
        || {
            let stage = Stage::new("supervise-unasked");
            let judged = orphaned(&stage, Some(Plant::AsksNoSignal), Duration::from_secs(1));
            let refusal = "the child outlived the thread that started it".to_owned();
            assert_eq!(judged, Err(refusal));
            assert_eq!(no_child_stands(&stage), Ok(()));
        },
    );
}

/// An exit code names the label the caller's table gives it, the next start carries that label, an exit
/// code the table reads under the carried label keeps it, and behind the exit the table reads as the
/// volume's last end the shell starts no child, says which exit ended it, and ends by itself: the script
/// asks for no stop until the lock of the state directory is free, which it is only behind the
/// supervision's return. A shell that dropped the label a start carried would write the second end with no
/// label, and one that waited for a stop behind the last end would hold the lock until the script gave up.
#[test]
fn an_exit_code_names_its_label_and_the_volume_s_last_end_starts_no_child() {
    exact_child::run(
        "bind::supervise::tests::an_exit_code_names_its_label_and_the_volume_s_last_end_starts_no_child",
        CHILD_DEADLINE,
        || {
            let stage = Stage::new("supervise-last");
            let volume = VolumeId::new("vol-0a").unwrap();
            let acts = ["exit-4", "exit-1", "exit-9"];
            let (ended, said) = supervised(&stage, &acts, |stage| {
                // The supervisor holds its lock once a child has started.
                until("the first start", || stage.starts().first().cloned());
                until("the supervision's own return", || {
                    let free = Record::open(&stage.state, volume);
                    free.ok().flatten().map(drop)
                });
            });
            assert!(matches!(ended, Ok(Stopped::Last(9))), "{ended:?}");
            assert_eq!(said, "");
            let starts = stage.starts();
            let labels: Vec<&str> = starts.iter().map(|began| began.label.as_str()).collect();
            assert_eq!(labels, ["none", "held", "held"], "{starts:?}");
            let record = stage.record();
            let ends: Vec<&String> = (record.iter())
                .filter(|line| line.starts_with("end "))
                .collect();
            let [held, kept, last] = &ends[..] else {
                panic!("three ends: {record:#?}");
            };
            assert!(held.ends_with(" exit=4 label=held"), "{held}");
            assert!(kept.ends_with(" exit=1 label=held"), "{kept}");
            assert!(last.ends_with(" exit=9 label=fault"), "{last}");
            assert_eq!(no_child_stands(&stage), Ok(()));
        },
    );
}

#[test]
fn a_child_that_ends_as_planned_starts_again_behind_the_first_backoff() {
    exact_child::run(
        "bind::supervise::tests::a_child_that_ends_as_planned_starts_again_behind_the_first_backoff",
        CHILD_DEADLINE,
        || {
            let stage = Stage::new("supervise-planned");
            let planned = "exit-11";
            let acts = [
                planned, planned, planned, planned, planned, planned, planned, planned, "serve",
            ];
            let (ended, said) = supervised(&stage, &acts, |stage| {
                until("the ninth start", || stage.starts().get(8).cloned());
            });
            assert!(matches!(ended, Ok(Stopped::Requested)), "{ended:?}");
            assert_eq!(said, "");
            let record = stage.record();
            let ends: Vec<&String> = (record.iter())
                .filter(|line| line.starts_with("end "))
                .collect();
            let starts = stage.starts();
            assert_eq!((ends.len(), starts.len()), (9, 9), "{record:#?}");
            for end in &ends[..8] {
                assert!(end.ends_with(" exit=11 label=rerun"), "{end}");
            }
            let labels: Vec<&str> = starts.iter().map(|began| began.label.as_str()).collect();
            assert_eq!(labels[1..], ["rerun"; 8], "{starts:?}");
            let waits_us: Vec<u64> = (ends.iter().zip(&starts[1..]))
                .map(|(end, next)| next.incarnation - field(end, "at_us=").parse::<u64>().unwrap())
                .collect();
            assert!(
                waits_us.iter().all(|wait| *wait >= BACKOFF_US),
                "{waits_us:?}"
            );
            let least_behind_the_fourth_end = waits_us[3..].iter().min().unwrap();
            assert!(
                *least_behind_the_fourth_end < 4 * BACKOFF_US,
                "{waits_us:?}"
            );
            assert_eq!(no_child_stands(&stage), Ok(()));
        },
    );
}

fn unstarted(name: &str, first: &str, starts: usize) -> (Stage, Vec<(u64, Option<Ended>)>, Writes) {
    let stage = Stage::new(name);
    let program = stage.dir.join("sh");
    std::os::unix::fs::symlink("/bin/sh", &program).unwrap();
    let stop = AtomicBool::new(false);
    let asked = RefCell::new(Vec::new());
    let words = |incarnation: Incarnation, ended: Option<Ended>, _: bool| {
        let mut asked = asked.borrow_mut();
        asked.push((incarnation.get(), ended));
        if asked.len() == 2 {
            fs::remove_file(&program).unwrap();
        }
        if asked.len() >= starts {
            stop.store(true, Ordering::Release);
        }
        let dir = stage.dir.as_os_str().to_owned();
        let words = ["-c", STUB, "stub"].map(OsString::from).into_iter();
        let incarnation = incarnation.get().to_string();
        let own = [&incarnation, word(ended), first].map(OsString::from);
        words.chain([dir]).chain(own).collect()
    };
    let mut err = Writes::default();
    let ended = supervise(Supervision {
        state: &stage.state,
        volume: VolumeId::new("vol-0a").unwrap(),
        program: Program {
            path: &program,
            words: &words,
            exited: &exited,
        },
        policy: policy(),
        time: &Source::INITIAL,
        stop: &stop,
        err: &mut err,
    });
    assert!(matches!(ended, Ok(Stopped::Requested)), "{ended:?}");
    (stage, asked.into_inner(), err)
}

/// A start that makes no child is answered with that start's end under the label the start carried: the
/// first child ends held, the program is gone at each later start, and every later start still carries the
/// hold's label, with a greater incarnation each time and a line of the shell for each start that made no
/// child. The case's error stream keeps each write apart, as a writer that takes a line whole or refuses it
/// does: each of the shell's lines reaches it in one write, its line feed with it. A shell that handed a
/// line over in parts would make more writes than lines.
#[test]
fn a_start_that_makes_no_child_is_answered_under_the_label_it_carried() {
    exact_child::run(
        "bind::supervise::tests::a_start_that_makes_no_child_is_answered_under_the_label_it_carried",
        CHILD_DEADLINE,
        || {
            let (stage, asked, writes) = unstarted("supervise-unstarted", "exit-4", 4);
            let labels: Vec<Option<Ended>> = asked.iter().map(|(_, ended)| *ended).collect();
            let held = Some(Ended::Held);
            assert_eq!(labels, [None, held, held, held]);
            assert!(
                asked.is_sorted_by(|(earlier, _), (later, _)| earlier < later),
                "{asked:?}"
            );
            let lines: Vec<&str> = (writes.0.iter())
                .map(|write| std::str::from_utf8(write).unwrap())
                .collect();
            assert_eq!(lines.len(), 3, "{lines:?}");
            for (line, (incarnation, _)) in lines.iter().zip(&asked[1..]) {
                let opening = format!(
                    "kestrike-owner: supervise: incarnation {incarnation} did not start, and no child stands: "
                );
                assert!(line.starts_with(&opening), "{line}");
                assert_eq!(line.find('\n'), Some(line.len() - 1), "{line:?}");
            }
            let record = stage.record();
            let [start, end] = &record[..] else {
                panic!("two lines: {record:#?}");
            };
            assert!(
                start.starts_with("start volume=vol-0a incarnation="),
                "{start}"
            );
            assert!(end.ends_with(" exit=4 label=held"), "{end}");
        },
    );
}

#[test]
fn starts_that_make_no_child_behind_a_planned_end_double_their_backoff() {
    exact_child::run(
        "bind::supervise::tests::starts_that_make_no_child_behind_a_planned_end_double_their_backoff",
        CHILD_DEADLINE,
        || {
            let (stage, asked, writes) = unstarted("supervise-planned-unstarted", "exit-11", 6);
            let labels: Vec<Option<Ended>> = asked.iter().map(|(_, ended)| *ended).collect();
            let rerun = Some(Ended::Rerun);
            assert_eq!(labels, [None, rerun, rerun, rerun, rerun, rerun]);
            assert_eq!(
                writes.0.len(),
                5,
                "one line for each start that made no child"
            );
            let record = stage.record();
            let end = record.last().expect("the first child's end");
            assert!(end.ends_with(" exit=11 label=rerun"), "{record:#?}");
            let waits_us: Vec<u64> = asked[1..]
                .windows(2)
                .map(|two| two[1].0 - two[0].0)
                .collect();
            for (wait, least) in waits_us.iter().zip([1, 2, 4, 8]) {
                assert!(*wait >= least * BACKOFF_US, "{waits_us:?}");
            }
            assert_eq!(waits_us.len(), 4);
        },
    );
}

#[test]
fn each_start_s_words_take_the_core_s_label_and_its_unsettled_state() {
    exact_child::run(
        "bind::supervise::tests::each_start_s_words_take_the_core_s_label_and_its_unsettled_state",
        CHILD_DEADLINE,
        || {
            let stage = Stage::new("supervise-unsettled");
            let stop = AtomicBool::new(false);
            let asked = RefCell::new(Vec::new());
            let acts = ["exit-11", "exit-12", "exit-4", "exit-4"];
            let labelled = |code: i32, carried: Option<Ended>| {
                let label = match code {
                    11 => Some(Ended::RoleChanged),
                    12 => Some(Ended::Takeover),
                    code => return exited(code, carried),
                };
                Exited {
                    label,
                    last: false,
                    planned: false,
                }
            };
            let words = |incarnation: Incarnation, ended: Option<Ended>, unsettled: bool| {
                let mut asked = asked.borrow_mut();
                asked.push((ended, unsettled));
                if asked.len() == acts.len() {
                    stop.store(true, Ordering::Release);
                }
                let act = acts[asked.len().min(acts.len()) - 1];
                let dir = stage.dir.as_os_str().to_owned();
                let words = ["-c", STUB, "stub"].map(OsString::from).into_iter();
                let incarnation = incarnation.get().to_string();
                let own = [&incarnation, word(ended), act].map(OsString::from);
                words.chain([dir]).chain(own).collect()
            };
            let mut err = Vec::new();
            let ended = supervise(Supervision {
                state: &stage.state,
                volume: VolumeId::new("vol-0a").unwrap(),
                program: Program {
                    path: Path::new("/bin/sh"),
                    words: &words,
                    exited: &labelled,
                },
                policy: policy(),
                time: &Source::INITIAL,
                stop: &stop,
                err: &mut err,
            });
            assert!(matches!(ended, Ok(Stopped::Requested)), "{ended:?}");
            let expected = [
                (None, true),
                (Some(Ended::RoleChanged), false),
                (Some(Ended::Takeover), true),
                (Some(Ended::Held), true),
            ];
            assert_eq!(asked.into_inner(), expected);
            assert_eq!(no_child_stands(&stage), Ok(()));
        },
    );
}

/// A `/proc` that cannot pass the descriptor module's checks makes no child (DESCRIPTOR-OR-NO-CHILD). With
/// `openat2` answered `EACCES` on the case's thread, as a host's system call policy can answer it, the
/// checks' first lookup beneath `/proc` is refused, and the launch answers as one that made no child: the
/// program, which would make a file, has not run, and the process has no child to wait for. On the
/// launch's path the descriptor module's lookups beneath `/proc` are the one caller of `openat2`: the spawn
/// makes none, so a launch that checked `/proc` behind its spawn would make the child and answer as a
/// launch that holds no descriptor of it.
#[test]
fn a_proc_that_refuses_the_descriptor_s_checks_makes_no_child() {
    exact_child::run(
        "bind::supervise::tests::a_proc_that_refuses_the_descriptor_s_checks_makes_no_child",
        CHILD_DEADLINE,
        || {
            let stage = Stage::new("supervise-proc");
            let made = stage.dir.join("made");
            let words = ["-c", ": > \"$1\"", "stub"].map(OsString::from);
            let words: Vec<OsString> = (words.into_iter())
                .chain([made.clone().into_os_string()])
                .collect();
            let first = Incarnation::new(1).unwrap();
            refuse(libc::SYS_openat2, libc::EACCES);
            let launched = launch(Path::new("/bin/sh"), &words, first, None);
            let Launch::None(refused) = launched else {
                panic!("a launch under a `/proc` that refuses the checks: {launched:?}");
            };
            // SAFETY: `waitpid` for any child, with `WNOHANG` and a null status pointer, writes nothing.
            let waited = unsafe { libc::waitpid(-1, std::ptr::null_mut(), libc::WNOHANG) };
            let no_child = io::Error::last_os_error().raw_os_error();
            assert_eq!((waited, no_child), (-1, Some(libc::ECHILD)), "{refused}");
            assert!(!made.exists(), "the program ran: {refused}");
        },
    );
}

/// The open file holds the newest open line the child printed, whole, and a line of another tag neither
/// counts as an open line nor is dropped: it goes into the record as the child wrote it. An entry that
/// stands at the open file's staging name ahead of the supervision, as a replacement that was cut short
/// leaves one, does not keep the open file from being replaced, and the state directory holds the record and
/// the open file alone behind it. The script stops the supervision once the stub's start line stands, which
/// the stub writes behind its lines and its trap.
#[test]
fn the_open_file_holds_the_newest_open_line_and_a_line_of_another_tag_goes_into_the_record() {
    exact_child::run(
        "bind::supervise::tests::the_open_file_holds_the_newest_open_line_and_a_line_of_another_tag_goes_into_the_record",
        CHILD_DEADLINE,
        || {
            let stage = Stage::new("supervise-lines");
            let open = stage.state.join(OPEN_NAME);
            let stale = stage.state.join(format!("{OPEN_NAME}{STAGING_SUFFIX}"));
            fs::write(stale, "a replacement that was cut short").unwrap();
            let (ended, said) = supervised(&stage, &["lines"], |stage| {
                until("the start", || stage.starts().first().cloned());
            });
            assert!(matches!(ended, Ok(Stopped::Requested)), "{ended:?}");
            assert_eq!(said, "");
            let incarnation = stage.starts()[0].incarnation;
            let opened = fs::read_to_string(&open).unwrap();
            let newest =
                format!("open volume=vol-0a incarnation={incarnation} opened-cold tenure=2.1\n");
            assert_eq!(opened, newest);
            let record = stage.record();
            let [start, line, end] = &record[..] else {
                panic!("three lines: {record:#?}");
            };
            assert!(start.starts_with("start "), "{start}");
            let head = format!("line volume=vol-0a incarnation={incarnation} at_us=");
            assert!(line.starts_with(&head), "{line}");
            assert!(
                line.ends_with(" text=registrant volume=vol-0a key=7"),
                "{line}"
            );
            assert!(end.ends_with(" exit=0 label=stopped"), "{end}");
            assert!(
                !record.iter().any(|line| line.contains("text=open ")),
                "{record:#?}"
            );
            let mut names: Vec<OsString> = fs::read_dir(&stage.state)
                .unwrap()
                .map(|entry| entry.expect("an entry of the state directory").file_name())
                .collect();
            names.sort();
            assert_eq!(names, [OPEN_NAME, RECORD_NAME]);
        },
    );
}

/// A second supervisor of one state directory is refused at the lock of that directory, ahead of its first
/// child: it asks for no command line and makes no record. The record's name is no part of the lock: with
/// the record renamed away under the first supervisor, and then removed, a second one is refused alike and
/// no record appears at the name. A lock on the record's file would leave the name free behind the rename,
/// and the second supervisor would make a record there, lock it and start a child.
#[test]
fn a_second_supervisor_of_one_state_directory_is_refused_ahead_of_its_first_child() {
    exact_child::run(
        "bind::supervise::tests::a_second_supervisor_of_one_state_directory_is_refused_ahead_of_its_first_child",
        CHILD_DEADLINE,
        || {
            let stage = Stage::new("supervise-second");
            let volume = VolumeId::new("vol-0a").unwrap();
            let named = stage.state.join(RECORD_NAME);
            let first = record_of(&stage, volume);
            let second = || {
                let stop = AtomicBool::new(false);
                let mut err = Vec::new();
                let ended = supervise(Supervision {
                    state: &stage.state,
                    volume,
                    program: Program {
                        path: Path::new("/bin/sh"),
                        words: &|_, _, _| panic!("a refused supervisor starts no child"),
                        exited: &exited,
                    },
                    policy: policy(),
                    time: &Source::INITIAL,
                    stop: &stop,
                    err: &mut err,
                });
                assert!(matches!(ended, Err(Failed::Supervised)), "{ended:?}");
                assert_eq!(err, b"");
            };
            second();
            assert_eq!(stage.record(), Vec::<String>::new());
            let rotated = stage.state.join("supervisor.1");
            fs::rename(&named, &rotated).unwrap();
            second();
            assert!(!named.exists(), "a record made by a refused supervisor");
            fs::remove_file(&rotated).unwrap();
            second();
            assert!(!named.exists(), "a record made by a refused supervisor");
            drop(first);
        },
    );
}

/// The core refuses a supervisor whose time source reads another namespace before `Record::open`: the state
/// directory stays empty and supervision ends before `supervise` calls `Program::words`.
#[test]
fn a_supervisor_in_another_time_namespace_is_refused_ahead_of_its_record() {
    let stage = Stage::new("supervise-time");
    let stop = AtomicBool::new(false);
    let mut err = Vec::new();
    let ended = supervise(Supervision {
        state: &stage.state,
        volume: VolumeId::new("vol-0a").unwrap(),
        program: Program {
            path: Path::new("/bin/sh"),
            words: &|_, _, _| panic!("a refused supervisor starts no child"),
            exited: &exited,
        },
        policy: policy(),
        time: &Source::reading(4_026_531_835),
        stop: &stop,
        err: &mut err,
    });
    let said = match ended {
        Err(refused @ Failed::TimeNamespace(_)) => refused.to_string(),
        ended => panic!("the supervision ended {ended:?}"),
    };
    assert_eq!(
        said,
        "refused: time_namespace::Refused::Other inode=4026531835 initial=4026531834 rule=ONE-TIME-NAMESPACE"
    );
    assert_eq!(err, b"");
    assert_eq!(fs::read_dir(&stage.state).unwrap().count(), 0);
}

/// At the record's name the open takes a regular file of the state directory alone (HELD-STATE): a link to
/// a regular file, a directory and a FIFO that no reader holds are each refused with the error the held
/// directory's open of a record gives for that entry, and a regular file that has a second name is refused
/// as a record with more than one link, with that second name's file left as it stood. The record then
/// opens over a regular file that stands. An open by the record's path that follows no final link refuses
/// the first two as well and waits on the FIFO for a reader, and a record that took a file with a second
/// name would append its lines to the file both names link. The case runs in a fresh process under its
/// deadline, so an open that waited on the FIFO would fail it there.
#[test]
fn the_record_s_name_opens_as_a_regular_file_of_the_state_directory_alone() {
    exact_child::run(
        "bind::supervise::tests::the_record_s_name_opens_as_a_regular_file_of_the_state_directory_alone",
        CHILD_DEADLINE,
        || {
            let stage = Stage::new("supervise-entry");
            let volume = VolumeId::new("vol-0a").unwrap();
            let named = stage.state.join(RECORD_NAME);
            let elsewhere = stage.dir.join("elsewhere");
            fs::write(&elsewhere, b"kept\n").unwrap();
            let told = |opened: std::io::Result<Option<Record>>| match opened {
                Ok(Some(_)) => "opened".to_owned(),
                Ok(None) => "held".to_owned(),
                Err(error) => match error.raw_os_error() {
                    Some(code) => format!("errno {code}"),
                    None => format!("{:?}", error.kind()),
                },
            };
            std::os::unix::fs::symlink(&elsewhere, &named).unwrap();
            let link = told(Record::open(&stage.state, volume));
            fs::remove_file(&named).unwrap();
            fs::create_dir(&named).unwrap();
            let directory = told(Record::open(&stage.state, volume));
            fs::remove_dir(&named).unwrap();
            make_fifo(&named);
            let fifo = told(Record::open(&stage.state, volume));
            fs::remove_file(&named).unwrap();
            fs::hard_link(&elsewhere, &named).unwrap();
            let linked =
                Record::open(&stage.state, volume).expect_err("a record with a second name");
            assert_eq!(linked.kind(), io::ErrorKind::InvalidData, "{linked}");
            assert!(
                linked.to_string().contains("more than one link"),
                "{linked}"
            );
            fs::remove_file(&named).unwrap();
            fs::write(&named, b"").unwrap();
            let regular = told(Record::open(&stage.state, volume));
            assert_eq!(
                [link, directory, fifo, regular],
                [
                    format!("errno {}", libc::ELOOP),
                    format!("errno {}", libc::EISDIR),
                    "InvalidData".to_owned(),
                    "opened".to_owned(),
                ],
                "(a link, a directory, a FIFO, a regular file) at the record's name"
            );
            assert_eq!(
                fs::read(&elsewhere).unwrap(),
                b"kept\n",
                "the file a link and a second name led to"
            );
        },
    );
}

/// The status flags the kernel reports, in `fdinfo`, for this process's one descriptor of the file at `path`.
fn status_flags(path: &Path) -> libc::c_int {
    let file = fs::canonicalize(path).unwrap();
    let mut found = Vec::new();
    for entry in fs::read_dir("/proc/self/fd").unwrap() {
        let number = entry.unwrap().file_name();
        let linked = fs::read_link(Path::new("/proc/self/fd").join(&number));
        if linked.is_ok_and(|linked| linked == file) {
            let info = fs::read_to_string(Path::new("/proc/self/fdinfo").join(&number)).unwrap();
            let flags = info.lines().find_map(|line| line.strip_prefix("flags:"));
            let flags = flags
                .expect("the flags line of a descriptor's record")
                .trim();
            found.push(libc::c_int::from_str_radix(flags, 8).unwrap());
        }
    }
    assert_eq!(found.len(), 1, "one descriptor of {file:?}: {found:?}");
    found[0]
}

/// The record's descriptor appends (LINES-WHOLE), and the record's lines and the open file stand in the
/// directory the record holds (HELD-STATE). A first record writes a line and is dropped; a second one opens
/// the same file and writes another, and both lines stand in their order. The file is then emptied in place
/// through a descriptor of the case's own, and the record's next line stands alone at the file's start. The
/// kernel reports `O_APPEND` among the status flags of the record's descriptor: no case can empty the file
/// between a seek and a write, so this read is what holds a writer that seeks to the end and then writes.
/// The state directory is then moved aside and an empty directory made at its path: the open file the
/// record replaces next lands beside the record in the moved directory, and the directory at the path
/// stays empty. A record that wrote from its descriptor's own offset would write the second line over the
/// first and would leave zero bytes ahead of the third, and one that joined the open file's name to the
/// state directory's path would write it into the directory at the path. The case runs in a fresh process:
/// a child that another case forked holds this process's descriptors, and the first record's lock with
/// them, until it executes or ends.
#[test]
fn a_record_appends_behind_the_lines_that_stand_and_writes_into_the_directory_it_holds() {
    exact_child::run(
        "bind::supervise::tests::a_record_appends_behind_the_lines_that_stand_and_writes_into_the_directory_it_holds",
        CHILD_DEADLINE,
        || {
            let stage = Stage::new("supervise-held");
            let volume = VolumeId::new("vol-0a").unwrap();
            let first = Incarnation::new(1).unwrap();
            let named = stage.state.join(RECORD_NAME);
            let mut record = record_of(&stage, volume);
            record.line(first, 5, b"the first run's line").unwrap();
            drop(record);
            let mut record = record_of(&stage, volume);
            record.line(first, 7, b"the second run's line").unwrap();
            assert_eq!(
                stage.record(),
                [
                    "line volume=vol-0a incarnation=1 at_us=5 text=the first run's line",
                    "line volume=vol-0a incarnation=1 at_us=7 text=the second run's line",
                ]
            );
            assert_ne!(status_flags(&named) & libc::O_APPEND, 0, "O_APPEND");
            let emptied = fs::OpenOptions::new().write(true).open(&named).unwrap();
            emptied.set_len(0).unwrap();
            drop(emptied);
            record
                .line(first, 9, b"the line behind the emptying")
                .unwrap();
            assert_eq!(
                fs::read(&named).unwrap(),
                b"line volume=vol-0a incarnation=1 at_us=9 text=the line behind the emptying\n"
            );
            let moved = stage.dir.join("moved");
            fs::rename(&stage.state, &moved).unwrap();
            DirBuilder::new().mode(0o700).create(&stage.state).unwrap();
            record.opened(b"open volume=vol-0a incarnation=1").unwrap();
            assert_eq!(
                fs::read(moved.join(OPEN_NAME)).unwrap(),
                b"open volume=vol-0a incarnation=1\n"
            );
            let at_path: Vec<_> = fs::read_dir(&stage.state).unwrap().collect();
            assert!(at_path.is_empty(), "the directory at the path: {at_path:?}");
        },
    );
}

/// A record whose file ends in a part of a line, as an earlier supervisor's last write leaves it where the
/// disk took a part of that line, takes its next line on a line of its own (LINES-WHOLE): the part stands
/// as the earlier run left it, a carriage return and a line feed close it, and the new line follows whole.
/// The part here is an `end` line cut two bytes short, which reads as a whole line under another label of
/// the table, `retire` for `retired`; its last byte tells it from one. A record that opened as if its file
/// ended in a whole line would write the new line onto the part, and one that closed the part by a line
/// feed alone would leave it as a whole line. The case runs in a fresh process, as each case that holds the
/// supervisor's lock does.
#[test]
fn a_record_opened_behind_a_part_of_a_line_writes_its_next_line_on_a_line_of_its_own() {
    exact_child::run(
        "bind::supervise::tests::a_record_opened_behind_a_part_of_a_line_writes_its_next_line_on_a_line_of_its_own",
        CHILD_DEADLINE,
        || {
            let stage = Stage::new("supervise-tail");
            let volume = VolumeId::new("vol-0a").unwrap();
            let named = stage.state.join(RECORD_NAME);
            let part = "end volume=vol-0a incarnation=1 at_us=5 exit=3 label=retire";
            fs::write(&named, part).unwrap();
            let mut record = record_of(&stage, volume);
            let second = Incarnation::new(2).unwrap();
            record.line(second, 7, b"the next run's line").unwrap();
            assert_eq!(
                fs::read_to_string(&named).unwrap(),
                format!(
                    "{part}\r\nline volume=vol-0a incarnation=2 at_us=7 text=the next run's line\n"
                )
            );
        },
    );
}

/// Sets this process's soft limit on the size of a file it writes to `bytes`, or lifts it to the hard limit.
fn file_size_limit(bytes: Option<usize>) {
    let mut limit = libc::rlimit {
        rlim_cur: 0,
        rlim_max: 0,
    };
    // SAFETY: `getrlimit` writes one `rlimit` through the pointer, and `limit` outlives the call.
    let read = unsafe { libc::getrlimit(libc::RLIMIT_FSIZE, &raw mut limit) };
    assert_eq!(read, 0, "getrlimit: {}", io::Error::last_os_error());
    limit.rlim_cur = bytes.map_or(limit.rlim_max, |bytes| {
        libc::rlim_t::try_from(bytes).expect("a limit in bytes")
    });
    // SAFETY: `setrlimit` reads one `rlimit` through the pointer, and `limit` outlives the call.
    let set = unsafe { libc::setrlimit(libc::RLIMIT_FSIZE, &raw const limit) };
    assert_eq!(set, 0, "setrlimit: {}", io::Error::last_os_error());
}

/// The record's mark of a part follows what a write left in the file (LINES-WHOLE). Under a limit on the
/// file's size, with `SIGXFSZ` ignored, a first line fills the file to the limit and a second is refused
/// with nothing written. With the limit 20 bytes further a third line is cut there, which leaves a part, and
/// a fourth is refused with nothing written. With the limit lifted the fifth line closes the part and follows
/// whole, and no empty line stands behind the refusals. A record that marked a part behind a write that took
/// nothing would open the third line with a carriage return and a line feed.
#[test]
fn a_record_closes_a_part_a_write_left_and_adds_no_line_behind_a_write_that_took_nothing() {
    exact_child::run(
        "bind::supervise::tests::a_record_closes_a_part_a_write_left_and_adds_no_line_behind_a_write_that_took_nothing",
        CHILD_DEADLINE,
        || {
            // SAFETY: `signal` takes its arguments by value and changes this process's action for `SIGXFSZ`.
            let ignored = unsafe { libc::signal(libc::SIGXFSZ, libc::SIG_IGN) };
            assert_ne!(ignored, libc::SIG_ERR);
            let stage = Stage::new("supervise-short");
            let volume = VolumeId::new("vol-0a").unwrap();
            let first = Incarnation::new(1).unwrap();
            let one = "line volume=vol-0a incarnation=1 at_us=5 text=one\n";
            let three = "line volume=vol-0a incarnation=1 at_us=7 text=three\n";
            let five = "line volume=vol-0a incarnation=1 at_us=9 text=five\n";
            let mut record = record_of(&stage, volume);
            file_size_limit(Some(one.len()));
            record.line(first, 5, b"one").unwrap();
            let refused = record
                .line(first, 6, b"two")
                .expect_err("a line at the limit");
            assert_eq!(refused.raw_os_error(), Some(libc::EFBIG), "{refused}");
            file_size_limit(Some(one.len() + 20));
            let cut = (record.line(first, 7, b"three")).expect_err("a line across the limit");
            assert_eq!(cut.kind(), io::ErrorKind::WriteZero, "{cut}");
            let refused = record
                .line(first, 8, b"four")
                .expect_err("a line at the limit");
            assert_eq!(refused.raw_os_error(), Some(libc::EFBIG), "{refused}");
            file_size_limit(None);
            record.line(first, 9, b"five").unwrap();
            assert_eq!(
                fs::read_to_string(stage.state.join(RECORD_NAME)).unwrap(),
                format!("{one}{}\r\n{five}", &three[..20])
            );
        },
    );
}

/// A child of the shell's own launch that has ended and been reaped, whose standard output the case reads
/// from a regular file of `bytes` in place of the child's pipe: the reader the child holds is made over the
/// file's descriptor. Every byte then stands unread when the case takes the lines, and no pipe's capacity
/// bounds it.
fn fed(stage: &Stage, name: &str, bytes: &[u8]) -> Child {
    let words = ["-c", "exit 0"].map(OsString::from);
    let first = Incarnation::new(1).unwrap();
    let mut child = match launch(Path::new("/bin/sh"), &words, first, None) {
        Launch::Started(child) => child,
        other => panic!("the stub's launch: {other:?}"),
    };
    let ended = descriptor::wait(&child.descriptor, true).unwrap();
    assert_eq!(ended.and_then(|status| status.code()), Some(0));
    let path = stage.dir.join(name);
    fs::write(&path, bytes).unwrap();
    let file = fs::File::open(&path).unwrap();
    child.out = Some(io::PipeReader::from(OwnedFd::from(file)));
    child
}

/// `count` numbered lines of unequal length, 13 to 109 bytes with their line feeds, so that a read of 4,096
/// bytes ends inside a line.
fn numbered(count: usize) -> Vec<Vec<u8>> {
    let line = |at: usize| format!("line {at:06} {}", "x".repeat(at % 97)).into_bytes();
    (0..count).map(line).collect()
}

/// `lines` as a stream: each with its line feed.
fn stream(lines: &[Vec<u8>]) -> Vec<u8> {
    lines
        .iter()
        .flat_map(|line| [line.as_slice(), b"\n"].concat())
        .collect()
}

/// The drain behind a child's end, [`DRAIN`] reads, takes what the child left whole and tells where its
/// count ended it with the stream still open; the record's `cut` line states that bound.
///
/// A first stream holds 9,000 numbered lines, about 540 KiB, then a line of 5,000 bytes, a last line that
/// opens with the open line's tag, and a part with no line feed. The take gives every numbered line as it
/// was written, though reads end inside lines; the long line cut at 4,096 bytes; the tagged line last; and
/// no line for the part. It ends at the stream's end. A drain of 64 reads would stop at 256 KiB.
///
/// A second stream holds 20,000 numbered lines, more than 1 MiB. The take gives the lines that end inside
/// its first 1,048,576 bytes and ends at its count with the stream open. A take that told no such end would
/// leave the shell silent on what stands behind the bound.
#[test]
fn the_drain_behind_an_end_takes_what_the_child_left_whole_and_tells_where_its_bound_cut_it() {
    exact_child::run(
        "bind::supervise::tests::the_drain_behind_an_end_takes_what_the_child_left_whole_and_tells_where_its_bound_cut_it",
        CHILD_DEADLINE,
        || {
            let stage = Stage::new("supervise-drain");
            let mut left = numbered(9_000);
            let whole = stream(&left);
            assert!(
                whole.len() > 272 * 1024 && whole.len() < 1 << 20,
                "{}",
                whole.len()
            );
            let long = [b'L'; 5_000];
            let last = b"open volume=vol-0a the last line";
            let fed_bytes = [&whole[..], &long[..], b"\n", &last[..], b"\na part"].concat();
            let mut ended = fed(&stage, "left", &fed_bytes);
            let mut lines = Vec::new();
            let cut = ended.lines(DRAIN, |line| lines.push(line.to_vec()));
            assert!(!cut, "the take of what the child left ended at its count");
            left.extend([long[..4096].to_vec(), last.to_vec()]);
            assert_eq!(lines.len(), left.len());
            let differs = lines
                .iter()
                .zip(&left)
                .position(|(took, wrote)| took != wrote);
            assert_eq!(differs, None, "the first line that differs");

            let many = numbered(20_000);
            let mut flowing = fed(&stage, "flowing", &stream(&many));
            let mut taken = Vec::new();
            let cut = flowing.lines(DRAIN, |line| taken.push(line.to_vec()));
            assert!(
                cut,
                "the take of more than its bound ended ahead of its count"
            );
            let mut end = 0;
            let inside = many.iter().take_while(|line| {
                end += line.len() + 1;
                end <= 1 << 20
            });
            let inside: Vec<&Vec<u8>> = inside.collect();
            assert!(
                inside.len() < many.len(),
                "the stream is longer than the bound"
            );
            assert_eq!(taken.len(), inside.len());
            assert!(
                taken.iter().eq(inside.iter().copied()),
                "the lines inside the bound"
            );

            let volume = VolumeId::new("vol-0a").unwrap();
            let mut record = record_of(&stage, volume);
            let third = Incarnation::new(3).unwrap();
            record.cut(third, 11, DRAIN * 4096).unwrap();
            assert_eq!(
                fs::read_to_string(stage.state.join(RECORD_NAME)).unwrap(),
                "cut volume=vol-0a incarnation=3 at_us=11 bound=1048576\n"
            );
        },
    );
}

#[test]
fn the_table_of_the_labels_words_holds_one_word_for_each_exit_label() {
    let spelled = |label: Ended| match label {
        Ended::Stopped => "stopped",
        Ended::Rerun => "rerun",
        Ended::Held => "held",
        Ended::Deposed => "deposed",
        Ended::Retire => "retire",
        Ended::Refused => "refused",
        Ended::Retired => "retired",
        Ended::Fault => "fault",
        Ended::RoleChanged => "role-changed",
        Ended::Takeover => "takeover",
    };
    let labels = [
        Ended::Stopped,
        Ended::Rerun,
        Ended::Held,
        Ended::Deposed,
        Ended::Retire,
        Ended::Refused,
        Ended::Retired,
        Ended::Fault,
        Ended::RoleChanged,
        Ended::Takeover,
    ];
    for label in labels {
        assert_eq!(word(Some(label)), spelled(label));
    }
    assert_eq!(word(None), "none");
    let mut words: Vec<&str> = LABELS.iter().map(|(word, _)| *word).collect();
    words.sort_unstable();
    words.dedup();
    assert_eq!(words.len(), 11, "{words:?}");
    for listed in words {
        assert!(label_form(listed), "{listed}");
    }
    for formed in ["x", "role-changed", "handed-over"] {
        assert!(label_form(formed), "{formed}");
    }
    for other in [
        "",
        "Held",
        "role_changed",
        "held2",
        "held again",
        "halt\u{e9}",
    ] {
        assert!(!label_form(other), "{other:?}");
    }
    let eight = [
        "none", "stopped", "rerun", "held", "deposed", "retire", "refused", "retired", "fault",
    ];
    for label in labels {
        let read = word_of_eight(Some(label));
        assert!(eight.contains(&read), "{label:?}: {read}");
        let same = !matches!(label, Ended::RoleChanged | Ended::Takeover);
        assert_eq!(read == word(Some(label)), same, "{label:?}");
    }
    assert_eq!(word_of_eight(Some(Ended::RoleChanged)), "rerun");
    assert_eq!(word_of_eight(Some(Ended::Takeover)), "rerun");
    assert_eq!(word_of_eight(None), "none");
}

/// The words of the shell's sources that would signal a process otherwise than through its descriptor, or
/// with `SIGKILL`, or wait for one by its process ID: a call of `kill`, `tgkill` or `killpg`, the tool
/// runner's signal by process ID, the descriptor module's wait by process ID, the selector of such a wait,
/// the C library's `waitpid` and `waitid`, which the shell reaches through the descriptor module alone, and
/// the standard library's `try_wait` on the child it spawned, a wait by process ID as well.
fn signals_by_id(source: &str) -> Vec<&str> {
    let by_id = [
        "kill",
        "tgkill",
        "killpg",
        "kill_by_pid",
        "SIGKILL",
        "P_PID",
        "wait_by_pid",
        "waitpid",
        "waitid",
        "try_wait",
    ];
    let mut found = tokens(source);
    found.retain(|token| by_id.contains(token));
    found
}

/// Outside its cases the shell names no signal by process ID, no wait by process ID and no `SIGKILL`: its
/// four sources hold none of those words outside comments, and the one signal they name is `SIGTERM`: in
/// the hook's signal set, in its reset of the action, in its request and in the forward. A planted source
/// that waits by process ID through the descriptor module and through the C library, and kills by process
/// ID, is told word for word.
#[test]
fn the_shell_s_sources_signal_by_no_process_id_and_name_no_sigkill() {
    let sources = [
        include_str!("child.rs"),
        include_str!("reader.rs"),
        include_str!("record.rs"),
        include_str!("shell.rs"),
    ];
    for source in sources {
        assert_eq!(signals_by_id(source), Vec::<&str>::new());
    }
    let named: Vec<&str> = (sources.iter())
        .flat_map(|source| tokens(source))
        .filter(|token| token.starts_with("SIG") && !token.starts_with("SIG_"))
        .collect();
    assert_eq!(
        named, ["SIGTERM"; 4],
        "the hook's set, its reset and its request, and the forward"
    );
    let planted = "fn stop(child: &Child, pid: i32) { let _ = descriptor::wait_by_pid(child, true); \
                   unsafe { libc::waitpid(pid, std::ptr::null_mut(), 0); libc::kill(pid, libc::SIGKILL) }; }";
    assert_eq!(
        signals_by_id(planted),
        ["wait_by_pid", "waitpid", "kill", "SIGKILL"]
    );
}

/// Each count covers token-sequence matches in production Rust code; the tokenizer skips comments.
fn named_outside_tests(sequence: &[&str]) -> Vec<(String, usize)> {
    let files = crate::clients_closed_tests::workspace();
    let counted = files.iter().filter_map(|(path, source)| {
        let tested = path.ends_with("tests.rs") || path.contains("_tests/");
        if tested || !path.ends_with(".rs") {
            return None;
        }
        let tokens = tokens(source);
        let (inactive, _) = crate::sim::chaos_guard_tests::test_only(source, &tokens);
        let active = |at: &usize| !inactive.iter().any(|range| range.contains(at));
        let starts = (0..tokens.len()).filter(|at| tokens[*at..].starts_with(sequence));
        let count = starts.filter(active).count();
        (count > 0).then(|| (path.clone(), count))
    });
    counted.collect()
}

#[test]
fn a_planned_rerun_is_written_behind_a_serving_tenure_s_planned_withdrawal_alone() {
    let rows = |rows: &[(&str, usize)]| -> Vec<(String, usize)> {
        let owned = |(path, count): &(&str, usize)| ((*path).to_owned(), *count);
        rows.iter().map(owned).collect()
    };
    assert_eq!(
        named_outside_tests(&["Rerun", "::", "Planned"]),
        rows(&[
            ("crates/kestrike-aws/src/bin/kestrike-owner/run/exits.rs", 1),
            ("crates/kestrike/src/host/duties_roll.rs", 2),
            ("crates/kestrike/src/host/serve.rs", 1),
        ])
    );
    assert_eq!(
        named_outside_tests(&["Cause", "::", "Planned"]),
        rows(&[
            ("crates/kestrike/src/failover/report.rs", 1),
            ("crates/kestrike/src/failover/serving.rs", 1),
            ("crates/kestrike/src/host/duties_roll.rs", 2),
            ("crates/kestrike/src/host/serve.rs", 1),
            ("crates/kestrike/src/net/owner.rs", 1),
        ])
    );
    assert_eq!(
        named_outside_tests(&["Withdraw", "(", "Cause", "::", "Planned", ")"]),
        rows(&[("crates/kestrike/src/host/duties_roll.rs", 1)])
    );
}
