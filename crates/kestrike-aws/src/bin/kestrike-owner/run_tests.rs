//! The cases of the word `run`: its usage and status table, its command line, the refusals that end it with
//! status 2 ahead of the owner lock, the bind of its thread to the owner's CPU, the rule of the boot's mark
//! around the dataplane's start, what keeps the process behind that start, the lab configuration's object
//! size, the end of an incarnation by its exit, by a store cycle's end and by a standby's wait, the two
//! callers of the composition's park, the run's end behind its handoffs, and its handoffs in a child process
//! whose standard output is a pipe nobody reads or a regular file at its size limit.
//!
//! A run behind its plan binds its thread and installs the process's one stop guard. So each run of a case
//! has a thread of its own, and the runs of this module go one at a time ([`ran_in`]). The cases need a
//! thread that is permitted two CPUs: a thread of one has no recovery CPU, and its run ends there.
//!
//! No case runs the body of the dataplane, and none passes the assignment's admission: the host of a case
//! shows no instance as the binder stamps one, and this target's test build links the kernel crate without
//! its doubles. So the gates' construction, the store client's open, the bring-up and the incarnation's call
//! are held by no case of this module.

use std::cell::Cell;
use std::ffi::OsString;
use std::io::{self, Write};
use std::os::fd::{AsFd, AsRawFd, BorrowedFd, OwnedFd};
use std::os::unix::fs::OpenOptionsExt;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::{Duration, Instant};

use kept_threads::child::{self, ExactChild};
use kestrike::bind::{Host, Metadata, OwnerLock};
use kestrike::failover::report::Ended as Label;
use kestrike::failover::retire::Target;
use kestrike::host::config::Config;
use kestrike::host::cycle::CycleEnd;
use kestrike::host::lab::LabStop;
use kestrike::host::link::Incarnation;
use kestrike::host::recover::Role;
use kestrike::host::{Exit, Rerun};
use kestrike::native::{Cause, Ended, Held, ReleaseReport, ReleaseStage, StartError};
use kestrike::net::ownership::ShardGeneration;
use kestrike::storage::CpuSet;

use super::exits::{ENDS, End, LABELS, usage, word};
use super::hold::in_reach;
use super::lines::Lines;
use super::start::{Custody, Start, Words, closed, finished, guarded};
use super::tenure::{Outcome, Parking, park};
use crate::lab_tests::{lab_host, locking, snapshot, spawning};

/// The usage text, whole.
const USAGE: &str = concat!(
    "usage: kestrike-owner run --config FILE --incarnation N --ended LABEL\n",
    "  N      the incarnation the starter assigns this run, a whole number above zero\n",
    "  LABEL  the label of the volume's last end: none, stopped, rerun, held, deposed, retire, refused, ",
    "retired, fault\n",
    "exit status:\n",
    "  0  a stop request ended the incarnation\n",
    "  1  the start ended short behind an accepted configuration, ahead of every open\n",
    "  2  the command line, the configuration, the key file or a value the start is planned from is ",
    "refused\n",
    "  3  the incarnation ended, or left its park, for a cause the next one resolves from the records\n",
    "  4  the sequence holds at the shard record's last known tenure\n",
    "  5  a later tenure of the shard exists\n",
    "  6  the incarnation ended on a fault\n",
    "  7  the records name this host standby or in no role; this build runs no standby's wait, and no ",
    "recovery ran\n",
    "  8  a line of the incarnation was not written whole; the last line on standard error names the end\n",
    "  9  a store request ended unknown or failed as unavailable; the next start follows a reset\n",
    "  10  a mark of the boot stands in the state directory: a process took its device in this boot and ",
    "no stop of it was proven, or the mark cannot be told stale; reboot the host before the next start\n",
    "  behind a start or a stop that leaves a device unproven the process does not end: it keeps its ",
    "custody and waits to be contained",
);

/// The usage text and the statuses are one table: the text is exact, the statuses are 0 to 10 in the table's
/// order with each end listed once under its own status, and the labels' words are `none` and the eight
/// labels of the closed set, each read back as its word.
#[test]
fn the_usage_text_and_the_statuses_are_one_table() {
    assert_eq!(usage(), USAGE);
    let statuses: Vec<u8> = ENDS.iter().map(|(_, status, _)| *status).collect();
    assert_eq!(statuses, (0..=10).collect::<Vec<u8>>());
    let named = [
        End::Stopped,
        End::Failed,
        End::Refused,
        End::Waits,
        End::Cycle,
        End::Marked,
    ];
    assert_eq!(
        named.map(End::status),
        [0, 1, 2, 7, 9, 10],
        "a stop, a start that ended short, a refusal, a waiting role, a cycle's end and a mark of the boot"
    );
    for (at, (end, status, _)) in ENDS.iter().enumerate() {
        assert_eq!(end.status(), *status);
        let again = ENDS.iter().skip(at + 1).any(|(other, ..)| other == end);
        assert!(!again, "{end:?} stands once");
    }
    let words: Vec<&str> = LABELS.iter().map(|(word, _)| *word).collect();
    assert_eq!(
        words,
        [
            "none", "stopped", "rerun", "held", "deposed", "retire", "refused", "retired", "fault"
        ]
    );
    for (named, label) in LABELS {
        assert_eq!(word(label), named);
    }
    let labels: Vec<Label> = LABELS.iter().filter_map(|(_, label)| *label).collect();
    assert_eq!(labels.len(), 8, "the closed set of labels");
}

fn words(words: &[&str]) -> Vec<OsString> {
    words.iter().map(OsString::from).collect()
}

/// The one form reads into its three values, for each label's word; every other command line reads as none:
/// a word missing or added, the words in another order, an incarnation of zero, beyond its type or no number,
/// and a label outside the closed set.
#[test]
fn the_one_command_line_reads_into_its_words_and_every_other_reads_as_none() {
    for (named, label) in LABELS {
        let line = words(&[
            "--config",
            "/etc/owner.conf",
            "--incarnation",
            "7",
            "--ended",
            named,
        ]);
        let read = Words::read(&line).expect("the one form");
        assert_eq!(read.config, PathBuf::from("/etc/owner.conf"));
        assert_eq!(Some(read.incarnation), Incarnation::new(7));
        assert_eq!(read.ended, label);
    }
    let refused: [&[&str]; 9] = [
        &[],
        &["--config", "/etc/owner.conf", "--incarnation", "7"],
        &[
            "--config",
            "/etc/owner.conf",
            "--incarnation",
            "7",
            "--ended",
            "none",
            "more",
        ],
        &[
            "--incarnation",
            "7",
            "--config",
            "/etc/owner.conf",
            "--ended",
            "none",
        ],
        &[
            "--config",
            "/etc/owner.conf",
            "--incarnation",
            "0",
            "--ended",
            "none",
        ],
        &[
            "--config",
            "/etc/owner.conf",
            "--incarnation",
            "18446744073709551616",
            "--ended",
            "none",
        ],
        &[
            "--config",
            "/etc/owner.conf",
            "--incarnation",
            "seven",
            "--ended",
            "none",
        ],
        &[
            "--config",
            "/etc/owner.conf",
            "--incarnation",
            "7",
            "--ended",
            "Stopped",
        ],
        &[
            "--config",
            "/etc/owner.conf",
            "--incarnation",
            "7",
            "--ended",
            "parked",
        ],
    ];
    for line in refused {
        assert_eq!(Words::read(&words(line)), None, "{line:?}");
    }
}

/// The boot the cases' host reads as its own.
const BOOT: &str = "0a1b2c3d-4e5f-4a6b-8c7d-9e0f1a2b3c4d";
/// Another boot's id.
const EARLIER: &str = "f0e1d2c3-b4a5-4968-8776-5a4b3c2d1e0f";
/// The mark's name in a state directory.
const MARK: &str = "cell-unstopped";

/// Held across each run of this module: a run installs the process's one stop guard.
static RUNS: Mutex<()> = Mutex::new(());

/// A sink that keeps what it is written, and the count of CPUs the thread of its last write was permitted.
#[derive(Clone, Default)]
struct Kept {
    bytes: Arc<Mutex<Vec<u8>>>,
    cpus: Arc<Mutex<Option<usize>>>,
}

impl Kept {
    fn text(&self) -> String {
        let bytes = self.bytes.lock().unwrap_or_else(PoisonError::into_inner);
        String::from_utf8(bytes.clone()).expect("the lines are text")
    }

    fn writer_cpus(&self) -> Option<usize> {
        *self.cpus.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

impl Write for Kept {
    fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
        let permitted = CpuSet::current().map(|set| set.len()).ok();
        *self.cpus.lock().unwrap_or_else(PoisonError::into_inner) = permitted;
        let mut kept = self.bytes.lock().unwrap_or_else(PoisonError::into_inner);
        kept.extend_from_slice(bytes);
        Ok(bytes.len())
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

/// A metadata service that answers no read: no run of a case reaches one.
struct Unread;

impl Metadata for Unread {
    fn get(&self, _: &str) -> io::Result<String> {
        Err(io::ErrorKind::NotFound.into())
    }
}

/// What one run left: its status, the lines of its standard error (those written ahead of the handoffs, then
/// those the handoff's drain thread wrote), the lines of its standard output, the CPUs its thread was
/// permitted ahead of the run and behind it, and the CPUs the thread that wrote its last line was permitted.
struct Ran {
    status: u8,
    err: String,
    out: String,
    cpus: [CpuSet; 2],
    writer_cpus: Option<usize>,
}

/// One run of `line` on a thread of its own, on a host whose boot reads as `boot`.
fn ran_in(line: &[&str], boot: Option<&str>) -> Ran {
    let _one = RUNS.lock().unwrap_or_else(PoisonError::into_inner);
    let run = || {
        let before = CpuSet::current().expect("the thread's affinity mask");
        let (host, mut direct) = (Host::system(), Vec::new());
        let (out, err) = (Kept::default(), Kept::default());
        let identity = || boot.map(|boot| ("i-0123456789abcdef0".to_owned(), boot.to_owned()));
        let handoffs = || Lines::over(out.clone(), err.clone());
        let start = Start {
            host: &host,
            identity: &identity,
            metadata: &Unread,
            err: &mut direct,
            lines: &handoffs,
        };
        let status = start.run(&words(line));
        let behind = CpuSet::current().expect("the thread's affinity mask");
        let direct = String::from_utf8(direct).expect("the lines are text");
        Ran {
            status,
            err: format!("{direct}{}", err.text()),
            out: out.text(),
            cpus: [before, behind],
            writer_cpus: err.writer_cpus(),
        }
    };
    std::thread::scope(|scope| scope.spawn(run).join().expect("the run's thread"))
}

/// The status and the lines of standard error of one run of `line` in the boot [`BOOT`].
fn ran(line: &[&str]) -> (u8, String) {
    let ran = ran_in(line, Some(BOOT));
    assert_eq!(
        ran.out, "",
        "a run that opens nothing writes no open's line"
    );
    (ran.status, ran.err)
}

/// The command line that runs the configuration at `config` as incarnation `incarnation` behind the last end
/// `ended`.
fn line<'l>(config: &'l Path, incarnation: &'l str, ended: &'l str) -> [&'l str; 6] {
    let config = config.to_str().expect("the configuration's path is text");
    [
        "--config",
        config,
        "--incarnation",
        incarnation,
        "--ended",
        ended,
    ]
}

/// Writes `text` as the private file `path`, in place of a file that stands there.
fn private(path: &Path, text: &str) {
    match std::fs::remove_file(path) {
        Err(error) if error.kind() != io::ErrorKind::NotFound => panic!("{path:?}: {error}"),
        _ => {}
    }
    let mut file = std::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(0o600)
        .open(path)
        .expect("the case's file");
    file.write_all(text.as_bytes()).expect("the file's text");
}

/// A command line of another form than the one ends with status 2 and the usage text alone.
#[test]
fn a_command_line_of_another_form_ends_with_the_usage_and_status_2() {
    let (status, lines) = ran(&["--config", "/etc/owner.conf"]);
    assert_eq!((status, lines), (2, format!("kestrike-owner: {USAGE}\n")));
}

/// The lab host of one case with a key file for both of its configuration's clients: its files' directory,
/// its state directory and its configuration.
fn keyed_host(row: &str) -> (PathBuf, PathBuf, PathBuf) {
    let (files, state, config) = lab_host(row, None);
    let keys = format!("11={}\n12={}\n", "1a".repeat(32), "2b".repeat(32));
    private(&files.join("principals.1"), &keys);
    (files, state, config)
}

/// The configuration at `config` with `from` replaced by `to`, as the private file `name` beside it.
fn changed(config: &Path, name: &str, from: &str, to: &str) -> PathBuf {
    let text = std::fs::read_to_string(config).expect("the configuration's text");
    assert!(text.contains(from), "{from:?} stands in the configuration");
    let path = config.with_file_name(name);
    private(&path, &text.replace(from, to));
    path
}

fn removed(dirs: [PathBuf; 2]) {
    for dir in dirs {
        std::fs::remove_dir_all(dir).expect("the directory's removal");
    }
}

/// The line a run of these cases ends with behind its plan and the mark's rule: the state directory of a case
/// holds no host key, so the assignment's read ends the start ahead of the gates, the store and the dataplane.
const UNSTARTED: &str = "kestrike-owner: run: the assignment: ";

/// REFUSE-BEFORE-ACCESS: a configuration that does not load, a key file that does not load, a key file that
/// holds a key for one of the configuration's two clients alone, and a configuration whose port the wire's
/// constructor refuses each end the run with status 2 and one line, the refusal. The case holds the state
/// directory's owner lock throughout: behind accepted values a run ends at that lock with status 1, so each
/// status 2 above was given ahead of the lock, and no entry of the two directories changes. A run that takes
/// the lock ahead of its plan fails it at the refused port.
#[test]
fn a_refused_configuration_key_file_or_port_ends_with_status_2_ahead_of_the_owner_lock() {
    let _locks = locking();
    let (files, state, config) = lab_host("run-front", None);
    let held = OwnerLock::acquire(&state).expect("the case holds the owner lock");
    let absent = files.join("absent.conf");
    let unloaded = "kestrike-owner: run: the configuration is refused: File(Open)\n";
    assert_eq!(ran(&line(&absent, "1", "none")), (2, unloaded.to_owned()));
    let unkeyed = "kestrike-owner: run: the key file is refused: File(Open)\n";
    assert_eq!(ran(&line(&config, "1", "none")), (2, unkeyed.to_owned()));
    let keys = files.join("principals.1");
    private(&keys, &format!("11={}\n", "1a".repeat(32)));
    let unpaired =
        "kestrike-owner: run: the key file is refused: Ring(Missing { principal: 12 })\n";
    assert_eq!(ran(&line(&config, "1", "none")), (2, unpaired.to_owned()));
    private(
        &keys,
        &format!("11={}\n12={}\n", "1a".repeat(32), "2b".repeat(32)),
    );
    // The owner's source ports run from its base port, and none lies past 65535.
    let unwired = changed(&config, "unwired.conf", "port=4000\n", "port=65535\n");
    let before = snapshot([&files, &state]);
    let (status, lines) = ran(&line(&unwired, "1", "none"));
    let refused = "kestrike-owner: run: the configuration is refused: the values of port, client are refused: ";
    assert!(
        status == 2 && lines.starts_with(refused),
        "{status}: {lines}"
    );
    let locked = "kestrike-owner: run: refused: the state directory's lock is held\n";
    assert_eq!(ran(&line(&config, "7", "rerun")), (1, locked.to_owned()));
    assert_eq!(snapshot([&files, &state]), before);
    drop(held);
    removed([files, state]);
}

/// ONE-CPU: a run behind its plan leaves its thread permitted one CPU, one of those it was permitted ahead
/// of the run, and a run that a refusal ends ahead of its plan leaves its thread's CPUs as they were. The
/// handoff's drain thread, which wrote the bound run's last line, is permitted every CPU the run's thread was
/// permitted ahead of the run: the handoffs are made ahead of the bind. The bound run goes on to the
/// assignment's read, which ends it with status 1, and no entry of the two directories changes. A start that
/// binds no thread, and one that makes its handoffs behind the bind, each fail it.
#[test]
fn a_run_behind_its_plan_binds_its_thread_to_one_cpu_it_was_permitted() {
    let _locks = locking();
    let (files, state, config) = keyed_host("run-cpu");
    drop(OwnerLock::acquire(&state).expect("the lock's entry is made"));
    let before = snapshot([&files, &state]);
    let absent = files.join("absent.conf");
    let refused = ran_in(&line(&absent, "1", "none"), Some(BOOT));
    let cpus = |set: &CpuSet| set.cpus().collect::<Vec<usize>>();
    let [ahead, behind] = refused.cpus;
    assert_eq!((refused.status, cpus(&behind)), (2, cpus(&ahead)));
    assert!(ahead.len() >= 2, "the cases need a thread of two CPUs");
    let bound = ran_in(&line(&config, "1", "none"), Some(BOOT));
    assert!(
        bound.status == 1 && bound.err.starts_with(UNSTARTED),
        "{}: {}",
        bound.status,
        bound.err
    );
    let [ahead, behind] = bound.cpus;
    assert_eq!(behind.len(), 1, "{:?}", cpus(&behind));
    assert!(cpus(&behind).iter().all(|&cpu| ahead.contains(cpu)));
    assert_eq!(bound.writer_cpus, Some(ahead.len()), "the drain thread");
    assert_eq!(snapshot([&files, &state]), before);
    removed([files, state]);
}

/// MARK-BEFORE-MEMORY through a whole run. A mark of the running boot ends the run with status 10 and the
/// admission's line: the mark stands, no other entry changes, and the owner lock is free behind the run. So
/// does every mark where the host's boot does not read. A mark of another boot is removed, and the run goes
/// on to its next step under the mark. On a host its configuration lists as one that may run without an
/// IOMMU, a run whose boot does not read ends with status 1 ahead of that step, since it can lay no mark,
/// where the same run on an unlisted host goes on; and behind a start that ended ahead of its dataplane the
/// listed run leaves no mark. A run that reads no mark, or one that starts a listed host with no boot id,
/// fails it.
#[test]
fn a_run_reads_the_mark_of_the_boot_under_the_owner_lock_ahead_of_the_bring_up() {
    let _locks = locking();
    let (files, state, config) = keyed_host("run-mark");
    drop(OwnerLock::acquire(&state).expect("the lock's entry is made"));
    let mark = state.join(MARK);
    let run = |config: &Path, boot| {
        let ran = ran_in(&line(config, "3", "stopped"), boot);
        (ran.status, ran.err)
    };

    std::fs::write(&mark, BOOT).expect("a mark of the running boot");
    let before = snapshot([&files, &state]);
    let current = "kestrike-owner: run: cell-unstopped holds this boot's id: a process took this state \
                   directory's device in this boot and no stop of it was proven; reboot the host before the \
                   next start\n";
    assert_eq!(run(&config, Some(BOOT)), (10, current.to_owned()));
    let unread = "kestrike-owner: run: cell-unstopped stands and the host's boot id cannot be read; reboot \
                  the host before the next start\n";
    assert_eq!(run(&config, None), (10, unread.to_owned()));
    assert_eq!(snapshot([&files, &state]), before);
    drop(OwnerLock::acquire(&state).expect("the lock is free behind a refused run"));

    std::fs::write(&mark, EARLIER).expect("a mark of another boot");
    let (status, lines) = run(&config, Some(BOOT));
    assert!(
        status == 1 && lines.starts_with(UNSTARTED),
        "{status}: {lines}"
    );
    assert!(!mark.exists(), "the stale mark is removed");

    let listed = changed(&config, "listed.conf", "no_iommu=0\n", "no_iommu=1\n");
    let unlaid = "kestrike-owner: run: the host's boot id cannot be read, so no mark of the boot is laid, \
                  and this host may run without an IOMMU\n";
    assert_eq!(run(&listed, None), (1, unlaid.to_owned()));
    let (status, lines) = run(&config, None);
    assert!(
        status == 1 && lines.starts_with(UNSTARTED),
        "{status}: {lines}"
    );
    let (status, lines) = run(&listed, Some(BOOT));
    assert!(
        status == 1 && lines.starts_with(UNSTARTED),
        "{status}: {lines}"
    );
    assert!(
        !mark.exists(),
        "a start that acquired nothing leaves no mark"
    );
    removed([files, state]);
}

/// MARK-BEFORE-MEMORY around the bring-up, which each row gives as a closure that reads the mark at its call.
/// On an unlisted host no mark stands at the bring-up or behind it. On a listed host the mark holds the
/// running boot's id at the bring-up; it is gone behind a release, and it stands behind a kept custody. The
/// boot's next start is then refused as marked with the bring-up not called, on a listed host and on an
/// unlisted one, and the next boot's start removes the mark and reaches its bring-up. A listed start whose
/// boot does not read ends ahead of the bring-up. A rule that lays the mark behind the bring-up, that lifts
/// it behind a kept custody, or that calls the bring-up of a marked boot fails it.
#[test]
fn the_mark_stands_from_ahead_of_a_listed_bring_up_until_a_release_and_refuses_the_boot_s_next_start()
 {
    let _locks = locking();
    let (files, state, _) = lab_host("run-guarded", None);
    let mut lock = OwnerLock::acquire(&state).expect("the case's owner lock");
    let mark = state.join(MARK);
    let read = || std::fs::read_to_string(&mark).ok();
    // What the bring-up read at the mark's name where it was called, and what stands there behind the rule.
    let mut ruled = |boot: Option<&str>, listed: bool, kept: bool| {
        let mut at_bring_up = None;
        let up = |_: &mut OwnerLock| {
            at_bring_up = Some(read());
            match kept {
                true => Custody::Kept("a device in reach".to_owned()),
                false => Custody::Released(7),
            }
        };
        let ended = match guarded(&mut lock, boot, listed, up) {
            Ok((Custody::Released(seven), None)) => format!("released {seven}"),
            Ok((Custody::Kept(why), None)) => format!("kept: {why}"),
            Ok((_, Some(unlifted))) => format!("unlifted: {unlifted}"),
            Err((end, line)) => format!("{end:?}: {line}"),
        };
        (ended, at_bring_up, read())
    };
    let (released, kept) = (
        "released 7".to_owned(),
        "kept: a device in reach".to_owned(),
    );
    let marked = Some(BOOT.to_owned());

    assert_eq!(
        ruled(Some(BOOT), false, false),
        (released.clone(), Some(None), None)
    );
    assert_eq!(
        ruled(Some(BOOT), false, true),
        (kept.clone(), Some(None), None)
    );
    assert_eq!(
        ruled(Some(BOOT), true, false),
        (released.clone(), Some(marked.clone()), None)
    );
    let unread = "Failed: the host's boot id cannot be read, so no mark of the boot is laid, and this host \
                  may run without an IOMMU";
    assert_eq!(ruled(None, true, false), (unread.to_owned(), None, None));
    assert_eq!(
        ruled(Some(BOOT), true, true),
        (kept, Some(marked.clone()), marked.clone())
    );
    let current = "Marked: cell-unstopped holds this boot's id: a process took this state directory's \
                   device in this boot and no stop of it was proven; reboot the host before the next start";
    for listed in [true, false] {
        let refused = (current.to_owned(), None, marked.clone());
        assert_eq!(ruled(Some(BOOT), listed, false), refused, "listed {listed}");
    }
    assert_eq!(
        ruled(Some(EARLIER), true, false),
        (released, Some(Some(EARLIER.to_owned())), None),
        "the next boot"
    );
    drop(lock);
    removed([files, state]);
}

/// KEPT-IN-REACH, by the stage a start was refused at and by what its release shows. A start refused at its
/// claim, or as a second start or for an unreadable core, reached no device. A start refused at its attach,
/// behind the environment's probe, with a release that stopped no port, left one in reach, though the
/// release ran to its end. A start whose release ran through the port's stop left none, whether its body ran
/// or a stage behind the port's attach refused. A held release leaves a device in reach where it is held at
/// the caller's stop, at the port's stop or at the registration's undo, and none where it is held behind the
/// undo. A rule that reads a release that ran to its end as proof, or a held release as none, fails it.
#[test]
fn a_start_leaves_a_device_in_reach_unless_it_ended_ahead_of_the_environment_or_its_stops_are_proven()
 {
    use ReleaseStage::{
        ArenaRelease, CallerDetach, CallerStop, EnvironmentFinish, HeaderPool, PayloadPool,
        PortBack, PortClose, PortStop, ReceivePool, Undo, ViewDrop,
    };
    type Start = Ended<(), String>;
    let whole = |stages: &[ReleaseStage]| {
        Ok(ReleaseReport {
            stages: stages.to_vec(),
        })
    };
    let held = |stage, cause, ran: &[ReleaseStage]| {
        Err(Held {
            stage,
            cause,
            ran: ran.to_vec(),
        })
    };
    let refused = |refused: StartError<String>, release| Start {
        body: Err(refused),
        release,
    };
    let ran = |release| Start {
        body: Ok(()),
        release,
    };
    let words = || "refused".to_owned();
    // A release in the order the one release path runs its stages, for a start with a controller and a port.
    let down = [
        PortBack,
        CallerStop,
        PortStop,
        ReceivePool,
        HeaderPool,
        PayloadPool,
        Undo,
        PortClose,
        CallerDetach,
        EnvironmentFinish,
        ViewDrop,
        ArenaRelease,
    ];
    // Behind a refused attach: the controller's stop and detach with no port, and the registration's undo.
    let portless = [
        CallerStop,
        Undo,
        CallerDetach,
        EnvironmentFinish,
        ArenaRelease,
    ];
    let rows: [(&str, Start, bool); 10] = [
        (
            "the claim",
            refused(StartError::CallerClaim(words()), whole(&[])),
            false,
        ),
        (
            "a second start",
            refused(StartError::Second, whole(&[])),
            false,
        ),
        ("the core", refused(StartError::Core, whole(&[])), false),
        (
            "the attach",
            refused(StartError::CallerAttach(words()), whole(&portless)),
            true,
        ),
        (
            "the check",
            refused(StartError::CallerCheck(words()), whole(&down)),
            false,
        ),
        ("a body that ran", ran(whole(&down)), false),
        (
            "held at the caller's stop",
            ran(held(CallerStop, Cause::Caller(words()), &down[..1])),
            true,
        ),
        (
            "held at the port's stop",
            ran(held(PortStop, Cause::Unproven, &down[..2])),
            true,
        ),
        (
            "held at the undo",
            ran(held(Undo, Cause::Expired, &down[..6])),
            true,
        ),
        (
            "held at the port's close",
            ran(held(PortClose, Cause::Expired, &down[..7])),
            false,
        ),
    ];
    for (what, start, reach) in rows {
        assert_eq!(in_reach(&start), reach, "{what}");
    }
}

/// An extent's payload is 253,952 bytes, 62 units of 4,096, and an object's metadata takes at most 64 of
/// them, so the largest body that rests in one extent holds 253,888 bytes.
const ONE_EXTENT_BODY: u64 = 62 * 4096 - 64;

/// The lab configuration, which a lab host's owner starts from, names a largest object that rests in one
/// extent: the plan builds no sequence arena, and the storage refuses each fill of two extents or more. The
/// expected size is the layout's extent payload less the metadata cap, worked by hand above. A lab
/// configuration whose largest object spans two extents fails it.
#[test]
fn the_lab_configuration_s_largest_object_rests_in_one_extent() {
    let (files, state, config) = lab_host("run-extent", None);
    let loaded = Config::load(&config).expect("the lab configuration loads");
    assert_eq!(ONE_EXTENT_BODY, 253_888);
    assert!(
        loaded.object_bytes <= ONE_EXTENT_BODY,
        "{} bytes",
        loaded.object_bytes
    );
    removed([files, state]);
}

fn target() -> Target {
    Target {
        generation: ShardGeneration::new(3).expect("a generation"),
        owner: kestrike::failover::records::Host::new(11).expect("a host"),
        attempts: 1,
    }
}

/// Each exit ends the run by its label, and an exit that parks by its park's end: a stop, a rerun, or, where
/// no park ran, the rerun of a process that lost its store client.
#[test]
fn an_exit_ends_the_run_by_its_label_and_a_park_by_its_own_end() {
    let rerun = Exit::Rerun(Rerun::Records);
    let ended = [
        (Exit::Stopped, End::Stopped),
        (rerun.clone(), End::Rerun),
        (Exit::Held { recovery: target() }, End::Held),
        (Exit::Deposed, End::Deposed),
        (Exit::Fault("fault".to_owned()), End::Fault),
    ];
    for (exit, end) in ended {
        assert!(!exit.parks());
        assert_eq!(End::of(&exit, None), end, "{exit:?}");
    }
    for parked in [Exit::Retired, Exit::Retire(target())] {
        assert!(parked.parks());
        assert_eq!(End::of(&parked, Some(&Exit::Stopped)), End::Stopped);
        let changed = Exit::Rerun(Rerun::RoleChanged);
        for left in [&changed, &rerun, &Exit::Rerun(Rerun::Unwound)] {
            assert_eq!(End::of(&parked, Some(left)), End::Rerun, "{left:?}");
        }
        assert_eq!(End::of(&parked, None), End::Rerun, "{parked:?}");
    }
}

/// The end of an incarnation and its last line. An exit ends the run by its label, with the park's end and
/// the connect's refused install in the line where one stands. The end of a store cycle takes the status of
/// the cycle, 9, for a request that ended unknown and for one that failed as unavailable, whether a serving
/// turn read it and ended the tenure on the fault it gives or the client's tally named it behind a stop; the
/// same exits with no cycle's end keep their own statuses, 6 and 0. A host the records name standby, and a
/// host in no role, end with the waiting role's status, 7, and the standby's line says that this build runs
/// no standby's wait. An end that gives a cycle's end the status of its exit, so that its starter starts
/// again with no reset, fails it; so does one that ends a standby's wait with the status of a stop.
#[test]
fn an_incarnation_ends_by_its_exit_by_a_store_cycle_s_end_or_as_a_waiting_role() {
    let ended = |exit: Exit, left, cycle, install| Outcome::Ended {
        exit,
        left,
        cycle,
        install,
    };
    let told = |outcome| {
        let (end, line) = closed(outcome);
        (end.status(), line)
    };
    assert_eq!(
        told(ended(Exit::Stopped, None, None, None)),
        (0, "ended stopped: Stopped".to_owned())
    );
    let parked = ended(Exit::Retired, Some(Exit::Stopped), None, None);
    let line = "ended retired: Retired; its park ended Stopped";
    assert_eq!(told(parked), (0, line.to_owned()));
    let uninstalled = ended(Exit::Deposed, None, None, Some("Fenced".to_owned()));
    let line = "ended deposed: Deposed; the connect's install is refused: Fenced";
    assert_eq!(told(uninstalled), (5, line.to_owned()));

    let cycles = [
        (CycleEnd::Unknown, "cycle: a store request ended unknown"),
        (
            CycleEnd::Unavailable,
            "cycle: a store request failed as unavailable",
        ),
    ];
    for (cycle, words) in cycles {
        // The turn that read the end ended the tenure on the fault the end gives.
        let fault = Exit::Fault(words.to_owned());
        assert_eq!(cycle.exit(), fault, "{cycle:?}");
        let line =
            format!("ended fault: Fault(\"{words}\"); {words}: the next start follows a reset");
        assert_eq!(
            told(ended(fault.clone(), None, Some(cycle), None)),
            (9, line)
        );
        assert_eq!(told(ended(fault, None, None, None)).0, 6, "{cycle:?}");
        // The client's tally named the end behind a tenure that a stop ended.
        let line = format!("ended stopped: Stopped; {words}: the next start follows a reset");
        assert_eq!(
            told(ended(Exit::Stopped, None, Some(cycle), None)),
            (9, line)
        );
    }

    let standby = "the records name this host standby; this build runs no standby's wait, and no recovery \
                   ran";
    assert_eq!(told(Outcome::Standby), (7, standby.to_owned()));
    let unnamed = "the records name this host in no role (Unnamed); no recovery ran";
    assert_eq!(told(Outcome::Waits(Role::Unnamed)), (7, unnamed.to_owned()));
}

/// STANDBY-ENDS, the two callers of the composition's park. Ahead of every stop a call is a standby's wait:
/// it sets the stop request, marks the wait, answers that its period passed and sleeps for no time, also at
/// a second call. Behind the composition's stop a call is an exit's park: it sets no stop request, sleeps
/// its bound and no longer than 50 ms, and answers that the period passed once a second of sleep is counted,
/// from which the count starts again. A park that waits out a standby's period, so that the wait reads its
/// role and goes on, and one that ends a parked exit's period with no sleep each fail it.
#[test]
fn a_park_ahead_of_every_stop_ends_a_standby_s_wait_and_one_behind_the_stop_waits_its_period() {
    let (parking, parked) = (Cell::new(Parking::Unstopped), Cell::new(0_u64));
    let stop = AtomicBool::new(false);
    let unslept = |_: Duration| panic!("a standby's wait is ended, not slept");
    for call in 1..=2 {
        assert!(
            park(&parking, &stop, &parked, 500_000, unslept),
            "call {call}"
        );
        assert_eq!(
            (parking.get(), stop.load(Ordering::Acquire), parked.get()),
            (Parking::Standby, true, 0),
            "call {call}"
        );
    }

    let (parking, parked) = (Cell::new(Parking::Stopped), Cell::new(0_u64));
    let stop = AtomicBool::new(false);
    let slept = Cell::new(Vec::new());
    let sleeps = |time: Duration| {
        let mut all = slept.take();
        all.push(time.as_micros());
        slept.set(all);
    };
    // Nineteen calls of 50 ms count 950 ms, and the twentieth ends the period.
    let periods: Vec<bool> = (0..20)
        .map(|_| park(&parking, &stop, &parked, 500_000, sleeps))
        .collect();
    let mut expected = vec![false; 19];
    expected.push(true);
    assert_eq!(periods, expected);
    assert_eq!(slept.take(), vec![50_000; 20]);
    assert_eq!(
        (parking.get(), stop.load(Ordering::Acquire), parked.get()),
        (Parking::Stopped, false, 0)
    );
    // A bound under the slice is slept whole and counted as it is.
    assert!(!park(&parking, &stop, &parked, 7, sleeps));
    assert_eq!((slept.take(), parked.get()), (vec![7], 7));
}

/// A sink that takes each write behind a pause, as a slow reader of the process's stream does.
struct Slow(Kept, Duration);

impl Write for Slow {
    fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
        std::thread::sleep(self.1);
        self.0.write(bytes)
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

/// DRAINED: the end of a run whose handoff took the open's line returns only behind the drain thread's write
/// of it. The line is the one the library offers for a standby's refused open, in one write, and the stream
/// takes each write behind a pause of 300 ms, so an end that returns without the drain leaves the stream
/// empty. Behind the end the stream holds that line and no second line of the open's tag, standard error
/// holds the run's own line, which names the standby, and the status is the waiting role's. An end that
/// forgets its handoffs, or that reads their tallies and returns, fails it.
#[test]
fn a_run_s_end_returns_behind_the_write_of_each_line_its_handoffs_took() {
    let (out, err) = (Kept::default(), Kept::default());
    let slow = Slow(out.clone(), Duration::from_millis(300));
    let lines = Lines::over(slow, err.clone()).expect("the handoffs");
    let open = "open volume=vol-0123456789abcdef0 incarnation=3 refused Exit::Stopped\n";
    let took = (&lines.out).write(open.as_bytes());
    assert_eq!(took.ok(), Some(open.len()), "the handoff takes the line");
    let (end, line) = closed(Outcome::Standby);
    assert_eq!(finished(end, line, lines), 7);
    let written = out.text();
    assert_eq!(written, open);
    let opens = written.lines().filter(|line| line.starts_with("open "));
    assert_eq!(opens.count(), 1, "one line of the open's tag");
    let own = "kestrike-owner: run: the records name this host standby; this build runs no standby's wait, \
               and no recovery ran\n";
    assert_eq!(err.text(), own);
}

/// The report of a child whose handoffs stand and whose standard output took all it can.
const ARMED: &str = "armed";
/// The case whose child's standard output is a pipe nobody reads.
const PIPE_CASE: &str = "run::tests::a_run_whose_standard_output_is_an_unread_pipe_ends_on_its_stop_request_with_its_status";
/// The case whose child's standard output is a regular file at its soft size limit.
const LIMIT_CASE: &str = "run::tests::a_run_whose_standard_output_is_a_file_at_its_size_limit_ends_with_the_unwritten_status";
/// The case whose child answers a lab word with its standard error a regular file at its soft size limit.
const UNPROTECTED_CASE: &str = "run::tests::a_lab_word_answered_under_a_file_size_limit_ends_with_its_status_and_not_on_a_signal";

/// The standard stream `stream` of this process as `target` until the guard drops, which puts the process's
/// own back.
struct Swapped(OwnedFd, i32);

fn swapped(target: BorrowedFd<'_>, stream: BorrowedFd<'_>) -> Swapped {
    let own = stream.try_clone_to_owned();
    let own = own.expect("the standard stream duplicates");
    let stream = stream.as_raw_fd();
    // SAFETY: both descriptors are open, and the case's child is the one process that writes to the stream.
    assert_eq!(unsafe { libc::dup2(target.as_raw_fd(), stream) }, stream);
    Swapped(own, stream)
}

impl Drop for Swapped {
    fn drop(&mut self) {
        // SAFETY: as in `swapped`; the saved descriptor is open until this guard drops.
        assert_eq!(unsafe { libc::dup2(self.0.as_raw_fd(), self.1) }, self.1);
    }
}

/// An open's line of 200 bytes, which a pipe takes whole or not at all.
fn open_line() -> String {
    let cause = "x".repeat(143);
    format!("open volume=vol-0123456789abcdef0 incarnation=1 refused {cause}\n")
}

/// The run's process side in a child whose standard output is a pipe nobody reads, from the handoffs to the
/// status: the two handoffs over the process's streams as they stand, the stop guard, open lines until the
/// full pipe holds the drain thread and every further line is refused, the stop request, and the run's end
/// over the handoffs. The binary's entry sets the write signals ignored ahead of the word; this child sets
/// them as that entry does.
fn piped() {
    let (unread, writer) = io::pipe().expect("a pipe");
    kestrike::native::ignore_write_signals().expect("the signals' dispositions");
    let lines = {
        let _piped = swapped(writer.as_fd(), io::stdout().as_fd());
        Lines::standard().expect("the handoffs")
    };
    drop(writer);
    let stop = LabStop::install().expect("the stop guard");
    let line = open_line();
    assert_eq!(line.len(), 200);
    let mut refusing = None::<Instant>;
    loop {
        let offering = Instant::now();
        match (&lines.out).write(line.as_bytes()) {
            Ok(_) => refusing = None,
            Err(_) if offering - *refusing.get_or_insert(offering) > Duration::from_millis(300) => {
                break;
            }
            Err(_) => std::thread::sleep(Duration::from_millis(1)),
        }
    }
    child::report(ARMED);
    let bound = Instant::now() + Duration::from_secs(30);
    while !stop.flag().load(Ordering::Acquire) {
        assert!(
            Instant::now() < bound,
            "no SIGTERM set the flag in thirty seconds"
        );
        std::thread::sleep(Duration::from_millis(1));
    }
    let ending = Instant::now();
    let status = finished(End::Stopped, "ended stopped: Stopped", lines);
    let within = ending.elapsed().as_secs();
    child::report(&format!("ended {status} within {within}"));
    drop((stop, unread));
}

/// A new regular file that holds one line, with the soft file size limit of this one-case child set to the
/// file's size: a write that would grow it is refused. Returns its path, the file and that size.
fn file_at_its_limit(tag: &str) -> (PathBuf, std::fs::File, u64) {
    let stamp = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |since| since.as_nanos());
    let name = format!("kestrike-owner-{tag}-limit-{}-{stamp}", std::process::id());
    let path = std::env::temp_dir().join(name);
    let mut file = std::fs::OpenOptions::new()
        .append(true)
        .create_new(true)
        .open(&path)
        .expect("the case's file");
    file.write_all(b"the file's first line\n").expect("a line");
    let size = file.metadata().expect("the file's size").len();
    let mut limit = libc::rlimit {
        rlim_cur: 0,
        rlim_max: 0,
    };
    // SAFETY: `limit` is a valid place for the limit the first call reads and the second sets, which lowers
    // the soft limit of this one-case child alone.
    let set = unsafe {
        libc::getrlimit(libc::RLIMIT_FSIZE, &mut limit);
        limit.rlim_cur = size;
        libc::setrlimit(libc::RLIMIT_FSIZE, &limit)
    };
    assert_eq!(set, 0, "the soft file size limit is set");
    (path, file, size)
}

/// The run's process side in a child whose standard output is a regular file at its soft size limit: with
/// the signals ignored the open line's write fails as a write, the handoff counts the line as failed, the
/// process goes on, the file keeps its size, and the end's status says that a line was not written whole.
fn limited() {
    let (path, file, size) = file_at_its_limit("run");
    kestrike::native::ignore_write_signals().expect("the signals' dispositions");
    let lines = {
        let _filed = swapped(file.as_fd(), io::stdout().as_fd());
        Lines::standard().expect("the handoffs")
    };
    (&lines.out)
        .write_all(open_line().as_bytes())
        .expect("the handoff takes the line");
    let status = finished(End::Stopped, "ended stopped: Stopped", lines);
    assert_eq!(file.metadata().expect("the file's size").len(), size);
    child::report(&format!("ended {status}"));
    std::fs::remove_file(&path).expect("the case's file is removed");
}

/// The binary's answer to a lab word in a child that starts with the default action for a write at the file
/// size limit, whatever its parent's was, and whose standard error is a regular file at its soft size limit.
/// `reset` over a command line of another form answers with its usage on standard error and the status of a
/// refused command line. The write of that text meets the limit: behind the answer's first act it fails as
/// a write, the file keeps its size, and the word's status stands.
fn unprotected() {
    // An ignored signal stays ignored across the start of a process, so the child sets the default action.
    // SAFETY: sets one signal's action for this one-case child, which holds no handler of its own.
    let unset = unsafe { libc::signal(libc::SIGXFSZ, libc::SIG_DFL) };
    assert_ne!(unset, libc::SIG_ERR, "the signal's default action is set");
    let (path, file, size) = file_at_its_limit("answer");
    let status = {
        let _filed = swapped(file.as_fd(), io::stderr().as_fd());
        crate::answered(&words(&["reset"]))
    };
    assert_eq!(file.metadata().expect("the file's size").len(), size);
    child::report(&format!("answered {status:?}"));
    std::fs::remove_file(&path).expect("the case's file is removed");
}

/// Starts this case's child, waits for `armed` where the case names that report and sends the child its stop
/// request behind it, and returns the child's reports once it has ended inside its deadline, which runs from
/// the child's start.
fn supervised(id: &str, armed: Option<&str>) -> Vec<String> {
    let (started, deadline) = {
        let _alone = spawning();
        (
            ExactChild::spawn(id, &[]),
            Instant::now() + Duration::from_secs(60),
        )
    };
    let mut child = started.unwrap_or_else(|error| panic!("spawn {id}: {error}"));
    if let Some(armed) = armed {
        let stood = std::iter::from_fn(|| child.next_report(deadline)).any(|said| said == armed);
        let sent = stood.then(|| child.terminate().map_err(|error| error.to_string()));
        assert_eq!(
            sent,
            Some(Ok(())),
            "the child's handoffs stood and took the signal"
        );
    }
    let outcome = child.finish(deadline);
    assert!(
        child::credited(id, &outcome),
        "{id} in a fresh child: {outcome:?}"
    );
    match outcome {
        child::Outcome::Completed { reports } => reports,
        _ => Vec::new(),
    }
}

/// A run whose standard output is a pipe nobody reads still ends on its stop request: no offer of an open
/// line waits for the pipe, the lines it cannot take are refused, the end waits for the stuck drain thread no
/// longer than its bound, and the status is the one for a line that was not written whole ([`piped`]).
#[test]
fn a_run_whose_standard_output_is_an_unread_pipe_ends_on_its_stop_request_with_its_status() {
    if child::is_child(PIPE_CASE) {
        child::report(&child::entered(PIPE_CASE));
        piped();
        return;
    }
    let reports = supervised(PIPE_CASE, Some(ARMED));
    let ended = reports
        .iter()
        .find_map(|said| said.strip_prefix("ended 8 within "));
    let within: u64 = ended
        .and_then(|seconds| seconds.parse().ok())
        .unwrap_or_else(|| panic!("the child ended with the unwritten status: {reports:?}"));
    assert!(
        within < 20,
        "the end waited for its bound alone: {within} s"
    );
}

/// A run whose standard output is a regular file at its soft size limit goes on behind the refused write
/// and ends with the status for a line that was not written whole ([`limited`]).
#[test]
fn a_run_whose_standard_output_is_a_file_at_its_size_limit_ends_with_the_unwritten_status() {
    if child::is_child(LIMIT_CASE) {
        child::report(&child::entered(LIMIT_CASE));
        limited();
        return;
    }
    let reports = supervised(LIMIT_CASE, None);
    assert!(reports.iter().any(|said| said == "ended 8"), "{reports:?}");
}

/// A lab word answered in a process that set no signal's action, with its standard error a regular file at
/// its soft size limit, ends with the word's own status and on no signal: the binary sets the write signals
/// ignored ahead of all three lab words, and not for one of them alone, so the write of `reset`'s usage fails
/// as a write ([`unprotected`]). A child the signal ended reports nothing and fails the case.
#[test]
fn a_lab_word_answered_under_a_file_size_limit_ends_with_its_status_and_not_on_a_signal() {
    if child::is_child(UNPROTECTED_CASE) {
        child::report(&child::entered(UNPROTECTED_CASE));
        unprotected();
        return;
    }
    let reports = supervised(UNPROTECTED_CASE, None);
    assert!(
        reports.iter().any(|said| said == "answered Some(2)"),
        "{reports:?}"
    );
}
