//! The reader's cases: records as bytes the cases state, read for their newest start and newest end.

use std::fs;

use super::reader::within;
use super::record::Record;
use super::{EndLabel, Finished, RECORD_NAME, Reading, Started, Waited, newest, read};
use crate::bind::fixture::temp_base;
use crate::failover::records::VolumeId;
use crate::failover::report::Ended;
use crate::host::link::Incarnation;

fn volume() -> VolumeId {
    VolumeId::new("vol-0a").unwrap()
}

fn start(incarnation: u64, at_us: u64, pid: u32) -> Started {
    Started {
        volume: volume(),
        incarnation: Incarnation::new(incarnation).unwrap(),
        at_us,
        pid,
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

/// Over a record with an end and a later start, the reader returns that start and that end with its exit
/// label: the newest of each by their order in the bytes. The record opens with the start and the end of an
/// earlier boot, whose incarnation and time are greater than those of every line behind them: the record
/// holds no mark between two boots' lines, so a reader that took the line with the greatest time or the
/// greatest incarnation would return that boot's lines. A line of another kind whose text holds the words of
/// an end, and the part of an end behind the last line feed, are no end. The `line` stands behind the newest
/// end, where no whole end follows it, so a reader that read the text of a `line` would return the stop that
/// text holds, and one that took the part behind the last line feed would return the end of incarnation
/// 1120.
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
    let reading = read(record.as_bytes());
    let newest = Reading {
        start: Some(start(1120, 1130, 43)),
        end: Some(end(7, 120, Waited::Exit(4), Some(Ended::Held))),
    };
    assert_eq!(reading, newest);
    let printed = concat!(
        "start volume=vol-0a incarnation=1120 at_us=1130 pid=43\n",
        "end volume=vol-0a incarnation=7 at_us=120 exit=4 label=held\n",
    );
    assert_eq!(reading.to_string(), printed);
}

/// Over a record with no end the reader returns none, and over no bytes neither a start nor an end.
#[test]
fn the_reader_returns_no_end_for_a_record_that_holds_none() {
    let record = "start volume=vol-0a incarnation=7 at_us=100 pid=41 started=9 command=run\n";
    let reading = read(record.as_bytes());
    let started = Reading {
        start: Some(start(7, 100, 41)),
        end: None,
    };
    assert_eq!(reading, started);
    let printed = "start volume=vol-0a incarnation=7 at_us=100 pid=41\nno end\n";
    assert_eq!(reading.to_string(), printed);
    let empty = read(b"");
    let neither = Reading {
        start: None,
        end: None,
    };
    assert_eq!(empty, neither);
    assert_eq!(empty.to_string(), "no start\nno end\n");
}

/// A death by signal reads as its signal with no label, and a line that does not read as the record's
/// writer writes it is passed over: an end under a word that is no label, one with a word behind its label,
/// one whose fields stand in another order, one of no volume, one of incarnation zero, one whose wait status
/// is under another key, a line of a kind the reader does not read, the shell's `cut` line among them, and a
/// start with no process ID. A part of a line that a write left, which the record's next line closed with a
/// carriage return and a line feed, is passed over whatever it reads as: a start cut inside its command
/// line, and an end that lacks its line feed alone. Each such line stands behind the whole end here, so a
/// reader that took it would return it; a reader that split a line at a carriage return and a line feed
/// together would take both parts.
/// `read` requires a well-formed `label=` word to accept an `end` line.
/// `read` requires LF termination and rejects CRLF, including for unknown labels.
#[test]
fn the_reader_passes_over_each_line_the_record_s_writer_does_not_write() {
    let whole = "end volume=vol-0a incarnation=7 at_us=120 signal=9 label=none\n";
    let killed = Some(end(7, 120, Waited::Signal(9), None));
    assert_eq!(read(whole.as_bytes()).end, killed);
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
        "status volume=vol-0a incarnation=8 at_us=130 exit=0 label=stopped\n",
        "cut volume=vol-0a incarnation=8 at_us=130 bound=1048576\n",
        "start volume=vol-0a incarnation=8 at_us=130 started=9 command=run\n",
        "start volume=vol-0a incarnation=8 at_us=130 pid=44 started=9 command=/bin/ow\r\n",
        "end volume=vol-0a incarnation=8 at_us=130 exit=0 label=stopped\r\n",
        "end volume=vol-0a incarnation=8 at_us=130 exit=0 label=halted\r\n",
        "end volume=vol-0a incarnation=8 at_us=130 exit=0 label=halted",
    ];
    for line in passed {
        let reading = read(format!("{whole}{line}").as_bytes());
        assert_eq!(
            (reading.start, reading.end),
            (None, killed.clone()),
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
    let whole = Reading {
        start: Some(start(9, 140, 45)),
        end: Some(end(7, 120, Waited::Exit(4), Some(Ended::Held))),
    };
    assert_eq!(newest(&state).unwrap(), whole);
    let bound = (lines[2].len() + text.len()) as u64;
    let tail = Reading {
        start: Some(start(9, 140, 45)),
        end: None,
    };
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
    let second = "start volume=vol-0a incarnation=2 at_us=2000 pid=42\n";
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
        let reading = read(format!("{earlier}{last}").as_bytes());
        let newest = Reading {
            start: Some(start(2, 2000, 42)),
            end: Some(end(2, 2500, Waited::Exit(0), label)),
        };
        assert_eq!(reading, newest, "{word}");
        assert_eq!(reading.to_string(), format!("{second}{last}"), "{word}");
    }
    let unknown = [
        ("halted", "exit=0", Waited::Exit(0)),
        ("handed-over", "exit=3", Waited::Exit(3)),
        ("x", "signal=15", Waited::Signal(15)),
    ];
    for (word, status, waited) in unknown {
        let last = format!("end volume=vol-0a incarnation=2 at_us=2500 {status} label={word}\n");
        let reading = read(format!("{earlier}{last}").as_bytes());
        assert_eq!(reading.start, Some(start(2, 2000, 42)), "{word}");
        assert_eq!(reading.to_string(), format!("{second}{last}"), "{word}");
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
    assert_eq!(started.start, Some(start(3, 3000, 43)));
    let printed = format!("start volume=vol-0a incarnation=3 at_us=3000 pid=43\n{unknown}");
    assert_eq!(started.to_string(), printed);
    let held = "end volume=vol-0a incarnation=3 at_us=3500 exit=4 label=held\n";
    let ended = read(format!("{earlier}{unknown}{third}{held}").as_bytes());
    let later = Reading {
        start: Some(start(3, 3000, 43)),
        end: Some(end(3, 3500, Waited::Exit(4), Some(Ended::Held))),
    };
    assert_eq!(ended, later);
}
