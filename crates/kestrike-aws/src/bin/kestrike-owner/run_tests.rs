//! The cases of the word `run`: its usage and status tables, its command line, the refusals that end it
//! ahead of the owner lock and of the bind, the ends of a start behind its handoffs, its two handoffs in
//! a child process whose standard output is a pipe nobody reads or a regular file at its size limit, and the
//! producer of the link's nominations over an input of the case's own.
//!
//! No case runs the body of the dataplane: a lab gate admits the EBS attach shape alone, and this target's
//! test build links the kernel crate without its doubles.

use std::cell::Cell;
use std::ffi::OsString;
use std::io::{self, Write};
use std::os::fd::{AsFd, AsRawFd, BorrowedFd, OwnedFd};
use std::os::unix::fs::OpenOptionsExt;
use std::path::{Path, PathBuf};
use std::sync::atomic::Ordering;
use std::sync::{Arc, Mutex, PoisonError};
use std::time::{Duration, Instant};

use kept_threads::child;
use kestrike::bind::{Host, Metadata, OwnerLock};
use kestrike::failover::detect::host::Revalidated;
use kestrike::failover::report::Ended as Label;
use kestrike::failover::retire::Target;
use kestrike::host::lab::LabStop;
use kestrike::host::link::{self, Inbound, Incarnation, Link, NOMINATE_LEN, Request};
use kestrike::host::{Exit, Rerun};
use kestrike::native::{Tally, ignore_write_signals};
use kestrike::net::ownership::{Shard, ShardGeneration};

use super::exits::{ENDS, End, LABELS, usage, word};
use super::lines::{Lines, written};
use super::nominations::{JOIN, Nominations, kept};
use super::start::{Start, Words};
use crate::lab_tests::{BOOT, INSTANCE, Reader, ZONE, identity_host, lab_host, locking, spawned};

/// The usage text, whole.
const USAGE: &str = concat!(
    "usage: kestrike-owner run --config FILE --incarnation N --ended LABEL\n",
    "  N      the incarnation the starter assigns this run, a whole number above zero\n",
    "  LABEL  the label of the volume's last end: none, stopped, rerun, held, deposed, retire, refused, ",
    "retired, fault\n",
    "exit status:\n",
    "  0  a stop request ended the incarnation\n",
    "  1  the start ended short behind an accepted configuration, ahead of every open\n",
    "  2  the command line or the configuration is refused\n",
    "  3  the incarnation ended, or left its park, for a cause the next one resolves from the records\n",
    "  4  the sequence holds at the shard record's last known tenure\n",
    "  5  a later tenure of the shard exists\n",
    "  6  the incarnation ended on a fault\n",
    "  7  the records name this host in no role, and no recovery and no wait ran\n",
    "  8  a line of the incarnation was not written whole; the last line on standard error names the end\n",
    "  9  a store request ended unknown or failed as unavailable; the next start follows a reset\n",
    "  behind a stop of a device that stays unproven the process does not end: it keeps its custody and ",
    "waits to be contained",
);

/// The usage text and the statuses are one table: the text is exact, the statuses are 0 to 9 in the table's
/// order with each end listed once, and the labels' words are `none` and the eight labels of the closed set,
/// each read back as its word.
#[test]
fn the_usage_text_and_the_statuses_are_one_table() {
    assert_eq!(usage(), USAGE);
    let statuses: Vec<u8> = ENDS.iter().map(|(_, status, _)| *status).collect();
    assert_eq!(statuses, (0..=9).collect::<Vec<u8>>());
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

/// A sink that keeps what it is given, for a case to read behind the run's end.
#[derive(Clone, Default)]
struct Kept(Arc<Mutex<Vec<u8>>>);

impl Kept {
    fn text(&self) -> String {
        let bytes = self.0.lock().unwrap_or_else(PoisonError::into_inner);
        String::from_utf8(bytes.clone()).expect("the lines are text")
    }
}

impl Write for Kept {
    fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
        let mut kept = self.0.lock().unwrap_or_else(PoisonError::into_inner);
        kept.extend_from_slice(bytes);
        Ok(bytes.len())
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

/// One process has one stop guard at a time, so the cases whose run reaches its guard run one at a time.
static STOPS: Mutex<()> = Mutex::new(());

/// What one run left: its status, the lines it wrote ahead of its handoffs, the lines its handoffs wrote
/// to standard output and to standard error, and whether it made its handoffs.
struct Ran {
    status: u8,
    direct: String,
    out: String,
    lines: String,
    handed: bool,
}

/// Runs `line` on `host`, whose metadata reads as `metadata`, over sinks that keep what they are given.
fn ran(line: &[&str], host: &Host, metadata: &dyn Metadata) -> Ran {
    let (out, lines) = (Kept::default(), Kept::default());
    let handed = Cell::new(false);
    let make = || {
        handed.set(true);
        Lines::over(out.clone(), lines.clone())
    };
    let mut direct = Vec::new();
    let start = Start {
        host,
        metadata,
        err: &mut direct,
        lines: &make,
    };
    let status = start.run(&words(line));
    Ran {
        status,
        direct: String::from_utf8(direct).expect("text"),
        out: out.text(),
        lines: lines.text(),
        handed: handed.get(),
    }
}

/// The command line that runs the configuration at `config`.
fn line(config: &Path) -> [&str; 6] {
    let config = config.to_str().expect("the configuration's path is text");
    ["--config", config, "--incarnation", "1", "--ended", "none"]
}

/// Writes `text` as the private file `path`.
fn private(path: &Path, text: &str) {
    let mut file = std::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(0o600)
        .open(path)
        .expect("the case's file");
    file.write_all(text.as_bytes()).expect("the file's text");
}

/// Writes the key file the lab host's configuration names: a key for each of its two principals.
fn key_file(files: &Path) {
    let text = format!("11={}\n12={}\n", "1a".repeat(32), "2b".repeat(32));
    private(&files.join("principals.1"), &text);
}

/// A command line of another form than the one ends with status 2 and the usage text alone, ahead of the
/// handoffs.
#[test]
fn a_command_line_of_another_form_ends_with_the_usage_and_status_2() {
    let run = ran(
        &["--config", "/etc/owner.conf"],
        &Host::system(),
        &Reader(None),
    );
    assert_eq!(run.status, 2);
    assert_eq!(run.direct, format!("{USAGE}\n"));
    assert!(!run.handed && run.out.is_empty() && run.lines.is_empty());
}

/// A configuration that does not load, a key file that does not load and a port the wire's constructor
/// refuses each end the run with status 2 and the refusal, ahead of the handoffs, of the owner lock, which
/// the case holds throughout, and so ahead of the store and of the bind; the port's refusal names the keys
/// it was built from. With the lock still held, the admitted configuration ends with status 1 behind the
/// handoffs, which take the one line that says so, and standard output takes none.
#[test]
fn a_refused_configuration_key_file_or_port_ends_with_status_2_ahead_of_the_lock_and_of_the_bind() {
    let (_locks, _stops) = (
        locking(),
        STOPS.lock().unwrap_or_else(PoisonError::into_inner),
    );
    let (files, state, config) = lab_host("run-refused", None);
    let held = OwnerLock::acquire(&state).expect("the case holds the owner lock");
    let host = Host::system();
    let refused = |config: &Path, opens: &str| {
        let run = ran(&line(config), &host, &Reader(None));
        assert_eq!(run.status, 2, "{}", run.direct);
        assert!(run.direct.starts_with(opens), "{}", run.direct);
        assert_eq!(
            run.direct.matches('\n').count(),
            1,
            "one line: {}",
            run.direct
        );
        assert!(!run.handed && run.out.is_empty() && run.lines.is_empty());
        run.direct
    };
    let unloaded = "kestrike-owner: run: the configuration is refused: ";
    refused(&files.join("absent.conf"), unloaded);
    refused(&config, "kestrike-owner: run: the key file is refused: ");
    key_file(&files);
    let text = std::fs::read_to_string(&config).expect("the configuration");
    let ported = files.join("owner-port.conf");
    private(&ported, &text.replace("port=4000\n", "port=65535\n"));
    assert_eq!(
        refused(&ported, unloaded),
        format!("{unloaded}the values of port, client are refused: wire: Ports\n")
    );
    let run = ran(&line(&config), &host, &Reader(None));
    assert_eq!(run.status, 1, "{}{}", run.direct, run.lines);
    let said = "kestrike-owner: run: refused: the state directory's lock is held\n";
    assert_eq!((run.lines.as_str(), run.out.as_str()), (said, ""));
    assert!(run.handed && run.direct.is_empty());
    drop(held);
}

/// A state directory that holds no host key ends the run with status 1 behind the owner lock: the
/// assignment does not verify, so no gate is built, no store is opened and no device is touched, and the
/// run gives the lock back.
#[test]
fn a_state_directory_with_no_host_key_ends_with_status_1_and_gives_the_owner_lock_back() {
    let (_locks, _stops) = (
        locking(),
        STOPS.lock().unwrap_or_else(PoisonError::into_inner),
    );
    let (files, state, config) = lab_host("run-unprovisioned", None);
    key_file(&files);
    let (host, trees) = identity_host(Some((INSTANCE, BOOT)));
    let run = ran(&line(&config), &host, &Reader(Some(ZONE)));
    std::fs::remove_dir_all(trees).expect("the trees' removal");
    assert_eq!(run.status, 1, "{}{}", run.direct, run.lines);
    assert_eq!(run.lines, "kestrike-owner: run: the assignment: HostKey\n");
    assert!(run.out.is_empty() && run.direct.is_empty());
    drop(OwnerLock::acquire(&state).expect("the run gave the owner lock back"));
}

/// The report of a child whose handoffs stand and whose drain thread the pipe holds.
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
/// status: the signals' dispositions, the two handoffs over the process's streams as they stand, the stop
/// guard, open lines until the full pipe holds the drain thread and every further line is refused, the
/// stop request, and the end's status over the handoffs' tallies.
fn piped() {
    let (unread, writer) = io::pipe().expect("a pipe");
    ignore_write_signals().expect("the signals' dispositions");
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
    lines.say("ended stopped: Stopped");
    let (out, err) = lines.finish();
    assert!(out.refused > 0 && out.written < out.taken, "{out:?}");
    assert_eq!(
        err,
        Tally {
            taken: 1,
            refused: 0,
            written: 1,
            failed: 0
        }
    );
    let end = written(End::Stopped, (out, err));
    child::report(&format!(
        "ended {} within {}",
        end.status(),
        ending.elapsed().as_secs()
    ));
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
/// process goes on, and the end's status says that a line was not written whole.
fn limited() {
    let (path, file, size) = file_at_its_limit("run");
    ignore_write_signals().expect("the signals' dispositions");
    let lines = {
        let _filed = swapped(file.as_fd(), io::stdout().as_fd());
        Lines::standard().expect("the handoffs")
    };
    (&lines.out)
        .write_all(open_line().as_bytes())
        .expect("the handoff takes the line");
    let (out, err) = lines.finish();
    assert_eq!(
        out,
        Tally {
            taken: 1,
            refused: 0,
            written: 0,
            failed: 1
        }
    );
    assert_eq!(file.metadata().expect("the file's size").len(), size);
    let end = written(End::Stopped, (out, err));
    child::report(&format!("ended {}", end.status()));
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

/// Starts this case's child, waits for `report` where the case names one and sends the child its stop
/// request behind it, and returns the child's reports once it has ended inside the deadline.
fn supervised(id: &str, armed: Option<&str>) -> Vec<String> {
    let (started, deadline) = spawned(id, Duration::from_secs(60));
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
/// ignored ahead of all three lab words, and not for `run` alone, so the write of `reset`'s usage fails as a
/// write ([`unprotected`]). A child the signal ended reports nothing and fails the case.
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

/// The nomination that expires at `until_us`, and its frame as the link codec encodes it.
fn nomination(until_us: u64) -> (Revalidated, Vec<u8>) {
    let witness = Revalidated {
        shard: Shard::new(7).expect("a shard"),
        target: target(),
        until_us,
    };
    let mut frame = [0_u8; NOMINATE_LEN];
    let encoded = link::encode(&Inbound::Nominate(witness), &mut frame);
    assert_eq!(encoded, Ok(NOMINATE_LEN));
    (witness, frame.to_vec())
}

/// The line a producer over `frames` left as it ended, the nomination `link`'s inbox then holds, and the
/// producer, whose line no second call returns.
fn produced(frames: Vec<u8>) -> (String, Option<Revalidated>, Arc<Link>, Nominations) {
    let link = Arc::new(Link::default());
    let nominations =
        Nominations::over(io::Cursor::new(frames), Arc::clone(&link)).expect("a thread");
    let waiting = Instant::now();
    let line = loop {
        if let Some(line) = nominations.ended() {
            break line;
        }
        assert!(
            waiting.elapsed() < Duration::from_secs(10),
            "the producer never ended"
        );
        std::thread::sleep(Duration::from_millis(1));
    };
    assert_eq!(nominations.ended(), None, "the producer leaves one line");
    let held = link.inbox.nomination();
    (line, held, link, nominations)
}

/// The producer's line for an end `why`.
fn ended_line(why: &str) -> String {
    format!("the nominations' producer ended: {why}; the wait takes no further nomination")
}

/// A whole nomination reaches the link's inbox as the link codec decodes it, and of two the inbox keeps the
/// one that expires last. An end of input, a frame cut short, a frame that does not decode and a frame of
/// another kind each end the producer with one line, and the wait's side is untouched behind each: the
/// inbox holds no message the producer did not read whole ahead of its end, a whole nomination behind a bad
/// frame included, and the link's status cell holds nothing. The producer is joined at the tenure's end.
#[test]
fn a_bad_frame_and_an_end_of_input_each_end_the_producer_with_one_line_and_the_wait_untouched() {
    let (first, early) = nomination(40);
    let (second, late) = nomination(90);
    assert_ne!(first, second);
    let wrong_version = {
        let mut frame = late.clone();
        frame[1] ^= 0xff;
        frame
    };
    let request = {
        // A request frame as long as a nomination's: the header, the byte count and that many bytes.
        let mut frame = vec![0_u8; NOMINATE_LEN];
        let bytes = Inbound::Request(Request::new(&[7; NOMINATE_LEN - 5]).expect("a request"));
        assert_eq!(link::encode(&bytes, &mut frame), Ok(NOMINATE_LEN));
        frame
    };
    let rows: [(&str, Vec<u8>, &str, Option<Revalidated>); 6] = [
        (
            "an end of input at once",
            Vec::new(),
            "the input ended",
            None,
        ),
        (
            "two nominations and the end of input",
            [early.clone(), late.clone()].concat(),
            "the input ended",
            Some(second),
        ),
        (
            "a frame cut short",
            late[..NOMINATE_LEN - 1].to_vec(),
            "the input ended inside a frame",
            None,
        ),
        (
            "a frame of another version, ahead of a whole nomination",
            [wrong_version, late.clone()].concat(),
            "a frame that does not decode (Version)",
            None,
        ),
        (
            "a frame of another kind, ahead of a whole nomination",
            [request, late.clone()].concat(),
            "a frame of another kind than a nomination",
            None,
        ),
        (
            "a nomination, then a frame of no kind",
            [early, vec![0xff; NOMINATE_LEN]].concat(),
            "a frame that does not decode (Version)",
            Some(first),
        ),
    ];
    for (row, frames, why, expected) in rows {
        let (line, held, link, nominations) = produced(frames);
        assert_eq!(line, ended_line(why), "{row}");
        assert_eq!(held, expected, "{row}");
        assert_eq!(
            link.inbox.nomination(),
            None,
            "{row}: the inbox holds nothing more"
        );
        assert!(
            link.status.take().is_none(),
            "{row}: the status cell is untouched"
        );
        assert_eq!(
            nominations.finish(JOIN),
            (None, true),
            "{row}: joined at the tenure's end"
        );
    }
}

/// A producer that is inside a read of its input at the tenure's end cannot be ended from outside: the end
/// waits its bound, joins nothing and leaves the thread on the process's list, undetached, and no line is
/// left since the loop did not end. Once the read returns, here at the end of the input, the loop ends and
/// the list's next join takes the thread.
#[test]
fn a_producer_inside_its_read_at_the_tenure_s_end_is_kept_on_the_process_s_list_and_never_detached()
{
    let (reader, writer) = io::pipe().expect("a pipe");
    let link = Arc::new(Link::default());
    let before = kept();
    let nominations = Nominations::over(reader, Arc::clone(&link)).expect("a thread");
    let ending = Instant::now();
    assert_eq!(nominations.finish(JOIN), (None, false));
    assert!(ending.elapsed() >= JOIN, "the end waited its bound");
    assert_eq!(
        kept(),
        before + 1,
        "the thread is kept while its read stands"
    );
    assert_eq!(
        nominations.finish(JOIN),
        (None, true),
        "a second end finds no thread"
    );
    drop(writer);
    let waiting = Instant::now();
    while kept() > before {
        assert!(
            waiting.elapsed() < Duration::from_secs(10),
            "the kept thread never ended"
        );
        std::thread::sleep(Duration::from_millis(1));
    }
    assert_eq!(link.inbox.nomination(), None);
}
