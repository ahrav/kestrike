//! The cases of the words `supervise` and `status`: the label and the next start each status of `run` names,
//! the command line the supervisor starts an incarnation with, the statuses of a supervision's end, the
//! refusals ahead of the record, the read of a record, a supervision over stub children that end with
//! statuses of `run`, and the two duties of the calling process that a process shows: a record write at the
//! file size limit that fails as a write, and a standard error that nobody reads. Behind them stand the
//! cases of the exercise's four words, `start`, `kill`, `supervised-restart` and `stop`, which read the
//! same record: each runs its word over stand-ins for the unit's service manager, the bind command and the
//! wait between two looks ([`Stand`]), and the wait writes what a supervisor would have written by then, so
//! no case of them reads a clock. The kill's case alone starts a process, a `sleep` that its record names.
//!
//! No case starts an owner: the shell's own cases, over stub children, stand in the kernel crate. The three
//! process cases run the word in a fresh process of this test executable. One gives the word a stub script
//! as its program. In the other two the test executable is the executable the supervisor starts as its
//! child: it answers the words of `run` as libtest answers an option it does not know, with one line on
//! standard error and a status that is no end of `run`.

use std::cell::{Cell, RefCell};
use std::ffi::{OsStr, OsString};
use std::io;
use std::os::fd::AsFd;
use std::os::unix::fs::PermissionsExt;
use std::os::unix::process::ExitStatusExt;
use std::path::{Path, PathBuf};
use std::process::ExitStatus;
use std::sync::atomic::AtomicBool;
use std::time::{Duration, Instant};

use kept_threads::child;
use kestrike::bind::supervise::{Exited, Failed, KILL_NAME, LABELS, RECORD_NAME, Stopped};
use kestrike::failover::report::Ended as Label;
use kestrike::host::config::Config;
use kestrike::host::link::Incarnation;

use crate::exercise::{self, Exercise};
use crate::lab_tests::{lab_host, locking, snapshot};
use crate::run::tests::{
    alone, exposed_to_the_size_signal, file_at_its_limit, filled, heard, removed, swapped, words,
};
use crate::run::{ENDS, Words, exited};
use crate::supervise::{CYCLE, FAILED, REFUSED, STOPPED, Supervise, ended_as, own, status};

/// The unit file of the supervisor, beside the binary's crate.
const UNIT: &str = include_str!("../../../kestrike-owner@.service");

/// Only a refusal and the cycle's end suppress the next child start.
#[test]
fn each_status_of_run_names_its_label_and_a_refusal_and_a_cycle_s_end_alone_start_no_child() {
    let statuses: Vec<i32> = ENDS
        .iter()
        .map(|(_, status, _)| i32::from(*status))
        .collect();
    assert_eq!(
        statuses,
        (0..=11).collect::<Vec<i32>>(),
        "the table's twelve statuses"
    );
    for carried in [None, Some(Label::Held), Some(Label::Fault)] {
        let named = [
            (0, Some(Label::Stopped), false),
            (1, carried, false),
            (2, carried, true),
            (3, Some(Label::Rerun), false),
            (4, Some(Label::Held), false),
            (5, Some(Label::Deposed), false),
            (6, Some(Label::Fault), false),
            (7, None, false),
            (8, None, false),
            (9, Some(Label::Fault), true),
            (10, carried, false),
            (11, Some(Label::Rerun), false),
            (101, None, false),
            (127, None, false),
            (255, None, false),
            (-1, None, false),
        ];
        for (status, label, last) in named {
            let read = exited(status, carried);
            let planned = status == 11;
            let expected = Exited {
                label,
                last,
                planned,
            };
            assert_eq!(read, expected, "{status} behind {carried:?}");
            let rows = LABELS.iter().filter(|(_, listed)| *listed == read.label);
            assert_eq!(rows.count(), 1, "{status} behind {carried:?}");
        }
    }
}

/// The command line the supervisor starts an incarnation with is the one `run` reads back, for the first
/// start and behind each label of the one table of the labels' words, with the label by its word. A
/// supervisor that spelled a label otherwise than `run` reads it would start a child that refuses its
/// command line.
#[test]
fn the_supervisor_s_command_line_is_the_one_run_reads_back() {
    let held = Words {
        config: PathBuf::from("/etc/owner.conf"),
        incarnation: Incarnation::new(7).expect("an incarnation"),
        ended: Some(Label::Held),
        unsettled: true,
    };
    let line = [
        "run",
        "--config",
        "/etc/owner.conf",
        "--incarnation",
        "7",
        "--ended",
        "held",
        "--takeover",
        "unsettled",
    ];
    assert_eq!(held.written(), words(&line));
    for (_, ended) in LABELS {
        let started = Words {
            ended,
            ..held.clone()
        };
        let written = started.written();
        assert_eq!(written[0], "run");
        assert_eq!(Words::read(&written[1..]), Some(started));
    }
}

/// The command line the supervisor starts an incarnation with names the status descriptor behind the one
/// form, `--status-fd` and the number, and `run` reads it back with that number, behind each label's word.
/// A supervisor that named the descriptor in another place or spelling than `run` reads it would start a
/// child that refuses its command line, which ends the supervision.
#[test]
fn the_supervisor_s_command_line_names_the_status_descriptor_as_run_reads_it() {
    let held = Words {
        config: PathBuf::from("/etc/owner.conf"),
        incarnation: Incarnation::new(7).expect("an incarnation"),
        ended: Some(Label::Held),
        unsettled: true,
    };
    let line = [
        "run",
        "--config",
        "/etc/owner.conf",
        "--incarnation",
        "7",
        "--ended",
        "held",
        "--takeover",
        "unsettled",
        "--status-fd",
        "12",
    ];
    assert_eq!(held.written_for(12), words(&line));
    for (_, ended) in LABELS {
        let started = Words {
            ended,
            ..held.clone()
        };
        let written = started.written_for(5);
        assert_eq!(written[0], "run");
        assert_eq!(Words::relayed(&written[1..]), Some((started, Some(5))));
    }
}

/// A supervision's end names the word's status: 0 behind a stop request that was carried out; the child's
/// own status behind an end that no start follows, 2 behind a refusal and 9 behind the end of a store cycle,
/// each with the line that says what the next start waits for; and 1 behind a supervision that ended short,
/// with its reason, for a second supervisor of one state directory and for each error behind which a child
/// may still stand. A word that ended with status 0 or 1 behind a child's refusal would be started again by
/// its unit: the unit's list of the statuses it does not restart behind holds the word's 2 and 9 and no
/// other.
#[test]
fn a_supervision_s_end_names_the_word_s_status() {
    assert_eq!((STOPPED, FAILED, REFUSED, CYCLE), (0, 1, 2, 9));
    let listed = format!("\nRestartPreventExitStatus={REFUSED} {CYCLE}\n");
    assert_eq!(UNIT.matches(&listed).count(), 1, "{listed:?}");
    assert_eq!(ended_as(&Ok(Stopped::Requested)), (0, None));
    let refused = "the child ended with status 2, a refusal of its command line, its configuration, its key \
                   file or a value of its start: no next child is started, and the next start follows its \
                   operator's correction";
    assert_eq!(
        ended_as(&Ok(Stopped::Last(2))),
        (2, Some(refused.to_owned()))
    );
    let cycle = "the child ended with status 9, the end of its store cycle: no next child is started, and \
                 the next start follows a reset";
    assert_eq!(ended_as(&Ok(Stopped::Last(9))), (9, Some(cycle.to_owned())));
    let second = "refused: another supervisor holds this state directory";
    assert_eq!(
        ended_as(&Err(Failed::Supervised)),
        (1, Some(second.to_owned()))
    );
    let gone = || io::Error::from_raw_os_error(libc::ECHILD);
    let short = [
        Failed::Record(gone()),
        Failed::Partial {
            pid: 41,
            error: gone(),
        },
        Failed::Poll(gone()),
        Failed::Wait(gone()),
    ];
    for failed in short {
        let (status, line) = ended_as(&Err(failed));
        assert_eq!(status, 1, "{line:?}");
        assert!(line.is_some_and(|line| line.ends_with(&gone().to_string())));
    }
}

/// A command line of another form, a configuration that does not load and one whose key file stands under
/// the supervisor's record's name each end `supervise` and `status` with status 2 and one text, the usage
/// or the refusal, ahead of the record: no entry is made in the state directory. A word that loaded the
/// configuration without the admission the lab's other words pass would take the third.
#[test]
fn a_refused_command_line_or_configuration_ends_both_words_with_status_2_ahead_of_the_record() {
    let (files, state, config) = lab_host("supervise-refused", None);
    let usage = "usage: kestrike-owner supervise --config FILE\n       kestrike-owner status --config FILE\n";
    let absent = files.join("absent.conf");
    let absent = absent.to_str().expect("a path of text");
    let config = config.to_str().expect("a path of text");
    for line in [
        &[][..],
        &["--config"],
        &["--state", config],
        &["--config", config, "more"],
    ] {
        let (mut out, mut err) = (Vec::new(), Vec::new());
        assert_eq!(status(&words(line), &mut out, &mut err), 2, "{line:?}");
        assert_eq!(
            (out.as_slice(), err.as_slice()),
            (&b""[..], usage.as_bytes())
        );
        let mut err = Vec::new();
        assert_eq!(own(&words(line), &mut err), 2, "{line:?}");
        assert_eq!(err, usage.as_bytes());
    }
    let named: &dyn Fn(&Path) -> PathBuf = &|state| state.join(RECORD_NAME);
    let (other_files, other_state, unplaced) = lab_host("supervise-unplaced", Some(named));
    let unplaced = unplaced.to_str().expect("a path of text");
    let rows = [
        (absent, ""),
        (unplaced, "an entry of the owner's state directory"),
    ];
    for (file, refusal) in rows {
        for word in ["status", "supervise"] {
            let (mut out, mut err) = (Vec::new(), Vec::new());
            let ended = match word {
                "status" => status(&words(&["--config", file]), &mut out, &mut err),
                _ => own(&words(&["--config", file]), &mut err),
            };
            let said = String::from_utf8(err).expect("a line of text");
            assert_eq!((ended, out.len()), (2, 0), "{word}: {said}");
            let opens = format!("kestrike-owner: {word}: the configuration is refused: ");
            assert!(
                said.starts_with(&opens) && said.matches('\n').count() == 1,
                "{word}: {said}"
            );
            assert!(said.contains(refusal), "{word}: {said}");
        }
    }
    for state in [&state, &other_state] {
        let entries: Vec<_> = std::fs::read_dir(state)
            .expect("the state directory")
            .collect();
        assert_eq!(entries.len(), 1, "the mappings alone: {entries:?}");
    }
    removed([files, state]);
    removed([other_files, other_state]);
}

/// `status` prints, from the record in the configuration's state directory, the newest start with its
/// latest phase, the newest end with the withdrawal label of the last tenure that withdrew ahead of it, and
/// the lines the newest start's child printed, and ends with status 0, beside a holder of the supervisor's
/// lock; where no record stands it ends with status 1 and one line. The record opens with an earlier boot's
/// start and end, whose incarnation and time are the greatest of the record: the newest lines are the last
/// ones. A `status` that took the supervisor's lock would be refused beside a running supervisor, one that
/// printed the lines of the greatest time or incarnation would print the earlier boot's, and one that
/// printed every kept line of the record would show the earlier start's line behind the later start.
#[test]
fn status_prints_the_record_s_newest_start_and_end_and_fails_where_no_record_stands() {
    let (files, state, config) = lab_host("supervise-status", None);
    let line = words(&["--config", config.to_str().expect("a path of text")]);
    let (mut out, mut err) = (Vec::new(), Vec::new());
    assert_eq!(status(&line, &mut out, &mut err), 1);
    let said = String::from_utf8(err).expect("a line of text");
    let opens = "kestrike-owner: status: the supervisor's record: ";
    assert!(
        said.starts_with(opens) && said.matches('\n').count() == 1,
        "{said}"
    );
    assert_eq!(out, b"");
    let record = concat!(
        "start volume=vol-0a incarnation=9000 at_us=900000 pid=31 started=5 command=owner run\n",
        "end volume=vol-0a incarnation=9000 at_us=910000 exit=0 label=stopped\n",
        "start volume=vol-0a incarnation=7 at_us=100 pid=41 started=9 command=owner run\n",
        "end volume=vol-0a incarnation=7 at_us=120 signal=9 label=none\n",
        "start volume=vol-0a incarnation=1120 at_us=1130 pid=43 started=12 command=owner run\n",
    );
    std::fs::write(state.join(RECORD_NAME), record).expect("the record");
    let held = std::fs::File::open(&state).expect("the state directory");
    held.lock().expect("the supervisor's lock");
    let (mut out, mut err) = (Vec::new(), Vec::new());
    assert_eq!(status(&line, &mut out, &mut err), 0);
    let printed = concat!(
        "start volume=vol-0a incarnation=1120 at_us=1130 pid=43 phase=none\n",
        "end volume=vol-0a incarnation=7 at_us=120 signal=9 label=none withdrawal=none\n",
    );
    assert_eq!(
        (String::from_utf8(out).as_deref(), err.as_slice()),
        (Ok(printed), &b""[..])
    );
    // A record whose children wrote statuses and lines of another tag.
    let record = concat!(
        "start volume=vol-0a incarnation=7 at_us=100 pid=41 started=9 command=owner run\n",
        "status volume=vol-0a incarnation=7 at_us=105 phase=Serving\n",
        "line volume=vol-0a incarnation=7 at_us=108 text=registrant volume=vol-0a key=7\n",
        "status volume=vol-0a incarnation=7 at_us=110 phase=Withdrawn withdrawal=Conflict\n",
        "end volume=vol-0a incarnation=7 at_us=120 exit=5 label=deposed\n",
        "start volume=vol-0a incarnation=1120 at_us=1130 pid=43 started=12 command=owner run\n",
        "status volume=vol-0a incarnation=1120 at_us=1140 phase=Starting\n",
        "line volume=vol-0a incarnation=1120 at_us=1150 text=retirement volume=vol-0a request=flip\n",
        "status volume=vol-0a incarnation=1120 at_us=1160 phase=Parked\n",
    );
    std::fs::write(state.join(RECORD_NAME), record).expect("the record");
    let (mut out, mut err) = (Vec::new(), Vec::new());
    assert_eq!(status(&line, &mut out, &mut err), 0);
    let printed = concat!(
        "start volume=vol-0a incarnation=1120 at_us=1130 pid=43 phase=Parked\n",
        "end volume=vol-0a incarnation=7 at_us=120 exit=5 label=deposed withdrawal=Conflict\n",
        "line volume=vol-0a incarnation=1120 at_us=1150 text=retirement volume=vol-0a request=flip\n",
    );
    assert_eq!(
        (String::from_utf8(out).as_deref(), err.as_slice()),
        (Ok(printed), &b""[..])
    );
    drop(held);
    removed([files, state]);
}

/// `supervise` that finds its stop request set ahead of its first start ends with status 0, and one over a
/// state directory whose lock another supervisor holds ends with status 1 and the line that says so: neither
/// starts a child, so the program, which does not exist, is never started, and the record holds no line.
/// The case holds the directory's lock as a supervisor does, on a descriptor of the directory, and the
/// supervision behind the held lock has its stop asked as well: a word that went on behind a held lock would
/// find the stop, end with status 0 and say nothing.
#[test]
fn supervise_starts_no_child_behind_a_held_state_directory_or_a_stop_request_ahead_of_its_first_start()
 {
    let _locks = locking();
    let (files, state, config) = lab_host("supervise-unstarted", None);
    let loaded = Config::load(&config).expect("the configuration");
    let supervised = |stop: bool| {
        let (stop, mut err) = (AtomicBool::new(stop), Vec::new());
        let word = Supervise {
            program: Path::new("/nonexistent/kestrike-owner"),
            stop: &stop,
            err: &mut err,
        };
        let ended = word.run(&config, &loaded);
        (ended, String::from_utf8(err).expect("lines of text"))
    };
    assert_eq!(supervised(true), (0, String::new()));
    let record = state.join(RECORD_NAME);
    let made = std::fs::read(&record).expect("the record the first supervision made");
    assert_eq!(made, b"");
    let held = std::fs::File::open(&state).expect("the state directory");
    held.lock().expect("the supervisor's lock");
    let second =
        "kestrike-owner: supervise: refused: another supervisor holds this state directory\n";
    assert_eq!(supervised(true), (1, second.to_owned()));
    assert_eq!(std::fs::read(&record).expect("the record"), b"");
    drop(held);
    removed([files, state]);
}

/// The case whose child answers `supervise` through the binary's entry under a file size limit.
const LIMIT_CASE: &str = "supervise_tests::a_record_write_at_the_file_size_limit_fails_as_a_write_and_does_not_end_the_supervisor";
/// The case whose child supervises with a standard error nobody reads.
const UNREAD_CASE: &str = "supervise_tests::a_supervisor_whose_standard_error_nobody_reads_says_its_lines_and_ends_on_its_stop_request";
/// The case whose child supervises stub children that end with statuses of `run`.
const TABLE_CASE: &str = "supervise_tests::the_word_starts_each_child_with_the_last_end_s_label_and_ends_behind_a_refusal_or_a_cycle_s_end";

/// The volume the lab host's mappings name.
const VOLUME: &str = "vol-0123456789abcdef0";

/// A stub of the owner in `files`: a script that appends its words as one line to the file `words` beside
/// it and ends its nth start with the nth status of `statuses`.
fn stub(files: &Path, name: &str, statuses: &str) -> PathBuf {
    let program = files.join(name);
    let script = format!(
        "#!/bin/sh\necho \"$*\" >> \"$0.words\"\nset -- {statuses}\n\
         shift $(($(wc -l < \"$0.words\") - 1))\nexit \"$1\"\n"
    );
    std::fs::write(&program, script).expect("the stub");
    let mode = std::fs::Permissions::from_mode(0o700);
    std::fs::set_permissions(&program, mode).expect("the stub's mode");
    program
}

/// The word over stub children, in a process that runs this case alone. The first supervision's child ends
/// with status 4, a hold, and its next with status 2, a refusal: the word starts the second child with the
/// first one's label, starts none behind the refusal and ends with status 2 and the line that says so. A
/// second supervision's child ends with status 9, the end of a store cycle: the word starts none behind it
/// and ends with status 9. Each child's words are `run`, the configuration's path, the incarnation of its
/// `start` line in the record, the label of the end ahead of it, `none` for a supervision's first, and the
/// number of its status descriptor, which the shell chose. Each `start` line names the volume of the
/// mappings.
fn tabled() {
    let (files, state, config) = lab_host("supervise-table", None);
    let loaded = Config::load(&config).expect("the configuration");
    let supervised = |name: &str, statuses: &str| {
        let program = stub(&files, name, statuses);
        let (stop, mut err) = (AtomicBool::new(false), Vec::new());
        let word = Supervise {
            program: &program,
            stop: &stop,
            err: &mut err,
        };
        let ended = word.run(&config, &loaded);
        let written = format!("{}.words", program.display());
        let written = std::fs::read_to_string(written).expect("the stub's words");
        (
            ended,
            String::from_utf8(err).expect("a line of text"),
            written,
        )
    };
    let held_then_refused = supervised("held-then-refused", "4 2");
    let cycle = supervised("cycle", "9");
    let record = std::fs::read_to_string(state.join(RECORD_NAME)).expect("the record");
    let opens = format!("start volume={VOLUME} incarnation=");
    let starts = record.lines().filter(|line| line.starts_with("start "));
    let started: Vec<&str> = starts
        .map(|line| line.strip_prefix(&opens).expect("the mappings' volume"))
        .map(|rest| rest.split(' ').next().expect("an incarnation"))
        .collect();
    let [first, second, third] = started[..] else {
        panic!("three starts: {record}");
    };
    let run = format!("run --config {} --incarnation", config.display());
    // The words of each child without their last two, which name its status descriptor by a number above
    // the standard streams.
    let unnumbered = |written: &str| -> String {
        let cut = |line: &str| {
            let (words, number) = line
                .rsplit_once(" --status-fd ")
                .expect("a status descriptor");
            assert!(
                number.parse::<i32>().is_ok_and(|number| number > 2),
                "{line}"
            );
            format!("{words}\n")
        };
        written.lines().map(cut).collect()
    };
    let refused = "kestrike-owner: supervise: the child ended with status 2, a refusal";
    let (ended, said, written) = held_then_refused;
    assert!(ended == 2 && said.starts_with(refused), "{ended}: {said}");
    let unsettled = "--takeover unsettled";
    let words = format!(
        "{run} {first} --ended none {unsettled}\n{run} {second} --ended held {unsettled}\n"
    );
    assert_eq!(unnumbered(&written), words);
    let ending =
        "kestrike-owner: supervise: the child ended with status 9, the end of its store cycle";
    let (ended, said, written) = cycle;
    assert!(ended == 9 && said.starts_with(ending), "{ended}: {said}");
    assert_eq!(
        unnumbered(&written),
        format!("{run} {third} --ended none {unsettled}\n")
    );
    removed([files, state]);
}

/// The word starts each child with the label of the end ahead of it and ends behind a refusal or the end of
/// a store cycle ([`tabled`]): it hands the shell the table of the statuses of `run` and the words of a
/// start. A word that handed the shell a table that names no label and no last end would start a third
/// child behind the refusal and run into the child's deadline, which runs from its start; one whose words
/// left the label out would start the second child with `none`.
#[test]
fn the_word_starts_each_child_with_the_last_end_s_label_and_ends_behind_a_refusal_or_a_cycle_s_end()
{
    let deadline = Duration::from_secs(60);
    child::run_through(alone, TABLE_CASE, deadline, tabled);
}

/// Sends this process its stop request once the record at `record` holds `bytes` bytes: the part of its
/// first line that the file size limit lets the supervisor write. That write stands behind the launch of the
/// first child, so behind the install of the stop guard, which takes the signal.
fn stop_behind_the_first_line(record: &Path, bytes: u64) {
    let bound = Instant::now() + Duration::from_secs(30);
    while std::fs::metadata(record).map_or(0, |record| record.len()) < bytes {
        assert!(
            Instant::now() < bound,
            "no line of a start stood in the record in thirty seconds"
        );
        std::thread::sleep(Duration::from_millis(1));
    }
    // SAFETY: sends this one-case child the signal its own stop guard takes.
    let sent = unsafe { libc::kill(libc::getpid(), libc::SIGTERM) };
    assert_eq!(sent, 0, "the stop request is sent");
}

/// The process's action for `SIGCHLD`: its handler word and whether it holds `SA_NOCLDWAIT`.
fn child_signal() -> (libc::sighandler_t, bool) {
    // SAFETY: all-zero bytes are a valid `sigaction` for the call to fill, and a null new action changes
    // nothing.
    let old = unsafe {
        let mut old: libc::sigaction = std::mem::zeroed();
        assert_eq!(
            libc::sigaction(libc::SIGCHLD, std::ptr::null(), &mut old),
            0
        );
        old
    };
    (old.sa_sigaction, old.sa_flags & libc::SA_NOCLDWAIT != 0)
}

/// The word `supervise`, answered as `main` answers it, in a child that starts with the default action for
/// a write at the file size limit and whose standard error is a regular file at that limit. The limit is 22
/// bytes, so the supervisor's first record write takes a part of its `start` line and its next one stands
/// at the limit, where the kernel refuses the write and raises the signal. The child sends itself its stop
/// request once that part stands. The supervisor has started a child by then, so it reads that child's end
/// and writes its `end` line, at the limit, ahead of its own end: behind the entry's first act, which sets
/// the write signals ignored, that write fails as a write, and the word ends with the status of a stop that
/// was carried out. The record holds the part alone, the first 22 bytes of a `start` line that names the
/// mappings' volume, the file at the limit keeps its size, and the process's action for `SIGCHLD` is the
/// default one with no `SA_NOCLDWAIT`, as it stood. `status`, answered through the same entry with its
/// standard output a file, then prints that the record holds no whole line.
fn limited() {
    exposed_to_the_size_signal();
    let (files, state, config) = lab_host("supervise-limit", None);
    let config = config.to_str().expect("a path of text");
    let record = state.join(RECORD_NAME);
    let (path, file, size) = file_at_its_limit("supervise");
    let supervised = {
        let _filed = swapped(file.as_fd(), io::stderr().as_fd());
        std::thread::scope(|scope| {
            scope.spawn(|| stop_behind_the_first_line(&record, size));
            crate::answered(&words(&["supervise", "--config", config]))
        })
    };
    assert_eq!(supervised, Some(0), "a stop that was carried out");
    let part = std::fs::read(&record).expect("the record");
    let line = format!("start volume={VOLUME} incarnation=");
    let taken = usize::try_from(size).expect("a size of the file");
    assert_eq!(String::from_utf8_lossy(&part), line[..taken]);
    assert_eq!(file.metadata().expect("the file's size").len(), size);
    assert_eq!(child_signal(), (libc::SIG_DFL, false));
    let printed = files.join("printed");
    let out = std::fs::File::create(&printed).expect("a file");
    let read = {
        let _filed = swapped(file.as_fd(), io::stderr().as_fd());
        let _printed = swapped(out.as_fd(), io::stdout().as_fd());
        crate::answered(&words(&["status", "--config", config]))
    };
    assert_eq!(read, Some(0));
    let printed = std::fs::read_to_string(&printed).expect("the printed lines");
    assert_eq!(printed, "no start\nno end\n");
    std::fs::remove_file(&path).expect("the case's file is removed");
    removed([files, state]);
}

/// A record write at the process's file size limit fails as a write and does not end the supervisor: the
/// binary's entry sets the write signals ignored ahead of `supervise` and `status` as ahead of its other
/// words, and both are reached through that entry ([`limited`]). A child the signal ended is credited with
/// nothing and fails the case, and so ends an entry that answers `supervise` ahead of the signals' setting.
/// An entry that handed `status` to no module would answer nothing for it. The child's deadline runs from its
/// start.
#[test]
fn a_record_write_at_the_file_size_limit_fails_as_a_write_and_does_not_end_the_supervisor() {
    let deadline = Duration::from_secs(60);
    child::run_through(alone, LIMIT_CASE, deadline, limited);
}

/// The word `supervise` in a child whose standard error is a pipe that is full and that nobody reads, with
/// the write signals set as the binary's entry sets them, under a file size limit of 22 bytes. The
/// supervisor's first record write takes a part of its `start` line, and the shell says so; the child it
/// started is this executable, whose own line waits on the same pipe, so it runs until the stop reaches it;
/// the child sends itself its stop request once the part stands; the shell forwards it, reads the end, and
/// says that its `end` line was refused at the limit. Both lines go to the handoff in front of standard
/// error, which takes them without a wait, so the supervision ends with the status of a stop that was
/// carried out, and the pipe, read behind the word's return, holds both lines behind its fill.
fn unread() {
    kestrike::native::ignore_write_signals().expect("the signals' dispositions");
    let (files, state, config) = lab_host("supervise-unread", None);
    let config = config.to_str().expect("a path of text");
    let record = state.join(RECORD_NAME);
    let (path, _, size) = file_at_its_limit("unread");
    let (said, writer) = io::pipe().expect("a pipe");
    filled(&writer);
    let supervised = {
        let _piped = swapped(writer.as_fd(), io::stderr().as_fd());
        std::thread::scope(|scope| {
            scope.spawn(|| stop_behind_the_first_line(&record, size));
            let mut refusals = Vec::new();
            let status = own(&words(&["--config", config]), &mut refusals);
            (status, refusals)
        })
    };
    drop(writer);
    assert_eq!(supervised, (0, Vec::new()), "a stop that was carried out");
    let text = heard(said);
    let lines = text.trim_start_matches('.');
    for kind in ["start", "end"] {
        let line =
            format!("kestrike-owner: supervise: the record's {kind} line was not written whole: ");
        assert_eq!(lines.matches(&line).count(), 1, "{kind}: {lines}");
    }
    std::fs::remove_file(&path).expect("the case's file is removed");
    removed([files, state]);
}

/// A supervisor whose standard error nobody reads says its lines and still ends on its stop request
/// ([`unread`]): the word hands the shell a writer that takes a line whole or refuses it without a wait.
/// A word that handed the shell the process's standard error itself would wait in the shell's first line
/// for a reader, read no stop request and run into the child's deadline, which runs from its start.
#[test]
fn a_supervisor_whose_standard_error_nobody_reads_says_its_lines_and_ends_on_its_stop_request() {
    let deadline = Duration::from_secs(60);
    child::run_through(alone, UNREAD_CASE, deadline, unread);
}

/// The stand-ins one run of an exercise word acts on, in place of the bind command, the unit's service
/// manager and the supervisor that writes the record while the word waits.
struct Stand<'s> {
    /// What the bind command's run returns: the wait status the kernel states for its end and its first
    /// line, or `None` for a program that does not start.
    bind: Option<(i32, &'s str)>,
    /// The unit's active state at each look; the last one repeats.
    states: &'s [&'s str],
    /// The text each wait appends to the supervisor's record; a wait behind the last appends nothing.
    appended: &'s [&'s str],
    /// Whether the service manager refuses a start and a stop of the unit.
    unasked: bool,
    /// Whether standard output refuses each write.
    full: bool,
}

/// A unit that reads `active` beside a bind command that ends at status 0 with the line `bound`.
const BOUND: Stand<'static> = Stand {
    bind: Some((0, "bound")),
    states: &["active"],
    appended: &[],
    unasked: false,
    full: false,
};

/// What a word did over a [`Stand`]: its status, its two streams, the bind command and each `systemctl`
/// it ran, in their order, and the count of its waits.
struct Stood {
    status: Option<u8>,
    out: String,
    err: String,
    ran: Vec<String>,
    waits: usize,
}

/// A standard output that refuses each write, as a full device does.
struct Full;

impl io::Write for Full {
    fn write(&mut self, _: &[u8]) -> io::Result<usize> {
        Err(io::ErrorKind::StorageFull.into())
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

/// The unit of the lab host's configuration `owner.conf`.
const OWNER_UNIT: &str = "kestrike-owner@owner.service";
/// The words the exercise's words read a unit's active state with.
const SHOW: &str = "systemctl show --property=ActiveState --value kestrike-owner@owner.service";
/// A bind program's path, which no case starts.
const BIND: &str = "/usr/local/bin/kestrike-bind";

/// Runs the exercise word of the command line `line` over `stand`, with `units` as the unit's
/// configuration directory and `record` as the supervisor's record that the waits append to.
fn stood(units: &Path, record: &Path, stand: &Stand<'_>, line: &[&str]) -> Stood {
    let ran = RefCell::new(Vec::new());
    let (looks, waits) = (Cell::new(0), Cell::new(0));
    let systemctl = |words: &[&str]| {
        ran.borrow_mut()
            .push(format!("systemctl {}", words.join(" ")));
        match words {
            ["show", ..] => {
                let at = looks.get().min(stand.states.len().saturating_sub(1));
                looks.set(looks.get() + 1);
                Ok(format!("{}\n", stand.states[at]))
            }
            _ if stand.unasked => Err(io::Error::other("Failed to connect to bus")),
            _ => Ok(String::new()),
        }
    };
    let bind = |program: &OsStr, words: &[OsString]| {
        let mut command = vec![program.to_string_lossy()];
        command.extend(words.iter().map(|word| word.to_string_lossy()));
        ran.borrow_mut().push(format!("bind {}", command.join(" ")));
        match stand.bind {
            Some((status, line)) => Ok((ExitStatus::from_raw(status), line.as_bytes().to_vec())),
            None => Err(io::ErrorKind::NotFound.into()),
        }
    };
    let pause = |span: Duration| {
        assert_eq!(
            span,
            Duration::from_millis(250),
            "the wait between two looks"
        );
        if let Some(lines) = stand.appended.get(waits.get()) {
            let mut written = std::fs::read(record).unwrap_or_default();
            written.extend_from_slice(lines.as_bytes());
            std::fs::write(record, written).expect("the record");
        }
        waits.set(waits.get() + 1);
        Ok(())
    };
    let (mut out, mut err, mut full) = (Vec::new(), Vec::new(), Full);
    let status = {
        let out: &mut dyn io::Write = if stand.full { &mut full } else { &mut out };
        let mut exercise = Exercise {
            units,
            systemctl: &systemctl,
            bind: &bind,
            pause: &pause,
            out,
            err: &mut err,
        };
        exercise.invoked(&words(line))
    };
    Stood {
        status,
        out: String::from_utf8(out).expect("lines of text"),
        err: String::from_utf8(err).expect("lines of text"),
        ran: ran.into_inner(),
        waits: waits.get(),
    }
}

/// WORDS-RUN-NOTHING-REFUSED: each of the four words ends with status 2 and runs nothing, neither the bind
/// command nor a request of the unit nor a wait, for a command line of another form, with the usage text;
/// for a `start` whose bind program is no absolute path, the same; for a `start` or a `stop` whose FILE
/// is a configuration that loads and is no `<i>.conf` of the unit's directory, or whose stem holds a
/// letter no unit's name takes, with the line that says so; and for a configuration that is refused,
/// with the loader's refusal. A first word that is none of the four is no word of the exercise. A `start`
/// that ran its bind command ahead of these would bind a volume for a unit it then refuses to name.
#[test]
fn a_refused_command_line_file_or_bind_program_ends_each_word_of_the_exercise_with_status_2_and_runs_nothing()
 {
    let (files, state, config) = lab_host("exercise-refused", None);
    let (other_files, other_state, elsewhere) = lab_host("exercise-elsewhere", None);
    let record = state.join(RECORD_NAME);
    let run = |line: &[&str]| stood(&files, &record, &BOUND, line);
    let config = config.to_str().expect("a path of text");
    let usage = format!("{}\n", exercise::USAGE);
    let lines: [&[&str]; 15] = [
        &["start"],
        &["start", "--config", config],
        &["start", "--config", config, "--"],
        &["start", "--config", config, BIND],
        &["start", "--state", config, "--", BIND],
        &[
            "start",
            "--config",
            config,
            "--",
            "kestrike-bind",
            "--volume",
            VOLUME,
        ],
        &["start", "--config", config, "--", "./kestrike-bind"],
        &["kill"],
        &["kill", "--config"],
        &["kill", "--state", config],
        &["kill", "--config", config, "more"],
        &["supervised-restart", "--config"],
        &["supervised-restart", "--config", config, "--", BIND],
        &["stop"],
        &["stop", "--config", config, "now"],
    ];
    for line in lines {
        let stood = run(line);
        let said = (stood.status, stood.out.as_str(), stood.err.as_str());
        assert_eq!(said, (Some(2), "", usage.as_str()), "{line:?}");
        assert_eq!((stood.ran.len(), stood.waits), (0, 0), "{line:?}");
    }
    let spaced = files.join("owner 1.conf");
    std::fs::copy(config, &spaced).expect("a second name of the configuration");
    let absent = files.join("absent.conf");
    let files_of = |file: &Path| file.to_str().expect("a path of text").to_owned();
    let (elsewhere, spaced, absent) = (files_of(&elsewhere), files_of(&spaced), files_of(&absent));
    let no_unit = format!("FILE is no <i>.conf of {}", files.display());
    let rows = [
        ("start", &elsewhere, &no_unit),
        ("stop", &elsewhere, &no_unit),
        ("start", &spaced, &no_unit),
        ("stop", &spaced, &no_unit),
        ("start", &absent, &String::new()),
        ("kill", &absent, &String::new()),
        ("supervised-restart", &absent, &String::new()),
        ("stop", &absent, &String::new()),
    ];
    for (word, file, refusal) in rows {
        let line: &[&str] = match word {
            "start" => &[word, "--config", file, "--", BIND],
            _ => &[word, "--config", file],
        };
        let stood = run(line);
        assert_eq!(
            (stood.status, stood.out.as_str()),
            (Some(2), ""),
            "{line:?}"
        );
        let opens = format!("kestrike-owner: {word}: the configuration is refused: {refusal}");
        let one = stood.err.starts_with(&opens) && stood.err.matches('\n').count() == 1;
        assert!(one, "{line:?}: {}", stood.err);
        assert_eq!((stood.ran.len(), stood.waits), (0, 0), "{line:?}");
    }
    assert_eq!(run(&["restart", "--config", config]).status, None);
    assert_eq!(run(&[]).status, None);
    for state in [&state, &other_state] {
        let entries: Vec<_> = std::fs::read_dir(state)
            .expect("the state directory")
            .collect();
        assert_eq!(entries.len(), 1, "the mappings alone: {entries:?}");
    }
    removed([files, state]);
    removed([other_files, other_state]);
}

/// `start` runs the bind command once, with the words behind `--` as they stand, prints its status and its
/// first line, asks the unit to start behind it, and ends with status 0 once the record's newest child
/// serves. The record holds an earlier child that served and ended, so a word that took a `Serving` line
/// of any child would end ahead of the unit's first one; the unit's first child ends short and the
/// supervisor's next one serves, so a word that ended short behind a child's end would not see it. The
/// order of what ran holds the bind ahead of the unit's start, and each look reads the unit's state once.
#[test]
fn start_runs_the_bind_command_asks_for_the_unit_behind_it_and_ends_once_the_newest_child_serves() {
    let (files, state, config) = lab_host("exercise-start", None);
    let record = state.join(RECORD_NAME);
    let earlier = concat!(
        "start volume=vol-0a incarnation=9000 at_us=900000 pid=31 started=5 command=owner run\n",
        "status volume=vol-0a incarnation=9000 at_us=900100 phase=Serving\n",
        "end volume=vol-0a incarnation=9000 at_us=910000 exit=0 label=stopped\n",
    );
    std::fs::write(&record, earlier).expect("the record");
    let stand = Stand {
        bind: Some((0, "bound Mappings { boot: 7 }")),
        states: &["activating", "active"],
        appended: &[
            concat!(
                "start volume=vol-0a incarnation=1 at_us=100 pid=41 started=9 command=owner run\n",
                "status volume=vol-0a incarnation=1 at_us=110 phase=Starting\n",
            ),
            "end volume=vol-0a incarnation=1 at_us=120 exit=3 label=rerun\n",
            concat!(
                "start volume=vol-0a incarnation=2 at_us=1130 pid=43 started=12 command=owner run\n",
                "status volume=vol-0a incarnation=2 at_us=1140 phase=Recovering\n",
            ),
            "status volume=vol-0a incarnation=2 at_us=1150 phase=Serving\n",
        ],
        ..BOUND
    };
    let config = config.to_str().expect("a path of text");
    let bind = [
        BIND,
        "--wc-manifest",
        "/etc/kestrike/wc.json",
        "--volume",
        VOLUME,
    ];
    let line = [&["start", "--config", config, "--"][..], &bind[..]].concat();
    let stood = stood(&files, &record, &stand, &line);
    let printed = concat!(
        "bind status=0 line=bound Mappings { boot: 7 }\n",
        "start volume=vol-0a incarnation=2 serving_us=1150\n",
    );
    assert_eq!(
        (stood.status, stood.out.as_str(), stood.err.as_str()),
        (Some(0), printed, "")
    );
    let mut ran = vec![
        format!("bind {}", bind.join(" ")),
        format!("systemctl start {OWNER_UNIT}"),
    ];
    ran.extend([SHOW; 4].map(str::to_owned));
    assert_eq!((stood.ran, stood.waits), (ran, 4));
    removed([files, state]);
}

/// One row of the short ends of `start`: the stand-ins, the word's status, its two streams, what it ran and
/// the count of its waits.
type Short<'r> = (Stand<'r>, u8, &'r str, &'r str, &'r [&'r str], usize);

/// BIND-AHEAD-OF-THE-UNIT, and the ends of `start` that are short. A bind command that ends at status 75,
/// and one that a signal ends, each end the word with status 3 behind the line `bind status=...`, and the
/// unit is not asked for; a bind command that does not start and a report that standard output refuses
/// end it with status 1, the unit not asked for either; a start the service manager refuses ends it with
/// status 1; and so does a unit that reads `failed` while the record shows no child that serves, at the
/// look that reads it, where no record stands yet at the first look.
#[test]
fn start_asks_for_no_unit_behind_a_bind_that_did_not_end_at_0_and_ends_short_where_its_unit_does() {
    let (files, state, config) = lab_host("exercise-unbound", None);
    let record = state.join(RECORD_NAME);
    let config = config.to_str().expect("a path of text");
    let line = ["start", "--config", config, "--", BIND, "--volume", VOLUME];
    let bound = format!("bind {BIND} --volume {VOLUME}");
    let asked = format!("systemctl start {OWNER_UNIT}");
    let unbound = "kestrike-owner: start: the bind command's status is not 0, and the unit is not asked for\n";
    let held = "kestrike-bind: Lock(Kind(WouldBlock))";
    let failed = format!(
        "kestrike-owner: start: the unit {OWNER_UNIT} reads failed, and the supervisor's record shows \
         no child that serves\n"
    );
    let refused =
        format!("kestrike-owner: start: the unit {OWNER_UNIT}: Failed to connect to bus\n");
    let rows: [Short<'_>; 6] = [
        (
            Stand {
                bind: Some((75 << 8, held)),
                ..BOUND
            },
            3,
            "bind status=75 line=kestrike-bind: Lock(Kind(WouldBlock))\n",
            unbound,
            &[&bound],
            0,
        ),
        (
            Stand {
                bind: Some((9, "")),
                ..BOUND
            },
            3,
            "bind status=signal line=\n",
            unbound,
            &[&bound],
            0,
        ),
        (
            Stand {
                bind: None,
                ..BOUND
            },
            1,
            "",
            "kestrike-owner: start: the bind command: entity not found\n",
            &[&bound],
            0,
        ),
        (
            Stand {
                full: true,
                ..BOUND
            },
            1,
            "",
            "kestrike-owner: start: standard output refused the report: no storage space\n",
            &[&bound],
            0,
        ),
        (
            Stand {
                unasked: true,
                ..BOUND
            },
            1,
            "bind status=0 line=bound\n",
            &refused,
            &[&bound, &asked],
            0,
        ),
        (
            Stand {
                states: &["activating", "failed"],
                ..BOUND
            },
            1,
            "bind status=0 line=bound\n",
            &failed,
            &[&bound, &asked, SHOW, SHOW],
            1,
        ),
    ];
    for (stand, status, out, err, ran, waits) in rows {
        let stood = stood(&files, &record, &stand, &line);
        assert_eq!(
            (stood.status, stood.out.as_str(), stood.err.as_str()),
            (Some(status), out, err)
        );
        assert_eq!(
            (
                stood.ran.iter().map(String::as_str).collect::<Vec<_>>(),
                stood.waits
            ),
            (ran.to_vec(), waits)
        );
    }
    removed([files, state]);
}

/// `stop` asks the unit to stop with no wait of the request's own, looks at the unit's state a quarter of
/// a second apart, and ends with status 0 at the look that reads `inactive`. A unit that reads
/// `deactivating` at each of the 360 looks ends the word with status 4 and the state it read last, and one
/// that reads `failed` ends it with status 4 at that look; a stop the service manager refuses, and a
/// report that standard output refuses, end it with status 1. The word runs no bind command and changes
/// no file of the configuration's directory or of the state directory: the mappings record of the
/// volume's binding stands as it stood.
#[test]
fn stop_asks_with_no_wait_and_ends_at_0_once_its_unit_reads_inactive_and_at_4_at_its_bound() {
    let (files, state, config) = lab_host("exercise-stop", None);
    let record = state.join(RECORD_NAME);
    let before = snapshot([&files, &state]);
    let config = config.to_str().expect("a path of text");
    let stopped = format!("systemctl stop --no-block {OWNER_UNIT}");
    let run = |stand: &Stand<'_>| stood(&files, &record, stand, &["stop", "--config", config]);
    let stand = Stand {
        states: &["active", "deactivating", "inactive"],
        ..BOUND
    };
    let done = run(&stand);
    let printed = format!("stop unit={OWNER_UNIT} inactive\n");
    assert_eq!(
        (done.status, done.out.as_str(), done.err.as_str()),
        (Some(0), printed.as_str(), "")
    );
    assert_eq!(
        (done.ran, done.waits),
        (
            vec![stopped.clone(), SHOW.into(), SHOW.into(), SHOW.into()],
            2
        )
    );
    let standing = run(&Stand {
        states: &["deactivating"],
        ..BOUND
    });
    let reads = |state: &str| {
        format!("kestrike-owner: stop: the unit {OWNER_UNIT} reads {state} and not inactive\n")
    };
    assert_eq!(
        (
            standing.status,
            standing.out.as_str(),
            standing.err.as_str()
        ),
        (Some(4), "", reads("deactivating").as_str())
    );
    assert_eq!((standing.ran.len(), standing.waits), (361, 360));
    let failed = run(&Stand {
        states: &["deactivating", "failed"],
        ..BOUND
    });
    assert_eq!(
        (failed.status, failed.err.as_str()),
        (Some(4), reads("failed").as_str())
    );
    assert_eq!((failed.ran.len(), failed.waits), (3, 1));
    let refused = run(&Stand {
        unasked: true,
        ..BOUND
    });
    let line = format!("kestrike-owner: stop: the unit {OWNER_UNIT}: Failed to connect to bus\n");
    assert_eq!(
        (refused.status, refused.err.as_str(), refused.ran),
        (Some(1), line.as_str(), vec![stopped])
    );
    let unread = run(&Stand {
        states: &["inactive"],
        full: true,
        ..BOUND
    });
    let line = "kestrike-owner: stop: standard output refused the report: no storage space\n";
    assert_eq!((unread.status, unread.err.as_str()), (Some(1), line));
    assert_eq!(snapshot([&files, &state]), before);
    removed([files, state]);
}

/// `supervised-restart` starts nothing and prints what the record shows. With no kill file it waits until
/// the newest child serves and prints that child. Behind a kill it waits for the killed child's end, which
/// the record shows by signal 9, and for a child behind it that serves, and prints the times of the
/// restart. The killed child's successor ends short and the child behind that one serves: `successor`,
/// `started_us` and `serving_us` are the serving child's, and `first_status_us` is the first `status` line
/// behind the killed child's end, which the child that ended short wrote; `last_status_us` is the killed
/// child's last change of phase. The record opens with a child of an earlier boot under the same
/// incarnation as the killed one, another process, which the note does not name: a word that paired the
/// note by incarnation alone would read that child's end, an exit, and end short. A killed child whose
/// end the record shows as an exit ends the word with status 1; a kill file of an earlier cycle, which
/// names no child of the record, is no kill of this cycle; and a kill file that holds no note, or a state
/// directory with no record, ends the word with status 1.
#[test]
fn supervised_restart_prints_the_restart_s_times_behind_a_kill_and_the_serving_child_without_one() {
    let (files, state, config) = lab_host("exercise-restart", None);
    let (record, note) = (state.join(RECORD_NAME), state.join(KILL_NAME));
    let config = config.to_str().expect("a path of text");
    let run = |appended: &[&str]| {
        let stand = Stand { appended, ..BOUND };
        stood(
            &files,
            &record,
            &stand,
            &["supervised-restart", "--config", config],
        )
    };
    let absent = run(&[]);
    let opens = "kestrike-owner: supervised-restart: the supervisor's record: ";
    assert_eq!((absent.status, absent.out.as_str()), (Some(1), ""));
    assert!(absent.err.starts_with(opens), "{}", absent.err);
    let alone = concat!(
        "start volume=vol-0a incarnation=1 at_us=5000 pid=50 started=20 command=owner run\n",
        "status volume=vol-0a incarnation=1 at_us=5010 phase=Starting\n",
    );
    let serves = "status volume=vol-0a incarnation=1 at_us=5100 phase=Serving\n";
    std::fs::write(&record, alone).expect("the record");
    let sibling = run(&[serves]);
    let printed = "supervised-restart volume=vol-0a serving=1\n";
    assert_eq!(
        (sibling.status, sibling.out.as_str(), sibling.err.as_str()),
        (Some(0), printed, "")
    );
    assert_eq!((sibling.ran.len(), sibling.waits), (0, 1));
    let killed = concat!(
        "start volume=vol-0a incarnation=7 at_us=90 pid=31 started=5 command=owner run\n",
        "end volume=vol-0a incarnation=7 at_us=95 exit=0 label=stopped\n",
        "start volume=vol-0a incarnation=7 at_us=100 pid=41 started=9 command=owner run\n",
        "status volume=vol-0a incarnation=7 at_us=110 phase=Starting\n",
        "status volume=vol-0a incarnation=7 at_us=150 phase=Serving\n",
    );
    let kill = "kill volume=vol-0a incarnation=7 pid=41 start_us=100 before_us=180 after_us=185\n";
    std::fs::write(&record, killed).expect("the record");
    std::fs::write(&note, kill).expect("the kill file");
    let restarted = run(&[
        "end volume=vol-0a incarnation=7 at_us=200 signal=9 label=none\n",
        concat!(
            "start volume=vol-0a incarnation=8 at_us=1300 pid=43 started=12 command=owner run\n",
            "status volume=vol-0a incarnation=8 at_us=1310 phase=Starting\n",
            "end volume=vol-0a incarnation=8 at_us=1400 exit=3 label=rerun\n",
        ),
        concat!(
            "start volume=vol-0a incarnation=9 at_us=2500 pid=44 started=15 command=owner run\n",
            "status volume=vol-0a incarnation=9 at_us=2510 phase=Starting\n",
        ),
        "status volume=vol-0a incarnation=9 at_us=2600 phase=Serving\n",
    ]);
    let printed = concat!(
        "supervised-restart volume=vol-0a killed=7 successor=9 signal_sent_us=180..185 ",
        "end_seen_us=200 started_us=2500 serving_us=2600 last_status_us=150 first_status_us=1310\n",
    );
    assert_eq!(
        (
            restarted.status,
            restarted.out.as_str(),
            restarted.err.as_str()
        ),
        (Some(0), printed, "")
    );
    assert_eq!((restarted.ran.len(), restarted.waits), (0, 4));
    // The same note over a record that the supervisor wrote behind a reset names no child of it.
    std::fs::write(&record, format!("{alone}{serves}")).expect("the record");
    let earlier = run(&[]);
    let printed = "supervised-restart volume=vol-0a serving=1\n";
    assert_eq!(
        (earlier.status, earlier.out.as_str(), earlier.waits),
        (Some(0), printed, 0)
    );
    let exited = "end volume=vol-0a incarnation=7 at_us=200 exit=0 label=stopped\n";
    std::fs::write(&record, format!("{killed}{exited}")).expect("the record");
    let other = run(&[]);
    let line = "kestrike-owner: supervised-restart: the record shows the end of incarnation 7 as \
                Exit(0), and no end by signal 9\n";
    assert_eq!(
        (other.status, other.out.as_str(), other.err.as_str()),
        (Some(1), "", line)
    );
    std::fs::write(&note, kill.replace(" pid=41", "")).expect("the kill file");
    let unread = run(&[]);
    let opens = "kestrike-owner: supervised-restart: the kill file: ";
    assert_eq!((unread.status, unread.out.as_str()), (Some(1), ""));
    assert!(unread.err.starts_with(opens), "{}", unread.err);
    removed([files, state]);
}

/// The case whose child runs the word `kill` over a process of its own.
const KILL_CASE: &str = "supervise_tests::kill_ends_the_child_the_record_names_through_its_descriptor_and_prints_its_note";

/// The word `kill` in a process that runs this case alone. Over a state directory with no record, and over
/// a record whose newest child has ended, it ends with status 1 and one line, and prints nothing. The case
/// then starts a `sleep` and writes a record whose newest child is that process, by its process ID, the
/// tick it started in and its command line as the process table states them. The word ends with status 0
/// and prints the note: the child's volume, incarnation and process ID, the time of its `start` line, and
/// two readings of the boot clock in their order. The process ended by signal 9, and the kill file holds
/// the line the word printed. A second run of the word, over the same record, finds no process under the
/// recorded ID, or another one where the kernel gave the ID out again, and ends with status 1.
fn killed_by_the_word() {
    let (files, state, config) = lab_host("exercise-kill", None);
    let (record, note) = (state.join(RECORD_NAME), state.join(KILL_NAME));
    let config = config.to_str().expect("a path of text");
    let run = || stood(&files, &record, &BOUND, &["kill", "--config", config]);
    let absent = run();
    let opens = "kestrike-owner: kill: the supervisor's record: ";
    assert_eq!((absent.status, absent.out.as_str()), (Some(1), ""));
    assert!(absent.err.starts_with(opens), "{}", absent.err);
    let ended = concat!(
        "start volume=vol-0a incarnation=6 at_us=50 pid=1 started=1 command=owner run\n",
        "end volume=vol-0a incarnation=6 at_us=60 exit=0 label=stopped\n",
    );
    std::fs::write(&record, ended).expect("the record");
    let none = run();
    let line = "kestrike-owner: kill: the supervisor's record shows no child that runs\n";
    assert_eq!(
        (none.status, none.out.as_str(), none.err.as_str()),
        (Some(1), "", line)
    );
    let mut slept = std::process::Command::new("/bin/sleep")
        .arg("600")
        .spawn()
        .expect("a process the record names");
    let pid = slept.id();
    let stat = std::fs::read_to_string(format!("/proc/{pid}/task/{pid}/stat")).expect("the stat");
    // The start tick is the 22nd field, the 20th behind the command name's closing parenthesis.
    let (_, behind) = stat.rsplit_once(')').expect("the command name");
    let tick = behind.split_whitespace().nth(19).expect("the start tick");
    let child = format!(
        "{ended}start volume=vol-0a incarnation=7 at_us=100 pid={pid} started={tick} command=/bin/sleep 600\n"
    );
    std::fs::write(&record, child).expect("the record");
    let killed = run();
    assert_eq!((killed.status, killed.err.as_str()), (Some(0), ""));
    let head = format!("kill volume=vol-0a incarnation=7 pid={pid} start_us=100 before_us=");
    let times = killed
        .out
        .strip_prefix(&head)
        .and_then(|times| times.strip_suffix('\n'));
    let (before, after) = times
        .and_then(|times| times.split_once(" after_us="))
        .unwrap_or_else(|| panic!("the note: {}", killed.out));
    let reading = |time: &str| time.parse::<u64>().expect("a reading of the boot clock");
    assert!(
        0 < reading(before) && reading(before) <= reading(after),
        "{}",
        killed.out
    );
    let end = slept.wait().expect("the process's end");
    assert_eq!(end.signal(), Some(9), "{end:?}");
    assert_eq!(
        std::fs::read_to_string(&note).expect("the kill file"),
        killed.out
    );
    assert_eq!((killed.ran.len(), killed.waits), (0, 0));
    let again = run();
    let refused = [
        "kestrike-owner: kill: the recorded child's descriptor: ",
        "kestrike-owner: kill: the process under the recorded ID is not the recorded child",
    ];
    assert_eq!((again.status, again.out.as_str()), (Some(1), ""));
    assert!(
        refused.iter().any(|opens| again.err.starts_with(opens)),
        "{}",
        again.err
    );
    removed([files, state]);
}

/// `kill` ends the process that the record's newest start names, through a descriptor held to that start's
/// process ID, start tick and command line, and prints the note it wrote ([`killed_by_the_word`]). The
/// kernel crate's case of the kill holds the refusals of another identity and the supervisor's read of
/// the end; this one holds the word's statuses and its two streams.
#[test]
fn kill_ends_the_child_the_record_names_through_its_descriptor_and_prints_its_note() {
    let deadline = Duration::from_secs(60);
    child::run_through(alone, KILL_CASE, deadline, killed_by_the_word);
}
