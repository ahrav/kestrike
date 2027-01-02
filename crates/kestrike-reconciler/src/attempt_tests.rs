//! The record of an attempt and the table over it, held against a second table that is written out by hand and
//! against every cut and every illegal line of a record.

use super::{
    Act, BUILD, FORM, Head, Known, Mark, Record, Row, Ruling, Run, Side, Stands, row, term,
};
use std::path::PathBuf;

/// The table of the operator's guide, written out by hand: what the record's last line on an act may say, what
/// stands at the configuration's, the executable's and the unit file's path, how the unit stands, and the row.
/// `same` is the run of the head and `new` another one. Every pair that no line names changes nothing.
const TABLE: [(&str, &str, &str, &str); 10] = [
    (
        "head, begun stop",
        "out out out",
        "up same, waiting same",
        "stop",
    ),
    (
        "head of a unit that was down",
        "out out out",
        "down same",
        "stop",
    ),
    (
        "begun stop, ended stop, begun rename",
        "out out out",
        "down same",
        "rename",
    ),
    (
        "begun rename, ended rename, begun install",
        "in out out",
        "down same",
        "install",
    ),
    (
        "begun install, ended install, begun unit",
        "in in out",
        "down same",
        "unit",
    ),
    (
        "begun unit, ended unit, begun reload",
        "in in in",
        "down same",
        "reload",
    ),
    ("ended reload", "in in in", "down same", "start"),
    ("begun start, ended start", "in in in", "up new", "ended"),
    (
        "head, begun stop, ended stop, begun rename",
        "out out out",
        "up new",
        "returned",
    ),
    (
        "begun restart, ended restart",
        "out out out",
        "up new",
        "returned",
    ),
];

const SIDES: [(Side, &str); 5] = [
    (Side::In, "in"),
    (Side::Out, "out"),
    (Side::Both, "both"),
    (Side::Other, "other"),
    (Side::Unread, "unread"),
];
const RUNS: [(Run, &str); 5] = [
    (Run::Up, "up"),
    (Run::Waiting, "waiting"),
    (Run::Down, "down"),
    (Run::Between, "between"),
    (Run::Unread, "unread"),
];

fn files(name: &str) -> [Known; 3] {
    ["build", "config", "unit"].map(|file| Known {
        sha256: format!("{name}-{file}"),
        mode: 0o644,
    })
}

fn record(unit: Run) -> Record {
    Record::new(Head {
        replace: FORM,
        way_back: false,
        incoming: files("in"),
        outgoing: files("out"),
        paths: ["/build", "/config", "/unit"].map(PathBuf::from),
        candidate: PathBuf::from("/config.a"),
        unit,
        invocation: "0123456789abcdef0123456789abcdef".to_owned(),
        verdict: 0,
        ruled_out: None,
    })
}

fn ruling(files: &[Known; 3]) -> Ruling {
    Ruling {
        sha256: files[BUILD].sha256.clone(),
        by: "entry 7".to_owned(),
    }
}

/// A read over which the order goes on from its head: nothing is changed and the head's run stands.
const UNTOUCHED: Stands = Stands {
    sides: [Side::Out; 3],
    commanded: true,
    limited: true,
    run: Run::Up,
    same: true,
    sound: [true; 3],
    settled: true,
};

fn stands(files: [Side; 3], run: Run, same: bool) -> Stands {
    let [config, build, unit] = files;
    Stands {
        sides: [build, config, unit],
        run,
        same,
        ..UNTOUCHED
    }
}

/// Each mark with the words of its line.
fn marks() -> Vec<(Mark, String)> {
    let mut marks = vec![(Mark::Head, "head".to_owned())];
    for act in Act::ALL {
        let word = format!("{act:?}").to_lowercase();
        marks.push((Mark::Begun(act, false), format!("begun {word}")));
        marks.push((Mark::Ended(act), format!("ended {word}")));
    }
    marks
}

/// The row that the hand-written [`TABLE`] gives, by its words alone.
fn worked(
    mark: &str,
    before: Run,
    files: [&str; 3],
    run: &str,
    same: bool,
) -> Option<&'static str> {
    let unit = format!("{run} {}", if same { "same" } else { "new" });
    let line = |(marks, sides, units, row): &(&'static str, &str, &str, &'static str)| {
        let marked = match *marks {
            "head of a unit that was down" => mark == "head" && before == Run::Down,
            marks => marks.split(", ").any(|one| one == mark),
        };
        // An executable or a unit file that is both stands for the side that the line asks for.
        let fits = (sides.split(' ').zip(files))
            .enumerate()
            .all(|(at, (asked, found))| asked == found || at > 0 && found == "both");
        (marked && fits && units.split(", ").any(|one| one == unit)).then_some(*row)
    };
    let rows: Vec<&str> = TABLE.iter().filter_map(line).collect();
    match rows.as_slice() {
        [] => None,
        [row] => Some(row),
        // Over an executable that is both, a begun `install` is made again. Over a unit file that is both, a begun
        // `unit` is taken as made.
        ["install", "unit"] => Some("install"),
        ["unit", "reload"] => Some("reload"),
        rows => panic!("{mark} over {files:?} and {unit} has the rows {rows:?}"),
    }
}

fn named(row: Row) -> Option<String> {
    match row {
        Row::Act(act) => Some(term(act)),
        Row::Ended => Some("ended".to_owned()),
        Row::Returned(_) => Some("returned".to_owned()),
        Row::Nothing(_) => None,
    }
}

/// ONE-TABLE: every pair of a recorded line and a read state has the row of the hand-written table, and a pair that
/// the table does not name changes nothing. The walk takes each of the 15 marks, each of the 125 triples of files,
/// each of the 10 states of the unit and each of the three states ahead of the stop.
#[test]
fn each_pair_of_a_recorded_line_and_a_read_state_has_the_row_of_the_written_table() {
    let (mut pairs, mut acting) = (0, 0);
    for before in [Run::Up, Run::Waiting, Run::Down] {
        for (mark, line) in marks() {
            let mut record = record(before);
            record.mark = mark;
            for (config, c) in SIDES {
                for (build, b) in SIDES {
                    for (unit, u) in SIDES {
                        for (run, r) in RUNS {
                            for same in [true, false] {
                                let read = stands([config, build, unit], run, same);
                                let found = named(row(&record, &read));
                                let expected = worked(&line, before, [c, b, u], r, same);
                                let pair = format!("{line}: {c} {b} {u}, {r}, same run {same}");
                                assert_eq!(found.as_deref(), expected, "{pair}, {before:?} ahead");
                                pairs += 1;
                                acting += usize::from(expected.is_some());
                            }
                        }
                    }
                }
            }
        }
    }
    assert_eq!(pairs, 3 * 15 * 125 * 10);
    // By hand, with 3 units ahead, and 2 executables and 2 unit files that stand for each side: stop 2 marks and 2
    // states are 48, and the head of a unit that was down 4; rename and install 3 marks each are 36 each; unit is 12
    // behind `ended install`, 6 behind `begun install` over the one executable that is not both, and 6 behind
    // `begun unit` over the one unit file that is `out`; reload 3 marks are 36, start 1 mark 12, the end 2 marks 24,
    // and the return 4 marks 48 and 2 marks 24.
    assert_eq!(
        acting,
        48 + 4 + 36 + 36 + 12 + 6 + 6 + 36 + 12 + 24 + 48 + 24
    );
}

/// The veto cases below: the record's mark, the unit ahead of the stop, and a read at which the order goes on.
fn at(mark: Mark, before: Run, files: [Side; 3], run: Run) -> (Record, Stands) {
    let mut record = record(before);
    record.mark = mark;
    (record, stands(files, run, true))
}

/// Ahead of the rename with the unit stopped, every cause that keeps the order from going on starts the outgoing
/// build again where the unit ran ahead of the stop and that build is not ruled out. It changes nothing where the
/// unit was down or waited, where the build that comes out was ruled out, or where another command is loaded.
#[test]
fn a_stopped_order_that_cannot_go_on_starts_the_outgoing_build_again_only_where_it_ran_and_may_run()
{
    use Side::Out;
    let rename = |before| at(Mark::Ended(Act::Stop), before, [Out; 3], Run::Down);
    let barred: [fn(&mut Record, &mut Stands); 5] = [
        |_, stands| stands.sound[0] = false,
        |_, stands| stands.sound[1] = false,
        |_, stands| stands.sound[2] = false,
        |record, _| record.rulings.push(ruling(&files("in"))),
        |record, _| record.mark = Mark::Begun(Act::Rename, true),
    ];
    for (case, bar) in barred.into_iter().enumerate() {
        for (before, expected) in [
            (Run::Up, Some("restart")),
            (Run::Waiting, None),
            (Run::Down, None),
        ] {
            let (mut record, mut stands) = rename(before);
            assert_eq!(
                named(row(&record, &stands)).as_deref(),
                Some("rename"),
                "premise"
            );
            bar(&mut record, &mut stands);
            assert_eq!(
                named(row(&record, &stands)).as_deref(),
                expected,
                "{case}, {before:?}"
            );
            record.rulings.push(ruling(&files("out")));
            assert_eq!(
                named(row(&record, &stands)),
                None,
                "{case}, {before:?}, ruled out"
            );
        }
    }
    let (record, mut stands) = rename(Run::Up);
    stands.commanded = false;
    assert_eq!(
        named(row(&record, &stands)),
        None,
        "another command is loaded"
    );
}

/// Each act asks for the files of the attempt that it and the later acts use and for no other: the cut at which a
/// file is no longer needed is the one behind the act that put it in place. Ahead of the stop such a cause ends the
/// order over the unit that runs, or changes nothing where that unit runs a build that was ruled out, and behind the
/// rename it changes nothing: no cause starts the outgoing build there. A start asks for the limit and the clock as
/// well.
#[test]
fn an_act_goes_on_over_the_files_it_needs_and_a_start_over_the_limit_and_the_clock() {
    use Side::{In, Out};
    let rows = [
        (Mark::Head, [Out, Out, Out], Run::Up, [true, true, true]),
        (
            Mark::Ended(Act::Rename),
            [In, Out, Out],
            Run::Down,
            [true, false, true],
        ),
        (
            Mark::Ended(Act::Install),
            [In, In, Out],
            Run::Down,
            [false, false, true],
        ),
        (
            Mark::Ended(Act::Unit),
            [In, In, In],
            Run::Down,
            [false, false, false],
        ),
        (
            Mark::Ended(Act::Reload),
            [In, In, In],
            Run::Down,
            [false, false, false],
        ),
    ];
    for (mark, files, run, needed) in rows {
        for (at_file, needed) in needed.into_iter().enumerate() {
            let (mut record, mut stands) = at(mark, Run::Up, files, run);
            let act = named(row(&record, &stands));
            assert!(
                matches!(row(&record, &stands), Row::Act(_)),
                "premise: {mark:?}"
            );
            stands.sound[at_file] = false;
            let found = named(row(&record, &stands));
            let expected = match (needed, mark) {
                (false, _) => act,
                (true, Mark::Head) => Some("returned".to_owned()),
                (true, _) => None,
            };
            assert_eq!(found, expected, "{mark:?} without file {at_file}");
            record.rulings.push(ruling(&self::files("out")));
            if needed {
                let found = named(row(&record, &stands));
                assert_eq!(found, None, "{mark:?} without file {at_file}, ruled out");
            }
        }
    }
    let (record, start) = at(Mark::Ended(Act::Reload), Run::Up, [In; 3], Run::Down);
    assert_eq!(
        named(row(&record, &start)).as_deref(),
        Some("start"),
        "premise"
    );
    for stands in [
        Stands {
            limited: false,
            ..start
        },
        Stands {
            settled: false,
            ..start
        },
        Stands {
            commanded: false,
            ..start
        },
    ] {
        assert_eq!(named(row(&record, &stands)), None, "{stands:?}");
    }
}

/// RULED-OUT: over every mark, every triple of files and every state of the unit, no row starts, installs or counts
/// as ended a build that the head or a later line rules out. With the incoming build ruled out the one act left is
/// the outgoing build's start, and with both ruled out no row acts or returns at all.
#[test]
fn no_row_starts_or_installs_a_build_that_was_ruled_out() {
    let mut restarts = 0;
    for (mark, line) in marks() {
        for outgoing in [false, true] {
            let mut record = record(Run::Up);
            record.mark = mark;
            record.rulings.push(ruling(&files("in")));
            if outgoing {
                record.rulings.push(ruling(&files("out")));
            }
            for (config, _) in SIDES {
                for (build, _) in SIDES {
                    for (unit, _) in SIDES {
                        for (run, _) in RUNS {
                            for same in [true, false] {
                                let read = stands([config, build, unit], run, same);
                                let found = named(row(&record, &read));
                                let allowed = match found.as_deref() {
                                    None => true,
                                    Some("restart" | "returned") => !outgoing,
                                    Some(_) => false,
                                };
                                assert!(allowed, "{line}, {read:?}: {found:?}");
                                restarts += usize::from(found.as_deref() == Some("restart"));
                            }
                        }
                    }
                }
            }
        }
    }
    // `begun stop`, `ended stop` and `begun rename`, each over 2 executables and 2 unit files, `out` and both.
    assert_eq!(restarts, 12);
}

/// Every act that the table gives is a line that the record takes at that mark, so an order never meets its own
/// record's refusal. Behind a second `begun` of an act the table begins it no third time, and behind `begun start`
/// and `begun restart` it makes no start (ONE-START).
#[test]
fn each_act_of_the_table_is_a_line_that_the_record_takes_and_none_is_begun_a_third_time() {
    let again = Act::ALL.map(|act| (Mark::Begun(act, true), format!("begun {} twice", term(act))));
    for (mark, line) in marks().into_iter().chain(again) {
        let mut record = record(Run::Up);
        record.mark = mark;
        for (config, _) in SIDES {
            for (build, _) in SIDES {
                for (unit, _) in SIDES {
                    for (run, _) in RUNS {
                        for sound in [true, false] {
                            let read = Stands {
                                sound: [sound; 3],
                                ..stands([config, build, unit], run, true)
                            };
                            let Row::Act(act) = row(&record, &read) else {
                                continue;
                            };
                            let mut next = record.clone();
                            let taken = next.take(&format!("begun {} 1767312000", term(act)));
                            assert!(taken.is_some(), "{line}: {act:?} over {read:?}");
                            assert_ne!(mark, Mark::Begun(act, true), "{read:?}");
                            let started = matches!(mark, Mark::Begun(Act::Start | Act::Restart, _));
                            assert!(!started, "{line}: {act:?} over {read:?}");
                        }
                    }
                }
            }
        }
    }
}

const LINES: &str = "begun stop 1767312000\nended stop 1767312003\nbegun rename 1767312003\nbegun rename 1767312009\n\
                     ruled-out in-build by entry 7 of the zone\nended rename 1767312009\n";

/// WHOLE-RECORD: a record reads back as what was written, and every shorter part of it is no record but the parts
/// that end with a whole line behind the head's own line: those are the records of an order that was cut there.
#[test]
fn a_record_that_is_cut_short_anywhere_but_behind_a_whole_line_is_no_record() {
    let written = record(Run::Waiting);
    let opening = written.opening();
    let whole = format!("{opening}{LINES}");
    let read = Record::read(whole.as_bytes()).unwrap();
    assert_eq!(read.head, written.head);
    assert_eq!(read.mark, Mark::Ended(Act::Rename));
    let by = "entry 7 of the zone".to_owned();
    let sha256 = "in-build".to_owned();
    assert_eq!(read.rulings, [Ruling { sha256, by }]);
    let mut records = Vec::new();
    for length in 0..whole.len() {
        if Record::read(&whole.as_bytes()[..length]).is_some() {
            records.push(length);
        }
    }
    let mut ends = vec![opening.len()];
    for line in LINES.split_inclusive('\n') {
        ends.push(ends.last().unwrap() + line.len());
    }
    ends.pop();
    assert_eq!(records, ends);
}

/// A head that was changed by one character under its digest, one of another form with its own digest, a record with
/// a line that no order writes at its place and one with a line of another shape are no records.
#[test]
fn a_record_with_a_changed_head_or_a_line_out_of_the_order_is_no_record() {
    let opening = record(Run::Up).opening();
    assert!(Record::read(opening.as_bytes()).is_some(), "premise");
    let changed = opening.replacen("\"verdict\": 0", "\"verdict\": 5", 1);
    assert_ne!(changed, opening, "premise");
    assert_eq!(Record::read(changed.as_bytes()), None);
    let mut other = record(Run::Up);
    other.head.replace = FORM + 1;
    assert_eq!(Record::read(other.opening().as_bytes()), None);
    for lines in [
        "ended stop 1\n",
        "begun rename 1\n",
        "begun restart 1\n",
        "begun stop 1\nended rename 2\n",
        "begun stop 1\nbegun install 2\n",
        "begun stop 1\nbegun stop 2\nbegun stop 3\n",
        "begun stop 1\nended stop 2\nbegun stop 3\n",
        "begun stop 1\nended stop 2\nended stop 3\n",
        "begun stop 1\nbegun rename 2\nbegun install 3\nbegun unit 4\nbegun reload 5\nbegun start 6\n",
        "begun stop 1\nbegun rename 2\nended rename 3\nbegun restart 4\n",
        "begun stop 1\nbegun restart 2\nbegun restart 3\n",
        "begun stop 1\nbegun restart 2\nended restart 3\nbegun rename 4\n",
        "begun stop\n",
        "begun stop now\n",
        "begun halt 1\n",
        "stop 1\n",
        "ruled-out in-build for 7\n",
        "\n",
    ] {
        assert_eq!(
            Record::read(format!("{opening}{lines}").as_bytes()),
            None,
            "{lines:?}"
        );
    }
}
