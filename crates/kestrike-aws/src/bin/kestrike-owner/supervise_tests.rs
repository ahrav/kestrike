//! The cases of the words `supervise` and `status`: the label and the last end each status of `run` names,
//! the command line the supervisor starts an incarnation with, the statuses of a supervision's end, the
//! refusals ahead of the record, and the read of a record.
//!
//! No case starts an owner: the shell's own cases, over stub children, stand in the kernel crate.

use std::ffi::OsString;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::atomic::AtomicBool;

use kestrike::bind::supervise::{Exited, Failed, RECORD_NAME, Stopped};
use kestrike::failover::report::Ended as Label;
use kestrike::host::config::Config;
use kestrike::host::link::Incarnation;

use super::{CYCLE, FAILED, REFUSED, STOPPED, Supervise, ended_as, own, status};
use crate::lab_tests::{lab_host, locking};
use crate::run::{ENDS, LABELS, Words, exited};

/// The unit file of the supervisor, beside the binary's crate.
const UNIT: &str = include_str!("../../../kestrike-owner@.service");

fn words(line: &[&str]) -> Vec<OsString> {
    line.iter().map(OsString::from).collect()
}

/// Each of the ten statuses of `run` names its label, and the end of a store cycle alone is the volume's last
/// end: a stop, a rerun, a hold, a deposal and a fault name theirs, the cycle's end names a fault, a start
/// that ended short and a refused configuration keep the label the start carried, and a waiting role, a line
/// that was not written whole and a status outside the table name none.
#[test]
fn each_status_of_run_names_its_label_and_the_cycle_s_end_alone_is_the_last() {
    let statuses: Vec<i32> = ENDS
        .iter()
        .map(|(_, status, _)| i32::from(*status))
        .collect();
    assert_eq!(
        statuses,
        (0..=9).collect::<Vec<i32>>(),
        "the table's ten statuses"
    );
    for carried in [None, Some(Label::Held), Some(Label::Fault)] {
        let named = [
            (0, Some(Label::Stopped), false),
            (1, carried, false),
            (2, carried, false),
            (3, Some(Label::Rerun), false),
            (4, Some(Label::Held), false),
            (5, Some(Label::Deposed), false),
            (6, Some(Label::Fault), false),
            (7, None, false),
            (8, None, false),
            (9, Some(Label::Fault), true),
            (10, None, false),
            (101, None, false),
            (127, None, false),
            (255, None, false),
            (-1, None, false),
        ];
        for (status, label, last) in named {
            let read = exited(status, carried);
            assert_eq!(read, Exited { label, last }, "{status} behind {carried:?}");
        }
    }
}

/// The command line the supervisor starts an incarnation with is the one `run` reads back, for the first
/// start and behind each label, with the label by its word and the status descriptor's number behind it.
#[test]
fn the_supervisor_s_command_line_is_the_one_run_reads_back() {
    let held = Words {
        config: PathBuf::from("/etc/owner.conf"),
        incarnation: Incarnation::new(7).expect("an incarnation"),
        ended: Some(Label::Held),
        status: Some(12),
    };
    let line = [
        "run",
        "--config",
        "/etc/owner.conf",
        "--incarnation",
        "7",
        "--ended",
        "held",
        "--status-fd",
        "12",
    ];
    assert_eq!(held.written(), words(&line));
    let alone = Words {
        status: None,
        ..held.clone()
    };
    assert_eq!(alone.written(), words(&line[..7]));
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

/// A supervision's end names the word's status: 0 behind a stop request that was carried out, 9 behind the
/// volume's last end, with the line that says the next start follows a reset, and 1 behind a supervision that
/// ended short, with its reason. The unit's list of statuses it does not restart behind is the refusal's and
/// the cycle's.
#[test]
fn a_supervision_s_end_names_the_word_s_status_and_the_unit_restarts_behind_neither_2_nor_9() {
    assert_eq!((STOPPED, FAILED, REFUSED, CYCLE), (0, 1, 2, 9));
    assert_eq!(ended_as(&Ok(Stopped::Requested)), (0, None));
    let cycle = "the child ended with status 9, the end of its store cycle: no next child is started, and \
                 the next start follows a reset";
    assert_eq!(ended_as(&Ok(Stopped::Last(9))), (9, Some(cycle.to_owned())));
    let second = "refused: another supervisor holds this state directory's record";
    assert_eq!(
        ended_as(&Err(Failed::Supervised)),
        (1, Some(second.to_owned()))
    );
    let listed = format!("\nRestartPreventExitStatus={REFUSED} {CYCLE}\n");
    assert_eq!(UNIT.matches(&listed).count(), 1, "{listed:?}");
}

/// A command line of another form and a configuration that does not load each end `supervise` and `status`
/// with status 2 and one text, the usage or the loader's refusal, ahead of the record: no entry is made in the
/// state directory.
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
    for (word, opens) in [
        (
            "status",
            "kestrike-owner: status: the configuration is refused: ",
        ),
        (
            "supervise",
            "kestrike-owner: supervise: the configuration is refused: ",
        ),
    ] {
        let (mut out, mut err) = (Vec::new(), Vec::new());
        let ended = match word {
            "status" => status(&words(&["--config", absent]), &mut out, &mut err),
            _ => own(&words(&["--config", absent]), &mut err),
        };
        let said = String::from_utf8(err).expect("a line of text");
        assert_eq!((ended, out.len()), (2, 0), "{said}");
        assert!(
            said.starts_with(opens) && said.matches('\n').count() == 1,
            "{said}"
        );
    }
    let entries: Vec<_> = std::fs::read_dir(&state)
        .expect("the state directory")
        .collect();
    assert_eq!(entries.len(), 1, "the mappings alone: {entries:?}");
    for dir in [files, state] {
        std::fs::remove_dir_all(dir).expect("the directory's removal");
    }
}

/// `status` prints, from the record in the configuration's state directory, the newest start with its latest
/// phase, the newest end with the withdrawal label of the last tenure that withdrew ahead of it, and the
/// lines the newest start's child printed, and ends with status 0, beside a holder of the record's lock;
/// where no record stands it ends with status 1 and one line.
#[test]
fn status_prints_the_record_s_newest_start_and_end_and_fails_where_no_record_stands() {
    let _locks = locking();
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
    let mut held = std::fs::OpenOptions::new();
    let mut held = (held.append(true).create(true))
        .open(state.join(RECORD_NAME))
        .expect("the record");
    held.try_lock().expect("the record's lock");
    held.write_all(record.as_bytes())
        .expect("the record's lines");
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
    for dir in [files, state] {
        std::fs::remove_dir_all(dir).expect("the directory's removal");
    }
}

/// `supervise` over a state directory whose record another supervisor holds ends with status 1 and the line
/// that says so, and one that finds its stop request set ahead of its first start ends with status 0: neither
/// starts a child, so the program is never asked for and the record holds no line.
#[test]
fn supervise_starts_no_child_behind_a_held_record_or_a_stop_request_ahead_of_its_first_start() {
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
    let held = std::fs::File::open(&record).expect("the record the first supervision made");
    held.try_lock().expect("the record's lock");
    let second = "kestrike-owner: supervise: refused: another supervisor holds this state directory's \
                  record\n";
    assert_eq!(supervised(false), (1, second.to_owned()));
    assert_eq!(std::fs::read(&record).expect("the record"), b"");
    drop(held);
    for dir in [files, state] {
        std::fs::remove_dir_all(dir).expect("the directory's removal");
    }
}
