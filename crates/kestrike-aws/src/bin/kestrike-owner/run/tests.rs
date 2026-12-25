//! The cases of the word `run`: its usage and status table, its command line, the refusals that end it with
//! status 2, its end behind an accepted command line, configuration and key file, with no lock taken and no
//! entry changed, and the binary's answer to a lab word in a child process whose standard error is a regular
//! file at its size limit.

use std::ffi::OsString;
use std::io::{self, Write};
use std::os::fd::{AsFd, AsRawFd, BorrowedFd, OwnedFd};
use std::os::unix::fs::OpenOptionsExt;
use std::path::{Path, PathBuf};
use std::time::Duration;

use kept_threads::child::{self, Launch, Launched};
use kestrike::bind::OwnerLock;
use kestrike::failover::report::Ended as Label;
use kestrike::host::link::Incarnation;

use super::exits::{ENDS, End, LABELS, usage, word};
use super::start::{Words, run};
use crate::lab_tests::{lab_host, locking, snapshot, spawning};

/// The usage text, whole.
const USAGE: &str = concat!(
    "usage: kestrike-owner run --config FILE --incarnation N --ended LABEL\n",
    "  N      the incarnation the starter assigns this run, a whole number above zero\n",
    "  LABEL  the label of the volume's last end: none, stopped, rerun, held, deposed, retire, refused, ",
    "retired, fault, role-changed, takeover\n",
    "exit status:\n",
    "  1  the start ended short behind an accepted configuration, ahead of every open\n",
    "  2  the command line, the configuration or the key file is refused",
);

/// The words of `--ended`, each with the label it names, written out: `none` and the eight labels of the
/// closed set.
const PAIRS: [(&str, Option<Label>); 11] = [
    ("none", None),
    ("stopped", Some(Label::Stopped)),
    ("rerun", Some(Label::Rerun)),
    ("held", Some(Label::Held)),
    ("deposed", Some(Label::Deposed)),
    ("retire", Some(Label::Retire)),
    ("refused", Some(Label::Refused)),
    ("retired", Some(Label::Retired)),
    ("fault", Some(Label::Fault)),
    ("role-changed", Some(Label::RoleChanged)),
    ("takeover", Some(Label::Takeover)),
];

/// The usage text and the statuses are one table: the text is exact, the statuses are 1 and 2 in the table's
/// order with each end listed once under its own status, and the table of the labels' words is the nine pairs
/// this file writes out ([`PAIRS`]), each label read back as its word. A table that pairs a word with another
/// label's value differs from the pairs.
#[test]
fn the_usage_text_and_the_statuses_are_one_table() {
    assert_eq!(usage(), USAGE);
    let statuses: Vec<u8> = ENDS.iter().map(|(_, status, _)| *status).collect();
    assert_eq!(statuses, [1, 2]);
    assert_eq!(
        [End::Failed.status(), End::Refused.status()],
        [1, 2],
        "a start that ended short, and a refusal"
    );
    for (at, (end, status, _)) in ENDS.iter().enumerate() {
        assert_eq!(end.status(), *status);
        let again = ENDS.iter().skip(at + 1).any(|(other, ..)| other == end);
        assert!(!again, "{end:?} stands once");
    }
    assert_eq!(LABELS, PAIRS);
    for (named, label) in PAIRS {
        assert_eq!(word(label), named);
    }
}

fn words(words: &[&str]) -> Vec<OsString> {
    words.iter().map(OsString::from).collect()
}

/// The one form reads into its three values, for each label's word, with the label the written pairs give
/// it, and the incarnation reads through its whole type: the widest, 2^64 - 1, reads as itself. Every other
/// command line reads as none: a word missing or added, the words in another order, an
/// incarnation of zero, beyond its type or no number, a label outside the closed set, and the one form with
/// one of its three flag words in another spelling and every other word as it reads.
#[test]
fn the_one_command_line_reads_into_its_words_and_every_other_reads_as_none() {
    for (named, label) in PAIRS {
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
    let widest = [
        "--config",
        "/etc/owner.conf",
        "--incarnation",
        "18446744073709551615",
        "--ended",
        "none",
    ];
    let read = Words::read(&words(&widest)).expect("the widest incarnation");
    assert_eq!(Some(read.incarnation), Incarnation::new(u64::MAX));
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
    let form = [
        "--config",
        "/etc/owner.conf",
        "--incarnation",
        "7",
        "--ended",
        "none",
    ];
    assert!(Words::read(&words(&form)).is_some(), "the one form");
    for (at, other) in [(0, "--conf"), (2, "--incarnations"), (4, "--end")] {
        let mut line = form;
        line[at] = other;
        assert_eq!(Words::read(&words(&line)), None, "{line:?}");
    }
}

/// The status and the lines of one run of `line`.
fn ran(line: &[&str]) -> (u8, String) {
    let mut lines = Vec::new();
    let status = run(&words(line), &mut lines);
    (
        status,
        String::from_utf8(lines).expect("the lines are text"),
    )
}

/// The status and the lines of one run of `line`, which leaves every entry of `dirs` as it stood.
fn kept(dirs: [&Path; 2], line: &[&str]) -> (u8, String) {
    let before = snapshot(dirs);
    let ended = ran(line);
    assert_eq!(snapshot(dirs), before, "{line:?}");
    ended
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

/// A configuration that does not load and a key file that does not load each end the run with status 2 and
/// one line, the loader's refusal: an absent configuration, an absent key file, and a key file that holds a
/// key for one of the configuration's two clients alone, which the key source refuses for the client without
/// one. Behind a key file that holds both, a second configuration of the same host, whose `put` line grants
/// a principal that is no client of it, is refused by the grant's rule, so a run that hands the key source no
/// grant, or its clients as the grant, fails the case; and the run of the host's own configuration ends with
/// status 1 and the one line that says where the word ends, with the incarnation and the label its command
/// line names. Each run, refused or accepted, leaves every entry of the two directories as it stood. Every
/// run but the last stands with no owner lock held and no lock file in the state directory, so a run that
/// takes the lock, or tries it and drops the refusal, leaves its file and fails the case; the last runs under
/// the lock the case then holds, so a run that took it would end otherwise.
#[test]
fn a_refused_configuration_or_key_file_ends_with_status_2_and_an_accepted_one_ends_the_word_with_status_1()
 {
    let _locks = locking();
    let (files, state, config) = lab_host("run-front", None);
    let dirs = [files.as_path(), state.as_path()];
    let absent = files.join("absent.conf");
    let unloaded = "kestrike-owner: run: the configuration is refused: File(Open)\n";
    let refused = kept(dirs, &line(&absent, "1", "none"));
    assert_eq!(refused, (2, unloaded.to_owned()));
    let unkeyed = "kestrike-owner: run: the key file is refused: File(Open)\n";
    let refused = kept(dirs, &line(&config, "1", "none"));
    assert_eq!(refused, (2, unkeyed.to_owned()));
    let keys = files.join("principals.1");
    private(&keys, &format!("11={}\n", "1a".repeat(32)));
    let unpaired =
        "kestrike-owner: run: the key file is refused: Ring(Missing { principal: 12 })\n";
    let refused = kept(dirs, &line(&config, "1", "none"));
    assert_eq!(refused, (2, unpaired.to_owned()));
    private(
        &keys,
        &format!("11={}\n12={}\n", "1a".repeat(32), "2b".repeat(32)),
    );
    let text = std::fs::read_to_string(&config).expect("the configuration's text");
    assert!(text.contains("\nput=11;12\n"), "{text}");
    let ungranted = files.join("ungranted.conf");
    private(&ungranted, &text.replace("\nput=11;12\n", "\nput=11;13\n"));
    let unknown = "kestrike-owner: run: the key file is refused: Put(Unknown { principal: 13 })\n";
    let refused = kept(dirs, &line(&ungranted, "1", "none"));
    assert_eq!(refused, (2, unknown.to_owned()));
    let ended = |incarnation: &str, label: &str| {
        format!(
            "kestrike-owner: run: incarnation {incarnation} behind the last end {label}: the command line, \
             the configuration and the key file are accepted, and this build's word ends there: it builds no \
             start value, takes no lock and opens no device, store or port\n"
        )
    };
    let accepted = kept(dirs, &line(&config, "1", "none"));
    assert_eq!(accepted, (1, ended("1", "none")));
    let held = OwnerLock::acquire(&state).expect("the case holds the owner lock");
    let accepted = kept(dirs, &line(&config, "7", "rerun"));
    assert_eq!(accepted, (1, ended("7", "rerun")));
    drop(held);
    for dir in [files, state] {
        std::fs::remove_dir_all(dir).expect("the directory's removal");
    }
}

/// The case whose child answers a lab word with its standard error a regular file at its soft size limit.
const UNPROTECTED_CASE: &str = "run::tests::a_lab_word_answered_under_a_file_size_limit_ends_with_its_status_and_not_on_a_signal";

/// The standard stream `stream` of this process as `target` until the guard drops, which puts the process's
/// own back.
struct Swapped(OwnedFd, i32);

fn swapped(target: BorrowedFd<'_>, stream: BorrowedFd<'_>) -> Swapped {
    let own = stream.try_clone_to_owned();
    let own = own.expect("the standard stream duplicates");
    let stream = stream.as_raw_fd();
    // SAFETY: both descriptors are open. The caller is the case's one-test child, in which no other thread
    // writes to `stream` while the case runs, so no thread uses the stream between this call and the guard's
    // drop.
    assert_eq!(unsafe { libc::dup2(target.as_raw_fd(), stream) }, stream);
    Swapped(own, stream)
}

impl Drop for Swapped {
    fn drop(&mut self) {
        // SAFETY: as in `swapped`; the saved descriptor is open until this guard drops.
        assert_eq!(unsafe { libc::dup2(self.0.as_raw_fd(), self.1) }, self.1);
    }
}

/// A new regular file that holds one line, with the soft file size limit of this one-case child set to the
/// file's size: a write that would grow it is refused. Returns its path, the file and that size.
fn file_at_its_limit() -> (PathBuf, std::fs::File, u64) {
    let stamp = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |since| since.as_nanos());
    let name = format!("kestrike-owner-answer-limit-{}-{stamp}", std::process::id());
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
    // SAFETY: `limit` is a valid place for the call to fill.
    let read = unsafe { libc::getrlimit(libc::RLIMIT_FSIZE, &mut limit) };
    assert_eq!(read, 0, "the file size limit is read");
    limit.rlim_cur = size;
    // SAFETY: `limit` is a valid limit for the call to read, and the call lowers the soft limit of this
    // one-case child alone.
    let set = unsafe { libc::setrlimit(libc::RLIMIT_FSIZE, &limit) };
    assert_eq!(set, 0, "the soft file size limit is set");
    (path, file, size)
}

/// A lab build's answer, as `main` gives it, in a child that starts with the default action for a write at the
/// file size limit and with that signal open on its thread, whatever action and mask it inherited, and whose
/// standard error is a regular file at its soft size limit. The child answers `run` and then `reset`, each
/// with no further word. Each answer writes the lab line and then the word's usage with the status of a
/// refused command line, and each write meets the limit: behind the answer's first act, which sets the write
/// signals ignored, each fails as a write, the file keeps its size, and each word's status stands.
fn unprotected() {
    // An ignored signal stays ignored across the start of a process, and a blocked one stays blocked on the
    // thread that runs the case, so the child sets the default action and opens the signal on its thread.
    // SAFETY: sets one signal's action for this one-case child, which holds no handler of its own.
    let unset = unsafe { libc::signal(libc::SIGXFSZ, libc::SIG_DFL) };
    assert_ne!(unset, libc::SIG_ERR, "the signal's default action is set");
    // SAFETY: all-zero bytes are a valid set for `sigemptyset` to fill, `open` then holds `SIGXFSZ` alone,
    // and a null old mask is valid.
    let opened = unsafe {
        let mut open: libc::sigset_t = std::mem::zeroed();
        libc::sigemptyset(&mut open);
        libc::sigaddset(&mut open, libc::SIGXFSZ);
        libc::pthread_sigmask(libc::SIG_UNBLOCK, &open, std::ptr::null_mut())
    };
    assert_eq!(opened, 0, "`SIGXFSZ` is open on the case's thread");
    let (path, file, size) = file_at_its_limit();
    let answers = {
        let _filed = swapped(file.as_fd(), io::stderr().as_fd());
        ["run", "reset"].map(|word| crate::answered(&words(&[word])))
    };
    assert_eq!(file.metadata().expect("the file's size").len(), size);
    let refused = [Some(2), Some(2)];
    assert_eq!(answers, refused, "`run` and `reset`, each refused");
    std::fs::remove_file(&path).expect("the case's file is removed");
}

/// Starts a child of this target while no case holds an owner lock.
fn alone(launch: &mut Launch) -> io::Result<Launched> {
    let _alone = spawning();
    launch.spawn()
}

/// A lab word answered in a process that set no signal's action, with its standard error a regular file at
/// its soft size limit, ends with the word's own status and on no signal: the binary sets the write signals
/// ignored ahead of its lab line and of all three lab words, so the write of the lab line and the write of
/// each word's usage fail as writes ([`unprotected`]). A child the signal ended is credited with nothing and
/// fails the case, and so ends a child whose answer writes the lab line ahead of the signals' setting. The
/// child answers `run` and `reset` through the binary's entry and fails on the status it requires of each:
/// an entry that hands `run` to no module answers nothing for it, and an entry that hands the lab module
/// other words than the process's, or asks it under a wrong condition, answers nothing for `reset`. The
/// child's deadline runs from its start.
#[test]
fn a_lab_word_answered_under_a_file_size_limit_ends_with_its_status_and_not_on_a_signal() {
    let deadline = Duration::from_secs(60);
    child::run_through(alone, UNPROTECTED_CASE, deadline, unprotected);
}
