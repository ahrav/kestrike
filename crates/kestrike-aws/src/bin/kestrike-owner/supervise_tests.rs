//! The cases of the words `supervise`, `status`, `launch` and `page`: the label and the next start each status of
//! `run` names,
//! the command line the supervisor starts an incarnation with, the statuses of a supervision's end, the
//! refusals ahead of the record, the read of a record, a supervision over stub children that end with
//! statuses of `run`, the report a supervision seals over a state directory `init` provisioned, the two
//! duties of the calling process that a process shows: a record write at the
//! file size limit that fails as a write, and a standard error that nobody reads, and the three lines of
//! `launch` over records the cases write and from a copy of the test executable whose file is replaced.
//! Behind them stand the
//! cases of the exercise's six words, `start`, `kill`, `supervised-restart`, `stop`, `stop-proven` and `start-kept`, which read the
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
use kestrike::bind::{BOOT_MARK_NAME, DeviceKind, LOCK_NAME, NvmeBinding, OwnerLock};
use kestrike::failover::records::VolumeId;
use kestrike::failover::report::{Ended as Label, Phase, Reader, ReportKey};
use kestrike::host::config::Config;
use kestrike::host::link::{Incarnation, STATUS_LEN, Status, encode_status};
use kestrike::net::ownership::Shard;

use crate::exercise::{self, Exercise};
use crate::lab_tests::{BOOT, INSTANCE, lab_host, locking, mapping, record, snapshot};
use crate::run::tests::{
    alone, changed, exposed_to_the_size_signal, file_at_its_limit, filled, heard,
    left_stopped_under_the_mark, one_case_child, removed, swapped, words,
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
        (0..=6).chain(8..=11).chain([13]).collect::<Vec<i32>>(),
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
                 kestrike-owner page --config FILE --run NAME --at open|close\n";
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
/// The report's writer is the configuration's own host, host 7 of the lab host's file, which a seed of the
/// owner's store names the shard's owner, so the shell's host number is the lab holder's and not the file
/// store's constant 1. Over the second, whose host key was replaced behind `init`,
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
    assert_eq!(report.writer.host, loaded.host);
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
/// its instance and the configuration's own host as its agent's. A word that named another instance would end the first supervision's read as `instance`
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
                 kestrike-owner page --config FILE --run NAME --at open|close\n";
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
    /// What each read of the proof's properties ([`exercise::SHOWN`]) prints; the last one repeats, and
    /// [`UNSEEN`] stands for a read that fails.
    shown: &'s [&'s str],
    /// The directory of the control groups, in which a case lays a group's `cgroup.events`.
    groups: &'s str,
    /// What the first wait leaves in the `cgroup.events` of [`GROUP`]: the file's text, the empty text
    /// for a group that is removed, and `None` for a stand that lays no group.
    emptied: Option<&'s str>,
    /// The active state that [`TARGET`] reads; [`UNSEEN`] stands for a look that fails.
    target: &'s str,
    /// The text each wait appends to the supervisor's record; a wait behind the last appends nothing. An
    /// entry that opens with [`REPLACED`] replaces the record, [`REMOVED`] removes it and [`EXPOSED`]
    /// lets every user write it.
    appended: &'s [&'s str],
    /// The line each wait leaves in the state directory's open file; a wait behind the last, and one
    /// whose text is empty, leaves the file as it stands.
    opened: &'s [&'s str],
    /// The process IDs of the record's children whose processes do not run; each other child's does.
    gone: &'s [u32],
    /// The count of looks at whether a child's process runs that find it as `gone` states; each look
    /// behind them finds no process.
    runs: usize,
    /// The instance and the boot the host reads as its own; `None` for a host whose two do not read.
    host: Option<(&'s str, &'s str)>,
    /// The reading of the host's boot clock, in microseconds; `None` for a clock that gives none.
    clock: Option<u64>,
    /// Whether the service manager refuses each request that is no look: a start and a stop of the unit,
    /// and the want of it under the target.
    unasked: bool,
    /// The count of writes standard output takes; it refuses each write behind them.
    taken: usize,
}

/// A unit that reads `active` beside a bind command that ends at status 0 with the line `bound`, a
/// record whose every child's process runs, a host that reads the lab host's instance and boot, and a
/// boot clock that reads 5,000.
const BOUND: Stand<'static> = Stand {
    bind: Some((0, "bound")),
    states: &["active"],
    shown: &[""],
    groups: "",
    emptied: None,
    target: "active",
    appended: &[],
    opened: &[],
    gone: &[],
    runs: usize::MAX,
    host: Some((INSTANCE, BOOT)),
    clock: Some(5_000),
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
/// The word `stop-proven` reads the proof's properties with, written out: a property that the program's
/// own constant misspelled meets no stand-in.
const PROOF: &str = "--property=LoadState,ActiveState,InvocationID,Result,ExecMainCode,ExecMainStatus,\
    ExecMainExitTimestampMonotonic,ControlGroup";
/// The control group of [`OWNER_UNIT`] and the target that `stop-proven` names the unit under.
const GROUP: &str = "/system.slice/kestrike-owner@owner.service";
const TARGET: &str = "multi-user.target";
/// A bind program's path, which no case starts.
const BIND: &str = "/usr/local/bin/kestrike-bind";
/// The entry of a stand-in's states at which the service manager refuses the look.
const UNSEEN: &str = "a look that fails";
/// The word that opens an entry of a stand's appended texts which replaces the record whole: the
/// record's front left its last bytes.
const REPLACED: &str = "replaced:";
/// The entries of a stand's appended texts at which the record is removed, and at which it is given the
/// mode 0666, under which it fails the rule of a state directory's record.
const REMOVED: &str = "removed:";
const EXPOSED: &str = "exposed:";
/// The most waits a word takes over a stand-in: above the 1240 looks of `stop`, so a word that would wait
/// on fails its case in place of holding it.
const WAITS: usize = 2000;

/// Runs the exercise word of the command line `line` over `stand`, with `units` as the unit's
/// configuration directory and `record` as the supervisor's record that the waits append to.
fn stood(units: &Path, record: &Path, stand: &Stand<'_>, line: &[&str]) -> Stood {
    let ran = RefCell::new(Vec::new());
    let (looks, reads, waits) = (Cell::new(0), Cell::new(0), Cell::new(0));
    // A trace joins a command's words with spaces, so a word that holds one would read as two.
    let spaced = |word: &str| word.contains(' ');
    let systemctl = |words: &[&str]| {
        assert!(!words.iter().copied().any(spaced), "{words:?}");
        ran.borrow_mut()
            .push(format!("systemctl {}", words.join(" ")));
        match words {
            ["show", PROOF, _] => {
                let at = reads.get().min(stand.shown.len() - 1);
                reads.set(reads.get() + 1);
                match stand.shown[at] {
                    UNSEEN => Err(io::Error::other("Failed to connect to bus")),
                    shown => Ok(shown.to_owned()),
                }
            }
            ["show", _, _, TARGET] => match stand.target {
                UNSEEN => Err(io::Error::other("Failed to connect to bus")),
                state => Ok(format!("{state}\n")),
            },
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
            match lines.strip_prefix(REPLACED) {
                Some(whole) => written = whole.as_bytes().to_vec(),
                None => written.extend_from_slice(lines.as_bytes()),
            }
            match *lines {
                REMOVED => std::fs::remove_file(record).expect("the record's removal"),
                EXPOSED => {
                    let exposed = std::fs::Permissions::from_mode(0o666);
                    std::fs::set_permissions(record, exposed).expect("the record's mode");
                }
                _ => std::fs::write(record, written).expect("the record"),
            }
        }
        // The first wait of a stop leaves the group as the stand states it: emptied, or removed.
        let events = Path::new(stand.groups)
            .join(&GROUP[1..])
            .join("cgroup.events");
        match stand.emptied.filter(|_| waits.get() == 0) {
            Some("") => std::fs::remove_file(events).expect("the group's removal"),
            Some(left) => std::fs::write(events, left).expect("the group's events"),
            None => {}
        }
        let opened = stand.opened.get(waits.get());
        if let Some(line) = opened.filter(|line| !line.is_empty()) {
            std::fs::write(record.with_file_name(OPEN_NAME), line).expect("the open file");
        }
        waits.set(waits.get() + 1);
        Ok(())
    };
    let ran_looks = Cell::new(0_usize);
    let running = |run: &Run| {
        let look = ran_looks.get();
        ran_looks.set(look.saturating_add(1));
        look < stand.runs && !stand.gone.contains(&run.start.pid)
    };
    let identity = || {
        stand
            .host
            .map(|(own, boot)| (own.to_owned(), boot.to_owned()))
    };
    let clock = || stand.clock;
    let (mut out, mut err) = (Taking(stand.taken, Vec::new()), Vec::new());
    let status = {
        let mut exercise = Exercise {
            units,
            groups: Path::new(stand.groups),
            systemctl: &systemctl,
            bind: &bind,
            running: &running,
            identity: &identity,
            clock: &clock,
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

/// WORDS-RUN-NOTHING-REFUSED: each of the six words ends with status 2 and runs nothing, neither the bind
/// command nor a request of the unit nor a wait, for a command line of another form, with the usage text;
/// for a `start` whose bind program is no absolute path, the same; for a `start`, a `stop`, a
/// `stop-proven` or a `start-kept` whose FILE
/// is a configuration that loads and is no `<i>.conf` of the unit's directory, by its place or by its
/// ending, `owner.bak` and `owner` in that directory among them, or whose stem holds a letter no unit's
/// name takes, with the line that says so; for a configuration that does not open, with the loader's own
/// cause for that; and for a configuration that is refused, one whose key file stands under the kill
/// file's name in its state directory among them, with the loader's refusal. A first word that is none of
/// the six is no word of the exercise. A `start` that ran its bind command ahead of these would bind a
/// volume for a unit it then refuses to name. No refused word writes: the three hosts' configuration and
/// state directories read behind the last row as they read ahead of the first. The usage text ends with
/// the eight statuses as the case states them, and holds the count of looks of `stop` as the module's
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
        "  1  the word ended short behind a configuration it accepted; a kill that ends so sent no signal, a start whose report of the bind was refused ends so with the unit not asked for, whatever the bind's status was, and a stop-proven that ends so did not ask its unit to stop\n",
        "  2  the command line or the configuration is refused, and nothing was run\n",
        "  3  start: the bind command's status was not 0, and the unit was not asked for\n",
        "  4  stop: the unit reads failed, or did not read inactive in 1240 looks a quarter of a second apart\n",
        "  5  kill: the signal was sent, and the kill file's write was not confirmed or standard output refused the note\n",
        "  6  stop-proven: the stop gave no proof of an orderly end, or standard output refused the proof's report; it is no event of the exercise, and the host is held until its next boot\n",
        "  7  start-kept: the mappings record is not this host's from this boot, its binding does not name the volume of a newest child of the record that has an end, that end is one behind which the supervisor starts no child, or the unit does not read inactive or failed, and the unit was not asked for\n",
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
    let lines: [&[&str]; 19] = [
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
        &["stop-proven"],
        &["stop-proven", "--config", config, "now"],
        &["start-kept", "--config"],
        &["start-kept", "--config", config, "--", BIND],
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
        ("stop-proven", &files, &elsewhere, no_unit.as_str()),
        ("start-kept", &files, &backup, no_unit.as_str()),
        ("stop-proven", &files, &absent, unopened),
        ("start-kept", &files, &absent, unopened),
        ("stop-proven", &kill_files, &unplaced, entry),
        ("start-kept", &kill_files, &unplaced, entry),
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

/// `start` on a host whose newest child waits: the unit's child publishes `Starting` and then `Standby`,
/// as a host the records name standby or in no role does, and the word ends at 0 with
/// `start volume=V incarnation=N standby_us=T`, the time of that child's `Standby` status line in the place
/// of a serving time, behind one look at the unit for each wait. The line names the phase and shows no
/// role. A child at `Standby` whose process does not run, and one at `Standby` that has its `end` line,
/// each leave the word waiting, and the unit that then reads `failed` ends it at status 1: a word that
/// took such a child by its lines would end at 0 on it. A word that waited for `Serving` alone would wait
/// on a standby's host until its caller's deadline.
#[test]
fn start_ends_at_0_on_a_newest_child_that_waits_at_standby_and_prints_the_time_of_that_status() {
    let (files, state, config) = lab_host("exercise-standby", None);
    let record = state.join(RECORD_NAME);
    let config = config.to_str().expect("a path of text");
    let line = ["start", "--config", config, "--", BIND];
    let waiting = Stand {
        appended: &[
            concat!(
                "start volume=vol-0a incarnation=4 at_us=2100 pid=51 started=14 command=owner run\n",
                "status volume=vol-0a incarnation=4 at_us=2110 phase=Starting\n",
            ),
            "status volume=vol-0a incarnation=4 at_us=2130 phase=Standby\n",
        ],
        ..BOUND
    };
    let first = stood(&files, &record, &waiting, &line);
    let printed = "bind status=0 line=bound\nstart volume=vol-0a incarnation=4 standby_us=2130\n";
    assert_eq!(
        (first.status, first.out.as_str(), first.err.as_str()),
        (Some(0), printed, "")
    );
    assert_eq!(first.waits, 2);
    let short = "kestrike-owner: start: unit=kestrike-owner@owner.service state=failed: the unit does not \
                 run, and the supervisor's record shows no child that serves\n";
    // The child's process does not run.
    let gone = Stand {
        gone: &[51],
        states: &["failed"],
        ..BOUND
    };
    let lost = stood(&files, &record, &gone, &line);
    assert_eq!(
        (lost.status, lost.out.as_str(), lost.err.as_str()),
        (Some(1), "bind status=0 line=bound\n", short)
    );
    // The child has its end.
    let mut ended = std::fs::read(&record).expect("the record");
    ended.extend_from_slice(b"end volume=vol-0a incarnation=4 at_us=2200 exit=0 label=stopped\n");
    std::fs::write(&record, ended).expect("the record");
    let stopped = Stand {
        states: &["failed"],
        ..BOUND
    };
    let over = stood(&files, &record, &stopped, &line);
    assert_eq!(
        (over.status, over.out.as_str(), over.err.as_str()),
        (Some(1), "bind status=0 line=bound\n", short)
    );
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

/// A unit's properties behind an orderly stop, as the proof's read prints them, in the service manager's
/// own words: a loaded unit of one invocation that is inactive with the result `success`, whose main
/// process exited by its own code (1, the kernel's `CLD_EXITED`) at status 0, with a stamp of that exit.
const ORDERLY: &str = "LoadState=loaded\nActiveState=inactive\n\
    InvocationID=5f0c1d2e3a4b4c5d8e9fa0b1c2d3e4f5\nResult=success\nExecMainCode=1\nExecMainStatus=0\n\
    ExecMainExitTimestampMonotonic=5200\nControlGroup=\n";
/// The invocation that [`ORDERLY`] reads.
const INVOCATION: &str = "5f0c1d2e3a4b4c5d8e9fa0b1c2d3e4f5";
/// What the service manager prints of a unit it has dropped and loads anew for the read: no invocation,
/// and the result `success` and status 0 as its defaults.
const DROPPED: &str = "LoadState=loaded\nActiveState=inactive\nInvocationID=\nResult=success\n\
    ExecMainCode=0\nExecMainStatus=0\nExecMainExitTimestampMonotonic=0\nControlGroup=\n";
/// A record whose newest child, incarnation 2, serves behind a child that a signal ended.
const SERVED: &str = "start volume=vol-0a incarnation=1 at_us=100 pid=41 started=9 command=owner run\n\
    end volume=vol-0a incarnation=1 at_us=120 signal=9 label=none\n\
    start volume=vol-0a incarnation=2 at_us=1130 pid=43 started=12 command=owner run\n\
    status volume=vol-0a incarnation=2 at_us=1150 phase=Serving\n";
/// The `end` line of an owner that ended stopped, for the newest child of [`SERVED`].
const STOPPED_END: &str = "end volume=vol-0a incarnation=2 at_us=5200 exit=0 label=stopped\n";

/// ORDERLY-BY-PROOF, by its rows. The proof stands where the record's newest child ended at exit 0, at
/// the time of the request or behind it and with no byte of the record behind its end line, no
/// mark of the boot stands behind the stop and
/// the unit reads [`ORDERLY`] under the invocation held ahead of the stop, with its group gone or reading
/// `populated 0`, and it names that child and the time of its end. Each other row changes one reading and
/// is no proof, by the name of what was asked: an end by a signal, an end at another status, no end and
/// no child; an end that the record times ahead of the request, where a proof that asked no time of the
/// end would pass a child that ended by itself; an end line with a later child's lines behind it, a
/// `start` line that a write cut and that child's end by a signal, which the reader gives to no child,
/// and with the cut part alone, closed or not, where a proof that took the newest child's end for the
/// record's last event would pass; a newest child that states the held child's start under another
/// start tick or another command line, another process's line, which a proof that compared the
/// start's other fields alone would take for the held child; a read of the mark that gave its line,
/// which the proof hands on,
/// where a proof that took
/// the exit at status 0 for the child's word of its release would pass; seven other words of the result
/// and one that is none, which claim no whole list of the
/// service manager's words; a
/// unit that is not loaded, one of another invocation, the dropped unit, and under an empty held
/// invocation a unit that reads so in every other word, which a proof that did not ask for a held
/// invocation would pass; a main process that reads as killed, another status, another state and an exit with no
/// stamp; and a group that holds a process or does not read. A proof that took the state `inactive`
/// alone would pass each row of a result, and one that took the result alone would pass the dropped
/// unit and the unit of another invocation.
#[test]
fn an_orderly_end_is_proven_by_an_exit_0_in_the_record_and_the_unit_s_own_invocation_alone() {
    let gone = || Err(io::ErrorKind::NotFound.into());
    let children = |record: &str| kestrike::bind::supervise::runs(record.as_bytes());
    // The child the word held ahead of its request: incarnation 2 of the record that serves.
    let served = children(SERVED).pop().expect("the child that serves");
    let proof = |record: &str, held: &str, shown: &str, events: io::Result<String>| {
        let newest = children(record)
            .pop()
            .ok_or("the record shows no child".to_owned());
        exercise::orderly(&served, newest, Ok(()), 5200, held, shown, events)
    };
    let stopped = format!("{SERVED}{STOPPED_END}");
    let child = Ok("volume=vol-0a incarnation=2 end_us=5200".to_owned());
    assert_eq!(proof(&stopped, INVOCATION, ORDERLY, gone()), child);
    let empty = Ok("populated 0\nfrozen 0\n".to_owned());
    assert_eq!(proof(&stopped, INVOCATION, ORDERLY, empty), child);
    // Over the same record, unit and group, a mark's read that gave its line is no proof.
    let standing = "the mark of the boot behind the stop: it stands";
    let newest = children(&stopped).pop().ok_or_else(String::new);
    let marked = Err(standing.to_owned());
    let marked = exercise::orderly(&served, newest, marked, 5200, INVOCATION, ORDERLY, gone());
    assert_eq!(marked, Err(standing.to_owned()));
    // The end is held to the request: its time does not lie ahead of the request's, and no byte of the
    // record stands behind its line.
    let asked = |asked_us: u64, record: &str| {
        let newest = children(record).pop().ok_or_else(String::new);
        exercise::orderly(
            &served,
            newest,
            Ok(()),
            asked_us,
            INVOCATION,
            ORDERLY,
            gone(),
        )
    };
    let ahead = "the record's newest child ended at 5200, ahead of the stop's request at 5201";
    assert_eq!(asked(5201, &stopped), Err(ahead.to_owned()));
    assert_eq!(asked(0, &stopped), child);
    let behind = Err("the record holds bytes behind the end line of its newest child".to_owned());
    let cut = "start volume=vol-0a incarnation=3 at_us=60";
    let lost = "end volume=vol-0a incarnation=3 at_us=6500 signal=9 label=none\n";
    for tail in [
        format!("{cut}\r\n{lost}"),
        format!("{cut}\r\n"),
        cut.to_owned(),
    ] {
        let record = format!("{stopped}{tail}");
        assert_eq!(asked(5200, &record), behind, "{tail:?}");
    }
    // One read judges one child: a newest child that states the held child's start under another
    // start tick, or another command line, is another process's line.
    let other = Err(
        "the record's newest child states the start of incarnation 2 under another start tick or \
         command line than the child the word held"
            .to_owned(),
    );
    for (from, to) in [
        ("pid=43 started=12", "pid=43 started=13"),
        (
            "pid=43 started=12 command=owner run",
            "pid=43 started=12 command=owner ran",
        ),
    ] {
        assert_eq!(asked(5200, &stopped.replace(from, to)), other, "{to}");
    }
    let newest = |end: &str| Err(format!("the record's newest child shows {end}"));
    for end in ["signal=15", "exit=13"] {
        let record =
            format!("{SERVED}end volume=vol-0a incarnation=2 at_us=5200 {end} label=none\n");
        assert_eq!(proof(&record, INVOCATION, ORDERLY, gone()), newest(end));
    }
    assert_eq!(proof(SERVED, INVOCATION, ORDERLY, gone()), newest("no end"));
    let none = Err("the record shows no child".to_owned());
    assert_eq!(proof("", INVOCATION, ORDERLY, gone()), none);
    // A child that started behind the request is not the child the word held, whatever its end.
    let later = "start volume=vol-0a incarnation=3 at_us=6000 pid=45 started=20 command=owner run\n\
                 end volume=vol-0a incarnation=3 at_us=6500 exit=0 label=stopped\n";
    let behind = Err(
        "the record's newest child is incarnation 3, started behind the stop's request".to_owned(),
    );
    let record = format!("{stopped}{later}");
    assert_eq!(proof(&record, INVOCATION, ORDERLY, gone()), behind);
    let other = "InvocationID=00000000000000000000000000000001";
    let unit = [
        ("Result=success", "Result=timeout"),
        ("Result=success", "Result=signal"),
        ("Result=success", "Result=exit-code"),
        ("Result=success", "Result=core-dump"),
        ("Result=success", "Result=watchdog"),
        ("Result=success", "Result=resources"),
        ("Result=success", "Result=start-limit"),
        ("Result=success", "Result=a-later-word"),
        ("LoadState=loaded", "LoadState=not-found"),
        ("LoadState=loaded", "LoadState=masked"),
        ("InvocationID=5f0c1d2e3a4b4c5d8e9fa0b1c2d3e4f5", other),
        ("ExecMainCode=1", "ExecMainCode=2"),
        ("ExecMainStatus=0", "ExecMainStatus=1"),
        ("ActiveState=inactive", "ActiveState=failed"),
        ("ActiveState=inactive", "ActiveState=deactivating"),
    ];
    for (asked, read) in unit {
        let shown = ORDERLY.replace(asked, read);
        let refused = proof(&stopped, INVOCATION, &shown, gone()).expect_err(read);
        let named = refused.starts_with(&format!("the unit does not read {asked}: "));
        assert!(named && refused.contains(read), "{refused}");
    }
    let unnamed = proof(&stopped, INVOCATION, DROPPED, gone()).expect_err("a dropped unit");
    let asked = format!("the unit does not read InvocationID={INVOCATION}: ");
    assert!(unnamed.starts_with(&asked), "{unnamed}");
    // Under an empty held invocation the reading that agrees in every other word is no proof either.
    let unheld = ORDERLY.replace(&format!("InvocationID={INVOCATION}"), "InvocationID=");
    let unheld = proof(&stopped, "", &unheld, gone()).expect_err("an empty invocation");
    assert!(
        unheld.starts_with("the unit does not read LoadState=loaded: "),
        "{unheld}"
    );
    let no_stamp = Err("the unit reads no stamp of its main process's exit".to_owned());
    for stamp in [
        "Monotonic=0",
        "Monotonic=00",
        "Monotonic=soon",
        "Monotonic=",
    ] {
        let unstamped = ORDERLY.replace("Monotonic=5200", stamp);
        assert_eq!(
            proof(&stopped, INVOCATION, &unstamped, gone()),
            no_stamp,
            "{stamp}"
        );
    }
    let held = Err("the unit's control group holds a process".to_owned());
    let populated = Ok("populated 1\nfrozen 0\n".to_owned());
    assert_eq!(proof(&stopped, INVOCATION, ORDERLY, populated), held);
    let denied = Err(io::ErrorKind::PermissionDenied.into());
    let unread = proof(&stopped, INVOCATION, ORDERLY, denied).expect_err("an unread group");
    assert!(
        unread.starts_with("the events of the unit's control group: "),
        "{unread}"
    );
}

/// `stop-proven` holds the record's newest child, which has no end and runs, reads its unit's invocation
/// and control group, the group's events with a process in it and the target's state, names the unit
/// under `multi-user.target` for the running boot, runs `stop`, whose line it prints, and reads the
/// proof behind it, the record ahead of the unit: it ends at 0 with its line only where
/// [`exercise::orderly`] holds for the child it held, for the unit under the invocation read ahead of
/// the request, and for the kernel's events of the group read there, emptied or removed. It ends at 6,
/// with what it read and the sentence on what such a stop is, over a unit that reads `failed`, over a
/// result of `timeout`, over a newest child that a signal ended, where a word that read the unit alone
/// would print the proof, over a child that started behind the request, over a record that changed
/// during the stop, with a last start line that does not read behind the held child's end, or with a
/// mode that fails the record's rule, where a word that read the record behind the stop by its path
/// would print the proof, over a mark of the boot that stands behind the stop, at its name and where a
/// removal set it aside, over one beside a boot id that does not read and under an owner lock that
/// another holds, so that the mark is not read, where a word that took the child's exit at status 0 for
/// its word of its release would print the proof, over an end that the record times ahead of the
/// clock's reading at the request, where a word that asked no time of the end would print the proof for
/// a child that ended by itself, over an end with a later child's cut `start` line and that child's end
/// by a signal behind it, where a word that took the newest listed child's end for the record's last
/// event would print it, over a unit that is not loaded
/// behind its stop, over one of another invocation, where a word that held the proof to the invocation
/// of its second read would print it, over a group that holds a process, behind a look that failed, and
/// behind a read of the proof's properties that failed, over a record and a group that prove, where a
/// word that took a failed read for one that agrees would print the proof.
/// One row runs the chain on made parts: a start whose incarnation stopped with its release held and a
/// device left, by the run's own rule of the mark, ends at status 0; the supervisor's `end` line of that
/// status is the line of a child that stopped; and the word over that record and that directory ends
/// at 6 by the mark's line.
/// Each of those runs asks the want and the one stop beside its reads: no start, no signal and no bind
/// command. The want stands ahead of the stop (LOADED-BEHIND-ITS-STOP): a word that asked the stop
/// first, or no want, would leave the manager free to unload the stopped unit ahead of the proof's read.
/// Ahead of the want each row of `unasked` ends the word at 1 with the unit not asked to stop and
/// nothing asked of the manager behind the read it names: a newest child that had ended ahead of the
/// request, which a word that read the record behind the stop alone would prove; one whose process does
/// not run; a record that another user can write and one whose last start line reads as no child, which
/// a word that read by the path would act on; a group with no events file and one that reads no
/// process, which a word that never saw the group would take as gone behind the stop; a target that is
/// not active; a refused want; a clock that gives no reading, behind the want; a held child that runs
/// no longer at the look behind the clock's reading, whose end the record times behind that reading,
/// which a word that held the end's time to the clock alone would prove; a unit with no
/// invocation or no control group, and one that lacks one of
/// the two alone, where a word that asked for one of them would stop a unit whose group or whose
/// invocation it cannot name; and a first read that failed. Each of those lines says that the unit is
/// not asked to stop: status 1 says it in every case, so a report that
/// standard output refuses behind the request ends the word at 6, where a word that ended it at 1
/// would tell its caller of a stop that was not asked.
#[test]
fn stop_proven_ends_at_0_with_the_proof_alone_and_at_6_with_what_it_read_and_nothing_started() {
    let (files, state, config) = lab_host("exercise-stop-proven", None);
    let (record, config) = (
        state.join(RECORD_NAME),
        config.to_str().expect("a path of text"),
    );
    let groups = files.join("groups");
    std::fs::create_dir_all(groups.join(&GROUP[1..])).expect("the group");
    let events = groups.join(&GROUP[1..]).join("cgroup.events");
    let ahead = ORDERLY.replace("=inactive", "=active");
    let ahead = ahead.replace("ControlGroup=", &format!("ControlGroup={GROUP}"));
    let words = ["stop-proven", "--config", config];
    let shown = [ahead.as_str(), ORDERLY];
    let stopping = ["active", "deactivating", "inactive"];
    let groups = groups.to_str().expect("a path of text");
    let full = "populated 1\nfrozen 0\n";
    // A run over the record of a child that serves and a group that holds a process, which the first
    // wait leaves as `emptied` states.
    let run = |shown: &[&str], end: &str, states: &[&str], emptied: &str, taken: usize| {
        std::fs::write(&record, SERVED).expect("the record");
        // The record stands at mode 0600, whatever the caller's umask left it: the word turns down a
        // record that its group or others can write.
        let private = std::fs::Permissions::from_mode(0o600);
        std::fs::set_permissions(&record, private).expect("the record's mode");
        std::fs::write(&events, full).expect("the group's events");
        let stand = Stand {
            states,
            shown,
            groups,
            appended: &[end],
            emptied: Some(emptied),
            taken,
            ..BOUND
        };
        stood(&files, &record, &stand, &words)
    };
    let done = run(&shown, STOPPED_END, &stopping, "", usize::MAX);
    let printed = format!(
        "stop unit={OWNER_UNIT} state=inactive\nstop-proven unit={OWNER_UNIT} \
         invocation={INVOCATION} volume=vol-0a incarnation=2 end_us=5200 result=success \
         group={GROUP} kept=multi-user.target\n"
    );
    assert_eq!(
        (done.status, done.out.as_str(), done.err.as_str()),
        (Some(0), printed.as_str(), "")
    );
    let read = format!("systemctl show {PROOF} {OWNER_UNIT}");
    let target = format!("systemctl show --property=ActiveState --value {TARGET}");
    let stop = format!("systemctl stop --no-block {OWNER_UNIT}");
    let want = format!("systemctl add-wants --runtime {TARGET} {OWNER_UNIT}");
    let ran = [&read, &target, &want, &stop, SHOW, SHOW, SHOW, &read[..]];
    assert_eq!(done.ran, ran);
    let empty = "populated 0\nfrozen 0\n";
    let emptied = run(&shown, STOPPED_END, &stopping, empty, usize::MAX);
    assert_eq!(
        (emptied.status, emptied.out.as_str()),
        (Some(0), printed.as_str())
    );
    let no_event = "no proof of an orderly end, so the stop is no event of the exercise and the host is \
                    held until its next boot";
    let unproven = |stood: Stood, read: &str| {
        let line = format!("kestrike-owner: stop-proven: {read}: {no_event}\n");
        assert_eq!(stood.status, Some(6), "{read}");
        assert!(!stood.out.contains("stop-proven"), "{}", stood.out);
        assert!(stood.err.ends_with(&line), "{}", stood.err);
        let asked =
            |ran: &String| ran.starts_with("systemctl show ") || *ran == stop || *ran == want;
        assert!(stood.ran.iter().all(asked), "{:?}", stood.ran);
    };
    let signalled = "end volume=vol-0a incarnation=2 at_us=5200 signal=15 label=none\n";
    let child = "the record's newest child shows signal=15";
    unproven(run(&shown, signalled, &stopping, "", usize::MAX), child);
    let later = format!(
        "{STOPPED_END}start volume=vol-0a incarnation=3 at_us=6000 pid=45 started=20 command=owner run\n"
    );
    let child = "the record's newest child is incarnation 3, started behind the stop's request";
    unproven(run(&shown, &later, &stopping, "", usize::MAX), child);
    // The record changes during the stop: behind the held child's end a start line that does not read.
    let torn = format!("{STOPPED_END}start volume=vol-0a incarnation=x at_us=6000 pid=45\n");
    let child = "the record's last start line reads as no child";
    unproven(run(&shown, &torn, &stopping, "", usize::MAX), child);
    let failed = ORDERLY.replace("=inactive", "=failed");
    let states = ["deactivating", "failed"];
    let stood = run(&[&ahead, &failed], STOPPED_END, &states, "", usize::MAX);
    unproven(stood, "stop ended at status 4");
    let other = "InvocationID=00000000000000000000000000000001";
    let rows = [
        ("Result=success", "Result=timeout"),
        ("LoadState=loaded", "LoadState=not-found"),
        ("InvocationID=5f0c1d2e3a4b4c5d8e9fa0b1c2d3e4f5", other),
    ];
    for (asked, read) in rows {
        let behind = ORDERLY.replace(asked, read);
        let stood = run(&[&ahead, &behind], STOPPED_END, &stopping, "", usize::MAX);
        let behind = behind.trim_end().replace('\n', " ");
        unproven(stood, &format!("the unit does not read {asked}: {behind}"));
    }
    let states = ["deactivating", UNSEEN];
    let unseen = run(&shown, STOPPED_END, &states, "", usize::MAX);
    unproven(unseen, "stop ended at status 1");
    let populated = run(&shown, STOPPED_END, &stopping, full, usize::MAX);
    unproven(populated, "the unit's control group holds a process");
    // The child's own word of its release: over the record, the unit and the group of the proof, a mark
    // of the running boot that stands behind the stop is no proof, at its name and where a removal set
    // it aside.
    let current = "holds this boot's id: a process may have taken this state directory's device in \
                   this boot, and no stop of it was proven; reboot the host before the next start";
    let stands =
        |name: &str, read: &str| format!("the mark of the boot behind the stop: {name} {read}");
    for name in [BOOT_MARK_NAME, "cell-unstopped.4242.aside"] {
        std::fs::write(state.join(name), BOOT).expect("a mark of the running boot");
        let marked = run(&shown, STOPPED_END, &stopping, "", usize::MAX);
        unproven(marked, &stands(name, current));
        std::fs::remove_file(state.join(name)).expect("the mark's removal");
    }
    // A mark beside a boot id that does not read is a read that failed, and so is a lock that another
    // holds: neither shows that the child gave its devices back.
    std::fs::write(state.join(BOOT_MARK_NAME), BOOT).expect("a mark of the running boot");
    std::fs::write(&record, SERVED).expect("the record");
    std::fs::write(&events, full).expect("the group's events");
    let unread = Stand {
        states: &stopping,
        shown: &shown,
        groups,
        appended: &[STOPPED_END],
        emptied: Some(""),
        host: None,
        ..BOUND
    };
    let unread = self::stood(&files, &record, &unread, &words);
    let no_boot =
        "stands and the host's boot id cannot be read; reboot the host before the next start";
    unproven(unread, &stands(BOOT_MARK_NAME, no_boot));
    std::fs::remove_file(state.join(BOOT_MARK_NAME)).expect("the mark's removal");
    let holder = OwnerLock::acquire(&state).expect("the owner lock");
    let locked = run(&shown, STOPPED_END, &stopping, "", usize::MAX);
    drop(holder);
    let unlocked = "kestrike-owner: stop-proven: the mark of the boot behind the stop: the owner lock \
                    of its directory: ";
    let said = (locked.status, locked.out.contains("stop-proven"));
    assert_eq!(said, (Some(6), false), "{}", locked.err);
    let named = locked.err.contains(unlocked) && locked.err.ends_with(&format!(": {no_event}\n"));
    assert!(named, "{}", locked.err);
    // The chain on made parts: the run's own rule of the mark over a start that stopped with its
    // release held and a device left, that process's status, the supervisor's `end` line of that
    // status, and the word over that record and that directory.
    let status = left_stopped_under_the_mark(&state);
    let label = kestrike::bind::supervise::word(exited(i32::from(status), None).label);
    let end = format!("end volume=vol-0a incarnation=2 at_us=5200 exit={status} label={label}\n");
    assert_eq!(end, STOPPED_END, "the end line of a child that stopped");
    let left = run(&shown, &end, &stopping, "", usize::MAX);
    unproven(left, &stands(BOOT_MARK_NAME, current));
    std::fs::remove_file(state.join(BOOT_MARK_NAME)).expect("the mark's removal");
    // The end is held to the request. Under a clock that reads the end's own time ahead of the request
    // the proof stands, and under one that reads a microsecond more the child ended by itself ahead of
    // the request.
    let at = |clock: u64| {
        std::fs::write(&record, SERVED).expect("the record");
        std::fs::write(&events, full).expect("the group's events");
        let stand = Stand {
            states: &stopping,
            shown: &shown,
            groups,
            appended: &[STOPPED_END],
            emptied: Some(""),
            clock: Some(clock),
            ..BOUND
        };
        self::stood(&files, &record, &stand, &words)
    };
    let met = at(5200);
    assert_eq!((met.status, met.out.as_str()), (Some(0), printed.as_str()));
    let early = "the record's newest child ended at 5200, ahead of the stop's request at 5201";
    unproven(at(5201), early);
    // Behind the held child's end a later child whose `start` write left no whole line, and that
    // child's end by a signal: the reader gives neither line to a child, so the held child is the
    // record's newest still, and the bytes behind its end are no proof.
    let lost = format!(
        "{STOPPED_END}start volume=vol-0a incarnation=3 at_us=60\r\nend volume=vol-0a \
         incarnation=3 at_us=6500 signal=9 label=none\n"
    );
    let lost = run(&shown, &lost, &stopping, "", usize::MAX);
    unproven(
        lost,
        "the record holds bytes behind the end line of its newest child",
    );
    // Ahead of the want: what the word read, the unit not asked to stop, and what it had asked by then.
    let unasked = |stood: Stood, read: &str, ran: &[&str]| {
        let line = format!("kestrike-owner: stop-proven: {read}\n");
        let said = (stood.status, stood.out.as_str(), stood.err.as_str());
        assert_eq!(said, (Some(1), "", line.as_str()), "{read}");
        assert_eq!(stood.ran, ran, "{read}");
    };
    let over = |text: &str, mode: u32, group: Option<&str>, stand: Stand<'_>| {
        std::fs::write(&record, text).expect("the record");
        let mode = std::fs::Permissions::from_mode(mode);
        std::fs::set_permissions(&record, mode).expect("the record's mode");
        match group {
            Some(group) => std::fs::write(&events, group).expect("the group's events"),
            None => drop(std::fs::remove_file(&events)),
        }
        let stand = Stand { groups, ..stand };
        self::stood(&files, &record, &stand, &words)
    };
    let quiet = || Stand {
        shown: &shown,
        ..BOUND
    };
    let not_asked = "and the unit is not asked to stop";
    let ended = format!("{SERVED}{STOPPED_END}");
    let idle = format!("the record's newest child does not run, {not_asked}");
    unasked(over(&ended, 0o644, Some(full), quiet()), &idle, &[]);
    let dead = Stand {
        gone: &[43],
        ..quiet()
    };
    unasked(over(SERVED, 0o644, Some(full), dead), &idle, &[]);
    let exposed = over(SERVED, 0o666, Some(full), quiet());
    let named = "kestrike-owner: stop-proven: the supervisor's record or the open file: ";
    assert_eq!((exposed.status, exposed.ran.len()), (Some(1), 0));
    let tail = format!(", {not_asked}\n");
    assert!(
        exposed.err.starts_with(named) && exposed.err.ends_with(&tail),
        "{}",
        exposed.err
    );
    let unread = format!("{SERVED}start volume=vol-0a incarnation=x at_us=6000 pid=45\n");
    let line = format!("the record's last start line reads as no child, {not_asked}");
    unasked(over(&unread, 0o644, Some(full), quiet()), &line, &[]);
    let line = format!(
        "{} does not read `populated 1`, {not_asked}",
        events.display()
    );
    unasked(over(SERVED, 0o644, None, quiet()), &line, &[&read]);
    unasked(over(SERVED, 0o644, Some(empty), quiet()), &line, &[&read]);
    let down = Stand {
        target: "inactive",
        ..quiet()
    };
    let line = format!("{TARGET} reads inactive and not active, {not_asked}");
    unasked(
        over(SERVED, 0o644, Some(full), down),
        &line,
        &[&read, &target],
    );
    let refused = Stand {
        unasked: true,
        ..quiet()
    };
    let line = format!("{want}: Failed to connect to bus; the unit is not asked to stop");
    let asked = [&read[..], &target, &want];
    unasked(over(SERVED, 0o644, Some(full), refused), &line, &asked);
    let clockless = Stand {
        clock: None,
        ..quiet()
    };
    let line = format!("the boot clock gives no reading, {not_asked}");
    unasked(over(SERVED, 0o644, Some(full), clockless), &line, &asked);
    // Behind the clock's reading the held child runs no longer: it ended by itself ahead of the
    // request, and the supervisor's record times its end behind the reading.
    let ended_ahead = Stand {
        runs: 1,
        states: &stopping,
        appended: &[STOPPED_END],
        emptied: Some(""),
        ..quiet()
    };
    let line = format!("the record's newest child ended ahead of the stop's request, {not_asked}");
    unasked(over(SERVED, 0o644, Some(full), ended_ahead), &line, &asked);
    let dropped = Stand {
        shown: &[DROPPED],
        ..BOUND
    };
    let line =
        format!("unit={OWNER_UNIT} reads no invocation or no group, and is not asked to stop");
    unasked(over(SERVED, 0o644, Some(full), dropped), &line, &[&read]);
    let unnamed = ahead.replace(&format!("InvocationID={INVOCATION}"), "InvocationID=");
    let ungrouped = ORDERLY.replace("=inactive", "=active");
    for shown in [unnamed.as_str(), ungrouped.as_str()] {
        let lacking = Stand {
            shown: &[shown],
            ..BOUND
        };
        unasked(over(SERVED, 0o644, Some(full), lacking), &line, &[&read]);
    }
    let unseen = Stand {
        shown: &[UNSEEN],
        ..BOUND
    };
    let line = format!("the unit {OWNER_UNIT}: Failed to connect to bus, {not_asked}");
    unasked(over(SERVED, 0o644, Some(full), unseen), &line, &[&read]);
    let unseen = run(&[&ahead, UNSEEN], STOPPED_END, &stopping, "", usize::MAX);
    unproven(unseen, "the unit does not read LoadState=loaded: ");
    // Behind the request the word ends with its report or as a stop with no proof: a report that
    // standard output refused ends it at 6, since status 1 says that the unit was not asked to stop.
    let unread = run(&shown, STOPPED_END, &stopping, "", 1);
    let line =
        "kestrike-owner: stop-proven: standard output refused the report: no storage space\n";
    assert_eq!((unread.status, unread.err.as_str()), (Some(6), line));
    // The record changes during the stop: the held child's end, and then a mode that fails the rule.
    std::fs::write(&record, SERVED).expect("the record");
    std::fs::write(&events, full).expect("the group's events");
    let exposed = Stand {
        states: &stopping,
        shown: &shown,
        groups,
        appended: &[STOPPED_END, EXPOSED],
        emptied: Some(""),
        ..BOUND
    };
    let exposed = self::stood(&files, &record, &exposed, &words);
    let said = (exposed.status, exposed.out.contains("stop-proven"));
    assert_eq!(said, (Some(6), false), "{}", exposed.err);
    let opens = "kestrike-owner: stop-proven: the supervisor's record or the open file: ";
    let named = exposed.err.contains(opens) && exposed.err.ends_with(&format!(": {no_event}\n"));
    assert!(named, "{}", exposed.err);
    removed([files, state]);
}

/// `start-kept` asks for its unit with no bind command, on the binding that stands, and prints the child
/// that serves behind the ended one with both tenures and the ended child. The record of the first run
/// ends with a child at exit 0 whose open line stands at tenure 3.4. Behind the request a child starts
/// that ends at status 10, as one that met the mark of the boot and lifted it, and the child behind that
/// one serves, a look ahead of its open line at tenure 3.6: a word that took the first child behind the
/// ended one, or that ended short at a child's end, would not print the child that serves, and one that
/// read the open file at the look in which the child serves would print no tenure. A tenure that did
/// not rise ends the word at 1, by name: the same tenure, and a higher epoch under a lower generation,
/// which a word that compared the epochs alone would pass; a higher generation under a lower epoch
/// stands above, which a word that asked a higher epoch as well would refuse. Each row of `unread` prints `tenure=unread`:
/// an open file of another child than the ended one, a refused open that holds a tenure word, which a
/// word that took any such word would read, and an open in a spelling the writer does not write. Each
/// row of `unkept` ends at 7 with the unit not asked for: a newest child that still runs, a record of
/// another volume than the binding's, which a word that asked only for a mappings record would start
/// over, a newest child whose end the supervisor's table reads as the volume's last, an exit at status
/// 9 or at status 2 under a unit that reads `failed`, which a word that took any end under a unit that
/// does not run would start over with no reset, where an exit at status 6 under such a unit starts as
/// before, a record that another user can write, one whose last start line reads as no child, no record,
/// a link at the open file's name, which a word that read that file by its path would follow,
/// no mappings record, a mappings record of another boot or of another instance than the host reads as
/// its own, which a word that held the record to its rule alone would take as the binding that stands,
/// a host whose instance or boot does not read, and a unit that reads `active`, `activating` or
/// `deactivating` ahead of the request, where the request would do
/// nothing. In its wait the word ends at 1 by name where the unit reads `inactive`, where a child of
/// another volume serves, where a child behind the ended one keeps its custody behind a `Serving`
/// status while its process runs, which a word that read a parked child as one that serves would
/// print as the restart, where a child of the volume between the ended child and the one that serves
/// reached `Serving` and was ended by a signal, which a word that reported from the child that
/// serves alone would print as the restart, and where such a child was ended by a signal ahead of any
/// service, where the record no longer holds the ended child's start, or states that start under
/// another start tick, which a word that held the child by its start's other fields alone would
/// report a restart over, where its last
/// start line reads as no child, and where the record is gone or fails its rule behind the request,
/// with the one start request in what ran and no word that the unit was not asked for, each of which a
/// word that read on would wait across.
#[test]
fn start_kept_asks_for_the_unit_with_no_bind_and_holds_the_serving_child_s_tenure_above_the_ended_one_s()
 {
    let (files, state, config) = lab_host("exercise-start-kept", None);
    let (record, open) = (state.join(RECORD_NAME), state.join(OPEN_NAME));
    let config = config.to_str().expect("a path of text");
    // The record's children are of the volume that the lab host's mappings record binds.
    let bound = |text: &str| text.replace("vol-0a", VOLUME);
    let lifted =
        "start volume=vol-0a incarnation=3 at_us=6000 pid=45 started=20 command=owner run\n";
    let serves = "start volume=vol-0a incarnation=4 at_us=9000 pid=47 started=31 command=owner run\n\
                  status volume=vol-0a incarnation=4 at_us=9150 phase=Serving\n";
    let lifts = "end volume=vol-0a incarnation=3 at_us=6500 exit=10 label=none\n";
    let appended = [lifted, lifts, serves].map(bound);
    let appended = appended.each_ref().map(String::as_str);
    let rest = ["inactive", "active"];
    let run = |record_text: &str, below: &str, above: &str, states: &[&str], behind: &[&str]| {
        std::fs::write(&record, record_text).expect("the record");
        // The record stands at mode 0600, whatever the caller's umask left it: the word turns down a
        // record that its group or others can write.
        let private = std::fs::Permissions::from_mode(0o600);
        std::fs::set_permissions(&record, private).expect("the record's mode");
        std::fs::write(&open, below).expect("the open file");
        let stand = Stand {
            states,
            appended: behind,
            opened: &["", "", "", above],
            ..BOUND
        };
        stood(&files, &record, &stand, &["start-kept", "--config", config])
    };
    let ended = bound(&format!("{SERVED}{STOPPED_END}"));
    let opened = |child: u8, tenure: &str| {
        format!("open volume={VOLUME} incarnation={child} opened warm tenure={tenure}\n")
    };
    let kept = run(
        &ended,
        &opened(2, "3.4"),
        &opened(4, "3.6"),
        &rest,
        &appended,
    );
    let printed = format!(
        "start-kept volume={VOLUME} incarnation=4 serving_us=9150 tenure=3.6 above=3.4 ended=2\n"
    );
    assert_eq!(
        (kept.status, kept.out.as_str(), kept.err.as_str()),
        (Some(0), printed.as_str(), "")
    );
    let asked = format!("systemctl start {OWNER_UNIT}");
    assert_eq!(kept.ran, [SHOW, asked.as_str(), SHOW, SHOW, SHOW, SHOW]);
    assert_eq!(kept.waits, 4);
    // A higher first number under a lower second one stands above: the first is compared first.
    let risen = run(
        &ended,
        &opened(2, "3.4"),
        &opened(4, "4.2"),
        &rest,
        &appended,
    );
    let line = printed.replace("tenure=3.6", "tenure=4.2");
    assert_eq!((risen.status, risen.out), (Some(0), line));
    for (above, tenures) in [
        ("3.4", "(3, 4) is not above (3, 4)"),
        ("2.8", "(2, 8) is not above (3, 4)"),
    ] {
        let level = run(
            &ended,
            &opened(2, "3.4"),
            &opened(4, above),
            &rest,
            &appended,
        );
        let line = format!("kestrike-owner: start-kept: the tenure did not rise: {tenures}\n");
        assert_eq!(
            (level.status, level.out.as_str(), level.err.as_str()),
            (Some(1), "", line.as_str())
        );
    }
    let printed =
        format!("start-kept volume={VOLUME} incarnation=4 serving_us=9150 tenure=unread ended=2\n");
    let unread = [
        opened(1, "3.4"),
        format!("open volume={VOLUME} incarnation=2 refused held tenure=3.4\n"),
        opened(2, "3.4").replace("opened warm", "opened-warm"),
    ];
    for below in unread {
        let unread = run(&ended, &below, &opened(4, "3.6"), &rest, &appended);
        let said = (unread.status, unread.out.as_str(), unread.waits);
        assert_eq!(said, (Some(0), printed.as_str(), 3), "{below}");
    }
    let failed = |stood: Stood, read: &str| {
        let line = format!("kestrike-owner: start-kept: {read}\n");
        assert_eq!((stood.status, stood.err.as_str()), (Some(1), line.as_str()));
    };
    let states = ["inactive", "activating", "inactive"];
    let down = run(&ended, &opened(2, "3.4"), "", &states, &appended);
    let line = format!("unit={OWNER_UNIT} state=inactive: the unit does not run");
    failed(down, &line);
    let other = [lifted, lifts, serves];
    let strange = run(&ended, &opened(2, "3.4"), "", &rest, &other);
    failed(strange, "the child that serves is of the volume vol-0a");
    // A child behind the ended one that parks behind its `Serving` status serves nothing, and the
    // supervisor starts no child behind it: the word ends over it by the line `start` prints.
    let custody = "line volume=vol-0a incarnation=4 at_us=9200 text=custody kestrike-owner: run: the \
                   port's stop stayed unproven; the process keeps its custody: the host's IOMMU \
                   contains its devices, so end the process\n";
    let parks = bound(&format!("{serves}{custody}"));
    let parked = run(
        &ended,
        &opened(2, "3.4"),
        &opened(4, "3.6"),
        &rest,
        &[&parks],
    );
    let line = format!(
        "incarnation 4 of volume {VOLUME} keeps its custody and serves nothing: the supervisor \
         starts no child until that process is ended"
    );
    failed(parked, &line);
    // Behind the ended child a child that serves and that a signal ends, and then a healthy child at a
    // tenure above: the child that served and was lost ends the word by name. So does one that a
    // signal ended ahead of any service.
    let third =
        "start volume=vol-0a incarnation=3 at_us=6000 pid=45 started=20 command=owner run\n";
    let served = format!("{third}status volume=vol-0a incarnation=3 at_us=6100 phase=Serving\n");
    let killed = "end volume=vol-0a incarnation=3 at_us=6500 signal=9 label=none\n";
    let between = |served: &str| {
        format!(
            "incarnation 3 of volume {VOLUME} stands between the ended child and the record's \
             newest, {served} and shows signal=9: a child that served and was lost, or that a \
             signal ended, is no part of an orderly restart"
        )
    };
    for (started, served) in [
        (served.as_str(), "reached Serving"),
        (third, "did not serve"),
    ] {
        let behind = [bound(started), bound(killed), bound(serves)];
        let behind = behind.each_ref().map(String::as_str);
        let lost = run(&ended, &opened(2, "3.4"), &opened(4, "3.6"), &rest, &behind);
        failed(lost, &between(served));
    }
    let cut = format!("{REPLACED}{}", bound(serves));
    let cut = run(&ended, &opened(2, "3.4"), "", &rest, &[&cut]);
    failed(cut, "the record no longer holds the ended child's start");
    // One read judges one child: behind the request the record states the ended child's start under
    // another start tick, and a child behind it serves at a tenure above. The line is another
    // process's, so the record no longer holds the ended child's start.
    let ticked = format!(
        "{REPLACED}{}{}",
        ended.replace("pid=43 started=12", "pid=43 started=13"),
        bound(serves)
    );
    let ticked = run(
        &ended,
        &opened(2, "3.4"),
        &opened(4, "3.6"),
        &rest,
        &[&ticked],
    );
    failed(ticked, "the record no longer holds the ended child's start");
    let torn = bound("start volume=vol-0a incarnation=x at_us=6000 pid=45\n");
    let torn = run(&ended, &opened(2, "3.4"), "", &rest, &[&torn]);
    failed(torn, "the record's last start line reads as no child");
    // Behind the request, with the unit active: a record that is gone, and one that fails its rule. The
    // one start request stands in what ran, and the line does not say that the unit was not asked for.
    for lost in [REMOVED, EXPOSED] {
        let lost = run(&ended, &opened(2, "3.4"), "", &rest, &[lost]);
        assert_eq!(lost.ran, [SHOW, asked.as_str(), SHOW]);
        let opens = "kestrike-owner: start-kept: the supervisor's record or the open file: ";
        let said = (
            lost.status,
            lost.err.starts_with(opens),
            lost.err.contains("not asked"),
        );
        assert_eq!(said, (Some(1), true, false), "{}", lost.err);
    }
    std::fs::set_permissions(&record, std::fs::Permissions::from_mode(0o644)).expect("the mode");
    let not_asked = "and the unit is not asked for";
    let refused = |stood: Stood, read: &str, ran: &[&str]| {
        let said = (stood.status, stood.out.as_str(), stood.ran, stood.waits);
        let ran = ran.iter().map(|ran| (*ran).to_owned()).collect();
        assert_eq!(said, (Some(7), "", ran, 0), "{read}");
        let line = format!("kestrike-owner: start-kept: {read}");
        let named = stood.err.starts_with(&line) && stood.err.ends_with(&format!("{not_asked}\n"));
        assert!(named, "{}", stood.err);
    };
    let wait = |text: &str, states: &[&str]| run(text, &opened(2, "3.4"), "", states, &[]);
    let unended =
        "the record's newest child has no end or is of another volume than the binding's, ";
    refused(wait(&bound(SERVED), &rest), unended, &[]);
    refused(wait(&format!("{SERVED}{STOPPED_END}"), &rest), unended, &[]);
    // An end behind which the supervisor starts no child, by its own table of the statuses of `run`,
    // is no end that the word starts over, under a unit that reads `failed`: the end of a store cycle
    // and a refusal.
    for status in [9, 2] {
        let last = format!(
            "{SERVED}end volume=vol-0a incarnation=2 at_us=5200 exit={status} label=fault\n"
        );
        let read = format!(
            "the record's newest child ended at exit={status}, behind which its supervisor starts no \
             child: "
        );
        refused(wait(&bound(&last), &["failed"]), &read, &[]);
    }
    // An end that the table does not read as the volume's last starts as before under such a unit.
    let faulted =
        format!("{SERVED}end volume=vol-0a incarnation=2 at_us=5200 exit=6 label=fault\n");
    let restarted = run(
        &bound(&faulted),
        &opened(2, "3.4"),
        &opened(4, "3.6"),
        &["failed", "active"],
        &appended,
    );
    let restart = format!(
        "start-kept volume={VOLUME} incarnation=4 serving_us=9150 tenure=3.6 above=3.4 ended=2\n"
    );
    assert_eq!(
        (restarted.status, restarted.out.as_str()),
        (Some(0), restart.as_str())
    );
    let unit = format!("unit={OWNER_UNIT} reads active, neither inactive nor failed, ");
    refused(wait(&ended, &["active"]), &unit, &[SHOW]);
    for state in ["activating", "deactivating"] {
        let unit = unit.replace("reads active", &format!("reads {state}"));
        refused(wait(&ended, &[state]), &unit, &[SHOW]);
    }
    // A record of another boot, of another instance, and a host whose two do not read: no binding that
    // stands, and nothing asked of the service manager.
    let other_boot = "6f2a9a1c-0000-4000-8000-000000000002";
    for (host, read) in [
        (
            Some((INSTANCE, other_boot)),
            "the mappings are not this host's from this boot: Boot, ",
        ),
        (
            Some(("i-0fedcba9876543210", BOOT)),
            "the mappings are not this host's from this boot: Instance, ",
        ),
        (None, "the host's instance or its boot cannot be read, "),
    ] {
        std::fs::write(&record, &ended).expect("the record");
        let stand = Stand {
            states: &rest,
            host,
            ..BOUND
        };
        let other = stood(&files, &record, &stand, &["start-kept", "--config", config]);
        refused(other, read, &[]);
    }
    let unread = format!(
        "{ended}{}",
        bound("start volume=vol-0a incarnation=x at_us=6000 pid=45\n")
    );
    refused(
        wait(&unread, &rest),
        "the record's last start line reads as no child, ",
        &[],
    );
    // A link at the open file's name is no open file of the held directory.
    let aside = files.join("open-aside");
    std::fs::write(&aside, opened(2, "3.4")).expect("a file beside");
    std::fs::write(&record, &ended).expect("the record");
    std::fs::remove_file(&open).expect("the open file's removal");
    std::os::unix::fs::symlink(&aside, &open).expect("a link at the open file's name");
    let linked = stood(&files, &record, &BOUND, &["start-kept", "--config", config]);
    refused(linked, "the supervisor's record or the open file: ", &[]);
    std::fs::remove_file(&open).expect("the link's removal");
    std::fs::write(&record, &ended).expect("the record");
    let exposed = std::fs::Permissions::from_mode(0o666);
    std::fs::set_permissions(&record, exposed).expect("the record's mode");
    let exposed = stood(&files, &record, &BOUND, &["start-kept", "--config", config]);
    refused(exposed, "the supervisor's record or the open file: ", &[]);
    std::fs::remove_file(&record).expect("the record's removal");
    let absent = stood(&files, &record, &BOUND, &["start-kept", "--config", config]);
    refused(absent, "the supervisor's record or the open file: ", &[]);
    std::fs::remove_file(kestrike::bind::mappings_path(&state)).expect("the mappings' removal");
    refused(
        wait(&ended, &rest),
        "no mappings record names a volume, ",
        &[],
    );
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
/// the exercise's module would answer none of the case's four runs, and one that handed the words a
/// stream whose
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
                 kestrike-owner page --config FILE --run NAME --at open|close\n";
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
