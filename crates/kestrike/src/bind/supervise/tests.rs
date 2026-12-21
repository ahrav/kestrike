//! The shell's cases, over stub children: each child is `sh` under one script, which marks itself as the
//! volume's holder, prints what its act says, writes the frames its act names to its status pipe and ends
//! as its act says. A case that starts a child runs in a
//! fresh process of the test executable (`exact_child`), on whose one test thread the shell runs, so the
//! parent-death request of a child is tied to that thread and no other case's descriptors or locks stand in
//! the process.
//!
//! The holder mark is the lock the children show one at a time by: a child reads the process ID the mark
//! holds and, where the process table still shows that process, running or ended and unreaped, writes that it
//! stands beside it; then it writes its own ID as the mark.
//!
//! A case lays the frames of each start out as files, encoded by the link's codec with the incarnation the
//! core gave that start, and the stub writes a file to the status pipe in one write. It does so through
//! `bash`, whose redirection takes a descriptor number of any length. A case that tells a hand-over from the
//! status's first publication holds the cell, as its other side would, while the shell takes the child's
//! frames, so the cell refuses each of those publications and takes the hand-over alone.

use std::cell::{Cell, RefCell};
use std::ffi::OsString;
use std::fs::{self, DirBuilder};
use std::os::fd::RawFd;
use std::os::unix::fs::DirBuilderExt;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use super::super::descriptor;
use super::super::fixture::temp_base;
use super::record::Record;
use super::shell::{LEFT, PLANT, Plant};
use super::{
    Exited, Failed, OPEN_NAME, POLICY, Program, RECORD_NAME, Stopped, Supervision, Waited, newest,
    supervise, word,
};
use crate::exact_child;
use crate::failover::records::VolumeId;
use crate::failover::report::tests::bare;
use crate::failover::report::{Ended, Phase, RecordedRole, VolumeEntry, Withdrawal};
use crate::failover::serving;
use crate::host::agent::RESTART_GRACE_US;
use crate::host::link::{Incarnation, STATUS_LEN, Status, StatusCell, encode_status};
use crate::host::supervise::{Policy, Terms};
use crate::net::ownership::Shard;
use crate::oracle::guard_tests::tokens;

/// Bounds each case's fresh process from its spawn.
const CHILD_DEADLINE: Duration = Duration::from_secs(60);
/// How long a case waits for a state its children reach.
const REACHED: Duration = Duration::from_secs(30);
/// The first backoff of the cases' policy, 10 ms.
const BACKOFF_US: u64 = 10_000;

/// The stub child: `sh -c STUB stub <directory> <incarnation> <label> <act> <status descriptor>`.
const STUB: &str = r#"
dir=$1 n=$2 label=$3 act=$4 fd=$5
held=
[ -r "$dir/holder" ] && read -r held < "$dir/holder"
[ -n "$held" ] && [ -e "/proc/$held" ] && echo "$n beside $held" >> "$dir/beside"
echo $$ > "$dir/holder"
echo "$n $label $$" >> "$dir/starts"
serve() { trap "$1" TERM; while :; do sleep 0.01; done; }
frame() { bash -c 'cat "$1" >&"$2"' frame "$dir/frame-$n-$1" "$fd"; }
await() { while [ ! -e "$dir/$1" ]; do sleep 0.01; done; }
case $act in
  serve) echo "open volume=vol-0a incarnation=$n opened-cold tenure=1.1"; serve 'exit 0' ;;
  linger) serve 'sleep 1; exit 0' ;;
  lines)
    echo "open volume=vol-0a incarnation=$n opened-warm tenure=1.1"
    echo "registrant volume=vol-0a key=7"
    echo "open volume=vol-0a incarnation=$n opened-cold tenure=2.1"
    serve 'exit 0' ;;
  exit-*) exit "${act#exit-}" ;;
  final-*) frame starting; frame serving; frame final; await go; exit "${act#final-}" ;;
  announce) await announce; frame starting; serve 'exit 0' ;;
  stale) frame starting; frame stale; frame short; frame serving; serve 'exit 0' ;;
  tenure) frame starting; frame serving; await go; frame progress; serve 'exit 0' ;;
  parked) echo "retirement volume=vol-0a request=flip target=3.7.2"; serve 'exit 0' ;;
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

    /// The record's lines, and none for a record that does not stand yet: a script can run ahead of the
    /// shell's first act, which makes the record.
    fn record(&self) -> Vec<String> {
        let record = match fs::read_to_string(self.state.join(RECORD_NAME)) {
            Ok(record) => record,
            Err(absent) if absent.kind() == std::io::ErrorKind::NotFound => String::new(),
            Err(error) => panic!("read the record: {error}"),
        };
        assert!(
            record.is_empty() || record.ends_with('\n'),
            "the record ends in a whole line"
        );
        record.lines().map(str::to_owned).collect()
    }

    /// Makes the file `name`, which a stub child waits for.
    fn make(&self, name: &str) {
        fs::write(self.dir.join(name), b"").unwrap();
    }

    /// Waits for a line of the record that begins with `kind` and ends with `tail`.
    fn recorded(&self, kind: &str, tail: &str) -> String {
        let found = |line: &String| line.starts_with(kind) && line.ends_with(tail);
        until(tail, || self.record().into_iter().find(found))
    }

    /// The record's lines as a case states them whole: each line's kind, the place among the stage's starts
    /// of the start it names, and its own fields; a start's own fields are left out.
    fn told(&self) -> Vec<String> {
        let starts = self.starts();
        let told = |line: &String| {
            let incarnation: u64 = field(line, "incarnation=").parse().unwrap();
            let named = |began: &Began| began.incarnation == incarnation;
            let nth = starts.iter().position(named).map_or(0, |at| at + 1);
            let mut words = line.split(' ');
            let kind = words.next().unwrap_or_default();
            let own: Vec<&str> = words.skip(3).collect();
            match kind {
                "start" => format!("start {nth}"),
                _ => format!("{kind} {nth} {}", own.join(" ")),
            }
        };
        self.record().iter().map(told).collect()
    }
}

impl Drop for Stage {
    fn drop(&mut self) {
        if !std::thread::panicking() {
            fs::remove_dir_all(&self.dir).unwrap();
        }
    }
}

/// The value of `field` in a line of the record, to the next space.
fn field<'l>(line: &'l str, field: &str) -> &'l str {
    let (_, behind) = line
        .split_once(field)
        .unwrap_or_else(|| panic!("{field} in {line:?}"));
    behind.split(' ').next().unwrap_or_default()
}

/// Waits for `reached` to return a value, up to [`REACHED`].
pub(super) fn until<T>(what: &str, mut reached: impl FnMut() -> Option<T>) -> T {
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

/// The cases' table of exit codes: 0 a stop, 3 a rerun, 4 a hold, 5 a deposed end, 6 a fault, 9 the volume's
/// last end, as a fault, 1 the label the start carried, and no label for any other code.
fn exited(code: i32, carried: Option<Ended>) -> Exited {
    let label = match code {
        0 => Some(Ended::Stopped),
        1 => carried,
        3 => Some(Ended::Rerun),
        4 => Some(Ended::Held),
        5 => Some(Ended::Deposed),
        6 | 9 => Some(Ended::Fault),
        _ => None,
    };
    Exited {
        label,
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

/// A status of the run of `incarnation` in `phase` that carries the label `ended`, with nothing observed.
fn status(incarnation: Incarnation, phase: Phase, ended: Option<Ended>) -> Status {
    let volume = VolumeId::new("vol-0a").unwrap();
    Status {
        ended,
        ..Status::idle(Shard::new(1).unwrap(), volume, (1, incarnation), phase)
    }
}

/// The frames a case lays out for one start, each under the name the stub's act writes it by.
type Laid<'l> = &'l dyn Fn(Incarnation, Option<Ended>) -> Vec<(&'static str, Status)>;

/// Runs one supervision over `stage` on the calling thread, each start's child taking the next act of `acts`
/// and the last act again behind them, while `script` runs on a second thread and the supervision stops at
/// the script's end. Returns how the supervision ended and what the shell printed.
fn supervised(
    stage: &Stage,
    acts: &[&str],
    script: impl FnOnce(&Stage) + Send,
) -> (Result<Stopped, Failed>, String) {
    staged(
        stage,
        acts,
        &StatusCell::default(),
        &|_, _| Vec::new(),
        script,
    )
}

/// [`supervised`] with `cell` as the volume's cell and with the frames `laid` gives for each start laid out
/// in the stage's directory ahead of that start.
fn staged(
    stage: &Stage,
    acts: &[&str],
    cell: &StatusCell,
    laid: Laid<'_>,
    script: impl FnOnce(&Stage) + Send,
) -> (Result<Stopped, Failed>, String) {
    let stop = AtomicBool::new(false);
    let mut err = Vec::new();
    let started = Cell::new(0);
    let words = |incarnation: Incarnation, ended: Option<Ended>, status: RawFd| {
        let act = acts[started.get().min(acts.len() - 1)];
        started.set(started.get() + 1);
        for (name, laid) in laid(incarnation, ended) {
            let mut frame = [0; STATUS_LEN];
            assert_eq!(encode_status(&laid, &mut frame), Ok(STATUS_LEN));
            let file = |name: &str| {
                stage
                    .dir
                    .join(format!("frame-{}-{name}", incarnation.get()))
            };
            fs::write(file(name), frame).unwrap();
            // A frame cut one byte short, which the shell refuses.
            fs::write(file("short"), &frame[..STATUS_LEN - 1]).unwrap();
        }
        let (incarnation, status) = (incarnation.get().to_string(), status.to_string());
        let dir = stage.dir.as_os_str().to_owned();
        let words = ["-c", STUB, "stub"].map(OsString::from).into_iter();
        let own = [incarnation.as_str(), word(ended), act, status.as_str()].map(OsString::from);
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
            cell,
            stop: &stop,
            err: &mut err,
        })
    });
    (ended, String::from_utf8(err).unwrap())
}

/// Kills the process `pid` with `SIGKILL`, through a process descriptor of the case's own.
fn kill(pid: u32) {
    let process = kept_threads::descriptor::of_process(pid).unwrap();
    descriptor::signal(&process, libc::SIGKILL).unwrap();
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

/// The judge of a stop: the process table shows no child the stage started.
fn no_child_stands(stage: &Stage) -> Result<(), String> {
    let stands = |began: &Began| Path::new(&format!("/proc/{}", began.pid)).exists();
    match stage.starts().iter().find(|began| stands(began)) {
        None => Ok(()),
        Some(began) => Err(format!(
            "a stop leaves no child: the child {} still stands",
            began.pid
        )),
    }
}

/// The history of a kill: the first child serves, the script kills it with `SIGKILL` and waits for the
/// second start, and the supervision stops.
fn killed(stage: &Stage) -> (Result<Stopped, Failed>, String) {
    supervised(stage, &["serve"], |stage| {
        let first = until("the first start", || stage.starts().first().cloned());
        kill(first.pid);
        until("the second start", || stage.starts().get(1).cloned());
    })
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
/// holder mark shows one child at a time. The stop then ends the second child, whose exit names its label.
#[test]
fn a_killed_child_s_end_is_read_as_signal_9_and_one_child_starts_with_the_next_incarnation() {
    exact_child::run(
        "bind::supervise::tests::a_killed_child_s_end_is_read_as_signal_9_and_one_child_starts_with_the_next_incarnation",
        CHILD_DEADLINE,
        || {
            let stage = Stage::new("supervise-kill");
            let (ended, said) = killed(&stage);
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
            assert_eq!(one_at_a_time(&stage), Ok(()));
            assert_eq!(no_child_stands(&stage), Ok(()));
            // The reader takes the same record for its newest start and end.
            let reading = newest(&stage.state).unwrap();
            let started = reading
                .start
                .map(|start| (start.incarnation.get(), start.pid));
            assert_eq!(started, Some((second.incarnation, second.pid)));
            let ended = (reading.end).map(|end| (end.incarnation.get(), end.waited, end.label));
            let stop = (second.incarnation, Waited::Exit(0), Some(Ended::Stopped));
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
/// while the killed one still stands in the process table, and the judge of one child at a time refuses the
/// run.
#[test]
fn control_a_shell_that_starts_ahead_of_the_wait_fails_one_child_at_a_time() {
    exact_child::run(
        "bind::supervise::tests::control_a_shell_that_starts_ahead_of_the_wait_fails_one_child_at_a_time",
        CHILD_DEADLINE,
        || {
            let stage = Stage::new("supervise-unreaped");
            PLANT.set(Some(Plant::StartsUnreaped));
            let (ended, _) = killed(&stage);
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

/// An exit code names the label the caller's table gives it, the next start carries that label, and behind
/// the exit the table reads as the volume's last end the shell starts no child and says which exit ended it.
#[test]
fn an_exit_code_names_its_label_and_the_volume_s_last_end_starts_no_child() {
    exact_child::run(
        "bind::supervise::tests::an_exit_code_names_its_label_and_the_volume_s_last_end_starts_no_child",
        CHILD_DEADLINE,
        || {
            let stage = Stage::new("supervise-last");
            let (ended, said) = supervised(&stage, &["exit-4", "exit-9"], |stage| {
                // The supervision ends by itself; the script waits for the record's last line.
                until("the last end", || {
                    (stage.record().iter())
                        .find(|line| line.ends_with(" exit=9 label=fault"))
                        .cloned()
                });
                std::thread::sleep(Duration::from_millis(20 * BACKOFF_US / 1000));
            });
            assert!(matches!(ended, Ok(Stopped::Last(9))), "{ended:?}");
            assert_eq!(said, "");
            let starts = stage.starts();
            let labels: Vec<&str> = starts.iter().map(|began| began.label.as_str()).collect();
            assert_eq!(labels, ["none", "held"], "{starts:?}");
            let record = stage.record();
            let ends: Vec<&String> = (record.iter())
                .filter(|line| line.starts_with("end "))
                .collect();
            let [held, last] = &ends[..] else {
                panic!("two ends: {record:#?}");
            };
            assert!(held.ends_with(" exit=4 label=held"), "{held}");
            assert!(last.ends_with(" exit=9 label=fault"), "{last}");
            assert_eq!(no_child_stands(&stage), Ok(()));
        },
    );
}

/// A start that makes no child is answered with that start's end under the label the start carried: the
/// first child ends held, the program is gone at each later start, and every later start still carries the
/// hold's label, with a greater incarnation each time and a line of the shell for each start that made no
/// child.
#[test]
fn a_start_that_makes_no_child_is_answered_under_the_label_it_carried() {
    exact_child::run(
        "bind::supervise::tests::a_start_that_makes_no_child_is_answered_under_the_label_it_carried",
        CHILD_DEADLINE,
        || {
            let stage = Stage::new("supervise-unstarted");
            let program = stage.dir.join("sh");
            std::os::unix::fs::symlink("/bin/sh", &program).unwrap();
            let stop = AtomicBool::new(false);
            let asked = RefCell::new(Vec::new());
            let words = |incarnation: Incarnation, ended: Option<Ended>, status: RawFd| {
                let mut asked = asked.borrow_mut();
                asked.push((incarnation.get(), ended));
                match asked.len() {
                    1 => {}
                    2 => fs::remove_file(&program).unwrap(),
                    3 => {}
                    _ => stop.store(true, Ordering::Release),
                }
                let dir = stage.dir.as_os_str().to_owned();
                let words = ["-c", STUB, "stub"].map(OsString::from).into_iter();
                let (incarnation, status) = (incarnation.get().to_string(), status.to_string());
                let own = [incarnation.as_str(), word(ended), "exit-4", status.as_str()];
                words.chain([dir]).chain(own.map(OsString::from)).collect()
            };
            let mut err = Vec::new();
            let ended = supervise(Supervision {
                state: &stage.state,
                volume: VolumeId::new("vol-0a").unwrap(),
                program: Program {
                    path: &program,
                    words: &words,
                    exited: &exited,
                },
                policy: policy(),
                cell: &StatusCell::default(),
                stop: &stop,
                err: &mut err,
            });
            assert!(matches!(ended, Ok(Stopped::Requested)), "{ended:?}");
            let asked = asked.into_inner();
            let labels: Vec<Option<Ended>> = asked.iter().map(|(_, ended)| *ended).collect();
            let held = Some(Ended::Held);
            assert_eq!(labels, [None, held, held, held]);
            assert!(
                asked.is_sorted_by(|(earlier, _), (later, _)| earlier < later),
                "{asked:?}"
            );
            let said = String::from_utf8(err).unwrap();
            let lines: Vec<&str> = said.lines().collect();
            assert_eq!(lines.len(), 3, "{said}");
            for (line, (incarnation, _)) in lines.iter().zip(&asked[1..]) {
                let opening = format!(
                    "kestrike-owner: supervise: incarnation {incarnation} did not start, and no child stands: "
                );
                assert!(line.starts_with(&opening), "{line}");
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

/// The open file holds the newest open line the child printed, whole, and a line of another tag neither
/// counts as an open line nor is dropped: it goes into the record as the child wrote it.
#[test]
fn the_open_file_holds_the_newest_open_line_and_a_line_of_another_tag_goes_into_the_record() {
    exact_child::run(
        "bind::supervise::tests::the_open_file_holds_the_newest_open_line_and_a_line_of_another_tag_goes_into_the_record",
        CHILD_DEADLINE,
        || {
            let stage = Stage::new("supervise-lines");
            let open = stage.state.join(OPEN_NAME);
            let (ended, said) = supervised(&stage, &["lines"], |stage| {
                until("the second open line", || {
                    let opened = fs::read_to_string(&open).unwrap_or_default();
                    opened.ends_with(" opened-cold tenure=2.1\n").then_some(())
                });
                until("the other line", || {
                    (stage.record().iter())
                        .find(|line| line.starts_with("line "))
                        .cloned()
                });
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
            let staged: Vec<_> = fs::read_dir(&stage.state).unwrap().collect();
            assert_eq!(
                staged.len(),
                2,
                "the record and the open file alone: {staged:?}"
            );
        },
    );
}

/// A second supervisor of one state directory is refused at the lock of the supervisor's record, ahead of
/// its first child: it asks for no command line.
#[test]
fn a_second_supervisor_of_one_state_directory_is_refused_ahead_of_its_first_child() {
    let stage = Stage::new("supervise-second");
    let volume = VolumeId::new("vol-0a").unwrap();
    let first = Record::open(&stage.state, volume).unwrap();
    let stop = AtomicBool::new(false);
    let mut err = Vec::new();
    let cell = StatusCell::default();
    let ended = supervise(Supervision {
        state: &stage.state,
        volume,
        program: Program {
            path: Path::new("/bin/sh"),
            words: &|_, _, _| panic!("a refused supervisor starts no child"),
            exited: &exited,
        },
        policy: policy(),
        cell: &cell,
        stop: &stop,
        err: &mut err,
    });
    assert!(matches!(ended, Err(Failed::Supervised)), "{ended:?}");
    assert_eq!(err, b"");
    assert_eq!(cell.take(), None);
    drop(first);
    assert_eq!(stage.record(), Vec::<String>::new());
}

/// The frames of a start that reaches a tenure: its `Starting` status and its `Serving` status, each with
/// the label the start carried.
fn tenure(incarnation: Incarnation, ended: Option<Ended>) -> Vec<(&'static str, Status)> {
    vec![
        ("starting", status(incarnation, Phase::Starting, ended)),
        ("serving", status(incarnation, Phase::Serving, ended)),
    ]
}

/// The incarnation a start of the stage was given.
fn run_of(began: &Began) -> Incarnation {
    Incarnation::new(began.incarnation).unwrap()
}

/// A child that exits leaves its last status with its end, and the shell hands that status over to the
/// volume's cell ahead of the next start: the cell is held while the shell takes the child's frames, so it
/// refuses each first publication, and behind the end it reads the child's last status, unchanged. The
/// record holds the child's first status and each change of its phase, the withdrawal label of a status
/// that withdrew on a deposing status among them, and the next child starts a backoff behind the end with
/// the end's label.
#[test]
fn a_normal_end_hands_the_child_s_last_status_over_and_the_next_child_starts_behind_it() {
    exact_child::run(
        "bind::supervise::tests::a_normal_end_hands_the_child_s_last_status_over_and_the_next_child_starts_behind_it",
        CHILD_DEADLINE,
        || {
            let stage = Stage::new("supervise-normal-end");
            let cell = StatusCell::default();
            let withdrawn = |incarnation: Incarnation| {
                let entry = VolumeEntry {
                    serving: Some(serving::State::Withdrawn),
                    withdrawal: Some(Withdrawal::Conflict),
                    ..bare("vol-0a", RecordedRole::Owner)
                };
                Status {
                    entry: Some(entry),
                    ..status(incarnation, Phase::Withdrawn, None)
                }
            };
            let laid = |incarnation: Incarnation, ended: Option<Ended>| {
                let mut frames = tenure(incarnation, ended);
                frames.push(("final", withdrawn(incarnation)));
                frames
            };
            let (ended, said) = staged(&stage, &["final-5", "serve"], &cell, &laid, |stage| {
                let held = cell.hold();
                stage.recorded("status ", " phase=Withdrawn withdrawal=Conflict");
                drop(held);
                stage.make("go");
                until("the second start", || stage.starts().get(1).cloned());
            });
            assert!(matches!(ended, Ok(Stopped::Requested)), "{ended:?}");
            assert_eq!(said, "");
            let starts = stage.starts();
            let [first, second] = &starts[..] else {
                panic!("two starts: {starts:?}");
            };
            assert_eq!(
                (first.label.as_str(), second.label.as_str()),
                ("none", "deposed")
            );
            // The second child wrote no frame: the cell holds the hand-over.
            assert_eq!(cell.take(), Some(withdrawn(run_of(first))));
            let told = [
                "start 1",
                "status 1 phase=Starting",
                "status 1 phase=Serving",
                "status 1 phase=Withdrawn withdrawal=Conflict",
                "end 1 exit=5 label=deposed",
                "start 2",
                "end 2 exit=0 label=stopped",
            ];
            assert_eq!(stage.told(), told);
            let record = stage.record();
            let at_us = |line: &str| field(line, "at_us=").parse::<u64>().unwrap();
            assert!(
                second.incarnation >= at_us(&record[4]) + BACKOFF_US,
                "{record:#?}"
            );
            let reading = newest(&stage.state).unwrap();
            assert_eq!(reading.withdrawal, Some(Withdrawal::Conflict));
            assert_eq!((reading.phase, reading.served), (None, false));
        },
    );
}

/// The history of an end behind a held final status: the first child publishes a held status as its last
/// and exits with `code`; the cell is held while the shell takes that child's frames, and is read once the
/// second child has started and again once that child, which waits for the case, has published its first
/// status. Returns the first child's held status, the two statuses the cell read, the label the second start
/// carried with the status that start laid out as its first, and the record as a case states it.
fn held_final(tag: &str, code: u8) -> ([Status; 3], (String, Status), Vec<String>) {
    let stage = Stage::new(tag);
    let cell = StatusCell::default();
    let held = |incarnation: Incarnation| status(incarnation, Phase::Held, Some(Ended::Held));
    let laid = |incarnation: Incarnation, ended: Option<Ended>| {
        let mut frames = tenure(incarnation, ended);
        frames.push(("final", held(incarnation)));
        frames
    };
    let read = std::sync::OnceLock::new();
    let act = format!("final-{code}");
    let (ended, said) = staged(&stage, &[&act, "announce"], &cell, &laid, |stage| {
        let other_side = cell.hold();
        stage.recorded("status ", " phase=Held");
        drop(other_side);
        stage.make("go");
        let second = until("the second start", || stage.starts().get(1).cloned());
        // The second child waits for the case, so the cell holds what the end left in it.
        let handed = until("the hand-over", || cell.take());
        stage.make("announce");
        let own = format!("status volume=vol-0a incarnation={} ", second.incarnation);
        stage.recorded(&own, " phase=Starting");
        let successor = until("the successor's first status", || cell.take());
        read.set((handed, successor)).unwrap();
    });
    assert!(matches!(ended, Ok(Stopped::Requested)), "{ended:?}");
    assert_eq!(said, "");
    let starts = stage.starts();
    let [first, second] = &starts[..] else {
        panic!("two starts: {starts:?}");
    };
    let (handed, successor) = read.into_inner().unwrap();
    let label = exited(i32::from(code), None).label;
    let announced = status(run_of(second), Phase::Starting, label);
    (
        [held(run_of(first)), handed, successor],
        (second.label.clone(), announced),
        stage.told(),
    )
}

/// The lines of the record that [`held_final`] leaves behind an exit with `code` under `label`.
fn held_final_told(code: u8, label: &str) -> Vec<String> {
    let end = format!("end 1 exit={code} label={label}");
    let told = [
        "start 1",
        "status 1 phase=Starting",
        "status 1 phase=Serving",
        "status 1 phase=Held",
        &end,
        "start 2",
        "status 2 phase=Starting",
        "end 2 exit=0 label=stopped",
    ];
    told.map(str::to_owned).to_vec()
}

/// A held end hands the child's held status over as every exit by code does, and the label of the end is the
/// one the successor's statuses carry: behind the end the cell reads the held status, and the successor's
/// first status, which replaces it, carries `held`.
#[test]
fn a_held_end_hands_the_held_status_over_and_the_successor_s_statuses_carry_its_label() {
    exact_child::run(
        "bind::supervise::tests::a_held_end_hands_the_held_status_over_and_the_successor_s_statuses_carry_its_label",
        CHILD_DEADLINE,
        || {
            let ([held, handed, successor], (label, announced), told) =
                held_final("supervise-held-end", 4);
            assert_eq!(handed, held);
            assert_eq!(label, "held");
            assert_eq!(successor, announced);
            assert_eq!(successor.ended, Some(Ended::Held));
            assert_eq!(told, held_final_told(4, "held"));
        },
    );
}

/// Behind an end whose exit label names a fault while the child's last status states a held owner, the cell
/// reads the held status, as the child left it, until the successor's first status replaces it, and that
/// status carries the end's label, `fault`: the shell hands the final status over unchanged and compares it
/// with no label.
#[test]
fn behind_a_fault_s_end_the_cell_reads_the_held_final_status_until_the_successor_s_first_status() {
    exact_child::run(
        "bind::supervise::tests::behind_a_fault_s_end_the_cell_reads_the_held_final_status_until_the_successor_s_first_status",
        CHILD_DEADLINE,
        || {
            let ([held, handed, successor], (label, announced), told) =
                held_final("supervise-fault-held", 6);
            assert_eq!(handed, held);
            assert_eq!(
                (handed.phase, handed.ended),
                (Phase::Held, Some(Ended::Held))
            );
            assert_eq!(label, "fault");
            assert_eq!(successor, announced);
            assert_eq!(successor.ended, Some(Ended::Fault));
            assert_eq!(told, held_final_told(6, "fault"));
        },
    );
}

/// A frame of an incarnation other than the running child's is dropped, and so is a frame the reader refuses:
/// neither reaches the cell, the record or the core, the shell says what it dropped, and the frames around
/// them count as they stand.
#[test]
fn a_frame_of_another_incarnation_and_a_refused_frame_are_dropped_and_the_frames_around_them_count()
{
    exact_child::run(
        "bind::supervise::tests::a_frame_of_another_incarnation_and_a_refused_frame_are_dropped_and_the_frames_around_them_count",
        CHILD_DEADLINE,
        || {
            let stage = Stage::new("supervise-stale");
            let cell = StatusCell::default();
            let other = |incarnation: Incarnation| Incarnation::new(incarnation.get() + 1).unwrap();
            let laid = |incarnation: Incarnation, ended: Option<Ended>| {
                let mut frames = tenure(incarnation, ended);
                frames.push(("stale", status(other(incarnation), Phase::Parked, None)));
                frames
            };
            let (ended, said) = staged(&stage, &["stale"], &cell, &laid, |stage| {
                stage.recorded("status ", " phase=Serving");
            });
            assert!(matches!(ended, Ok(Stopped::Requested)), "{ended:?}");
            let running = run_of(&stage.starts()[0]);
            let dropped = format!(
                "kestrike-owner: supervise: a status of incarnation {} is dropped: the child runs as \
                 incarnation {running}\n\
                 kestrike-owner: supervise: a frame of incarnation {running}'s status pipe is refused and \
                 dropped: Length\n",
                other(running).get(),
                running = running.get()
            );
            assert_eq!(said, dropped);
            assert_eq!(cell.take(), Some(status(running, Phase::Serving, None)));
            let told = [
                "start 1",
                "status 1 phase=Starting",
                "status 1 phase=Serving",
                "end 1 exit=0 label=stopped",
            ];
            assert_eq!(stage.told(), told);
        },
    );
}

/// A child that a signal ends behind its last frame leaves no status with its end: no hand-over opens, and
/// the cell keeps the status it held. The cell is held while the shell takes the child's frames and then
/// takes a status of the case's own, which a hand-over of the child's last frame would replace.
#[test]
fn a_child_a_signal_ends_behind_its_last_frame_opens_no_hand_over_and_the_cell_keeps_its_status() {
    exact_child::run(
        "bind::supervise::tests::a_child_a_signal_ends_behind_its_last_frame_opens_no_hand_over_and_the_cell_keeps_its_status",
        CHILD_DEADLINE,
        || {
            let stage = Stage::new("supervise-signal-frame");
            let cell = StatusCell::default();
            let laid = |incarnation: Incarnation, ended: Option<Ended>| {
                let mut frames = tenure(incarnation, ended);
                frames.push(("final", status(incarnation, Phase::Closing, ended)));
                frames
            };
            let kept = status(Incarnation::new(1).unwrap(), Phase::Standby, None);
            let (ended, said) = staged(&stage, &["final-0", "serve"], &cell, &laid, |stage| {
                let other_side = cell.hold();
                stage.recorded("status ", " phase=Closing");
                drop(other_side);
                until("the cell's own status", || cell.publish(kept).then_some(()));
                kill(stage.starts()[0].pid);
                until("the second start", || stage.starts().get(1).cloned());
            });
            assert!(matches!(ended, Ok(Stopped::Requested)), "{ended:?}");
            assert_eq!(said, "");
            assert_eq!(cell.take(), Some(kept));
            let told = [
                "start 1",
                "status 1 phase=Starting",
                "status 1 phase=Serving",
                "status 1 phase=Closing",
                "end 1 signal=9 label=none",
                "start 2",
                "end 2 exit=0 label=stopped",
            ];
            assert_eq!(stage.told(), told);
            assert_eq!(stage.starts()[1].label, "none");
        },
    );
}

/// While a supervisor's child serves, a second supervisor of the same state directory is refused ahead of
/// its first child and of any status: its cell stays empty and it prints nothing, no second child starts,
/// and the serving child's later status, with its progress, reaches the first supervisor's cell.
#[test]
fn a_second_supervisor_is_refused_while_the_first_one_s_child_serves_and_that_child_s_progress_reaches_the_cell()
 {
    exact_child::run(
        "bind::supervise::tests::a_second_supervisor_is_refused_while_the_first_one_s_child_serves_and_that_child_s_progress_reaches_the_cell",
        CHILD_DEADLINE,
        || {
            let stage = Stage::new("supervise-second-serving");
            let cell = StatusCell::default();
            let progressed = |incarnation: Incarnation| Status {
                io: 5,
                completions: 9,
                ..status(incarnation, Phase::Serving, None)
            };
            let laid = |incarnation: Incarnation, ended: Option<Ended>| {
                let mut frames = tenure(incarnation, ended);
                frames.push(("progress", progressed(incarnation)));
                frames
            };
            let (ended, said) = staged(&stage, &["tenure"], &cell, &laid, |stage| {
                stage.recorded("status ", " phase=Serving");
                let (later, stop, mut err) =
                    (StatusCell::default(), AtomicBool::new(false), Vec::new());
                let refused = supervise(Supervision {
                    state: &stage.state,
                    volume: VolumeId::new("vol-0a").unwrap(),
                    program: Program {
                        path: Path::new("/bin/sh"),
                        words: &|_, _, _| panic!("a refused supervisor starts no child"),
                        exited: &exited,
                    },
                    policy: policy(),
                    cell: &later,
                    stop: &stop,
                    err: &mut err,
                });
                assert!(matches!(refused, Err(Failed::Supervised)), "{refused:?}");
                assert_eq!((later.take(), err), (None, Vec::new()));
                stage.make("go");
                let running = run_of(&stage.starts()[0]);
                let reached = || cell.take().filter(|status| *status == progressed(running));
                until("the serving child's progress", reached);
            });
            assert!(matches!(ended, Ok(Stopped::Requested)), "{ended:?}");
            assert_eq!(said, "");
            assert_eq!(stage.starts().len(), 1);
            let told = [
                "start 1",
                "status 1 phase=Starting",
                "status 1 phase=Serving",
                "end 1 exit=0 label=stopped",
            ];
            assert_eq!(stage.told(), told);
        },
    );
}

/// A line of another tag that a child printed is read from the record while that child still runs, with no
/// lock and with the fields of its record line, and it is not returned behind a later start: the reader
/// returns the kept lines of the newest start alone.
#[test]
fn a_kept_line_is_read_while_its_child_still_runs_and_is_not_returned_behind_a_later_start() {
    exact_child::run(
        "bind::supervise::tests::a_kept_line_is_read_while_its_child_still_runs_and_is_not_returned_behind_a_later_start",
        CHILD_DEADLINE,
        || {
            let stage = Stage::new("supervise-kept-line");
            let (ended, said) = supervised(&stage, &["parked", "serve"], |stage| {
                let text = " text=retirement volume=vol-0a request=flip target=3.7.2";
                let line = stage.recorded("line ", text);
                let first = stage.starts()[0].clone();
                assert!(Path::new(&format!("/proc/{}", first.pid)).exists());
                let start = stage.recorded("start ", "");
                let printed = format!(
                    "start volume=vol-0a incarnation={incarnation} at_us={} pid={} phase=none\n\
                     no end\n\
                     line volume=vol-0a incarnation={incarnation} at_us={}{text}\n",
                    field(&start, "at_us="),
                    first.pid,
                    field(&line, "at_us="),
                    incarnation = first.incarnation,
                );
                assert_eq!(newest(&stage.state).unwrap().to_string(), printed);
                kill(first.pid);
                let second = until("the second start", || stage.starts().get(1).cloned());
                let later = until("the second start's line", || {
                    let reading = newest(&stage.state).unwrap();
                    let restarted = |start: &super::Started| start.pid == second.pid;
                    reading
                        .start
                        .as_ref()
                        .is_some_and(restarted)
                        .then_some(reading)
                });
                assert!(later.lines.is_empty(), "{later:?}");
                let ended = later.end.map(|end| (end.incarnation.get(), end.waited));
                assert_eq!(ended, Some((first.incarnation, Waited::Signal(9))));
            });
            assert!(matches!(ended, Ok(Stopped::Requested)), "{ended:?}");
            assert_eq!(said, "");
        },
    );
}

/// The words of the shell's sources that would signal a process otherwise than through its descriptor, or
/// with `SIGKILL`: a call of `kill`, the tool runner's signal by process ID, a wait by process ID.
fn signals_by_id(source: &str) -> Vec<&str> {
    let by_id = ["kill", "kill_by_pid", "SIGKILL", "P_PID"];
    let mut found = tokens(source);
    found.retain(|token| by_id.contains(token));
    found
}

/// Outside its cases the shell names no signal by process ID, no wait by process ID and no `SIGKILL`: its
/// five sources hold none of those words outside comments, and the one signal they name is `SIGTERM`. A
/// planted source that kills by process ID is told.
#[test]
fn the_shell_s_sources_signal_by_no_process_id_and_name_no_sigkill() {
    let sources = [
        include_str!("child.rs"),
        include_str!("frames.rs"),
        include_str!("reader.rs"),
        include_str!("record.rs"),
        include_str!("shell.rs"),
    ];
    for source in sources {
        assert_eq!(signals_by_id(source), Vec::<&str>::new());
    }
    let named: Vec<&str> = (sources.iter())
        .flat_map(|source| tokens(source))
        .filter(|token| token.starts_with("SIG"))
        .collect();
    assert_eq!(
        named,
        ["SIGTERM", "SIGTERM"],
        "the hook's request and the forward"
    );
    let planted = "fn stop(pid: i32) { unsafe { libc::kill(pid, libc::SIGKILL) }; }";
    assert_eq!(signals_by_id(planted), ["kill", "SIGKILL"]);
}
