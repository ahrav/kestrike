//! The cases of the words `supervise` and `status`: the label and the next start each status of `run` names,
//! the command line the supervisor starts an incarnation with, the statuses of a supervision's end, the
//! refusals ahead of the record, the read of a record, a supervision over stub children that end with
//! statuses of `run`, the report a supervision seals over a state directory `init` provisioned, and the two
//! duties of the calling process that a process shows: a record write at the
//! file size limit that fails as a write, and a standard error that nobody reads.
//!
//! No case starts an owner: the shell's own cases, over stub children, stand in the kernel crate. The four
//! process cases run the word in a fresh process of this test executable. Two give the word a stub script
//! as its program. In the other two the test executable is the executable the supervisor starts as its
//! child: it answers the words of `run` as libtest answers an option it does not know, with one line on
//! standard error and a status that is no end of `run`.

use std::io;
use std::os::fd::AsFd;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::sync::atomic::AtomicBool;
use std::time::{Duration, Instant};

use kept_threads::child;
use kestrike::bind::supervise::{Exited, Failed, LABELS, RECORD_NAME, REPORT_NAME, Stopped};
use kestrike::bind::{LOCK_NAME, Mappings, OwnerLock};
use kestrike::failover::report::{Ended as Label, Reader, ReportKey};
use kestrike::host::config::Config;
use kestrike::host::lab::lab_client;
use kestrike::host::link::Incarnation;

use crate::lab_tests::{invoked, lab_host, locking};
use crate::run::tests::{
    alone, exposed_to_the_size_signal, file_at_its_limit, filled, heard, one_case_child, removed,
    swapped, words,
};
use crate::run::{ENDS, Words, exited};
use crate::supervise::{CYCLE, FAILED, REFUSED, STOPPED, Supervise, ended_as, own, status};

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
        let (status, _, said) = invoked(&words, Some(loaded.attachment.as_str()));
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
    let holder = lab_client(&mut lock, &nvme).map(|(_, _, (_, host, _))| host);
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
