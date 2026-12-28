//! The reader's cases: records as bytes the cases state, read for their newest start with its phase and its
//! kept lines and for their newest end with what stands ahead of it and behind it, and one case of what a
//! process table the case lays out says of the newest start's child.

use std::fs;
use std::path::Path;

use super::reader::within;
use super::record::Record;
use super::{Child, EndLabel, Finished, Kept, RECORD_NAME, Reading, Started, Waited, newest, read};
use crate::bind::fixture::temp_base;
use crate::failover::records::VolumeId;
use crate::failover::report::{Ended, Phase, Withdrawal};
use crate::host::link::Incarnation;

fn volume() -> VolumeId {
    VolumeId::new("vol-0a").unwrap()
}

/// The start of `incarnation` as its line holds it, `started` the tick of its `started=` word, `None` for
/// the word `none`.
fn start(incarnation: u64, at_us: u64, pid: u32, started: Option<u64>) -> Started {
    Started {
        volume: volume(),
        incarnation: Incarnation::new(incarnation).unwrap(),
        at_us,
        pid,
        started,
    }
}

fn end(incarnation: u64, at_us: u64, waited: Waited, label: Option<Ended>) -> Finished {
    Finished {
        volume: volume(),
        incarnation: Incarnation::new(incarnation).unwrap(),
        at_us,
        waited,
        label: EndLabel::Known(label),
    }
}

/// The reading of a record whose newest start is `start` and whose newest end is `end`, with no status line
/// and no kept line of that start, no tenure that withdrew, no start that served, and an end that is none
/// of the newest start's.
fn reading(start: Option<Started>, end: Option<Finished>) -> Reading {
    Reading {
        start,
        phase: None,
        lines: Vec::new(),
        end,
        withdrawal: None,
        served: false,
        ended: false,
    }
}

/// Over a record with an end and a later start, the reader returns that start and that end with its exit
/// label: the newest of each by their order in the bytes. The record opens with the start and the end of an
/// earlier boot, whose incarnation and time are greater than those of every line behind them: the record
/// holds no mark between two boots' lines, so a reader that took the line with the greatest time or the
/// greatest incarnation would return that boot's lines. A line of another kind whose text holds the words of
/// an end, and the part of an end behind the last line feed, are no end. The `line` stands behind the newest
/// end, where no whole end follows it, so a reader that read the text of a `line` would return the stop that
/// text holds, and one that took the part behind the last line feed would return the end of incarnation
/// 1120. The `line` names the newest start, so it is that start's one kept line, with its text whole.
#[test]
fn the_reader_returns_the_newest_start_and_the_newest_end_with_its_exit_label() {
    let record = concat!(
        "start volume=vol-0a incarnation=9000 at_us=900000 pid=31 started=5 command=/bin/owner run\n",
        "end volume=vol-0a incarnation=9000 at_us=910000 exit=6 label=fault\n",
        "start volume=vol-0a incarnation=7 at_us=100 pid=41 started=9 command=/bin/owner run --config c\n",
        "end volume=vol-0a incarnation=7 at_us=120 exit=4 label=held\n",
        "start volume=vol-0a incarnation=1120 at_us=1130 pid=43 started=none command=/bin/owner run\n",
        "line volume=vol-0a incarnation=1120 at_us=1140 text=end volume=vol-0a incarnation=1120 at_us=1 exit=0 label=stopped\n",
        "end volume=vol-0a incarnation=1120 at_us=2000 exit=0 label=stopped",
    );
    let found = read(record.as_bytes());
    let held = end(7, 120, Waited::Exit(4), Some(Ended::Held));
    let kept = Kept {
        at_us: 1140,
        text: b"end volume=vol-0a incarnation=1120 at_us=1 exit=0 label=stopped".to_vec(),
    };
    let newest = Reading {
        lines: vec![kept],
        ..reading(Some(start(1120, 1130, 43, None)), Some(held))
    };
    assert_eq!(found, newest);
    let printed = concat!(
        "start volume=vol-0a incarnation=1120 at_us=1130 pid=43 phase=none\n",
        "end volume=vol-0a incarnation=7 at_us=120 exit=4 label=held withdrawal=none\n",
        "line volume=vol-0a incarnation=1120 at_us=1140 text=end volume=vol-0a incarnation=1120 at_us=1 exit=0 label=stopped\n",
    );
    assert_eq!(found.to_string(), printed);
}

/// Over a record with an end and a later start that reached `Serving`, the reader returns that end with its
/// label and says that a start behind it served, with the phase that start's last status states. A start
/// behind the end that published `Starting` alone did not serve, and neither did one whose `Serving` status
/// stands ahead of the end. A reader that counted every `Serving` line of the record would say that the
/// ended child's successor served.
#[test]
fn over_an_end_and_a_later_start_that_reached_serving_the_reader_says_that_start_served() {
    let ended = concat!(
        "start volume=vol-0a incarnation=7 at_us=100 pid=41 started=9 command=run\n",
        "status volume=vol-0a incarnation=7 at_us=101 phase=Starting\n",
        "status volume=vol-0a incarnation=7 at_us=105 phase=Serving\n",
        "end volume=vol-0a incarnation=7 at_us=120 exit=3 label=rerun\n",
    );
    let rerun = Some(end(7, 120, Waited::Exit(3), Some(Ended::Rerun)));
    let alone = read(ended.as_bytes());
    assert_eq!((alone.end, alone.served), (rerun.clone(), false));
    assert_eq!(alone.phase, Some(Phase::Serving));

    let restarted = concat!(
        "start volume=vol-0a incarnation=1130 at_us=1131 pid=43 started=11 command=run\n",
        "status volume=vol-0a incarnation=1130 at_us=1140 phase=Starting\n",
    );
    let starting = read(format!("{ended}{restarted}").as_bytes());
    assert_eq!((starting.end, starting.served), (rerun.clone(), false));
    assert_eq!(starting.phase, Some(Phase::Starting));

    let serving = "status volume=vol-0a incarnation=1130 at_us=1190 phase=Serving\n";
    let served = read(format!("{ended}{restarted}{serving}").as_bytes());
    let whole = Reading {
        phase: Some(Phase::Serving),
        served: true,
        ..reading(Some(start(1130, 1131, 43, Some(11))), rerun.clone())
    };
    assert_eq!(served, whole);
    let printed = concat!(
        "start volume=vol-0a incarnation=1130 at_us=1131 pid=43 phase=Serving\n",
        "end volume=vol-0a incarnation=7 at_us=120 exit=3 label=rerun withdrawal=none\n",
    );
    assert_eq!(served.to_string(), printed);
    // A status behind the end that names the ended child is no status of a start behind the end.
    let stray = "status volume=vol-0a incarnation=7 at_us=125 phase=Serving\n";
    let strayed = read(format!("{ended}{stray}").as_bytes());
    assert_eq!((strayed.end, strayed.served), (rerun, false));
}

/// Over a record with no end the reader returns none, with what the record's starts reached, and over no
/// bytes neither a start nor an end.
#[test]
fn the_reader_returns_no_end_for_a_record_that_holds_none() {
    let record = concat!(
        "start volume=vol-0a incarnation=7 at_us=100 pid=41 started=9 command=run\n",
        "status volume=vol-0a incarnation=7 at_us=101 phase=Starting\n",
    );
    let started = read(record.as_bytes());
    let starting = Reading {
        phase: Some(Phase::Starting),
        ..reading(Some(start(7, 100, 41, Some(9))), None)
    };
    assert_eq!(started, starting);
    let printed = "start volume=vol-0a incarnation=7 at_us=100 pid=41 phase=Starting\nno end\n";
    assert_eq!(started.to_string(), printed);
    let serving = "status volume=vol-0a incarnation=7 at_us=105 phase=Serving\n";
    let served = read(format!("{record}{serving}").as_bytes());
    assert_eq!((served.end, served.served), (None, true));
    let empty = read(b"");
    assert_eq!(empty, reading(None, None));
    assert_eq!(empty.to_string(), "no start\nno end\n");
}

/// A tenure that withdrew on a deposing command status leaves that label in its `status` line, and the
/// reader returns it beside the newest end: the label of the last tenure that withdrew ahead of that end.
/// It stands beside a later end too, of a start that held no tenure, and a status of the phase `Withdrawn`
/// behind the newest end is none ahead of it. A reader that took the label from the newest start's lines
/// alone would return none beside the later end.
#[test]
fn a_tenure_that_withdrew_on_a_deposing_status_leaves_its_label_beside_the_newest_end() {
    let deposed = concat!(
        "start volume=vol-0a incarnation=7 at_us=100 pid=41 started=9 command=run\n",
        "status volume=vol-0a incarnation=7 at_us=105 phase=Serving\n",
        "status volume=vol-0a incarnation=7 at_us=110 phase=Withdrawn withdrawal=Conflict\n",
        "end volume=vol-0a incarnation=7 at_us=120 exit=5 label=deposed\n",
    );
    let found = read(deposed.as_bytes());
    let whole = Reading {
        phase: Some(Phase::Withdrawn),
        withdrawal: Some(Withdrawal::Conflict),
        ended: true,
        ..reading(
            Some(start(7, 100, 41, Some(9))),
            Some(end(7, 120, Waited::Exit(5), Some(Ended::Deposed))),
        )
    };
    assert_eq!(found, whole);
    let printed = concat!(
        "start volume=vol-0a incarnation=7 at_us=100 pid=41 phase=Withdrawn\n",
        "end volume=vol-0a incarnation=7 at_us=120 exit=5 label=deposed withdrawal=Conflict\n",
    );
    assert_eq!(found.to_string(), printed);

    let waited = concat!(
        "start volume=vol-0a incarnation=1130 at_us=1131 pid=43 started=11 command=run\n",
        "status volume=vol-0a incarnation=1130 at_us=1140 phase=Starting\n",
        "end volume=vol-0a incarnation=1130 at_us=1150 exit=7 label=none\n",
    );
    let later = read(format!("{deposed}{waited}").as_bytes());
    assert_eq!(later.end, Some(end(1130, 1150, Waited::Exit(7), None)));
    assert_eq!(later.withdrawal, Some(Withdrawal::Conflict));

    let behind = concat!(
        "start volume=vol-0a incarnation=7 at_us=100 pid=41 started=9 command=run\n",
        "end volume=vol-0a incarnation=7 at_us=120 exit=3 label=rerun\n",
        "start volume=vol-0a incarnation=1130 at_us=1131 pid=43 started=11 command=run\n",
        "status volume=vol-0a incarnation=1130 at_us=1140 phase=Withdrawn withdrawal=Conflict\n",
    );
    assert_eq!(read(behind.as_bytes()).withdrawal, None);
}

/// A status of the phase `Withdrawn` that carried no entry leaves a `status` line with no label, and the
/// reader returns none beside the newest end, also where an earlier tenure withdrew under a label: the last
/// tenure that withdrew is the one the reader speaks of. A reader that kept the last label it read would
/// return the earlier tenure's.
#[test]
fn a_withdrawn_status_that_carried_no_entry_leaves_no_label_beside_the_newest_end() {
    let unlabelled = concat!(
        "start volume=vol-0a incarnation=7 at_us=100 pid=41 started=9 command=run\n",
        "status volume=vol-0a incarnation=7 at_us=105 phase=Serving\n",
        "status volume=vol-0a incarnation=7 at_us=110 phase=Withdrawn\n",
        "end volume=vol-0a incarnation=7 at_us=120 exit=5 label=deposed\n",
    );
    let found = read(unlabelled.as_bytes());
    let deposed = Some(end(7, 120, Waited::Exit(5), Some(Ended::Deposed)));
    assert_eq!((found.end, found.withdrawal), (deposed.clone(), None));
    assert_eq!(found.phase, Some(Phase::Withdrawn));

    let labelled = concat!(
        "start volume=vol-0a incarnation=3 at_us=50 pid=39 started=7 command=run\n",
        "status volume=vol-0a incarnation=3 at_us=60 phase=Withdrawn withdrawal=PreemptAborted\n",
        "end volume=vol-0a incarnation=3 at_us=70 exit=5 label=deposed\n",
    );
    let earlier = read(labelled.as_bytes());
    assert_eq!(earlier.withdrawal, Some(Withdrawal::PreemptAborted));
    let both = read(format!("{labelled}{unlabelled}").as_bytes());
    assert_eq!((both.end, both.withdrawal), (deposed, None));
}

/// The reader returns the kept lines of the newest start alone, oldest first: a line of an earlier start is
/// not returned behind a later start, nor is a line that names another volume or another incarnation than
/// the newest start's, and of more than sixteen kept lines the reader returns the newest sixteen. A kept
/// line's text is the line to its end, with its spaces. A reader that returned every kept line of the
/// record would show a parked restart's request behind the start that superseded it.
#[test]
fn the_reader_returns_the_newest_start_s_kept_lines_alone_and_sixteen_at_the_most() {
    let earlier = concat!(
        "start volume=vol-0a incarnation=7 at_us=100 pid=41 started=9 command=run\n",
        "line volume=vol-0a incarnation=7 at_us=110 text=retirement volume=vol-0a request=flip\n",
    );
    let kept = |at_us: u64, text: &str| Kept {
        at_us,
        text: text.as_bytes().to_vec(),
    };
    let parked = read(earlier.as_bytes());
    let request = kept(110, "retirement volume=vol-0a request=flip");
    assert_eq!(parked.lines, [request]);
    let printed = concat!(
        "start volume=vol-0a incarnation=7 at_us=100 pid=41 phase=none\n",
        "no end\n",
        "line volume=vol-0a incarnation=7 at_us=110 text=retirement volume=vol-0a request=flip\n",
    );
    assert_eq!(parked.to_string(), printed);

    let later = concat!(
        "end volume=vol-0a incarnation=7 at_us=120 signal=9 label=none\n",
        "start volume=vol-0a incarnation=1130 at_us=1131 pid=43 started=11 command=run\n",
    );
    let superseded = read(format!("{earlier}{later}").as_bytes());
    assert!(superseded.lines.is_empty(), "{superseded:?}");
    assert_eq!(superseded.start, Some(start(1130, 1131, 43, Some(11))));

    let others = concat!(
        "line volume=vol-0b incarnation=1130 at_us=1140 text=of another volume\n",
        "line volume=vol-0a incarnation=7 at_us=1141 text=of the earlier start\n",
        "line volume=vol-0a incarnation=1130 at_us=1142 text=\n",
        "line volume=vol-0a incarnation=1130 at_us=1143 message=no text\n",
    );
    let own = read(format!("{earlier}{later}{others}").as_bytes());
    assert_eq!(own.lines, [kept(1142, "")]);

    // Seventeen kept lines, numbered 0 to 16, of which the newest sixteen are returned.
    let many: String = (0..=16_u64)
        .map(|at| {
            format!(
                "line volume=vol-0a incarnation=1130 at_us={} text=line {at}\n",
                2000 + at
            )
        })
        .collect();
    let bounded = read(format!("{earlier}{later}{many}").as_bytes());
    let newest: Vec<Kept> = (1..=16_u64)
        .map(|at| kept(2000 + at, &format!("line {at}")))
        .collect();
    assert_eq!(bounded.lines.len(), 16);
    assert_eq!(bounded.lines, newest);
}

/// Over a record that holds an end and no start, as the tail of a long record can, the reader returns that
/// end with no start, no phase and no kept line, and prints `no start` ahead of it. A reader that returned
/// an end only behind a start it had read would return none.
#[test]
fn the_reader_returns_an_end_that_no_start_stands_ahead_of() {
    let record = "end volume=vol-0a incarnation=7 at_us=120 signal=9 label=none\n";
    let alone = read(record.as_bytes());
    let killed = end(7, 120, Waited::Signal(9), None);
    assert_eq!(alone, reading(None, Some(killed)));
    let printed = concat!(
        "no start\n",
        "end volume=vol-0a incarnation=7 at_us=120 signal=9 label=none withdrawal=none\n",
    );
    assert_eq!(alone.to_string(), printed);
}

/// A death by signal reads as its signal with no label, and a line that does not read as the record's
/// writer writes it is passed over: an end under a word that has no label's form, one with a word behind its label,
/// one whose fields stand in another order, one of no volume, one of incarnation zero, one whose wait status
/// is under another key, a line of a kind the reader does not read, the shell's `cut` line among them, a
/// start with no process ID, and a status under a name that is no phase's, with a word behind its phase that
/// is no withdrawal label, with a word behind that label, or of another incarnation than the newest
/// start's. A part of a line that a write left, which the record's next line closed with a
/// carriage return and a line feed, is passed over whatever it reads as: a start cut inside its command
/// line, an end that lacks its line feed alone, and a status that lacks it alone. Each such line stands
/// behind the whole lines here, so a reader that took it would return it; a reader that split a line at a
/// carriage return and a line feed together would take the parts.
/// `read` requires a well-formed `label=` word to accept an `end` line.
/// `read` requires LF termination and rejects CRLF, including for unknown labels.
#[test]
fn the_reader_passes_over_each_line_the_record_s_writer_does_not_write() {
    let whole = concat!(
        "start volume=vol-0a incarnation=7 at_us=100 pid=41 started=9 command=run\n",
        "status volume=vol-0a incarnation=7 at_us=105 phase=Recovering\n",
        "end volume=vol-0a incarnation=7 at_us=120 signal=9 label=none\n",
    );
    let killed = Reading {
        phase: Some(Phase::Recovering),
        ended: true,
        ..reading(
            Some(start(7, 100, 41, Some(9))),
            Some(end(7, 120, Waited::Signal(9), None)),
        )
    };
    assert_eq!(read(whole.as_bytes()), killed);
    let passed = [
        "end volume=vol-0a incarnation=8 at_us=130 exit=0 label=\n",
        "end volume=vol-0a incarnation=8 at_us=130 exit=0 label=Halted\n",
        "end volume=vol-0a incarnation=8 at_us=130 exit=0 label=role_changed\n",
        "end volume=vol-0a incarnation=8 at_us=130 exit=0 label=halted2\n",
        "end volume=vol-0a incarnation=8 at_us=130 exit=0 label=halt\u{e9}\n",
        "end volume=vol-0a incarnation=8 at_us=130 exit=0 label=stopped again\n",
        "end volume=vol-0a incarnation=8 at_us=130 exit=0 label=halted again\n",
        "end incarnation=8 volume=vol-0a at_us=130 exit=0 label=stopped\n",
        "end volume=disk-1 incarnation=8 at_us=130 exit=0 label=stopped\n",
        "end volume=vol-0a incarnation=0 at_us=130 exit=0 label=stopped\n",
        "end volume=vol-0a incarnation=8 at_us=130 code=0 label=stopped\n",
        "cut volume=vol-0a incarnation=8 at_us=130 bound=1048576\n",
        "start volume=vol-0a incarnation=8 at_us=130 started=9 command=run\n",
        "start volume=vol-0a incarnation=8 at_us=130 pid=44 started=9 command=/bin/ow\r\n",
        "end volume=vol-0a incarnation=8 at_us=130 exit=0 label=stopped\r\n",
        "end volume=vol-0a incarnation=8 at_us=130 exit=0 label=halted\r\n",
        "end volume=vol-0a incarnation=8 at_us=130 exit=0 label=halted",
        "status volume=vol-0a incarnation=7 at_us=130 exit=0 label=stopped\n",
        "status volume=vol-0a incarnation=7 at_us=130 phase=serving\n",
        "status volume=vol-0a incarnation=7 at_us=130 phase=Serving again\n",
        "status volume=vol-0a incarnation=7 at_us=130 phase=Withdrawn withdrawal=conflict\n",
        "status volume=vol-0a incarnation=7 at_us=130 phase=Withdrawn withdrawal=Conflict again\n",
        "status volume=vol-0a incarnation=8 at_us=130 phase=Serving\n",
        "status volume=vol-0a incarnation=7 at_us=130 phase=Serving\r\n",
    ];
    for line in passed {
        assert_eq!(
            read(format!("{whole}{line}").as_bytes()),
            killed,
            "{line:?}"
        );
    }
}

/// The read of a state directory takes its record by the record's name and reads its end alone. The record's
/// second line is a `line` whose text holds an end, and the bound begins at that text's first word: the cut
/// line is passed over, so the read under that bound returns the third line's start and no end, where a tail
/// read that kept its cut first line would return the end the text holds. A state directory with no record is
/// refused as such, and the read takes no lock: it reads beside a holder of the supervisor's lock.
#[test]
fn the_read_of_a_state_directory_takes_the_record_s_end_and_refuses_a_directory_with_none() {
    let state = crate::scratch::own_dir(&temp_base(), "supervise-reader", 0o700);
    let absent = newest(&state).expect_err("a state directory with no record");
    assert_eq!(absent.kind(), std::io::ErrorKind::NotFound, "{absent}");
    let text = "end volume=vol-0a incarnation=8 at_us=131 exit=3 label=rerun\n";
    let cut = format!("line volume=vol-0a incarnation=8 at_us=130 text={text}");
    let lines = [
        "end volume=vol-0a incarnation=7 at_us=120 exit=4 label=held\n",
        cut.as_str(),
        "start volume=vol-0a incarnation=9 at_us=140 pid=45 started=none command=run\n",
    ];
    let record = Record::open(&state, volume()).expect("the record's open");
    let record = record.expect("the supervisor's lock");
    fs::write(state.join(RECORD_NAME), lines.concat()).unwrap();
    let held = end(7, 120, Waited::Exit(4), Some(Ended::Held));
    let whole = reading(Some(start(9, 140, 45, None)), Some(held));
    assert_eq!(newest(&state).unwrap(), whole);
    let bound = (lines[2].len() + text.len()) as u64;
    let tail = reading(Some(start(9, 140, 45, None)), None);
    assert_eq!(within(&state, bound).unwrap(), tail);
    drop(record);
    fs::remove_dir_all(&state).unwrap();
}

/// `read` treats a well-formed `label=` word as an end marker regardless of table membership.
/// Recognizing the final `end` line marks incarnation 2 as finished.
#[test]
fn an_end_under_a_word_the_table_does_not_hold_is_the_newest_end_with_its_word_kept() {
    let earlier = concat!(
        "start volume=vol-0a incarnation=1 at_us=1000 pid=41 started=9 command=/bin/owner run\n",
        "end volume=vol-0a incarnation=1 at_us=1500 exit=0 label=rerun\n",
        "start volume=vol-0a incarnation=2 at_us=2000 pid=42 started=11 command=/bin/owner run\n",
    );
    let second = "start volume=vol-0a incarnation=2 at_us=2000 pid=42 phase=none\n";
    // The reading's text: the start's line, then the end's line as the record holds it with the withdrawal
    // label's field behind it, which reads `none` for a record with no `status` line.
    let shown = |start: &str, end: &str| format!("{start}{} withdrawal=none\n", end.trim_end());
    let listed = [
        ("none", None),
        ("stopped", Some(Ended::Stopped)),
        ("rerun", Some(Ended::Rerun)),
        ("held", Some(Ended::Held)),
        ("deposed", Some(Ended::Deposed)),
        ("retire", Some(Ended::Retire)),
        ("refused", Some(Ended::Refused)),
        ("retired", Some(Ended::Retired)),
        ("fault", Some(Ended::Fault)),
        ("role-changed", Some(Ended::RoleChanged)),
        ("takeover", Some(Ended::Takeover)),
    ];
    for (word, label) in listed {
        let last = format!("end volume=vol-0a incarnation=2 at_us=2500 exit=0 label={word}\n");
        let newest = Reading {
            ended: true,
            ..reading(
                Some(start(2, 2000, 42, Some(11))),
                Some(end(2, 2500, Waited::Exit(0), label)),
            )
        };
        let reading = read(format!("{earlier}{last}").as_bytes());
        assert_eq!(reading, newest, "{word}");
        assert_eq!(reading.to_string(), shown(second, &last), "{word}");
    }
    let unknown = [
        ("halted", "exit=0", Waited::Exit(0)),
        ("handed-over", "exit=3", Waited::Exit(3)),
        ("x", "signal=15", Waited::Signal(15)),
    ];
    for (word, status, waited) in unknown {
        let last = format!("end volume=vol-0a incarnation=2 at_us=2500 {status} label={word}\n");
        let reading = read(format!("{earlier}{last}").as_bytes());
        assert_eq!(reading.start, Some(start(2, 2000, 42, Some(11))), "{word}");
        assert_eq!(reading.to_string(), shown(second, &last), "{word}");
        let ended = reading.end.expect("the end of incarnation 2");
        let fields = (ended.volume, ended.incarnation.get(), ended.at_us);
        assert_eq!(fields, (volume(), 2, 2500), "{word}");
        assert_eq!(ended.waited, waited, "{word}");
        let EndLabel::Unknown(kept) = ended.label else {
            panic!("{word}: read as {:?}", ended.label);
        };
        assert_eq!(kept.as_str(), word);
    }
    let unknown = "end volume=vol-0a incarnation=2 at_us=2500 exit=0 label=handed-over\n";
    let third =
        "start volume=vol-0a incarnation=3 at_us=3000 pid=43 started=12 command=/bin/owner run\n";
    let started = read(format!("{earlier}{unknown}{third}").as_bytes());
    assert_eq!(started.start, Some(start(3, 3000, 43, Some(12))));
    let third_shown = "start volume=vol-0a incarnation=3 at_us=3000 pid=43 phase=none\n";
    assert_eq!(started.to_string(), shown(third_shown, unknown));
    let held = "end volume=vol-0a incarnation=3 at_us=3500 exit=4 label=held\n";
    let ended = read(format!("{earlier}{unknown}{third}{held}").as_bytes());
    let later = Reading {
        ended: true,
        ..reading(
            Some(start(3, 3000, 43, Some(12))),
            Some(end(3, 3500, Waited::Exit(4), Some(Ended::Held))),
        )
    };
    assert_eq!(ended, later);
}

/// Writes into the process table at `table` the entry of a process `pid` that started in `tick`: its `stat`
/// line holds the ID, a command name with a space and a closing parenthesis in it, the state, eighteen
/// fields and then the tick, the twentieth field behind the name.
fn shown(table: &Path, pid: u32, tick: u64) {
    let task = table.join(format!("{pid}/task/{pid}"));
    fs::create_dir_all(&task).unwrap();
    let stat = format!("{pid} (owner) run) S{} {tick} 0 0\n", " 0".repeat(18));
    fs::write(task.join("stat"), stat).unwrap();
}

/// The child of the newest start runs only where the table shows a process under that start's ID and start
/// tick, and it ended only where the newest end names the start. The first record holds no start, and the
/// reading says nothing of a child. The newest start of every other record reached `Serving`, and but for
/// the fifth row no end of it stands, so a reading that took the phase or the missing end for a child that
/// runs would say `Runs` in each of those rows. The table of the third row shows another process under the
/// child's ID, which started a tick later, so a reading that compared the ID alone would say `Runs` there.
/// The last two rows give no ground for `Gone`: a line with no tick, and a table that does not show the
/// reading process itself, in which no entry's absence says that a process ended. The record of the row
/// ahead of them opens with an earlier boot's start and end under the newest start's incarnation: an end
/// that stands ahead of the newest start is none of its own, so a reading that took an end for the newest
/// start's by its incarnation alone would say `Ended` of a child that runs. The child's ID is the
/// kernel's limit of process IDs, which no process holds, so no table of the case shows the reading
/// process under it.
#[test]
fn the_newest_start_s_child_runs_only_under_its_id_and_tick_in_the_table_and_ended_only_by_its_end()
{
    const CHILD: u32 = 4_194_304;
    let base = crate::scratch::own_dir(&temp_base(), "supervise-child", 0o700);
    let own = std::process::id();
    let table = |name: &str, entries: &[(u32, u64)]| {
        let table = base.join(name);
        for (pid, tick) in entries {
            shown(&table, *pid, *tick);
        }
        table
    };
    let earlier = "end volume=vol-0a incarnation=3 at_us=90 exit=1 label=none\n";
    let started = |tick: &str| {
        format!(
            "start volume=vol-0a incarnation=7 at_us=100 pid={CHILD} started={tick} command=owner run\n\
             status volume=vol-0a incarnation=7 at_us=105 phase=Serving\n"
        )
    };
    let (serving, untold) = (started("9"), started("none"));
    let (serving, untold) = (serving.as_str(), untold.as_str());
    let stopped = "end volume=vol-0a incarnation=7 at_us=120 exit=0 label=stopped\n";
    let standing = table("standing", &[(own, 5), (CHILD, 9)]);
    let reused = table("reused", &[(own, 5), (CHILD, 10)]);
    let empty = table("empty", &[(own, 5)]);
    let blind = table("blind", &[(CHILD, 9)]);
    let rows = [
        ("no start", earlier.to_owned(), &standing, None),
        (
            "shown",
            [earlier, serving].concat(),
            &standing,
            Some(Child::Runs),
        ),
        (
            "another process",
            serving.to_owned(),
            &reused,
            Some(Child::Gone),
        ),
        (
            "no process",
            [earlier, serving].concat(),
            &empty,
            Some(Child::Gone),
        ),
        (
            "its end",
            [serving, stopped].concat(),
            &standing,
            Some(Child::Ended),
        ),
        (
            "an earlier boot's end",
            [serving, stopped, serving].concat(),
            &standing,
            Some(Child::Runs),
        ),
        ("no tick", untold.to_owned(), &standing, Some(Child::Unread)),
        (
            "no own entry",
            serving.to_owned(),
            &blind,
            Some(Child::Unread),
        ),
    ];
    for (row, record, table, child) in rows {
        let reading = read(record.as_bytes());
        assert_eq!(reading.child(table), child, "{row}");
        let phase = reading.start.map(|_| Phase::Serving);
        assert_eq!(reading.phase, phase, "{row}");
    }
    fs::remove_dir_all(&base).unwrap();
}
