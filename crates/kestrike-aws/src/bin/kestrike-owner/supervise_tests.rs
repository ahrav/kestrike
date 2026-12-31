//! The cases of the words `supervise`, `status`, `launch` and `page`: the label and the next start each status of
//! `run` names,
//! the command line the supervisor starts an incarnation with, the statuses of a supervision's end, the
//! refusals ahead of the record, the read of a record, a supervision over stub children that end with
//! statuses of `run`, the report a supervision seals over a state directory `init` provisioned, the two
//! duties of the calling process that a process shows: a record write at the
//! file size limit that fails as a write, and a standard error that nobody reads, and the three lines of
//! `launch` over records the cases write and from a copy of the test executable whose file is replaced.
//! Behind them stand the
//! cases of the exercise's four words, `start`, `kill`, `supervised-restart` and `stop`, which read the
//! same record: each runs its word over stand-ins for the unit's service manager, the bind command and the
//! wait between two looks ([`Stand`]), and the wait writes what a supervisor would have written by then, so
//! no wait of them reads a clock. The stand-ins also say which of the record's children run. The kill's
//! case and the case of the process's own word alone start a process, a `sleep` that their record names,
//! and the kill's case takes real readings of the boot clock, which its word prints.
//! The last case is the answer of `page` over a state directory in which the case plays the owner's side by
//! hand.
//!
//! No case starts an owner: the shell's own cases, over stub children, stand in the kernel crate. The seven
//! process cases run a word in a fresh process of this test executable. Two give the word a stub script
//! as its program. In two the test executable is the executable the supervisor starts as its
//! child: it answers the words of `run` as libtest answers an option it does not know, with one line on
//! standard error and a status that is no end of `run`. The last three answer `launch` and `page` through
//! the module's entry with files in the place of the process's two output streams. Beside those seven, the
//! exercise's two process cases run their word in a fresh process of this test executable.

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
use kestrike::bind::supervise::{
    Exited, Failed, KILL_NAME, LABELS, OPEN_NAME, RECORD_NAME, REPORT_NAME, Run, Stopped,
};
use kestrike::bind::{DeviceKind, LOCK_NAME, Mappings, NvmeBinding, OwnerLock};
use kestrike::failover::records::VolumeId;
use kestrike::failover::report::{Ended as Label, Phase, Reader, ReportKey};
use kestrike::host::config::Config;
use kestrike::host::lab::lab_client;
use kestrike::host::link::{Incarnation, STATUS_LEN, Status, encode_status};
use kestrike::net::ownership::Shard;

use crate::exercise::{self, Exercise};
use crate::lab_tests::{lab_host, locking, mapping, record, snapshot};
use crate::run::tests::{
    alone, changed, exposed_to_the_size_signal, file_at_its_limit, filled, heard, one_case_child,
    removed, swapped, words,
};
use crate::run::{ENDS, Words, exited};
use crate::supervise::{
    CYCLE, FAILED, REFUSED, STOPPED, Supervise, ended_as, invoked, launch, own, page_by, status,
};

/// The unit file of the supervisor, beside the binary's crate.
const UNIT: &str = include_str!("../../../kestrike-owner@.service");

/// The one line the shell says over a lab host's state directory that holds the mappings alone: its one
/// read refuses for the host key, and the supervision builds no agent.
const NO_AGENT: &str = "kestrike-owner: supervise: agent none: host key\n";

/// Only a refusal and the cycle's end suppress the next child start.
#[test]
fn each_status_of_run_names_its_label_and_a_refusal_and_a_cycle_s_end_alone_start_no_child() {
    let statuses: Vec<i32> = ENDS
        .iter()
        .map(|(_, status, _)| i32::from(*status))
        .collect();
    assert_eq!(
        statuses,
        (0..=11).chain([13]).collect::<Vec<i32>>(),
        "the table's thirteen statuses"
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
            (13, None, false),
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
                   file, its host or a value of its start: no next child is started, and the next start follows its \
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
    let usage = "usage: kestrike-owner supervise --config FILE\n       kestrike-owner status --config FILE\n       \
                 kestrike-owner launch --config FILE\n       \
                 kestrike-owner page --config FILE --run NAME --at open|close\n       \
                 kestrike-owner ends --config FILE\n";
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
/// The first has taken the supervisor's lock, so it makes its one read ahead of the stop: over a state
/// directory with no host key it says the refused read's line and leaves the owner lock's file. The second
/// is refused ahead of the read and says its refusal alone.
/// The case holds the directory's lock as a supervisor does, on a descriptor of the directory, and the
/// supervision behind the held lock has its stop asked as well: a word that went on behind a held lock would
/// find the stop, end with status 0 and say the read's line.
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
    assert_eq!(supervised(true), (0, NO_AGENT.to_owned()));
    assert!(state.join(LOCK_NAME).exists(), "the owner lock's file");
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

#[test]
fn supervise_refuses_a_mappings_record_that_other_users_can_write_ahead_of_its_record_and_its_first_child()
 {
    use std::os::unix::fs::MetadataExt;
    let _locks = locking();
    let mode = |path: &Path, bits| {
        let bits = std::fs::Permissions::from_mode(bits);
        std::fs::set_permissions(path, bits).expect("the entry's mode");
    };
    // The line the shell says over each row's directory, which holds the mappings alone: its one read
    // refuses, for a state directory that others can read or for the host key, and builds no agent.
    let open = "kestrike-owner: supervise: agent none: state directory\n";
    for (row, directory, said) in [
        ("supervise-ruled-0755", 0o755, open),
        ("supervise-ruled-0700", 0o700, NO_AGENT),
    ] {
        let (files, state, config) = lab_host(row, None);
        let loaded = Config::load(&config).expect("the configuration");
        let supervised = || {
            let (stop, mut err) = (AtomicBool::new(true), Vec::new());
            let word = Supervise {
                program: Path::new("/nonexistent/kestrike-owner"),
                stop: &stop,
                err: &mut err,
            };
            let ended = word.run(&config, &loaded);
            (ended, String::from_utf8(err).expect("lines of text"))
        };
        let mappings = state.join("mappings");
        mode(&state, directory);
        mode(&mappings, 0o666);
        let owner = std::fs::metadata(&mappings).expect("the mappings").uid();
        let refused = format!(
            "kestrike-owner: supervise: the mappings: Io(Custom {{ kind: InvalidData, error: Unruled \
             {{ path: \"{}\", owner: {owner}, mode: 0666 }} }})\n",
            mappings.display()
        );
        assert_eq!(supervised(), (1, refused), "{row}");
        let record = state.join(RECORD_NAME);
        let made = std::fs::symlink_metadata(&record).map_err(|error| error.kind());
        assert_eq!(
            made.err(),
            Some(io::ErrorKind::NotFound),
            "{row}: the refusal stands ahead of the supervisor's record"
        );
        mode(&mappings, 0o600);
        assert_eq!(
            supervised(),
            (0, said.to_owned()),
            "{row}: a record of mode 0600 passes to the stop request"
        );
        assert_eq!(std::fs::read(&record).expect("the record"), b"", "{row}");
        removed([files, state]);
    }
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
        // The state directory holds no host key, so the shell's first line is the refused read's, whole and
        // once, and the case is handed what the word said behind it.
        let said = String::from_utf8(err).expect("a line of text");
        let behind = said.strip_prefix(NO_AGENT).map(str::to_owned);
        let behind =
            behind.unwrap_or_else(|| panic!("the first line is not the refused read's: {said}"));
        assert!(
            !behind.contains(NO_AGENT),
            "the refused read's line twice: {said}"
        );
        (ended, behind, written)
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
/// An entry that handed `status` to no module would, behind its signals' setting, refuse the command line
/// with status 2 and print neither `no start` nor `no end`, where the case requires status 0 and both lines
/// on standard output. The child's deadline runs from its start.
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
    one_case_child();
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

/// The case whose child supervises over state directories that `init` provisioned.
const SEALED_CASE: &str = "supervise_tests::a_supervision_seals_its_host_s_report_where_the_state_directory_s_assignment_verifies_and_none_where_it_does_not";

/// The word over two state directories that `init` provisioned, each with one stub child that ends its
/// store cycle, in a process that runs this case alone. Over the first the shell's one read passes: the
/// shell builds its agent under the lab build's gate and says no line of its own, and the report file
/// holds a seal that the report's reader accepts under the key derived from the directory's host key.
/// The report's writer is the host that the lab client hands its holder over the same directory, so the
/// shell's host number is the lab holder's. Over the second, whose host key was replaced behind `init`,
/// the assignment does not verify: the shell says the refusal's class, supervises its child as over the
/// first, and no report file stands.
fn sealed() {
    let provisioned = |row: &str| {
        let (files, state, config) = lab_host(row, None);
        let loaded = Config::load(&config).expect("the configuration");
        let words = ["init", "--config", config.to_str().expect("a path of text")];
        let attachment = Some(loaded.attachment.as_str());
        let (status, _, said) = crate::lab_tests::invoked(&words, attachment);
        assert_eq!((status, said.as_str()), (Some(0), ""), "init over {row}");
        (files, state, config, loaded)
    };
    let supervised = |files: &Path, config: &Path, loaded: &Config| {
        let program = stub(files, "cycle", "9");
        let (stop, mut err) = (AtomicBool::new(false), Vec::new());
        let word = Supervise {
            program: &program,
            stop: &stop,
            err: &mut err,
        };
        let ended = word.run(config, loaded);
        (ended, String::from_utf8(err).expect("lines of text"))
    };
    let ending =
        "kestrike-owner: supervise: the child ended with status 9, the end of its store cycle";
    let (files, state, config, loaded) = provisioned("supervise-sealed");
    let (ended, said) = supervised(&files, &config, &loaded);
    assert!(ended == 9 && said.starts_with(ending), "{ended}: {said}");
    let key = std::fs::read(state.join("host.key")).expect("the host key");
    let key: [u8; 32] = key.try_into().expect("a key's length");
    let sealed = std::fs::read(state.join(REPORT_NAME)).expect("the report file");
    let report = Reader::default()
        .accept(&sealed, |_| Some(ReportKey::derive(&key)))
        .expect("the report's reader accepts the file");
    let mappings = Mappings::ruled_at(&state).expect("the mappings");
    let nvme = mappings.nvme.expect("the mappings' volume");
    let mut lock = OwnerLock::acquire(&state).expect("the owner lock");
    let holder = lab_client(&mut lock, &nvme, 0).map(|(_, _, (_, host, _))| host);
    assert_eq!(holder, Ok(report.writer.host));
    drop(lock);
    removed([files, state]);
    let (files, state, config, loaded) = provisioned("supervise-unsealed");
    std::fs::write(state.join("host.key"), [0x24; 32]).expect("another host key");
    let (ended, said) = supervised(&files, &config, &loaded);
    let refused = "kestrike-owner: supervise: agent none: verification\n";
    let behind = said.strip_prefix(refused);
    assert!(
        ended == 9 && behind.is_some_and(|behind| behind.starts_with(ending)),
        "{ended}: {said}"
    );
    assert!(!state.join(REPORT_NAME).exists(), "a report file");
    removed([files, state]);
}

/// A supervision over a state directory whose assignment verifies builds its host agent under the lab
/// build's gate and seals its host's report, and one over a state directory whose assignment does not
/// verify builds none and says so ([`sealed`]): the word hands the shell the configuration's attachment as
/// its instance. A word that named another instance would end the first supervision's read as `instance`
/// and leave no report file, and a shell whose agent ran under another host number than the lab holder's
/// would seal a report of another writer.
#[test]
fn a_supervision_seals_its_host_s_report_where_the_state_directory_s_assignment_verifies_and_none_where_it_does_not()
 {
    let deadline = Duration::from_secs(60);
    child::run_through(alone, SEALED_CASE, deadline, sealed);
}

/// The case whose child answers `launch` over the records it writes.
const LAUNCH_CASE: &str = "supervise_tests::launch_prints_the_answering_image_the_newest_start_and_the_file_it_would_start_each_by_a_digest_or_unread";
/// The case whose child starts copies of this executable that answer `launch` ahead of and behind the
/// replacement of the copy's file.
const REPLACED_CASE: &str = "supervise_tests::launch_reads_the_file_at_its_path_anew_and_keeps_the_digest_the_newest_start_recorded";
/// The variable that tells a copy of this executable which answers of [`REPLACED_CASE`] are its own: the
/// round's name, a colon and the configuration's path.
const ROUND: &str = "KESTRIKE_LAUNCH_ROUND";

/// The SHA-256 of `bytes` as 64 lowercase hexadecimal digits, by the hash crate over bytes the case read or
/// wrote itself, and by no code of the word.
fn hex_of(bytes: &[u8]) -> String {
    use sha2::{Digest, Sha256};
    let digest = Sha256::digest(bytes);
    digest.iter().map(|byte| format!("{byte:02x}")).collect()
}

/// What the module's entry answers for `line` while `out` stands in the place of the process's standard
/// output and a file of `files` in the place of its standard error: the word's status and what it said.
fn answered_over(out: &std::fs::File, files: &Path, line: &[&str]) -> (Option<u8>, String) {
    let said = files.join("said");
    let err = std::fs::File::create(&said).expect("a file");
    let answer = {
        let _out = swapped(out.as_fd(), io::stdout().as_fd());
        let _err = swapped(err.as_fd(), io::stderr().as_fd());
        invoked(&words(line))
    };
    let said = std::fs::read_to_string(&said).expect("lines of text");
    (answer, said)
}

/// What the module's entry answers for `line` with a file of `files` in the place of each of the process's
/// two output streams: the word's status, what it printed and what it said.
fn answered_into_files(files: &Path, line: &[&str]) -> (Option<u8>, String, String) {
    let printed = files.join("printed");
    let out = std::fs::File::create(&printed).expect("a file");
    let (answer, said) = answered_over(&out, files, line);
    let printed = std::fs::read_to_string(&printed).expect("lines of text");
    (answer, printed, said)
}

/// The names of the entries of `dir`, in their order.
fn entries(dir: &Path) -> Vec<std::ffi::OsString> {
    let read = std::fs::read_dir(dir).expect("the directory");
    let mut names: Vec<_> = read
        .map(|entry| entry.expect("an entry").file_name())
        .collect();
    names.sort();
    names
}

/// `path` as `launch` prints a path behind `path=`: its bytes in the spelling of `escape_ascii`, which the
/// case applies itself, so a checkout whose path holds a quote, a backslash or a byte outside ASCII is
/// expected as the word spells it.
fn spelled(path: &Path) -> String {
    use std::os::unix::ffi::OsStrExt;

    path.as_os_str().as_bytes().escape_ascii().to_string()
}

/// `launch` over the records the case writes, in a child that reads its own two streams. Each answer is
/// three lines on standard output and nothing on standard error. The first line states the SHA-256 of this
/// executable, as the case hashes the file's bytes, and the third the same digest under this executable's
/// path, the file a supervisor of this program would start. The second line is read from the record, beside
/// a holder of the supervisor's lock:
///
/// - no record: `unread` with the open's error, status 1, and no record is made;
/// - a record with no `start` line, empty or an `end` alone: `unread`, since no complete start stands in
///   the part of the record that the word examined, status 1;
/// - a start of the form before the field: its incarnation and its pid with `unread`, status 1;
/// - a start with its field: the digest the line states, status 0;
/// - a start whose field reads `unread`, or holds 63 digits: `unread`, status 1;
/// - a start of the earlier form whose command line holds the field's text, inside it or as its first
///   word: `unread`, status 1, where a reader that searched the line for the field would print a digest
///   that no supervisor read;
/// - a start with its field whose command line holds the field's text with another digest: the field's
///   digest, status 0, where a reader that took the line's last such text would print the command line's,
///   and one that read a line with two such texts as a start with no digest would print `unread`;
/// - a later start of the earlier form behind a start with a digest: the later start with `unread`, and a
///   later start with a digest of its own: that digest, where a reader that kept the last digest it read
///   would print the earlier start's;
/// - a torn tail, a `start` line with another digest and no line feed, and a part of such a line that a
///   carriage return and a line feed close: the whole line ahead of it, with its digest, status 0.
///
/// A command line of another form ends with status 2 and the usage, and one whose configuration does not
/// load with status 2 and the word's line, each with nothing printed. On a standard output opened for
/// reading alone the word ends with status 1 and the line that names the stream. The state directory holds
/// the mappings and the record as the case wrote it behind every answer: the word writes nothing there.
fn launched() {
    one_case_child();
    let (files, state, config) = lab_host("launch", None);
    let config = config.to_str().expect("a path of text");
    let line = ["launch", "--config", config];
    let own = std::env::current_exe().expect("this executable's path");
    let image = hex_of(&std::fs::read(&own).expect("this executable's bytes"));
    let answering = format!("answering executable-sha256={image}\n");
    let would = format!(
        "would-start executable-sha256={image} path={}\n",
        spelled(&own)
    );
    let answer = |newest: &str, status: u8| {
        let printed = format!("{answering}{newest}{would}");
        (Some(status), printed, String::new())
    };
    let held = std::fs::File::open(&state).expect("the state directory");
    held.lock().expect("the supervisor's lock");
    let mappings = entries(&state);
    let absent = io::Error::from_raw_os_error(libc::ENOENT);
    let unread =
        format!("newest-start executable-sha256=unread cause=the supervisor's record: {absent}\n");
    assert_eq!(answered_into_files(&files, &line), answer(&unread, 1));
    assert_eq!(entries(&state), mappings, "no record is made");
    let (first, second) = ("ab".repeat(32), "cd".repeat(32));
    let start = |incarnation: u32, pid: u32, own: &str| {
        format!("start volume={VOLUME} incarnation={incarnation} at_us=100 pid={pid} {own}\n")
    };
    let stated = |digest: &str| format!("started=9 executable-sha256={digest} command=owner run");
    let end = format!("end volume={VOLUME} incarnation=7 at_us=120 exit=5 label=deposed\n");
    let newest = |incarnation: u32, pid: u32, digest: Option<&str>| {
        let digest = digest.map_or_else(
            || "unread cause=the start's line states no digest".to_owned(),
            str::to_owned,
        );
        format!(
            "newest-start volume={VOLUME} incarnation={incarnation} pid={pid} \
             executable-sha256={digest}\n"
        )
    };
    let none = "newest-start executable-sha256=unread cause=no complete start stands in the part of the \
                record that the word examined\n";
    let earlier = "started=9 command=owner run";
    let torn = start(8, 43, &stated(&second));
    let rows = [
        ("an empty record", String::new(), none.to_owned(), 1),
        ("an end alone", end.clone(), none.to_owned(), 1),
        (
            "a start of the form before the field",
            start(7, 41, earlier),
            newest(7, 41, None),
            1,
        ),
        (
            "a start with its field",
            start(7, 41, &stated(&first)),
            newest(7, 41, Some(&first)),
            0,
        ),
        (
            "a start whose image was not read",
            start(7, 41, &stated("unread")),
            newest(7, 41, None),
            1,
        ),
        (
            "a field of 63 digits",
            start(7, 41, &stated(&first[1..])),
            newest(7, 41, None),
            1,
        ),
        (
            "the field's text inside the command line",
            start(
                7,
                41,
                &format!("started=9 command=owner executable-sha256={second} run"),
            ),
            newest(7, 41, None),
            1,
        ),
        (
            "the field's text as the command line's first word",
            start(
                7,
                41,
                &format!("started=9 command=executable-sha256={second}"),
            ),
            newest(7, 41, None),
            1,
        ),
        (
            "the field with one digest and its text with another inside the command line",
            start(
                7,
                41,
                &format!(
                    "started=9 executable-sha256={first} command=owner executable-sha256={second} run"
                ),
            ),
            newest(7, 41, Some(&first)),
            0,
        ),
        (
            "a later start of the earlier form",
            [
                start(7, 41, &stated(&first)),
                end.clone(),
                start(8, 43, earlier),
            ]
            .concat(),
            newest(8, 43, None),
            1,
        ),
        (
            "a later start with a digest of its own",
            [
                start(7, 41, &stated(&first)),
                end.clone(),
                start(8, 43, &stated(&second)),
            ]
            .concat(),
            newest(8, 43, Some(&second)),
            0,
        ),
        (
            "a torn tail",
            [start(7, 41, &stated(&first)), torn.trim_end().to_owned()].concat(),
            newest(7, 41, Some(&first)),
            0,
        ),
        (
            "a part of a line that a carriage return closes",
            [
                start(7, 41, &stated(&first)),
                format!("{}\r\n", &torn[..torn.len() - 5]),
            ]
            .concat(),
            newest(7, 41, Some(&first)),
            0,
        ),
    ];
    let record = state.join(RECORD_NAME);
    for (row, bytes, read, status) in &rows {
        std::fs::write(&record, bytes).expect("the record");
        assert_eq!(
            answered_into_files(&files, &line),
            answer(read, *status),
            "{row}"
        );
        assert_eq!(
            std::fs::read_to_string(&record).expect("the record"),
            *bytes,
            "{row}"
        );
    }
    let unwritable = std::fs::File::open(config).expect("a descriptor opened for reading alone");
    let refused = io::Error::from_raw_os_error(libc::EBADF);
    let said = format!("kestrike-owner: launch: standard output: {refused}\n");
    assert_eq!(answered_over(&unwritable, &files, &line), (Some(1), said));
    let usage = "usage: kestrike-owner supervise --config FILE\n       kestrike-owner status --config FILE\n       \
                 kestrike-owner launch --config FILE\n       \
                 kestrike-owner page --config FILE --run NAME --at open|close\n       \
                 kestrike-owner ends --config FILE\n";
    for form in [
        &["launch"][..],
        &["launch", "--config"],
        &["launch", "--state", config],
        &["launch", "--config", config, "more"],
    ] {
        let refused = (Some(2), String::new(), usage.to_owned());
        assert_eq!(answered_into_files(&files, form), refused, "{form:?}");
    }
    let unloaded = "kestrike-owner: launch: the configuration is refused: File(Relative)\n";
    assert_eq!(
        answered_into_files(&files, &["launch", "--config", "relative.conf"]),
        (Some(2), String::new(), unloaded.to_owned())
    );
    let mut stands = mappings;
    stands.push(RECORD_NAME.into());
    stands.sort();
    assert_eq!(entries(&state), stands, "the mappings and the record alone");
    drop(held);
    removed([files, state]);
}

/// `launch` prints three lines, the answering executable's digest, the newest start of the record with the
/// digest its line states, and the digest of the file at this executable's path, each a digest or `unread`
/// with its cause ([`launched`]). At a head whose entry knows no such word the entry answers nothing and the
/// case fails at its first answer. A word that took a digest from anywhere in a `start` line, kept an
/// earlier start's digest for a later start, read a part of a line as a line, or printed a digest where the
/// line states none fails at that row. The child's deadline runs from its start.
#[test]
fn launch_prints_the_answering_image_the_newest_start_and_the_file_it_would_start_each_by_a_digest_or_unread()
 {
    let deadline = Duration::from_secs(60);
    child::run_through(alone, LAUNCH_CASE, deadline, launched);
}

/// Writes `bytes` as a new file at `path` that its user may read, write and execute, and closes it.
fn executable(path: &Path, bytes: &[u8]) {
    use std::os::unix::fs::OpenOptionsExt;
    let mut options = std::fs::OpenOptions::new();
    let file = options.write(true).create_new(true).mode(0o700).open(path);
    io::Write::write_all(&mut file.expect("a new file"), bytes).expect("the file's bytes");
}

/// Starts the copy `copy` of this executable on this case, as this child was started, with `round` as the
/// copy's round, and requires that it ran the round's body and passed.
fn copied(copy: &Path, round: &str, config: &str) {
    let ran = {
        let _alone = crate::lab_tests::spawning();
        std::process::Command::new(copy)
            .args(std::env::args_os().skip(1))
            .env(ROUND, format!("{round}:{config}"))
            .stdin(std::process::Stdio::null())
            .output()
    };
    let ran = ran.expect("the copy starts");
    let (out, err) = (
        String::from_utf8_lossy(&ran.stdout),
        String::from_utf8_lossy(&ran.stderr),
    );
    let passed = ran.status.success() && out.contains(&format!("the round {round} held"));
    assert!(passed, "{round}: {:?}\n{out}\n{err}", ran.status);
}

/// The answers of a copy of this executable in the round `round`, over the configuration `config`, whose
/// record's newest start states the digest of the file the first copy was.
///
/// In the round `first` the copy's file is that file. All three lines state its digest, the third under the
/// copy's path, and the status is 0. The copy then renames a file of other bytes over its own path and
/// answers again: the kernel now names this process's executable by a path that holds no file, so the
/// third line reads `unread` under that path and the status is 1, while the first line still states the
/// digest of the image the process runs and the second the digest the record states. A word that printed
/// its image's digest for the file at the path, or the path's for its image, fails there.
///
/// The round `second` runs in a process started from the replaced file: the first and the third line state
/// that file's digest and the second line keeps the digest the record states, that of the file without its
/// last byte, with status 0. A word that printed for the newest start the digest of the file that stands at
/// the path now fails there.
fn copy_s_round(round: &str, config: &str) {
    let files = Path::new(config)
        .parent()
        .expect("the configuration's directory");
    let line = ["launch", "--config", config];
    let own = std::env::current_exe().expect("this executable's path");
    let bytes = std::fs::read("/proc/self/exe").expect("this executable's bytes");
    let image = hex_of(&bytes);
    let recorded = match round {
        "first" => image.clone(),
        _ => hex_of(&bytes[..bytes.len() - 1]),
    };
    assert_eq!(round == "first", recorded == image, "{round}");
    let answering = format!("answering executable-sha256={image}\n");
    let newest =
        format!("newest-start volume={VOLUME} incarnation=7 pid=41 executable-sha256={recorded}\n");
    let would = format!(
        "would-start executable-sha256={image} path={}\n",
        spelled(&own)
    );
    assert_eq!(
        answered_into_files(files, &line),
        (
            Some(0),
            format!("{answering}{newest}{would}"),
            String::new()
        ),
        "{round}"
    );
    if round == "first" {
        let other = own.with_extension("other");
        executable(&other, &[bytes.as_slice(), b"\n"].concat());
        std::fs::rename(&other, &own).expect("the replacement");
        let gone = std::env::current_exe().expect("this executable's path");
        assert_ne!(
            gone, own,
            "premise: the kernel names the replaced file otherwise"
        );
        let would = format!(
            "would-start executable-sha256=unread cause=no regular file there could be read path={}\n",
            spelled(&gone)
        );
        assert_eq!(
            answered_into_files(files, &line),
            (
                Some(1),
                format!("{answering}{newest}{would}"),
                String::new()
            ),
            "behind the replacement"
        );
    }
    child::report(&format!("the round {round} held"));
}

/// The orchestration of [`REPLACED_CASE`], and in a copy of this executable that copy's round. The child
/// writes a copy of this executable into the lab host's files and a record whose newest start states that
/// file's digest, starts the copy for the round `first`, which replaces the copy's file, and then starts
/// the file that stands at the copy's path for the round `second` ([`copy_s_round`]).
fn replaced() {
    one_case_child();
    if let Some(round) = std::env::var_os(ROUND) {
        let round = round.into_string().expect("a round of text");
        let (round, config) = round.split_once(':').expect("a round and a configuration");
        return copy_s_round(round, config);
    }
    let (files, state, config) = lab_host("launch-replaced", None);
    let config = config.to_str().expect("a path of text");
    let bytes = std::fs::read("/proc/self/exe").expect("this executable's bytes");
    let copy = files.join("kestrike-owner");
    executable(&copy, &bytes);
    let record = format!(
        "start volume={VOLUME} incarnation=7 at_us=100 pid=41 started=9 executable-sha256={} \
         command=owner run\n",
        hex_of(&bytes)
    );
    std::fs::write(state.join(RECORD_NAME), record).expect("the record");
    copied(&copy, "first", config);
    let stands = std::fs::read(&copy).expect("the file at the copy's path");
    assert_eq!(stands, [bytes.as_slice(), b"\n"].concat());
    copied(&copy, "second", config);
    removed([files, state]);
}

/// `launch` reads the file at its executable's path anew at each answer, apart from the image it runs, and
/// keeps for the newest start the digest that start's line states ([`replaced`]). A file replaced at the
/// path shows as another digest on the third line of a process started from it, and as `unread` on that
/// line of a process that still runs the earlier file, while the second line states the recorded digest in
/// both. The child's deadline runs from its start.
#[test]
fn launch_reads_the_file_at_its_path_anew_and_keeps_the_digest_the_newest_start_recorded() {
    let deadline = Duration::from_secs(120);
    child::run_through(alone, REPLACED_CASE, deadline, replaced);
}

/// What `launch` answers for the words `line` behind its name where the lookup of this executable's path
/// gave `next`: the word's status, what it printed into a file of `files` and what it said.
fn launched_at(files: &Path, line: &[&str], next: io::Result<PathBuf>) -> (u8, String, String) {
    let printed = files.join("printed");
    let out = std::fs::File::create(&printed);
    let mut said = Vec::new();
    let status = launch(&words(line), next, out, &mut said);
    let printed = std::fs::read(&printed).expect("the printed lines");
    let text = |bytes: Vec<u8>| String::from_utf8_lossy(&bytes).into_owned();
    (status, text(printed), text(said))
}

/// Writes a record of one start whose line states `digest` into the state directory `state`, and returns
/// the second line `launch` prints for it.
fn recorded_start(state: &Path, digest: &str) -> String {
    let record = format!(
        "start volume={VOLUME} incarnation=7 at_us=100 pid=41 started=9 executable-sha256={digest} \
         command=owner run\n"
    );
    std::fs::write(state.join(RECORD_NAME), record).expect("the record");
    format!("newest-start volume={VOLUME} incarnation=7 pid=41 executable-sha256={digest}\n")
}

/// One answer of `launch` states three different digests, each of the thing its line names: the image that
/// answers, as the case hashes this executable's bytes; the digest the record's newest start states; and
/// the bytes the case wrote at the path the lookup gave, a readable file that is neither of the two. A word
/// that printed the answering image's digest for every candidate it could read, or the recorded digest in
/// the candidate's place, fails at that line.
#[test]
fn launch_states_three_different_digests_in_one_answer_each_of_the_thing_its_line_names() {
    use std::os::unix::ffi::OsStrExt;

    let (files, state, config) = lab_host("launch-three", None);
    let line = ["--config", config.to_str().expect("a path of text")];
    let image = hex_of(&std::fs::read("/proc/self/exe").expect("this executable's bytes"));
    let recorded = "ab".repeat(32);
    let newest = recorded_start(&state, &recorded);
    let candidate = files.join("candidate");
    let bytes = b"the bytes of another program\n";
    std::fs::write(&candidate, bytes).expect("the candidate");
    let next = hex_of(bytes);
    assert!(
        image != recorded && recorded != next && next != image,
        "premise: three different digests"
    );
    let lines = format!(
        "answering executable-sha256={image}\n{newest}would-start executable-sha256={next} path={}\n",
        candidate.as_os_str().as_bytes().escape_ascii()
    );
    assert_eq!(
        launched_at(&files, &line, Ok(candidate)),
        (0, lines, String::new())
    );
    removed([files, state]);
}

/// The third line of `launch` is one line whatever bytes the path holds, and two different paths print
/// differently. The path stands behind `path=` in the spelling of `escape_ascii`: a line feed as `\n`, a
/// carriage return as `\r`, a backslash as `\\` and a byte outside ASCII as `\x` and two hexadecimal
/// digits, which the case spells by hand for each name. The names are one that holds a line feed and the
/// text of a line of the word, one that holds a carriage return and a backslash, and two that differ in one
/// byte outside UTF-8. A word that printed the path as it stands would print four lines for the first,
/// and for the last two the same path field, under digests that still differ. A directory at the path
/// reads `unread` with the cause of a path that names no regular file. A lookup that failed with a text
/// that holds a line feed, a carriage return and the text ` path=` prints its cause on one line, the line
/// feed and the carriage return each as a space, and no path behind it: the line ends with the cause. A
/// word that wrote the line feed alone as a space would leave the carriage return in the line.
#[test]
fn launch_prints_its_third_line_as_one_line_whatever_bytes_the_path_and_the_cause_hold() {
    use std::os::unix::ffi::{OsStrExt, OsStringExt};

    let (files, state, config) = lab_host("launch-path", None);
    let line = ["--config", config.to_str().expect("a path of text")];
    let image = hex_of(&std::fs::read("/proc/self/exe").expect("this executable's bytes"));
    let head = format!(
        "answering executable-sha256={image}\n{}",
        recorded_start(&state, &"ab".repeat(32))
    );
    let directory = files.as_os_str().as_bytes().escape_ascii().to_string();
    let names: [(&[u8], &str); 4] = [
        (b"a\nwould-start b", r"a\nwould-start b"),
        (b"a\rb\\c", r"a\rb\\c"),
        (b"twin\xfe", r"twin\xfe"),
        (b"twin\xff", r"twin\xff"),
    ];
    for (name, spelled) in names {
        let candidate = files.join(std::ffi::OsString::from_vec(name.to_vec()));
        std::fs::write(&candidate, name).expect("the candidate");
        let third = format!(
            "would-start executable-sha256={} path={directory}/{spelled}\n",
            hex_of(name)
        );
        assert_eq!(
            launched_at(&files, &line, Ok(candidate)),
            (0, format!("{head}{third}"), String::new()),
            "{spelled}"
        );
    }
    let third = format!(
        "would-start executable-sha256=unread cause=no regular file there could be read \
         path={directory}\n"
    );
    assert_eq!(
        launched_at(&files, &line, Ok(files.clone())),
        (1, format!("{head}{third}"), String::new()),
        "a directory at the path"
    );
    let failed = io::Error::other("a lookup's refusal\nof two lines\rand the text path=/elsewhere");
    let third = "would-start executable-sha256=unread cause=this executable's path: a lookup's refusal of \
                 two lines and the text path=/elsewhere\n";
    assert_eq!(
        launched_at(&files, &line, Err(failed)),
        (1, format!("{head}{third}"), String::new()),
        "a lookup that failed"
    );
    removed([files, state]);
}

/// The stand-ins one run of an exercise word acts on, in place of the bind command, the unit's service
/// manager, the process table and the supervisor that writes the record while the word waits.
struct Stand<'s> {
    /// What the bind command's run returns: the wait status the kernel states for its end and its first
    /// line, or `None` for a program that does not start.
    bind: Option<(i32, &'s str)>,
    /// The unit's active state at each look; the last one repeats. [`UNSEEN`] stands for a look that fails.
    states: &'s [&'s str],
    /// The text each wait appends to the supervisor's record; a wait behind the last appends nothing.
    appended: &'s [&'s str],
    /// The process IDs of the record's children whose processes do not run; each other child's does.
    gone: &'s [u32],
    /// Whether the service manager refuses a start and a stop of the unit.
    unasked: bool,
    /// The count of writes standard output takes; it refuses each write behind them.
    taken: usize,
}

/// A unit that reads `active` beside a bind command that ends at status 0 with the line `bound`, and a
/// record whose every child's process runs.
const BOUND: Stand<'static> = Stand {
    bind: Some((0, "bound")),
    states: &["active"],
    appended: &[],
    gone: &[],
    unasked: false,
    taken: usize::MAX,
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

/// A standard output that takes a count of writes whole and refuses each write behind them, as a device
/// that filled does.
struct Taking(usize, Vec<u8>);

impl io::Write for Taking {
    fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
        let Some(left) = self.0.checked_sub(1) else {
            return Err(io::ErrorKind::StorageFull.into());
        };
        self.0 = left;
        self.1.extend_from_slice(bytes);
        Ok(bytes.len())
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
/// The entry of a stand-in's states at which the service manager refuses the look.
const UNSEEN: &str = "a look that fails";
/// The most waits a word takes over a stand-in: above the 1240 looks of `stop`, so a word that would wait
/// on fails its case in place of holding it.
const WAITS: usize = 2000;

/// Runs the exercise word of the command line `line` over `stand`, with `units` as the unit's
/// configuration directory and `record` as the supervisor's record that the waits append to.
fn stood(units: &Path, record: &Path, stand: &Stand<'_>, line: &[&str]) -> Stood {
    let ran = RefCell::new(Vec::new());
    let (looks, waits) = (Cell::new(0), Cell::new(0));
    // A trace joins a command's words with spaces, so a word that holds one would read as two.
    let spaced = |word: &str| word.contains(' ');
    let systemctl = |words: &[&str]| {
        assert!(!words.iter().copied().any(spaced), "{words:?}");
        ran.borrow_mut()
            .push(format!("systemctl {}", words.join(" ")));
        match words {
            ["show", ..] => {
                let at = looks.get().min(stand.states.len().saturating_sub(1));
                looks.set(looks.get() + 1);
                match stand.states[at] {
                    UNSEEN => Err(io::Error::other("Failed to connect to bus")),
                    state => Ok(format!("{state}\n")),
                }
            }
            _ if stand.unasked => Err(io::Error::other("Failed to connect to bus")),
            _ => Ok(String::new()),
        }
    };
    let bind = |program: &OsStr, words: &[OsString]| {
        let mut command = vec![program.to_string_lossy()];
        command.extend(words.iter().map(|word| word.to_string_lossy()));
        assert!(!command.iter().any(|word| spaced(word)), "{command:?}");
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
        assert!(
            waits.get() < WAITS,
            "{line:?} waits on behind {WAITS} waits"
        );
        if let Some(lines) = stand.appended.get(waits.get()) {
            let mut written = std::fs::read(record).unwrap_or_default();
            written.extend_from_slice(lines.as_bytes());
            std::fs::write(record, written).expect("the record");
        }
        waits.set(waits.get() + 1);
        Ok(())
    };
    let running = |run: &Run| !stand.gone.contains(&run.start.pid);
    let (mut out, mut err) = (Taking(stand.taken, Vec::new()), Vec::new());
    let status = {
        let mut exercise = Exercise {
            units,
            systemctl: &systemctl,
            bind: &bind,
            running: &running,
            pause: &pause,
            out: &mut out,
            err: &mut err,
        };
        exercise.invoked(&words(line))
    };
    Stood {
        status,
        out: String::from_utf8(out.1).expect("lines of text"),
        err: String::from_utf8(err).expect("lines of text"),
        ran: ran.into_inner(),
        waits: waits.get(),
    }
}

/// WORDS-RUN-NOTHING-REFUSED: each of the four words ends with status 2 and runs nothing, neither the bind
/// command nor a request of the unit nor a wait, for a command line of another form, with the usage text;
/// for a `start` whose bind program is no absolute path, the same; for a `start` or a `stop` whose FILE
/// is a configuration that loads and is no `<i>.conf` of the unit's directory, by its place or by its
/// ending, `owner.bak` and `owner` in that directory among them, or whose stem holds a letter no unit's
/// name takes, with the line that says so; for a configuration that does not open, with the loader's own
/// cause for that; and for a configuration that is refused, one whose key file stands under the kill
/// file's name in its state directory among them, with the loader's refusal. A first word that is none of
/// the four is no word of the exercise. A `start` that ran its bind command ahead of these would bind a
/// volume for a unit it then refuses to name. No refused word writes: the three hosts' configuration and
/// state directories read behind the last row as they read ahead of the first. The usage text ends with
/// the six statuses as the case states them, and holds the count of looks of `stop` as the module's
/// constant has it; the two values of the module that restate the unit file stand beside its lines: the
/// directory of the configuration its `ExecStart` reads, and a bound of `stop` of twice its stop timeout
/// and ten seconds.
#[test]
fn a_refused_command_line_file_or_bind_program_ends_each_word_of_the_exercise_with_status_2_and_runs_nothing()
 {
    let (files, state, config) = lab_host("exercise-refused", None);
    let (other_files, other_state, elsewhere) = lab_host("exercise-elsewhere", None);
    let record = state.join(RECORD_NAME);
    let run = |units: &Path, line: &[&str]| stood(units, &record, &BOUND, line);
    let config = config.to_str().expect("a path of text");
    let usage = format!("{}\n", exercise::usage());
    let statuses = concat!(
        "\nstatuses:\n",
        "  0  the word did what its form states\n",
        "  1  the word ended short behind a configuration it accepted; a kill that ends so sent no signal, and a start whose report of the bind was refused ends so with the unit not asked for, whatever the bind's status was\n",
        "  2  the command line or the configuration is refused, and nothing was run\n",
        "  3  start: the bind command's status was not 0, and the unit was not asked for\n",
        "  4  stop: the unit reads failed, or did not read inactive in 1240 looks a quarter of a second apart\n",
        "  5  kill: the signal was sent, and the kill file's write was not confirmed or standard output refused the note\n",
    );
    assert!(usage.ends_with(statuses), "{usage}");
    let read = format!(" --config {}/%i.conf\n", exercise::UNITS);
    assert_eq!(UNIT.matches(&read).count(), 1, "{read}");
    assert_eq!(UNIT.matches("\nTimeoutStopSec=150\n").count(), 1);
    let looks = format!(" in {} looks a quarter", exercise::STOP_LOOKS);
    assert_eq!(usage.matches(&looks).count(), 1, "{looks}");
    assert_eq!(u64::from(exercise::STOP_LOOKS) * 250, (2 * 150 + 10) * 1000);
    let spaced = files.join("owner 1.conf");
    std::fs::copy(config, &spaced).expect("a second name of the configuration");
    let (backup, bare) = (files.join("owner.bak"), files.join("owner"));
    for copy in [&backup, &bare] {
        std::fs::copy(config, copy).expect("a name of the configuration with another ending");
    }
    let named: &dyn Fn(&Path) -> PathBuf = &|state| state.join(KILL_NAME);
    let (kill_files, kill_state, unplaced) = lab_host("exercise-unplaced", Some(named));
    let hosts: [[&Path; 2]; 3] = [
        [&files, &state],
        [&other_files, &other_state],
        [&kill_files, &kill_state],
    ];
    let before = hosts.map(snapshot);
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
        let stood = run(&files, line);
        let said = (stood.status, stood.out.as_str(), stood.err.as_str());
        assert_eq!(said, (Some(2), "", usage.as_str()), "{line:?}");
        assert_eq!((stood.ran.len(), stood.waits), (0, 0), "{line:?}");
    }
    let text = |file: &Path| file.to_str().expect("a path of text").to_owned();
    let (elsewhere, spaced) = (text(&elsewhere), text(&spaced));
    let (backup, bare) = (text(&backup), text(&bare));
    let (absent, unplaced) = (text(&files.join("absent.conf")), text(&unplaced));
    let no_unit = format!("FILE is no <i>.conf of {}", files.display());
    let entry = "an entry of the owner's state directory";
    // The loader's own cause for a file that does not open, to the line's end.
    let unopened = "the configuration is refused: File(Open)\n";
    let rows = [
        ("start", &files, &elsewhere, no_unit.as_str()),
        ("stop", &files, &elsewhere, no_unit.as_str()),
        ("start", &files, &spaced, no_unit.as_str()),
        ("stop", &files, &spaced, no_unit.as_str()),
        ("start", &files, &backup, no_unit.as_str()),
        ("stop", &files, &backup, no_unit.as_str()),
        ("start", &files, &bare, no_unit.as_str()),
        ("stop", &files, &bare, no_unit.as_str()),
        ("start", &files, &absent, unopened),
        ("kill", &files, &absent, unopened),
        ("supervised-restart", &files, &absent, unopened),
        ("stop", &files, &absent, unopened),
        ("start", &kill_files, &unplaced, entry),
        ("kill", &kill_files, &unplaced, entry),
        ("supervised-restart", &kill_files, &unplaced, entry),
        ("stop", &kill_files, &unplaced, entry),
    ];
    for (word, units, file, refusal) in rows {
        let line: &[&str] = match word {
            "start" => &[word, "--config", file, "--", BIND],
            _ => &[word, "--config", file],
        };
        let stood = run(units, line);
        assert_eq!(
            (stood.status, stood.out.as_str()),
            (Some(2), ""),
            "{line:?}"
        );
        let opens = format!("kestrike-owner: {word}: the configuration is refused: ");
        let one = stood.err.starts_with(&opens) && stood.err.matches('\n').count() == 1;
        assert!(
            one && stood.err.contains(refusal),
            "{line:?}: {}",
            stood.err
        );
        assert_eq!((stood.ran.len(), stood.waits), (0, 0), "{line:?}");
    }
    assert_eq!(run(&files, &["restart", "--config", config]).status, None);
    assert_eq!(run(&files, &[]).status, None);
    assert_eq!(hosts.map(snapshot), before, "a refused word wrote nothing");
    removed([files, state]);
    removed([other_files, other_state]);
    removed([kill_files, kill_state]);
}

/// `start` runs the bind command once, with the words behind `--` as they stand, prints its status and its
/// first line, asks the unit to start behind it, and ends with status 0 once the record's newest child
/// serves. SERVES-MEANS-RUNS: the record opens with a child whose last written `status` line is of the
/// phase `Serving`, with no `end` line, whose process does not run at the look, as a supervisor that ended
/// without that line leaves it, and the unit reads
/// `active` at every look, as it does from its next supervisor's exec: a word that took the record's
/// newest child by its lines alone, or by them and the unit's state, would end at once on a child no
/// process runs. The unit's first child serves and then closes, with no `end` line yet: a word that took a
/// child that has a `Serving` line, whatever its last one, would end there. That child then ends short
/// and the supervisor's next one serves, so a word that ended short behind a child's end would not see
/// it. The order of what ran holds the bind ahead of the unit's start, and one look at the unit a wait. A
/// second `start` over the same record ends on the serving child, whose process runs, with no look at
/// the unit and no wait. A third, whose standard output takes the bind's line and refuses the next write,
/// ends with status 1 behind the bind and the unit's start, with the bind's line alone printed: a word
/// that dropped the status of its second report would end at 0 with no line of the child that serves.
#[test]
fn start_runs_the_bind_command_asks_for_the_unit_behind_it_and_ends_once_the_newest_child_serves() {
    let (files, state, config) = lab_host("exercise-start", None);
    let record = state.join(RECORD_NAME);
    let earlier = concat!(
        "start volume=vol-0a incarnation=9000 at_us=900000 pid=31 started=5 command=owner run\n",
        "status volume=vol-0a incarnation=9000 at_us=900100 phase=Serving\n",
    );
    std::fs::write(&record, earlier).expect("the record");
    let stand = Stand {
        bind: Some((0, "bound Mappings { boot: 7 }")),
        gone: &[31],
        appended: &[
            concat!(
                "start volume=vol-0a incarnation=1 at_us=100 pid=41 started=9 command=owner run\n",
                "status volume=vol-0a incarnation=1 at_us=110 phase=Serving\n",
                "status volume=vol-0a incarnation=1 at_us=115 phase=Closing\n",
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
    let first = stood(&files, &record, &stand, &line);
    let printed = concat!(
        "bind status=0 line=bound Mappings { boot: 7 }\n",
        "start volume=vol-0a incarnation=2 serving_us=1150\n",
    );
    assert_eq!(
        (first.status, first.out.as_str(), first.err.as_str()),
        (Some(0), printed, "")
    );
    let bound = format!("bind {}", bind.join(" "));
    let asked = format!("systemctl start {OWNER_UNIT}");
    let ran = [bound.as_str(), asked.as_str(), SHOW, SHOW, SHOW, SHOW];
    assert_eq!(
        (
            first.ran.iter().map(String::as_str).collect::<Vec<_>>(),
            first.waits
        ),
        (ran.to_vec(), 4)
    );
    let again = stood(&files, &record, &BOUND, &line);
    let printed = "bind status=0 line=bound\nstart volume=vol-0a incarnation=2 serving_us=1150\n";
    assert_eq!(
        (again.status, again.out.as_str(), again.err.as_str()),
        (Some(0), printed, "")
    );
    let ran = [bound.as_str(), asked.as_str()];
    assert_eq!(
        (
            again.ran.iter().map(String::as_str).collect::<Vec<_>>(),
            again.waits
        ),
        (ran.to_vec(), 0)
    );
    let once = Stand { taken: 1, ..BOUND };
    let cut = stood(&files, &record, &once, &line);
    let refused = "kestrike-owner: start: standard output refused the report: no storage space\n";
    assert_eq!(
        (cut.status, cut.out.as_str(), cut.err.as_str()),
        (Some(1), "bind status=0 line=bound\n", refused)
    );
    assert_eq!(cut.ran, ran);
    removed([files, state]);
}

/// One row of the short ends of `start`: the stand-ins, the word's status, its two streams, what it ran and
/// the count of its waits.
type Short<'r> = (Stand<'r>, u8, &'r str, &'r str, &'r [&'r str], usize);

/// BIND-AHEAD-OF-THE-UNIT, and the ends of `start` that are short. A bind command that ends at status 75,
/// whose line ends in a carriage return, and one that signal 9 ends, each end the word with status 3
/// behind the line `bind status=...`, and the unit is neither read nor asked for; a bind command that does
/// not start and a report that standard output refuses end it with status 1, the unit not asked for
/// either, and the refused report does so behind a bind that ended at status 75 as behind one that ended
/// at 0, where a word that judged the bind's status ahead of its report would end at 3;
/// a start the service manager refuses ends it with status 1; so does a look that fails behind a
/// start the service manager took, at that look, where a word that read such a look as a unit that still
/// starts would wait on; and so does a unit that reads
/// `failed`, or `inactive`, while the record shows no child that serves, at the look that reads it, where
/// no record stands yet. Over a record whose newest child is at the phase `Serving` with no `end` line and
/// whose process does not run, a unit that reads `failed` ends the word the same way: a word that took
/// that child by its lines would end at 0 on it (SERVES-MEANS-RUNS). And over a record whose one child
/// reached `Serving` and then has its `end` line, a child that the stand-in reads as one whose process
/// runs, the word ends the same way: a word that took a child with an end as one that serves would end at
/// 0 on it.
#[test]
fn start_asks_for_no_unit_behind_a_bind_that_did_not_end_at_0_and_ends_short_where_its_unit_does() {
    let (files, state, config) = lab_host("exercise-unbound", None);
    let record = state.join(RECORD_NAME);
    let config = config.to_str().expect("a path of text");
    let line = ["start", "--config", config, "--", BIND, "--volume", VOLUME];
    let bound = format!("bind {BIND} --volume {VOLUME}");
    let asked = format!("systemctl start {OWNER_UNIT}");
    let unbound = "kestrike-owner: start: the bind command's status is not 0, and the unit is not asked for\n";
    let held = "kestrike-bind: Lock(Kind(WouldBlock))\r";
    let reads = |state: &str| {
        format!(
            "kestrike-owner: start: unit={OWNER_UNIT} state={state}: the unit does not run, and the \
             supervisor's record shows no child that serves\n"
        )
    };
    let (failed, inactive) = (reads("failed"), reads("inactive"));
    let refused =
        format!("kestrike-owner: start: the unit {OWNER_UNIT}: Failed to connect to bus\n");
    let rows: [Short<'_>; 9] = [
        (
            Stand {
                bind: Some((75 << 8, held)),
                ..BOUND
            },
            3,
            "bind status=75 line=kestrike-bind: Lock(Kind(WouldBlock)) \n",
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
            "bind status=signal:9 line=\n",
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
            Stand { taken: 0, ..BOUND },
            1,
            "",
            "kestrike-owner: start: standard output refused the report: no storage space\n",
            &[&bound],
            0,
        ),
        (
            Stand {
                bind: Some((75 << 8, held)),
                taken: 0,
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
        (
            Stand {
                states: &["activating", UNSEEN],
                ..BOUND
            },
            1,
            "bind status=0 line=bound\n",
            &refused,
            &[&bound, &asked, SHOW, SHOW],
            1,
        ),
        (
            Stand {
                states: &["inactive"],
                ..BOUND
            },
            1,
            "bind status=0 line=bound\n",
            &inactive,
            &[&bound, &asked, SHOW],
            0,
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
    let stale = concat!(
        "start volume=vol-0a incarnation=9000 at_us=900000 pid=31 started=5 command=owner run\n",
        "status volume=vol-0a incarnation=9000 at_us=900100 phase=Serving\n",
    );
    std::fs::write(&record, stale).expect("the record");
    let stand = Stand {
        states: &["failed"],
        gone: &[31],
        ..BOUND
    };
    let unserved = stood(&files, &record, &stand, &line);
    assert_eq!(
        (
            unserved.status,
            unserved.out.as_str(),
            unserved.err.as_str()
        ),
        (Some(1), "bind status=0 line=bound\n", failed.as_str())
    );
    assert_eq!((unserved.ran.len(), unserved.waits), (3, 0));
    let ended = concat!(
        "start volume=vol-0a incarnation=9001 at_us=900000 pid=32 started=5 command=owner run\n",
        "status volume=vol-0a incarnation=9001 at_us=900100 phase=Serving\n",
        "end volume=vol-0a incarnation=9001 at_us=900200 signal=9 label=none\n",
    );
    std::fs::write(&record, ended).expect("the record");
    let stand = Stand {
        states: &["failed"],
        ..BOUND
    };
    let ended = stood(&files, &record, &stand, &line);
    assert_eq!(
        (ended.status, ended.out.as_str(), ended.err.as_str()),
        (Some(1), "bind status=0 line=bound\n", failed.as_str())
    );
    removed([files, state]);
}

/// `stop` asks the unit to stop with no wait of the request's own, looks at the unit's state a quarter of
/// a second apart, and ends with status 0 at the look that reads `inactive`. A unit that reads
/// `deactivating` at each of the 1240 looks ends the word with status 4 and the state it read last, and one
/// that reads `failed` ends it with status 4 at that look; a stop the service manager refuses, a look that
/// fails behind a stop it took, which a word that read it as a unit not yet inactive would wait behind
/// to its bound, and a
/// report that standard output refuses, end it with status 1. The unit's name holds the whole stem of the
/// configuration's file: for a second name of the configuration whose stem holds a period, a hyphen and
/// an underscore, the request and the look both name the unit of that stem, where a name cut at the
/// stem's first period, or one name for every file, would ask another unit. The word runs no bind
/// command and changes no file of the configuration's directory or of the state directory: the mappings
/// record of the volume's binding stands as it stood.
#[test]
fn stop_asks_with_no_wait_and_ends_at_0_once_its_unit_reads_inactive_and_at_4_at_its_bound() {
    let (files, state, config) = lab_host("exercise-stop", None);
    let record = state.join(RECORD_NAME);
    let dotted = files.join("lab-0.a_b.conf");
    std::fs::copy(&config, &dotted).expect("a second name of the configuration");
    let before = snapshot([&files, &state]);
    let config = config.to_str().expect("a path of text");
    let stopped = format!("systemctl stop --no-block {OWNER_UNIT}");
    let run = |stand: &Stand<'_>| stood(&files, &record, stand, &["stop", "--config", config]);
    let stand = Stand {
        states: &["active", "deactivating", "inactive"],
        ..BOUND
    };
    let done = run(&stand);
    let printed = format!("stop unit={OWNER_UNIT} state=inactive\n");
    assert_eq!(
        (done.status, done.out.as_str(), done.err.as_str()),
        (Some(0), printed.as_str(), "")
    );
    let ran = [stopped.as_str(), SHOW, SHOW, SHOW];
    assert_eq!(
        (
            done.ran.iter().map(String::as_str).collect::<Vec<_>>(),
            done.waits
        ),
        (ran.to_vec(), 2)
    );
    let reads = |state: &str| {
        format!(
            "kestrike-owner: stop: unit={OWNER_UNIT} state={state}: the unit does not read inactive\n"
        )
    };
    let unstopped = run(&Stand {
        states: &["deactivating"],
        ..BOUND
    });
    assert_eq!(
        (
            unstopped.status,
            unstopped.out.as_str(),
            unstopped.err.as_str()
        ),
        (Some(4), "", reads("deactivating").as_str())
    );
    assert_eq!((unstopped.ran.len(), unstopped.waits), (1241, 1240));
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
    let unseen = run(&Stand {
        states: &["deactivating", UNSEEN],
        ..BOUND
    });
    assert_eq!(
        (unseen.status, unseen.out.as_str(), unseen.err.as_str()),
        (Some(1), "", line.as_str())
    );
    assert_eq!((unseen.ran.len(), unseen.waits), (3, 1));
    let unread = run(&Stand {
        states: &["inactive"],
        taken: 0,
        ..BOUND
    });
    let line = "kestrike-owner: stop: standard output refused the report: no storage space\n";
    assert_eq!((unread.status, unread.err.as_str()), (Some(1), line));
    let inactive = Stand {
        states: &["inactive"],
        ..BOUND
    };
    let dotted = dotted.to_str().expect("a path of text");
    let named = stood(&files, &record, &inactive, &["stop", "--config", dotted]);
    let printed = "stop unit=kestrike-owner@lab-0.a_b.service state=inactive\n";
    assert_eq!((named.status, named.out.as_str()), (Some(0), printed));
    let ran = [
        "systemctl stop --no-block kestrike-owner@lab-0.a_b.service",
        "systemctl show --property=ActiveState --value kestrike-owner@lab-0.a_b.service",
    ];
    assert_eq!(named.ran, ran);
    assert_eq!(snapshot([&files, &state]), before);
    removed([files, state]);
}

/// `supervised-restart` starts nothing and prints what the record shows. With no kill file it waits until
/// the newest child serves and prints that child. The record of that run opens with a child whose last
/// written `status` line is of the phase `Serving`, with no `end` line, whose process does not run at the
/// look, as a supervisor that ended without that line leaves it: a word that took the newest child by its
/// lines would print that child at its first look (SERVES-MEANS-RUNS). Behind a kill it waits for the
/// killed child's end, which the record shows by signal 9, and for a child behind it that reached
/// `Serving`, and prints the times of the restart. The killed child's successor ends short and the child
/// behind that one serves and ends in the same look: `successor`, `started_us` and `serving_us` are of
/// the child that served, whose end does not take them back, and `first_status_us` is the first `status`
/// line behind the killed child's end, which the child that ended short wrote; `last_status_us` is the
/// killed child's last change of phase, and `none` for a child killed ahead of its first status, where a
/// word that printed 0 or left the field out would give a time the record does not hold. The record
/// opens with a child of an earlier boot under the same incarnation as the killed one, another process,
/// which the note does not name: a word that took the first child of the note's incarnation from the
/// record's front would read that child's end, an exit, and end short. A note names a child by its
/// process ID and the time of its `start` line as well: over a record whose one child has the note's
/// volume and incarnation, a note with another process ID and one with another start time are each an
/// earlier cycle's, and the word prints the serving child as it does with no kill file, where a word that
/// paired a note with a child by incarnation alone would wait for that child's end. A killed child whose
/// end the record shows as an exit ends the word with status 1, and so does one whose end it shows as
/// signal 15 with a child behind it that served, where a word that took any signal's end for the kill's
/// would print a restart; so does one that the record shows with no end and a child started behind it, at
/// the first look, since no line of the record can end that child any more and a word that waited for its
/// end would wait for good, and the same where that later `start` line names another volume, since a
/// child takes no line behind any later start: a word that asked that refusal of the note's volume alone
/// would wait on there; and so do a kill file that holds no note and a state directory with no
/// record. A child behind the killed one whose `start` line names another volume, as a supervisor leaves
/// it that ran over the same state directory under a configuration of another volume, is no successor and
/// gives no time, whatever it reached: the word waits on over it and prints the next child of the note's
/// volume with that child's own first status, where a word that took the first later child that served
/// would print the other volume's child and its times under the note's volume.
#[test]
fn supervised_restart_prints_the_restart_s_times_behind_a_kill_and_the_serving_child_without_one() {
    let (files, state, config) = lab_host("exercise-restart", None);
    let (record, note) = (state.join(RECORD_NAME), state.join(KILL_NAME));
    let config = config.to_str().expect("a path of text");
    let run = |appended: &[&str]| {
        let stand = Stand {
            appended,
            gone: &[40],
            ..BOUND
        };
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
    let stale = concat!(
        "start volume=vol-0a incarnation=6 at_us=4000 pid=40 started=18 command=owner run\n",
        "status volume=vol-0a incarnation=6 at_us=4010 phase=Serving\n",
    );
    let alone = concat!(
        "start volume=vol-0a incarnation=7 at_us=5000 pid=41 started=20 command=owner run\n",
        "status volume=vol-0a incarnation=7 at_us=5010 phase=Starting\n",
    );
    let serves = "status volume=vol-0a incarnation=7 at_us=5100 phase=Serving\n";
    let serving = "supervised-restart volume=vol-0a serving=7\n";
    std::fs::write(&record, stale).expect("the record");
    let sibling = run(&[alone, serves]);
    assert_eq!(
        (sibling.status, sibling.out.as_str(), sibling.err.as_str()),
        (Some(0), serving, "")
    );
    assert_eq!((sibling.ran.len(), sibling.waits), (0, 2));
    std::fs::write(&record, format!("{alone}{serves}")).expect("the record");
    for earlier in [
        "kill volume=vol-0a incarnation=7 pid=40 start_us=5000 before_us=180 after_us=185\n",
        "kill volume=vol-0a incarnation=7 pid=41 start_us=100 before_us=180 after_us=185\n",
    ] {
        std::fs::write(&note, earlier).expect("the kill file");
        let stood = run(&[]);
        assert_eq!(
            (stood.status, stood.out.as_str(), stood.waits),
            (Some(0), serving, 0),
            "{earlier}"
        );
    }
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
        concat!(
            "status volume=vol-0a incarnation=9 at_us=2600 phase=Serving\n",
            "end volume=vol-0a incarnation=9 at_us=2700 exit=0 label=stopped\n",
        ),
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
    let exited = "end volume=vol-0a incarnation=7 at_us=200 exit=0 label=stopped\n";
    std::fs::write(&record, format!("{killed}{exited}")).expect("the record");
    let other = run(&[]);
    let line = "kestrike-owner: supervised-restart: the record shows the end of incarnation 7 as \
                exit=0, and no end by signal 9\n";
    assert_eq!(
        (other.status, other.out.as_str(), other.err.as_str()),
        (Some(1), "", line)
    );
    let termed = concat!(
        "end volume=vol-0a incarnation=7 at_us=200 signal=15 label=none\n",
        "start volume=vol-0a incarnation=8 at_us=1300 pid=43 started=12 command=owner run\n",
        "status volume=vol-0a incarnation=8 at_us=1310 phase=Serving\n",
    );
    std::fs::write(&record, format!("{killed}{termed}")).expect("the record");
    let other = run(&[]);
    let line = "kestrike-owner: supervised-restart: the record shows the end of incarnation 7 as \
                signal=15, and no end by signal 9\n";
    assert_eq!(
        (other.status, other.out.as_str(), other.err.as_str()),
        (Some(1), "", line)
    );
    assert_eq!(other.waits, 0);
    let early = concat!(
        "start volume=vol-0a incarnation=7 at_us=100 pid=41 started=9 command=owner run\n",
        "end volume=vol-0a incarnation=7 at_us=200 signal=9 label=none\n",
        "start volume=vol-0a incarnation=8 at_us=1300 pid=43 started=12 command=owner run\n",
        "status volume=vol-0a incarnation=8 at_us=1310 phase=Serving\n",
    );
    std::fs::write(&record, early).expect("the record");
    let unseen = run(&[]);
    let printed = concat!(
        "supervised-restart volume=vol-0a killed=7 successor=8 signal_sent_us=180..185 ",
        "end_seen_us=200 started_us=1300 serving_us=1310 last_status_us=none first_status_us=1310\n",
    );
    assert_eq!(
        (unseen.status, unseen.out.as_str(), unseen.err.as_str()),
        (Some(0), printed, "")
    );
    let foreign = concat!(
        "end volume=vol-0a incarnation=7 at_us=200 signal=9 label=none\n",
        "start volume=vol-0b incarnation=1 at_us=1300 pid=43 started=12 command=owner run\n",
        "status volume=vol-0b incarnation=1 at_us=1310 phase=Serving\n",
    );
    std::fs::write(&record, format!("{killed}{foreign}")).expect("the record");
    let own = run(&[concat!(
        "start volume=vol-0a incarnation=8 at_us=2500 pid=44 started=15 command=owner run\n",
        "status volume=vol-0a incarnation=8 at_us=2510 phase=Starting\n",
        "status volume=vol-0a incarnation=8 at_us=2600 phase=Serving\n",
    )]);
    let printed = concat!(
        "supervised-restart volume=vol-0a killed=7 successor=8 signal_sent_us=180..185 ",
        "end_seen_us=200 started_us=2500 serving_us=2600 last_status_us=150 first_status_us=2510\n",
    );
    assert_eq!(
        (own.status, own.out.as_str(), own.err.as_str()),
        (Some(0), printed, "")
    );
    assert_eq!((own.ran.len(), own.waits), (0, 1));
    let behind =
        "start volume=vol-0a incarnation=8 at_us=1300 pid=43 started=12 command=owner run\n";
    std::fs::write(&record, format!("{killed}{behind}")).expect("the record");
    let unended = run(&[]);
    let line = "kestrike-owner: supervised-restart: the record shows no end of incarnation 7 and a \
                child started behind it\n";
    assert_eq!(
        (unended.status, unended.out.as_str(), unended.err.as_str()),
        (Some(1), "", line)
    );
    assert_eq!(unended.waits, 0);
    let elsewhere = behind.replace("vol-0a incarnation=8", "vol-0b incarnation=1");
    std::fs::write(&record, format!("{killed}{elsewhere}")).expect("the record");
    let unended = run(&[]);
    assert_eq!(
        (unended.status, unended.out.as_str(), unended.err.as_str()),
        (Some(1), "", line)
    );
    assert_eq!(unended.waits, 0);
    std::fs::write(&note, kill.replace(" pid=41", "")).expect("the kill file");
    let unread = run(&[]);
    let opens = "kestrike-owner: supervised-restart: the kill file: ";
    assert_eq!((unread.status, unread.out.as_str()), (Some(1), ""));
    assert!(unread.err.starts_with(opens), "{}", unread.err);
    removed([files, state]);
}

/// SERVES-MEANS-RUNS, by custody: a child whose record holds its custody line is no child that serves,
/// whatever its last `status` line says. The record's one child reached `Serving` and then printed the
/// line of an owner that keeps its custody and parks, as the supervisor writes that line into the record;
/// its process runs and its unit reads `active`. `start`, and `supervised-restart` with no kill file, each
/// end with status 1 at their first look, behind the line that names the child and its custody, with no
/// wait and, for `start`, no look at the unit: a word that took a child by its last `status` line, its
/// missing end and its running process would print that child and end at 0. A second record holds the
/// custody line ahead of the `Serving` line, as one turn of the supervisor leaves the two, since it takes
/// a child's output lines ahead of its status frames: the words read it the same way, where a reader that
/// dropped a child's custody at a later status would print the parked child. A third record holds the
/// custody line and no status, as an owner leaves it that parked ahead of its first status: the words
/// end the same way, where a word that asked the custody line only behind a `Serving` status would wait
/// on over that child. Where that child's process
/// does not run at the look, as behind a kill whose `end` line the supervisor has not written yet,
/// `start` waits on: the record then shows the end, the supervisor's next child serves, and the word
/// prints that child behind two waits, where a word that ended short by the custody line alone, with no
/// reading of the process, would end with status 1 ahead of a child that serves.
/// TIMES-OF-THE-RECORD: the restart's line behind a kill is no reading of custody. Over a record whose
/// killed child's successor reached `Serving` and parked afterwards, `supervised-restart` prints that
/// successor with the time of its first `Serving` status at its first look, where a word that held the
/// successor to the reading of a child that serves would find none and wait on. The line is the record's
/// history: the word prints the same successor where that child served and ended and a later child,
/// another run, parked with no `Serving` status while its process runs, though the processes of the
/// killed child and of the successor run no more, where a word that decided from the newest child's own
/// time of serving would end with status 1 over the parked one.
/// WAITS-HAVE-NO-BOUND: over the same record with the successor's one status of the phase `Starting`, a
/// successor that parked before it served, the word ends with status 1 at its first look, behind the line
/// that names the successor and its custody, with no wait. The supervisor starts no child behind a parked
/// one while its process runs, so a word that waited there for a child of the note's volume to serve
/// would name no child and, where no `Serving` status of the parked one reaches the record, wait until
/// its caller's deadline. In the rows of this end the killed child's process has ended, as
/// the record's `end` line states, and the parked child's runs: a word that asked the killed child's
/// process in the parked one's place would read no parked child that runs and wait on.
/// The end is one look's reading. With that child's first `Serving` line appended behind its custody
/// line, as a status reaches the record that the child published before it parked, a second run of the
/// word with the same note prints the child as the successor with its times, where a word that read no
/// time of serving from a `Serving` status behind the child's custody line would find no successor and
/// end with status 1 again.
/// Where the parked successor's process runs no more either and the record does not show its end yet,
/// the word waits on: the record then shows that end and a later child of the note's volume that serves,
/// and the word prints that child's line behind two waits, where a word that asked no process and ended
/// short by the custody line alone would end with status 1 ahead of the restart.
/// The same end stands where that parked child's `start` line names
/// another volume than the note's: its supervisor starts no child behind it either, and the line names
/// the child under its own volume, where a word that read the newest child of the note's volume alone
/// would find none and wait until its caller's deadline. It stands as well where that child of another
/// volume served before it parked: a child of another volume is no successor, whatever it reached, where
/// a word that decided from the newest child's own time of serving would take the other volume's child
/// for the restart's successor.
#[test]
fn a_child_that_keeps_its_custody_is_no_child_that_serves_for_start_and_for_supervised_restart_with_no_kill()
 {
    let (files, state, config) = lab_host("exercise-custody", None);
    let (record, note) = (state.join(RECORD_NAME), state.join(KILL_NAME));
    let config = config.to_str().expect("a path of text");
    let started =
        "start volume=vol-0a incarnation=1 at_us=100 pid=41 started=9 command=owner run\n";
    let serves = "status volume=vol-0a incarnation=1 at_us=110 phase=Serving\n";
    let custody = |incarnation: u64, at_us: u64| {
        format!(
            "line volume=vol-0a incarnation={incarnation} at_us={at_us} text=custody kestrike-owner: run: \
             the port's stop stayed unproven; the process keeps its custody: the host's IOMMU contains \
             its devices, so end the process\n"
        )
    };
    let start = ["start", "--config", config, "--", BIND, "--volume", VOLUME];
    let restart = ["supervised-restart", "--config", config];
    let bound = format!("bind {BIND} --volume {VOLUME}");
    let asked = format!("systemctl start {OWNER_UNIT}");
    let kept = |word: &str, incarnation: u64| {
        format!(
            "kestrike-owner: {word}: incarnation {incarnation} of volume vol-0a keeps its custody and serves \
             nothing: the supervisor starts no child until that process is ended\n"
        )
    };
    let behind = format!("{started}{serves}{}", custody(1, 120));
    let ahead = format!("{started}{}{serves}", custody(1, 105));
    let early = format!("{started}{}", custody(1, 105));
    for parked in [&behind, &ahead, &early] {
        std::fs::write(&record, parked).expect("the record");
        let begun = stood(&files, &record, &BOUND, &start);
        assert_eq!(
            (begun.status, begun.out.as_str(), begun.err.as_str()),
            (
                Some(1),
                "bind status=0 line=bound\n",
                kept("start", 1).as_str()
            ),
            "{parked}"
        );
        assert_eq!(
            (
                begun.ran.iter().map(String::as_str).collect::<Vec<_>>(),
                begun.waits
            ),
            (vec![bound.as_str(), asked.as_str()], 0),
            "{parked}"
        );
        let read = stood(&files, &record, &BOUND, &restart);
        assert_eq!(
            (read.status, read.out.as_str(), read.err.as_str()),
            (Some(1), "", kept("supervised-restart", 1).as_str()),
            "{parked}"
        );
        assert_eq!((read.ran.len(), read.waits), (0, 0), "{parked}");
    }
    std::fs::write(&record, &behind).expect("the record");
    let gone = Stand {
        gone: &[41],
        appended: &[
            "end volume=vol-0a incarnation=1 at_us=200 signal=9 label=none\n",
            concat!(
                "start volume=vol-0a incarnation=2 at_us=1300 pid=43 started=12 command=owner run\n",
                "status volume=vol-0a incarnation=2 at_us=1310 phase=Serving\n",
            ),
        ],
        ..BOUND
    };
    let followed = stood(&files, &record, &gone, &start);
    let printed = "bind status=0 line=bound\nstart volume=vol-0a incarnation=2 serving_us=1310\n";
    assert_eq!(
        (
            followed.status,
            followed.out.as_str(),
            followed.err.as_str()
        ),
        (Some(0), printed, "")
    );
    assert_eq!(
        (
            followed.ran.iter().map(String::as_str).collect::<Vec<_>>(),
            followed.waits
        ),
        (vec![bound.as_str(), asked.as_str(), SHOW, SHOW], 2)
    );
    let killed = concat!(
        "start volume=vol-0a incarnation=7 at_us=100 pid=41 started=9 command=owner run\n",
        "status volume=vol-0a incarnation=7 at_us=150 phase=Serving\n",
        "end volume=vol-0a incarnation=7 at_us=200 signal=9 label=none\n",
        "start volume=vol-0a incarnation=8 at_us=1300 pid=43 started=12 command=owner run\n",
    );
    let served = "status volume=vol-0a incarnation=8 at_us=1310 phase=Serving\n";
    let kill = "kill volume=vol-0a incarnation=7 pid=41 start_us=100 before_us=180 after_us=185\n";
    std::fs::write(&record, format!("{killed}{served}{}", custody(8, 1400))).expect("the record");
    std::fs::write(&note, kill).expect("the kill file");
    let restarted = stood(&files, &record, &BOUND, &restart);
    let printed = concat!(
        "supervised-restart volume=vol-0a killed=7 successor=8 signal_sent_us=180..185 ",
        "end_seen_us=200 started_us=1300 serving_us=1310 last_status_us=150 first_status_us=1310\n",
    );
    assert_eq!(
        (
            restarted.status,
            restarted.out.as_str(),
            restarted.err.as_str()
        ),
        (Some(0), printed, "")
    );
    assert_eq!((restarted.ran.len(), restarted.waits), (0, 0));
    let rerun = "end volume=vol-0a incarnation=8 at_us=1500 exit=3 label=rerun\n";
    let later =
        "start volume=vol-0a incarnation=9 at_us=2500 pid=44 started=15 command=owner run\n";
    let since = format!("{killed}{served}{rerun}{later}{}", custody(9, 2600));
    std::fs::write(&record, since).expect("the record");
    let past = Stand {
        gone: &[41, 43],
        ..BOUND
    };
    let history = stood(&files, &record, &past, &restart);
    assert_eq!(
        (history.status, history.out.as_str(), history.err.as_str()),
        (Some(0), printed, "")
    );
    assert_eq!((history.ran.len(), history.waits), (0, 0));
    let starting = "status volume=vol-0a incarnation=8 at_us=1310 phase=Starting\n";
    let short = format!("{killed}{starting}{}", custody(8, 1400));
    std::fs::write(&record, &short).expect("the record");
    // The record shows the end of the killed child, so its process, 41, runs no more.
    let ended = Stand {
        gone: &[41],
        ..BOUND
    };
    let unserved = stood(&files, &record, &ended, &restart);
    assert_eq!(
        (
            unserved.status,
            unserved.out.as_str(),
            unserved.err.as_str()
        ),
        (Some(1), "", kept("supervised-restart", 8).as_str())
    );
    assert_eq!((unserved.ran.len(), unserved.waits), (0, 0));
    let late = "status volume=vol-0a incarnation=8 at_us=1410 phase=Serving\n";
    std::fs::write(&record, format!("{short}{late}")).expect("the record");
    let again = stood(&files, &record, &ended, &restart);
    let printed = concat!(
        "supervised-restart volume=vol-0a killed=7 successor=8 signal_sent_us=180..185 ",
        "end_seen_us=200 started_us=1300 serving_us=1410 last_status_us=150 first_status_us=1310\n",
    );
    assert_eq!(
        (again.status, again.out.as_str(), again.err.as_str()),
        (Some(0), printed, "")
    );
    assert_eq!((again.ran.len(), again.waits), (0, 0));
    let unrun = Stand {
        gone: &[41, 43],
        appended: &[
            "end volume=vol-0a incarnation=8 at_us=1500 signal=9 label=none\n",
            concat!(
                "start volume=vol-0a incarnation=9 at_us=2500 pid=44 started=15 command=owner run\n",
                "status volume=vol-0a incarnation=9 at_us=2510 phase=Starting\n",
                "status volume=vol-0a incarnation=9 at_us=2600 phase=Serving\n",
            ),
        ],
        ..BOUND
    };
    std::fs::write(&record, format!("{killed}{}", custody(8, 1400))).expect("the record");
    let waited = stood(&files, &record, &unrun, &restart);
    let printed = concat!(
        "supervised-restart volume=vol-0a killed=7 successor=9 signal_sent_us=180..185 ",
        "end_seen_us=200 started_us=2500 serving_us=2600 last_status_us=150 first_status_us=2510\n",
    );
    assert_eq!(
        (waited.status, waited.out.as_str(), waited.err.as_str()),
        (Some(0), printed, "")
    );
    assert_eq!((waited.ran.len(), waited.waits), (0, 2));
    for reached in ["", served] {
        let foreign = format!("{killed}{reached}{}", custody(8, 1400))
            .replace("vol-0a incarnation=8", "vol-0b incarnation=1");
        std::fs::write(&record, foreign).expect("the record");
        let other = stood(&files, &record, &ended, &restart);
        let line = kept("supervised-restart", 1).replace("vol-0a", "vol-0b");
        assert_eq!(
            (other.status, other.out.as_str(), other.err.as_str()),
            (Some(1), "", line.as_str()),
            "{reached}"
        );
        assert_eq!((other.ran.len(), other.waits), (0, 0), "{reached}");
    }
    removed([files, state]);
}

/// The case whose child runs the word `kill` over processes of its own.
const KILL_CASE: &str = "supervise_tests::kill_ends_the_child_the_record_names_through_its_descriptor_and_prints_its_note";

/// Starts a `sleep` of 60 s with no stream of the case's and appends to `record` the `start` line of a
/// child of `incarnation` that is that process, by its process ID, the tick it started in and its command
/// line as the process table states them. The start tick is the 22nd field of the process's `stat` line,
/// the 20th behind the command name's closing parenthesis.
///
/// The line is appended once the process table shows `/bin/sleep 60` for the process. The spawn returns
/// while the process is still inside its exec, and until the kernel has laid out the new program's
/// arguments the process table shows a command line of no bytes for it, which is not the line a `start`
/// holds: at such a look the word `kill` refuses the record's child by its rule and sends nothing
/// (HELD-TO-THE-RECORD of the kernel crate's exercise). The wait is the setup of this fixture's own
/// process, which the case's kills need: a case that recorded the process at the spawn's return would
/// send a kill at a child that the word cannot hold yet. The wait is on that reading and takes no sleep:
/// it reads again behind a yield of the processor, and a process that shows no such line in sixty
/// seconds fails the case.
fn slept(record: &Path, incarnation: u64) -> std::process::Child {
    let null = std::process::Stdio::null;
    let mut sleep = std::process::Command::new("/bin/sleep");
    sleep.arg("60").stdin(null()).stdout(null()).stderr(null());
    let slept = sleep.spawn().expect("a process the record names");
    let pid = slept.id();
    // The start returns while the kernel still lays the new image, and until then the command line reads empty.
    let line = || std::fs::read(format!("/proc/{pid}/cmdline")).expect("the command line");
    let until = Instant::now() + Duration::from_secs(60);
    while line() != b"/bin/sleep\x0060\0" {
        assert!(Instant::now() < until, "the command line of process {pid}");
        std::thread::yield_now();
    }
    let stat = std::fs::read_to_string(format!("/proc/{pid}/task/{pid}/stat")).expect("the stat");
    let (_, behind) = stat.rsplit_once(')').expect("the command name");
    let tick = behind.split_whitespace().nth(19).expect("the start tick");
    let mut written = std::fs::read_to_string(record).unwrap_or_default();
    written.push_str(&format!(
        "start volume=vol-0a incarnation={incarnation} at_us={incarnation}00 pid={pid} started={tick} \
         command=/bin/sleep 60\n"
    ));
    std::fs::write(record, written).expect("the record");
    slept
}

/// The word `kill` in a process that runs this case alone. Over a state directory with no record, and over
/// a record whose newest child has ended, it ends with status 1 and one line, and prints nothing. Three
/// kills then each reach a `sleep` that the record's newest start names, which [`slept`] records once the
/// process table shows its command line, and each `sleep` ends by signal
/// 9. A-SENT-SIGNAL-IS-NO-STATUS-1: where a directory stands under the kill file's staging name, so that
/// the kill file is not written, the word prints the note and ends with status 5, and where standard
/// output refuses the note, with the kill file written, it ends with status 5 as well; a word that ended
/// either with status 1 would read as one that sent nothing. The third kill ends with status 0 and prints
/// the note: the child's volume, incarnation and process ID, the time of its `start` line, and two
/// readings of the boot clock in their order, and the kill file holds the line the word printed. A kill
/// leaves no earlier kill's note: behind that kill, a fourth whose kill file is not written leaves no kill
/// file, and `supervised-restart` over the record, which shows the third and the fourth child ended by
/// signal 9 and a child behind them that serves, prints the serving child and none of the third kill's
/// times; a kill that left the earlier note would have the restart report the third kill for the fourth.
/// A last
/// run of the word, over the same record, finds no process under the recorded ID, or another one where
/// the kernel gave the ID out again, and ends with status 1.
fn killed_by_the_word() {
    let (files, state, config) = lab_host("exercise-kill", None);
    let (record, note) = (state.join(RECORD_NAME), state.join(KILL_NAME));
    let config = config.to_str().expect("a path of text");
    let run = |stand: &Stand<'_>| stood(&files, &record, stand, &["kill", "--config", config]);
    let absent = run(&BOUND);
    let opens = "kestrike-owner: kill: the supervisor's record: ";
    assert_eq!((absent.status, absent.out.as_str()), (Some(1), ""));
    assert!(absent.err.starts_with(opens), "{}", absent.err);
    let ended = concat!(
        "start volume=vol-0a incarnation=6 at_us=50 pid=1 started=1 command=owner run\n",
        "end volume=vol-0a incarnation=6 at_us=60 exit=0 label=stopped\n",
    );
    std::fs::write(&record, ended).expect("the record");
    // The record stands at mode 0600 from here on, whatever the caller's umask left it: `kill` refuses a
    // record that its group or others can write, and each later write keeps the file and its mode.
    let private = std::fs::Permissions::from_mode(0o600);
    std::fs::set_permissions(&record, private).expect("the record's mode");
    let none = run(&BOUND);
    let line = "kestrike-owner: kill: the supervisor's record shows no child that runs\n";
    assert_eq!(
        (none.status, none.out.as_str(), none.err.as_str()),
        (Some(1), "", line)
    );
    // The note of a kill of the child of `incarnation`, held to its form: the two readings in their order.
    let noted = |out: &str, incarnation: u64, pid: u32| {
        let head = format!(
            "kill volume=vol-0a incarnation={incarnation} pid={pid} start_us={incarnation}00 before_us="
        );
        let times = out
            .strip_prefix(&head)
            .and_then(|times| times.strip_suffix('\n'));
        let (before, after) = times
            .and_then(|times| times.split_once(" after_us="))
            .unwrap_or_else(|| panic!("the note: {out}"));
        let reading = |time: &str| time.parse::<u64>().expect("a reading of the boot clock");
        assert!(
            0 < reading(before) && reading(before) <= reading(after),
            "{out}"
        );
    };
    let staging = state.join("kill.tmp");
    std::fs::create_dir(&staging).expect("a directory under the staging name");
    let mut first = slept(&record, 7);
    let unwritten = run(&BOUND);
    let opens =
        "kestrike-owner: kill: the signal was sent, and the kill file's write was not confirmed: ";
    assert_eq!(unwritten.status, Some(5), "{}", unwritten.err);
    assert!(unwritten.err.starts_with(opens), "{}", unwritten.err);
    noted(&unwritten.out, 7, first.id());
    assert_eq!(first.wait().expect("the process's end").signal(), Some(9));
    assert!(!note.exists(), "no kill file behind a write that failed");
    std::fs::remove_dir(&staging).expect("the directory's removal");
    let mut second = slept(&record, 8);
    let unheard = run(&Stand { taken: 0, ..BOUND });
    let line = "kestrike-owner: kill: standard output refused the report: no storage space\n";
    assert_eq!((unheard.status, unheard.err.as_str()), (Some(5), line));
    assert_eq!(second.wait().expect("the process's end").signal(), Some(9));
    noted(
        &std::fs::read_to_string(&note).expect("the kill file"),
        8,
        second.id(),
    );
    let mut third = slept(&record, 9);
    let killed = run(&BOUND);
    assert_eq!((killed.status, killed.err.as_str()), (Some(0), ""));
    noted(&killed.out, 9, third.id());
    assert_eq!(third.wait().expect("the process's end").signal(), Some(9));
    assert_eq!(
        std::fs::read_to_string(&note).expect("the kill file"),
        killed.out
    );
    assert_eq!((killed.ran.len(), killed.waits), (0, 0));
    // Behind the kill that ended at 0, a kill whose note is not written leaves no kill file.
    let append = |lines: &str| {
        let mut written = std::fs::read_to_string(&record).expect("the record");
        written.push_str(lines);
        std::fs::write(&record, written).expect("the record");
    };
    append("end volume=vol-0a incarnation=9 at_us=950 signal=9 label=none\n");
    std::fs::create_dir(&staging).expect("a directory under the staging name");
    let mut fourth = slept(&record, 10);
    assert_eq!(run(&BOUND).status, Some(5));
    assert_eq!(fourth.wait().expect("the process's end").signal(), Some(9));
    assert!(!note.exists(), "no earlier kill's note behind this kill");
    std::fs::remove_dir(&staging).expect("the directory's removal");
    append("end volume=vol-0a incarnation=10 at_us=1050 signal=9 label=none\n");
    let mut fifth = slept(&record, 11);
    append("status volume=vol-0a incarnation=11 at_us=1150 phase=Serving\n");
    let line = ["supervised-restart", "--config", config];
    let restarted = stood(&files, &record, &BOUND, &line);
    let serving = "supervised-restart volume=vol-0a serving=11\n";
    assert_eq!(
        (restarted.status, restarted.out.as_str(), restarted.waits),
        (Some(0), serving, 0)
    );
    fifth.kill().expect("the signal");
    fifth.wait().expect("the process's end");
    let again = run(&BOUND);
    let refused = [
        "kestrike-owner: kill: the recorded child's descriptor: ",
        "kestrike-owner: kill: the process under the recorded ID could not be held to the record",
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

/// The case whose child answers `supervised-restart` through the binary's own entry.
const STREAMS_CASE: &str = "supervise_tests::the_process_s_own_word_ends_at_1_where_its_standard_output_refuses_its_report";

/// The word `supervised-restart` through the binary's own entry, the function its `main` calls with the
/// process's words, in a process that runs this case alone. The entry sets the write signals ignored
/// itself, ahead of its lab line, and hands the words on to the exercise's module last, behind the other
/// words' modules. The record's one child
/// serves. That child is a `sleep` of the case's own, which the entry's own reading of a recorded child,
/// the kernel crate's, holds as one that runs: a child that names no process would keep the word waiting.
/// With the process's standard output on a full device, on a pipe whose reader has gone, and on a
/// descriptor of the null device that is open for reading alone, the word
/// ends with status 1; with the process's own standard output it ends with status 0. The stream the words
/// get where no duplicate of standard output could be made refuses a whole line's write at once, with no
/// kind of its cause: built over a cause of the kind `Interrupted`, a stream that kept that kind would
/// have the line's writer write again without end, and the word would wait on with nothing printed.
fn refused_by_its_standard_output() {
    let (files, state, config) = lab_host("exercise-streams", None);
    let record = state.join(RECORD_NAME);
    let mut served = slept(&record, 7);
    let mut lines = std::fs::read_to_string(&record).expect("the record");
    lines.push_str("status volume=vol-0a incarnation=7 at_us=750 phase=Serving\n");
    std::fs::write(&record, lines).expect("the record");
    let line = words(&[
        "supervised-restart",
        "--config",
        config.to_str().expect("text"),
    ]);
    let full = std::fs::OpenOptions::new().write(true).open("/dev/full");
    let full = full.expect("the full device");
    let over_full = {
        let _swapped = swapped(full.as_fd(), io::stdout().as_fd());
        crate::answered(&line)
    };
    let (reader, writer) = io::pipe().expect("a pipe");
    drop(reader);
    let over_pipe = {
        let _swapped = swapped(writer.as_fd(), io::stdout().as_fd());
        crate::answered(&line)
    };
    let unwritable = std::fs::File::open("/dev/null").expect("the null device");
    let over_reading = {
        let _swapped = swapped(unwritable.as_fd(), io::stdout().as_fd());
        crate::answered(&line)
    };
    let over_own = crate::answered(&line);
    assert_eq!(
        [over_full, over_pipe, over_reading, over_own],
        [Some(1), Some(1), Some(1), Some(0)]
    );
    // The stream of a duplicate that could not be made, written on a thread of its own: a writer that
    // never returned would fail the case here, inside five seconds, and not at the child's deadline.
    let (told, heard) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        use std::io::Write;
        let mut unmade = exercise::Reports::Unmade(io::ErrorKind::Interrupted.into());
        let written = unmade.write_all(b"a report\n");
        let _ = told.send(written.map_err(|refused| refused.kind()));
    });
    let unmade = heard.recv_timeout(Duration::from_secs(5));
    assert_eq!(
        unmade,
        Ok(Err(io::ErrorKind::Other)),
        "a duplicate that was not made"
    );
    served.kill().expect("the signal");
    served.wait().expect("the process's end");
    removed([files, state]);
}

/// REPORTS-OR-NO-ZERO through the process's own invocation ([`refused_by_its_standard_output`]): the
/// binary's entry reaches the exercise's words, and hands them the process's standard output, so a word
/// whose report that stream refuses ends with status 1. An entry that no longer handed its words on to
/// the exercise's module would answer none of the four, and one that handed the words a stream whose
/// refusal they do not see would end each of the first three at 0. The words write through a duplicate of the
/// process's standard output: the process's own handle answers a write to a descriptor that is open for
/// reading alone with success, so an entry that handed the words that handle would end the third at 0.
/// The entry also hands the words the kernel
/// crate's reading of a recorded child, which holds the case's own process as one that runs.
#[test]
fn the_process_s_own_word_ends_at_1_where_its_standard_output_refuses_its_report() {
    let deadline = Duration::from_secs(60);
    child::run_through(
        alone,
        STREAMS_CASE,
        deadline,
        refused_by_its_standard_output,
    );
}

/// The case whose child answers `page` over a state directory in which the case plays the owner's side.
const PAGE_CASE: &str = "supervise_tests::page_prints_its_answer_s_lines_alone_and_ends_with_status_1_where_no_answer_comes";

/// A reading that returned a page, in the raw volume case's three lines, written out by hand: the counters
/// with the two stamps and the sequence number, the read histogram's bins and the write histogram's.
const PAGE_LINES: &str = concat!(
    r#"{"page":"open","asked_us":7000001,"returned_us":7000902,"sequence":1,"#,
    r#""read":{"ops":101,"bytes":303,"time_us":505},"write":{"ops":202,"bytes":404,"time_us":606},"#,
    r#""exceeded":{"volume_iops_us":707,"volume_throughput_us":808,"instance_iops_us":909,"#,
    r#""instance_throughput_us":1010}}"#,
    "\n",
    r#"{"page_read_latency":[[0,128,5],[128,256,7]]}"#,
    "\n",
    r#"{"page_write_latency":[[256,512,9]]}"#,
    "\n",
);

/// A reading that gave no page, in the raw volume case's one line, written out by hand.
const STATE_LINE: &str = concat!(
    r#"{"page":"close","state":"unasked","failed":"the request's run is not the run of the last open reading this owner answered"}"#,
    "\n",
);

/// The boot clock in microseconds, read by the C library's call and by no code of the word.
fn boot_us() -> u64 {
    let mut now = libc::timespec {
        tv_sec: 0,
        tv_nsec: 0,
    };
    // SAFETY: `clock_gettime` writes one `timespec` through the pointer, which names this frame's value.
    assert_eq!(
        unsafe { libc::clock_gettime(libc::CLOCK_BOOTTIME, &raw mut now) },
        0
    );
    u64::try_from(now.tv_sec).expect("a time behind the boot") * 1_000_000
        + u64::try_from(now.tv_nsec).expect("a part of a second") / 1_000
}

/// An owner's side played by hand over the state directory `state`, on a thread of its own and by the
/// standard library's file calls alone, with no code of the exchange: it waits for one request in the
/// directory `page-requests`, an entry whose name opens with `request-` and does not end in the record
/// writer's staging suffix, reads it and removes it, and, where `answer` holds lines, installs them as
/// `answer-ID` at mode 0600 by a rename. The thread returns the request's `ID` and its text. The call
/// returns only behind the thread's first look at the directory, which it reads from a channel, so the
/// word that the case starts next places its request beside an owner's side that already looks: no row
/// rests on how soon the host runs a started thread.
fn owner_by_hand(
    state: &Path,
    answer: Option<&'static str>,
) -> std::thread::JoinHandle<(String, String)> {
    let exchange = state.join("page-requests");
    let (looking, looked) = std::sync::mpsc::channel();
    let owner = std::thread::spawn(move || {
        let deadline = Instant::now() + Duration::from_secs(60);
        let mut looking = Some(looking);
        let name = loop {
            let placed = |name: &String| name.starts_with("request-") && !name.ends_with(".tmp");
            let names = entries(&exchange).into_iter();
            let found = names
                .filter_map(|name| name.into_string().ok())
                .find(placed);
            if let Some(looking) = looking.take() {
                looking.send(()).expect("the case waits for the first look");
            }
            if let Some(name) = found {
                break name;
            }
            assert!(Instant::now() < deadline, "no request was placed");
            std::thread::sleep(Duration::from_millis(2));
        };
        let text = std::fs::read_to_string(exchange.join(&name)).expect("the request's text");
        std::fs::remove_file(exchange.join(&name)).expect("the request's removal");
        let id = name["request-".len()..].to_owned();
        if let Some(lines) = answer {
            let staged = exchange.join(format!("by-hand-{id}"));
            std::fs::write(&staged, lines).expect("the answer's bytes");
            let private = std::fs::Permissions::from_mode(0o600);
            std::fs::set_permissions(&staged, private).expect("the answer's mode");
            let installed = exchange.join(format!("answer-{id}"));
            std::fs::rename(&staged, installed).expect("the answer's name");
        }
        (id, text)
    });
    looked.recv().expect("the owner's side made its first look");
    owner
}

/// `page` through the module's entry, in a child that reads its own two streams, over a state directory in
/// which the case plays the owner's side by hand ([`owner_by_hand`]):
///
/// - no directory `page-requests`, and one that others can read: status 1, nothing printed, and the line
///   that says which;
/// - an answer of three lines, a page: status 0, those bytes alone on standard output and nothing on
///   standard error. The request the owner's side read holds the five lines of its form, the run and the
///   edge the command line named, under the `ID` of its deadline and this process's ID, and its deadline
///   stands five seconds ahead of the boot clock as the case read it around the word;
/// - an answer of one line, a state, at a `close`: status 0 and that line alone;
/// - an answer over a standard output opened for reading alone: status 1 and the line that names the stream;
/// - an owner's side that takes the request and answers nothing, and no owner's side at all: status 1,
///   nothing printed, and one line that says what the word saw of its request when it withdrew it, that it
///   was gone or that it still stood and no owner's side took it inside the word's wait, each behind the
///   seven seconds the word looks for;
/// - the word over a clock of the case ([`page_by`]), with no owner's side: a clock that gives no reading
///   at the first look ends the word with status 1, nothing printed and the line that says so, which is no
///   line of a wait that passed; and behind a clock that reads past the wait's end at the first look, where
///   the case has put a directory under the request's name, the line names the error of the withdrawal;
/// - a command line of another form, a run name of another form among them: status 2 and the usage; and a
///   configuration that does not load: status 2 and the word's line.
///
/// Behind every answer the directory holds no entry: the word leaves neither its request nor its answer.
fn paged() {
    one_case_child();
    let (files, state, config) = lab_host("page", None);
    let config = config.to_str().expect("a path of text");
    let line = |at: &'static str| ["page", "--config", config, "--run", "span-1", "--at", at];
    let silent = |said: &str| {
        (
            Some(1),
            String::new(),
            format!("kestrike-owner: page: {said}\n"),
        )
    };
    let absent = "no answer: the state directory holds no directory page-requests, which a serving owner \
                  makes at its start";
    assert_eq!(answered_into_files(&files, &line("open")), silent(absent));
    let exchange = state.join("page-requests");
    let mode = |mode| std::fs::Permissions::from_mode(mode);
    std::fs::create_dir(&exchange).expect("the exchange's directory");
    std::fs::set_permissions(&exchange, mode(0o755)).expect("a mode that others read");
    let shared = "no answer: the directory page-requests is not of mode 0700 and of its state directory's \
                  user";
    assert_eq!(answered_into_files(&files, &line("open")), silent(shared));
    std::fs::set_permissions(&exchange, mode(0o700)).expect("the owner's mode");

    let ahead = boot_us();
    let owner = owner_by_hand(&state, Some(PAGE_LINES));
    let answer = (Some(0), PAGE_LINES.to_owned(), String::new());
    assert_eq!(answered_into_files(&files, &line("open")), answer);
    let behind = boot_us();
    let (id, text) = owner.join().expect("the owner's side");
    let (deadline, pid) = id.split_once('-').expect("an id of two parts");
    assert_eq!(pid, std::process::id().to_string());
    let deadline_us: u64 = deadline.parse().expect("a deadline");
    assert!(
        (ahead + 5_000_000..=behind + 5_000_000).contains(&deadline_us),
        "{deadline_us} stands five seconds ahead of a reading between {ahead} and {behind}"
    );
    let form = format!("form 1\nid {id}\nrun span-1\nat open\ndeadline_us {deadline}\n");
    assert_eq!(text, form);

    let owner = owner_by_hand(&state, Some(STATE_LINE));
    let answer = (Some(0), STATE_LINE.to_owned(), String::new());
    assert_eq!(answered_into_files(&files, &line("close")), answer);
    let (_, text) = owner.join().expect("the owner's side");
    assert!(text.contains("\nrun span-1\nat close\n"), "{text}");

    let owner = owner_by_hand(&state, Some(PAGE_LINES));
    let unwritable = std::fs::File::open(config).expect("a descriptor opened for reading alone");
    let refused = io::Error::from_raw_os_error(libc::EBADF);
    let said = format!("kestrike-owner: page: standard output: {refused}\n");
    let answer = answered_over(&unwritable, &files, &line("open"));
    assert_eq!(answer, (Some(1), said));
    owner.join().expect("the owner's side");

    let late = "no answer came by two seconds behind the request's deadline: ";
    let stood = "the request still stood and the word withdrew it";
    let owner = owner_by_hand(&state, None);
    let gone = silent(&format!(
        "{late}the request was gone from the directory when the word withdrew it: an owner's side read \
         it, refused it or removed it at its start"
    ));
    assert_eq!(answered_into_files(&files, &line("open")), gone);
    owner.join().expect("the owner's side");
    let unserved = silent(&format!(
        "{late}{stood}: no owner's side took it inside the word's wait"
    ));
    assert_eq!(answered_into_files(&files, &line("open")), unserved);
    assert_eq!(entries(&exchange), Vec::<std::ffi::OsString>::new());

    // The word over a clock of the case, with a file in the place of its standard output.
    let by_clock = |clock: &mut dyn FnMut() -> Option<u64>| {
        let printed = files.join("printed");
        let out = std::fs::File::create(&printed);
        let mut said = Vec::new();
        let status = page_by(&words(&line("open"))[1..], out, &mut said, clock);
        let printed = std::fs::read_to_string(&printed).expect("lines of text");
        let said = String::from_utf8(said).expect("a line of text");
        (Some(status), printed, said)
    };
    let reads = std::cell::Cell::new(0);
    let unread = by_clock(&mut || (reads.replace(reads.get() + 1) == 0).then(boot_us));
    let blind =
        format!("no answer: the boot clock gave no reading at a look for the answer: {stood}");
    assert_eq!((unread, reads.get()), (silent(&blind), 2));
    assert_eq!(entries(&exchange), Vec::<std::ffi::OsString>::new());
    // At the first look the case, in an owner's place, removes the request and makes a directory under
    // its name, and the clock reads more than two seconds behind the deadline.
    let kept = std::cell::RefCell::new(None);
    let unwithdrawn = by_clock(&mut || {
        let now_us = boot_us();
        let placed = entries(&exchange);
        let Some(name) = placed.first() else {
            return Some(now_us);
        };
        std::fs::remove_file(exchange.join(name)).expect("the request's removal");
        std::fs::create_dir(exchange.join(name)).expect("a directory under the request's name");
        kept.replace(Some(exchange.join(name)));
        Some(now_us + 7_000_001)
    });
    let refused = io::Error::from_raw_os_error(libc::EISDIR);
    let failed = silent(&format!("{late}the request's withdrawal failed: {refused}"));
    assert_eq!(unwithdrawn, failed);
    std::fs::remove_dir(kept.take().expect("the directory's path")).expect("its removal");
    assert_eq!(entries(&exchange), Vec::<std::ffi::OsString>::new());

    let usage = "usage: kestrike-owner supervise --config FILE\n       kestrike-owner status --config FILE\n       \
                 kestrike-owner launch --config FILE\n       \
                 kestrike-owner page --config FILE --run NAME --at open|close\n       \
                 kestrike-owner ends --config FILE\n";
    for form in [
        &["page"][..],
        &["page", "--config", config],
        &["page", "--config", config, "--run", "span-1"],
        &[
            "page", "--config", config, "--run", "span-1", "--at", "between",
        ],
        &[
            "page", "--config", config, "--run", "Span-1", "--at", "open",
        ],
        &["page", "--config", config, "--run", "", "--at", "open"],
        &[
            "page", "--config", config, "--at", "open", "--run", "span-1",
        ],
        &["page", "--state", config, "--run", "span-1", "--at", "open"],
        &[
            "page", "--config", config, "--run", "span-1", "--at", "open", "more",
        ],
    ] {
        let refused = (Some(2), String::new(), usage.to_owned());
        assert_eq!(answered_into_files(&files, form), refused, "{form:?}");
    }
    let unloaded = "kestrike-owner: page: the configuration is refused: File(Relative)\n";
    let relative = [
        "page",
        "--config",
        "relative.conf",
        "--run",
        "span-1",
        "--at",
        "open",
    ];
    let refused = (Some(2), String::new(), unloaded.to_owned());
    assert_eq!(answered_into_files(&files, &relative), refused);
    assert_eq!(entries(&exchange), Vec::<std::ffi::OsString>::new());
    removed([files, state]);
}

/// `page` prints the answer of the owner's side, a page's three lines or a state's one, alone on standard
/// output and ends with status 0; with status 1 and an empty standard output where no answer comes, the
/// directory is absent or refused, or standard output refuses the lines; and with status 2 on a refused
/// command line or configuration ([`paged`]). At a head whose entry knows no such word the entry answers
/// nothing and the case fails at its first answer. A word that printed a line of its own beside the
/// answer, ended with status 0 behind an owner that took its request and gave no answer, or left its
/// request behind fails at that row. The child's deadline runs from its start.
#[test]
fn page_prints_its_answer_s_lines_alone_and_ends_with_status_1_where_no_answer_comes() {
    let deadline = Duration::from_secs(120);
    child::run_through(alone, PAGE_CASE, deadline, paged);
}

const RANGES_CASE: &str = "supervise_tests::the_word_takes_the_statuses_of_each_range_of_a_shared_drive_and_refuses_a_ninth_owner_by_name";

fn ranged() {
    let (files, state, one) = lab_host("supervise-ranges", None);
    let drive = NvmeBinding {
        volume: "vol-0123456789abcd".into(),
        ..mapping(DeviceKind::Nvme, 0xcd01)
    };
    record(&state, Some(&drive));
    let script = files.join("two-owners");
    let mut lines = "#!/bin/sh\nfor fd; do :; done\n".to_owned();
    for (shard, range) in [(1, "vol-0123456789abcd20"), (2, "vol-0123456789abcd21")] {
        let volume = VolumeId::new(range).expect("a range's name");
        let run = (1, Incarnation::new(u64::MAX).expect("an incarnation"));
        let shard = Shard::new(shard).expect("a shard");
        let status = Status::idle(shard, volume, run, Phase::Starting);
        let mut frame = [0; STATUS_LEN];
        encode_status(&status, &mut frame).expect("a frame");
        let frame_at = files.join(range);
        std::fs::write(&frame_at, frame).expect("the frame's file");
        lines.push_str(&format!("cat '{}' >&\"$fd\"\n", frame_at.display()));
    }
    std::fs::write(&script, format!("{lines}exit 2\n")).expect("the stub");
    let mode = std::fs::Permissions::from_mode(0o700);
    std::fs::set_permissions(&script, mode).expect("the stub's mode");
    let supervised = |config: &Path| {
        let loaded = Config::load(config).expect("the configuration");
        let (stop, mut err) = (AtomicBool::new(false), Vec::new());
        let word = Supervise {
            program: &script,
            stop: &stop,
            err: &mut err,
        };
        let ended = word.run(config, &loaded);
        (ended, String::from_utf8(err).expect("lines of text"))
    };
    let owners = |count: u8| {
        let (name, keys) = (
            format!("owners-{count}.conf"),
            format!("port=4000\nowners={count}\n"),
        );
        changed(&one, &name, "port=4000\n", &keys)
    };
    let (ended, said) = supervised(&owners(9));
    assert_eq!(ended, REFUSED, "{said}");
    let refused = "kestrike-owner: supervise: the configuration is refused: ";
    assert!(
        said.starts_with(refused) && said.contains("9 owners pass the 8"),
        "{said}"
    );
    assert!(!state.join(RECORD_NAME).exists(), "no supervision began");
    let (ended, said) = supervised(&owners(2));
    assert_eq!(ended, REFUSED, "the stub's status: {said}");
    assert!(!said.contains("is dropped"), "{said}");
    let record = std::fs::read_to_string(state.join(RECORD_NAME)).expect("the record");
    let told: Vec<&str> = (record.lines())
        .filter(|line| line.starts_with("status volume=vol-0123456789abcd "))
        .filter_map(|line| line.split_once("phase="))
        .map(|(_, own)| own)
        .collect();
    assert_eq!(told, ["Starting shard=1", "Starting shard=2"], "{record}");
    removed([files, state]);
}

#[test]
fn the_word_takes_the_statuses_of_each_range_of_a_shared_drive_and_refuses_a_ninth_owner_by_name() {
    child::run_through(alone, RANGES_CASE, Duration::from_secs(60), ranged);
}

/// The case whose child answers `ends` through the module's entry over the two record files the case writes.
const ENDS_CASE: &str = "supervise_tests::ends_prints_every_end_of_the_record_in_its_order_with_the_cause_its_child_stated_and_then_the_newest_open_line";
/// The case whose child answers `ends` on a standard output that takes a part of its lines.
const ENDS_PART_CASE: &str = "supervise_tests::ends_names_standard_output_and_ends_with_status_1_where_that_stream_takes_a_part_of_its_lines";

/// Each entry of `dir` by its name, its mode, its modification time and, for a regular file, its bytes, in
/// the order of the names.
fn standing(dir: &Path) -> Vec<(OsString, u32, std::time::SystemTime, Vec<u8>)> {
    use std::os::unix::fs::MetadataExt;
    let entry = |entry: io::Result<std::fs::DirEntry>| {
        let path = entry.expect("an entry").path();
        let meta = std::fs::symlink_metadata(&path).expect("the entry's metadata");
        let bytes = match meta.is_file() {
            true => std::fs::read(&path).expect("the file's bytes"),
            false => Vec::new(),
        };
        let name = path.file_name().expect("the entry's name").to_owned();
        let modified = meta.modified().expect("its modification time");
        (name, meta.mode(), modified, bytes)
    };
    let read = std::fs::read_dir(dir).expect("the directory");
    let mut entries: Vec<_> = read.map(entry).collect();
    entries.sort();
    entries
}

/// `ends` over the two record files the case writes, in a child that reads its own two streams, beside a
/// holder of the supervisor's lock. Behind each answer the state directory holds the same names, and each
/// entry its bytes, its mode and its modification time, as ahead of it.
///
/// The word ends with status 0, nothing on standard error and, on standard output, each end of the record
/// in the record's order and then the open file's line:
///
/// - a record of two boots, the earlier with the greater incarnation and time: an exit by status 0 with the
///   cause `Exit::Stopped`, a death by signal 9 with no cause and the label `none`, and a fault with its
///   text, then the refused open's line of a later child that has no end; a word that sorted by time or by
///   incarnation would print the first end last, and one that read the newest end alone would print one;
/// - the same record as a build before the `cause` line wrote it: each end as it stands;
/// - an end with no `start` line ahead of it, with its cause;
/// - one incarnation and one time in two boots, of which the later end alone has a `cause` line: the
///   earlier end stands alone, where a word that joined a cause to an end by their numbers would print the
///   text behind both;
/// - a `cause` line that a write cut, at the record's end and closed by the next line's carriage return and
///   line feed: the end alone;
/// - an `end` line that a write cut, closed so and at the record's end: no end;
/// - a line of a kind the word does not read, and an end under a label outside the table: that end, under
///   its word;
/// - a `start` line alone, and an empty record: the open's line alone;
/// - a line of another kind that is longer than an end's line can be: the ends on both sides of it;
/// - an end and its cause ahead of more than 16 MiB of other lines and a later end: both ends, where a
///   word that read the record's last 16 MiB would print the later one alone;
/// - an open file whose line is 4,096 bytes long: that line.
///
/// The word ends with status 1 and one line on standard error that names the supervisor's record and the
/// byte at which the refused line begins, with the ends ahead of that line on standard output: at a whole
/// `end` line with a word behind its label, the form that states the text on the end's own line, with a
/// label outside the labels' form or longer than an end's line can be; at a whole `cause` line at the
/// record's first byte, under another incarnation, time or volume than the `end` line ahead of it, behind
/// a `start` line, behind a part of a line, behind another `cause` line, with no text, or with a time that
/// does not read. It ends with status 1 and the open's error, with nothing on standard output, where no
/// record stands, which it does not make, and where a link stands at the record's name; with the open
/// file's line where no open file stands or the file does not hold one whole open line: no byte, the
/// tag with a volume and an incarnation and nothing behind them, a line with no line feed, two lines,
/// another tag, an incarnation of zero, the fields in another order, or a line longer than 4,096 bytes. A
/// command line of another form ends with status 2 and the usage, and one whose configuration does not
/// load with status 2 and the word's line. On a standard output opened for reading alone, and on the full
/// device, the word ends with status 1 and the line that names the stream.
fn ended() {
    one_case_child();
    let (files, state, config) = lab_host("ends", None);
    let config = config.to_str().expect("a path of text");
    let line = ["ends", "--config", config];
    let held = std::fs::File::open(&state).expect("the state directory");
    held.lock().expect("the supervisor's lock");
    let (record, open) = (state.join(RECORD_NAME), state.join(OPEN_NAME));
    let end = |incarnation: u64, at_us: u64, wait: &str, label: &str| {
        format!(
            "end volume={VOLUME} incarnation={incarnation} at_us={at_us} {wait} label={label}\n"
        )
    };
    let cause = |incarnation: u64, at_us: u64, text: &str| {
        format!("cause volume={VOLUME} incarnation={incarnation} at_us={at_us} text={text}\n")
    };
    let other = |kind: &str, incarnation: u64, at_us: u64, own: &str| {
        format!("{kind} volume={VOLUME} incarnation={incarnation} at_us={at_us} {own}\n")
    };
    let start = |incarnation: u64, at_us: u64, pid: u32| {
        let own = format!("pid={pid} started=9 executable-sha256=unread command=owner run");
        other("start", incarnation, at_us, &own)
    };
    // An end as the word prints it: its line of the record, with the text behind it where it has one.
    let shown = |end: &str, cause: Option<&str>| {
        let end = end.strip_suffix('\n').expect("a whole line");
        match cause {
            Some(text) => format!("{end} cause={text}\n"),
            None => format!("{end}\n"),
        }
    };
    let laid = |name: &Path, bytes: Option<&[u8]>| match bytes {
        Some(bytes) => std::fs::write(name, bytes).expect("the file"),
        None => match std::fs::remove_file(name) {
            Err(error) if error.kind() != io::ErrorKind::NotFound => panic!("{error}"),
            _ => {}
        },
    };
    // The word's answer over a record and an open file of these bytes, each absent where it has none.
    let answered = |row: &str, bytes: Option<&[u8]>, opened: Option<&[u8]>| {
        laid(&record, bytes);
        laid(&open, opened);
        let stood = standing(&state);
        let answer = answered_into_files(&files, &line);
        let stands = standing(&state) == stood;
        assert!(stands, "{row}: the state directory stands as it stood");
        answer
    };
    let refused = format!(
        "open volume={VOLUME} incarnation=1120 refused restart::Check::Local local=Unreadable\n"
    );
    let fault = "Exit::Fault duties: the holder names another volume than the bump committed";
    let (killed, faulted) = (
        end(7, 120, "signal=9", "none"),
        end(8, 150, "exit=6", "fault"),
    );
    let boots = |causes: bool| {
        let cause = |incarnation, at_us, text| match causes {
            true => cause(incarnation, at_us, text),
            false => String::new(),
        };
        [
            start(9000, 900_000, 31),
            end(9000, 910_000, "exit=0", "stopped"),
            cause(9000, 910_000, "Exit::Stopped"),
            start(7, 100, 41),
            other("status", 7, 105, "phase=Serving"),
            other("counts", 7, 119, "reports_late=none"),
            killed.clone(),
            start(8, 130, 42),
            other("line", 8, 140, "text=a line of another tag"),
            faulted.clone(),
            cause(8, 150, fault),
            start(1120, 1130, 43),
        ]
        .concat()
    };
    let stated = format!(
        "end volume={VOLUME} incarnation=9000 at_us=910000 exit=0 label=stopped cause=Exit::Stopped\n\
         end volume={VOLUME} incarnation=7 at_us=120 signal=9 label=none\n\
         end volume={VOLUME} incarnation=8 at_us=150 exit=6 label=fault cause={fault}\n"
    );
    let unstated = format!(
        "end volume={VOLUME} incarnation=9000 at_us=910000 exit=0 label=stopped\n\
         end volume={VOLUME} incarnation=7 at_us=120 signal=9 label=none\n\
         end volume={VOLUME} incarnation=8 at_us=150 exit=6 label=fault\n"
    );
    let held_text = "Exit::Held recovery=Target { generation: ShardGeneration(1), owner: Host(7), attempts: 4 }";
    let part = format!("cause volume={VOLUME} incarnation=8 at_us=150 text=Exit::Fau");
    let cut = format!("end volume={VOLUME} incarnation=8 at_us=150 exit=6 lab");
    let halted = end(8, 150, "exit=0", "halted");
    let long = other("line", 8, 140, &format!("text={}", "x".repeat(9000)));
    let rows: Vec<(&str, String, String)> = vec![
        ("two boots and a later refused open", boots(true), stated),
        (
            "a record of a build before the cause line",
            boots(false),
            unstated,
        ),
        (
            "an end with no start ahead of it",
            [end(7, 120, "exit=4", "held"), cause(7, 120, held_text)].concat(),
            shown(&end(7, 120, "exit=4", "held"), Some(held_text)),
        ),
        (
            "one incarnation and one time in two boots",
            [
                killed.clone(),
                start(7, 100, 41),
                end(7, 120, "exit=6", "fault"),
                cause(7, 120, "Exit::Fault of the later boot"),
            ]
            .concat(),
            [
                shown(&killed, None),
                shown(
                    &end(7, 120, "exit=6", "fault"),
                    Some("Exit::Fault of the later boot"),
                ),
            ]
            .concat(),
        ),
        (
            "a cause that a write cut at the record's end",
            format!("{faulted}{part}"),
            shown(&faulted, None),
        ),
        (
            "a cut cause that the next line closed",
            format!("{faulted}{part}\r\n{}", start(1120, 1130, 43)),
            shown(&faulted, None),
        ),
        (
            "an end that a write cut",
            format!(
                "{}{cut}\r\n{}{cut}el=fault",
                start(8, 130, 42),
                start(1120, 1130, 43)
            ),
            String::new(),
        ),
        (
            "a line of another kind and a label outside the table",
            [other("later", 8, 149, "word=1"), halted.clone()].concat(),
            shown(&halted, None),
        ),
        ("a start alone", start(7, 100, 41), String::new()),
        ("an empty record", String::new(), String::new()),
        (
            "a line longer than an end's",
            [killed.clone(), long, faulted.clone()].concat(),
            [shown(&killed, None), shown(&faulted, None)].concat(),
        ),
    ];
    for (row, bytes, ends) in &rows {
        let answer = answered(row, Some(bytes.as_bytes()), Some(refused.as_bytes()));
        let printed = format!("{ends}{refused}");
        assert_eq!(answer, (Some(0), printed, String::new()), "{row}");
    }
    // More than 16 MiB of lines between an end with its cause and a later end.
    let filler = other("line", 8, 140, &format!("text={}", "y".repeat(4000)));
    let ahead = [
        end(7, 120, "exit=6", "fault"),
        cause(7, 120, "Exit::Fault ahead"),
    ]
    .concat();
    let later = end(8, 99_000, "exit=0", "stopped");
    let far = [ahead.as_str(), filler.repeat(4400).as_str(), later.as_str()].concat();
    assert!(
        far.len() > (1 << 24) + ahead.len() + later.len(),
        "{}",
        far.len()
    );
    let answer = answered(
        "sixteen mebibytes",
        Some(far.as_bytes()),
        Some(refused.as_bytes()),
    );
    let both = [
        shown(&end(7, 120, "exit=6", "fault"), Some("Exit::Fault ahead")),
        shown(&later, None),
        refused.clone(),
    ]
    .concat();
    assert_eq!(answer, (Some(0), both, String::new()));
    // The open file's longest line.
    let head = format!("open volume={VOLUME} incarnation=1120 refused ");
    let longest = format!("{head}{}\n", "c".repeat(4096 - head.len()));
    let answer = answered(
        "the longest open line",
        Some(killed.as_bytes()),
        Some(longest.as_bytes()),
    );
    let printed = format!("{}{longest}", shown(&killed, None));
    assert_eq!(answer, (Some(0), printed, String::new()));

    let unwritten = "does not read as the record's writer writes one";
    let an_end = format!("is an `end` line and {unwritten}");
    let a_cause = format!("is a `cause` line and {unwritten}");
    let unplaced = "is a `cause` line directly behind no `end` line of its volume, its incarnation and its \
                    time";
    let stopped = "Exit::Stopped";
    let behind_a_start = [faulted.clone(), start(9, 160, 44)].concat();
    let behind_a_part = format!("{faulted}{part}\r\n");
    let once = [faulted.clone(), cause(8, 150, "Exit::Fault once")].concat();
    let refusals: Vec<(&str, String, String, String, &str)> = vec![
        (
            "the text on the end's own line",
            killed.clone(),
            format!("{} cause=Exit::Fault one line\n", faulted.trim_end()),
            shown(&killed, None),
            an_end.as_str(),
        ),
        (
            "a label outside the form",
            String::new(),
            end(8, 150, "exit=6", "Fault"),
            String::new(),
            an_end.as_str(),
        ),
        (
            "an end longer than an end's line",
            String::new(),
            end(8, 150, "exit=0", &"a".repeat(9000)),
            String::new(),
            an_end.as_str(),
        ),
        (
            "a cause at the first byte",
            String::new(),
            cause(7, 120, stopped),
            String::new(),
            unplaced,
        ),
        (
            "another incarnation",
            faulted.clone(),
            cause(7, 150, stopped),
            shown(&faulted, None),
            unplaced,
        ),
        (
            "another time",
            faulted.clone(),
            cause(8, 151, stopped),
            shown(&faulted, None),
            unplaced,
        ),
        (
            "another volume",
            faulted.clone(),
            format!("cause volume=vol-0fedcba9876543210 incarnation=8 at_us=150 text={stopped}\n"),
            shown(&faulted, None),
            unplaced,
        ),
        (
            "behind a start",
            behind_a_start,
            cause(8, 150, stopped),
            shown(&faulted, None),
            unplaced,
        ),
        (
            "behind a part of a line",
            behind_a_part,
            cause(8, 150, stopped),
            shown(&faulted, None),
            unplaced,
        ),
        (
            "a second cause",
            once,
            cause(8, 150, "Exit::Fault twice"),
            shown(&faulted, Some("Exit::Fault once")),
            unplaced,
        ),
        (
            "no text",
            faulted.clone(),
            format!("cause volume={VOLUME} incarnation=8 at_us=150 text=\n"),
            shown(&faulted, None),
            a_cause.as_str(),
        ),
        (
            "a time that does not read",
            faulted.clone(),
            format!("cause volume={VOLUME} incarnation=8 at_us=x text={stopped}\n"),
            shown(&faulted, None),
            a_cause.as_str(),
        ),
    ];
    for (row, ahead, refused_line, printed, what) in &refusals {
        let bytes = format!("{ahead}{refused_line}{}", start(1120, 1130, 43));
        let answer = answered(row, Some(bytes.as_bytes()), Some(refused.as_bytes()));
        let said = format!(
            "kestrike-owner: ends: the supervisor's record: its line at byte {} {what}\n",
            ahead.len()
        );
        assert_eq!(answer, (Some(1), printed.clone(), said), "{row}");
    }

    let absent = io::Error::from_raw_os_error(libc::ENOENT);
    let unread = format!("kestrike-owner: ends: the supervisor's record: {absent}\n");
    let answer = answered("no record", None, Some(refused.as_bytes()));
    assert_eq!(answer, (Some(1), String::new(), unread));
    let aside = files.join("aside");
    std::fs::write(&aside, boots(true)).expect("a record beside the state directory");
    std::os::unix::fs::symlink(&aside, &record).expect("a link at the record's name");
    let stood = standing(&state);
    let looped = io::Error::from_raw_os_error(libc::ELOOP);
    let linked = format!("kestrike-owner: ends: the supervisor's record: {looped}\n");
    assert_eq!(
        answered_into_files(&files, &line),
        (Some(1), String::new(), linked)
    );
    assert!(standing(&state) == stood, "a link at the record's name");
    std::fs::remove_file(&record).expect("the link's removal");
    let unopened = format!("kestrike-owner: ends: the open file: {absent}\n");
    let answer = answered("no open file", Some(boots(true).as_bytes()), None);
    assert_eq!(answer, (Some(1), String::new(), unopened));
    let unformed = [
        String::new(),
        format!("open volume={VOLUME} incarnation=1120\n"),
        format!("open volume={VOLUME} incarnation=1120 \n"),
        format!("open volume={VOLUME} incarnation=1120 refused x"),
        format!("{refused}{refused}"),
        format!("opened volume={VOLUME} incarnation=1120 refused x\n"),
        format!("open volume={VOLUME} incarnation=0 refused x\n"),
        format!("open incarnation=1120 volume={VOLUME} refused x\n"),
        format!("{head}{}\n", "c".repeat(4097 - head.len())),
    ];
    let unheld = "kestrike-owner: ends: the open file: it does not hold one whole open line\n";
    for bytes in &unformed {
        let answer = answered(
            "an open file",
            Some(boots(true).as_bytes()),
            Some(bytes.as_bytes()),
        );
        assert_eq!(
            answer,
            (Some(1), String::new(), unheld.to_owned()),
            "{bytes:?}"
        );
    }

    laid(&record, Some(boots(true).as_bytes()));
    laid(&open, Some(refused.as_bytes()));
    let stood = standing(&state);
    let unwritable = std::fs::File::open(config).expect("a descriptor opened for reading alone");
    let closed = io::Error::from_raw_os_error(libc::EBADF);
    let said = format!("kestrike-owner: ends: standard output: {closed}\n");
    assert_eq!(answered_over(&unwritable, &files, &line), (Some(1), said));
    let mut full = std::fs::OpenOptions::new();
    let full = full.write(true).open("/dev/full").expect("the full device");
    let spent = io::Error::from_raw_os_error(libc::ENOSPC);
    let said = format!("kestrike-owner: ends: standard output: {spent}\n");
    assert_eq!(answered_over(&full, &files, &line), (Some(1), said));
    let usage = "usage: kestrike-owner supervise --config FILE\n       kestrike-owner status --config FILE\n       \
                 kestrike-owner launch --config FILE\n       \
                 kestrike-owner page --config FILE --run NAME --at open|close\n       \
                 kestrike-owner ends --config FILE\n";
    for form in [
        &["ends"][..],
        &["ends", "--config"],
        &["ends", "--state", config],
        &["ends", "--config", config, "more"],
    ] {
        let refused = (Some(2), String::new(), usage.to_owned());
        assert_eq!(answered_into_files(&files, form), refused, "{form:?}");
    }
    let unloaded = "kestrike-owner: ends: the configuration is refused: File(Relative)\n";
    assert_eq!(
        answered_into_files(&files, &["ends", "--config", "relative.conf"]),
        (Some(2), String::new(), unloaded.to_owned())
    );
    assert!(
        standing(&state) == stood,
        "the refused streams and command lines"
    );
    let names: Vec<OsString> = stood.into_iter().map(|(name, ..)| name).collect();
    assert_eq!(names, ["mappings", OPEN_NAME, RECORD_NAME]);
    drop(held);
    removed([files, state]);
}

/// `ends` prints every end of the supervisor's record in the record's order, each as its `end` line holds
/// it with the cause its child stated where the record holds one directly behind it, and then the newest
/// open line; it refuses a record or an open file that it cannot read as their writer writes them, by name
/// ([`ended`]). At a head whose entry knows no such word the entry answers nothing and the case fails at
/// its first answer. A word that sorted the ends, read the record's end alone, asked a start for each end,
/// joined a cause by its numbers alone or across another line, took an open file with nothing behind its
/// incarnation, made an absent record, or left a refused write unsaid fails at that row. The child's
/// deadline runs from its start.
#[test]
fn ends_prints_every_end_of_the_record_in_its_order_with_the_cause_its_child_stated_and_then_the_newest_open_line()
 {
    let deadline = Duration::from_secs(120);
    child::run_through(alone, ENDS_CASE, deadline, ended);
}

/// `ends` on a standard output that takes a part of its lines, in a child that runs this case alone: a
/// regular file whose size limit leaves room for the first 40 bytes the word writes, with the write
/// signals ignored as the binary's entry sets them and standard error a pipe of the child's own. The word
/// ends with status 1 and the line that names standard output, the file holds those 40 bytes behind its
/// own first line, and the two record files stand as they stood. A word that left its write unchecked
/// would end with status 0 over a standard output that holds a part of the first end.
fn parted() {
    let (files, state, config) = lab_host("ends-part", None);
    let config = config.to_str().expect("a path of text");
    let ends = format!(
        "end volume={VOLUME} incarnation=7 at_us=120 signal=9 label=none\n\
         end volume={VOLUME} incarnation=8 at_us=150 exit=6 label=fault\n"
    );
    let opened = format!("open volume={VOLUME} incarnation=8 refused Exit::Stopped\n");
    std::fs::write(state.join(RECORD_NAME), &ends).expect("the record");
    std::fs::write(state.join(OPEN_NAME), &opened).expect("the open file");
    let stood = standing(&state);
    let (path, file, size) = file_at_its_limit("ends");
    let mut limit = libc::rlimit {
        rlim_cur: 0,
        rlim_max: 0,
    };
    // SAFETY: `limit` is a valid place for the call to fill.
    let read = unsafe { libc::getrlimit(libc::RLIMIT_FSIZE, &mut limit) };
    assert_eq!(read, 0, "the file size limit is read");
    limit.rlim_cur = size + 40;
    // SAFETY: `limit` is a valid limit for the call to read, and the call sets the soft limit of this
    // one-case child alone.
    let set = unsafe { libc::setrlimit(libc::RLIMIT_FSIZE, &limit) };
    assert_eq!(set, 0, "the soft file size limit is set");
    kestrike::native::ignore_write_signals().expect("the signals' dispositions");
    let (said, saying) = io::pipe().expect("a pipe");
    let answer = {
        let _out = swapped(file.as_fd(), io::stdout().as_fd());
        let _err = swapped(saying.as_fd(), io::stderr().as_fd());
        invoked(&words(&["ends", "--config", config]))
    };
    drop(saying);
    let large = io::Error::from_raw_os_error(libc::EFBIG);
    let named = format!("kestrike-owner: ends: standard output: {large}\n");
    assert_eq!((answer, heard(said)), (Some(1), named));
    let took = std::fs::read_to_string(&path).expect("the file's bytes");
    let part = format!("the file's first line\n{}", &ends[..40]);
    assert_eq!(took, part);
    assert!(standing(&state) == stood, "the two record files");
    std::fs::remove_file(&path).expect("the case's file is removed");
    removed([files, state]);
}

#[test]
fn ends_names_standard_output_and_ends_with_status_1_where_that_stream_takes_a_part_of_its_lines() {
    child::run_through(alone, ENDS_PART_CASE, Duration::from_secs(60), parted);
}
