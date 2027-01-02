use std::cell::{Cell, RefCell};
use std::os::unix::process::ExitStatusExt;
use std::path::{Path, PathBuf};
use std::process::ExitStatus;
use std::rc::Rc;
use std::time::{Duration, Instant};

use super::exercise::{
    Ended, end_record, end_status, open_record, open_row, opening, pending_end_record, record_name,
    start_record, started, tenure_record,
};
use super::exercise_tests::base;
use super::measure::clock_us;
use super::measure_tests::clock;
use super::owner::{OpenRecord, Opened};
use super::owner_tests::Scratch;
use super::state;
use super::tools::Watched;
use super::units::{
    LISTING_BYTES, Listing, Live, OWNER_CASE, POLL, Ran, Runner, Stopped, Systemd, TOOL_PATH,
    Units, Unlaunched, Waited, awaited, awaited_by, census, closed, ended, ended_by, jobs_words,
    launched, list_words, live_units, named, none_above, over_budget, own_unit,
    pending_ready_record, queued_units, ran, ready_digest, ready_record, reaped, run_words,
    show_words, stated_over, stop_exit, stop_exit_by, stop_status, stop_timeout_ms, stop_words,
    system_tool, unit_name, waited,
};

const SNAPSHOT: &str = "abababababababababababababababababababababababababababababababab";
const STATE: (u64, u64) = (64_768, 77);

#[derive(Default)]
struct Fake {
    live: Vec<String>,
    stopped: Vec<String>,
    stuck: bool,
    absent: bool,
    refused: Option<String>,
    published: Option<(PathBuf, Vec<(&'static str, String)>)>,
    recorded: Rc<RefCell<Vec<&'static str>>>,
    unnamed: Vec<String>,
    listings: u32,
}

impl Units for Fake {
    fn active(&mut self, prefix: &str, _: u64) -> Result<Vec<Live>, String> {
        assert_eq!(prefix, "made-run-1-4-");
        self.listings += 1;
        if let Some((dir, records)) = self.published.take() {
            let mut done = Vec::new();
            for (kind, line) in records {
                publish(&dir, kind, 1, &line);
                done.push(kind);
            }
            self.recorded.borrow_mut().extend(done);
            self.live.clear();
        }
        let live = |unit: &String| Live {
            unit: unit.clone(),
            state: Some("active".to_owned()),
            named: true,
        };
        let unnamed = |row: &String| Live {
            unit: row.clone(),
            state: None,
            named: false,
        };
        let rows = self.unnamed.iter().map(unnamed);
        Ok(rows.chain(self.live.iter().map(live)).collect())
    }

    fn stop(&mut self, unit: &str, _: u64) -> Result<Stopped, String> {
        self.stopped.push(unit.to_owned());
        if self.refused.as_deref() == Some(unit) {
            return Err(format!("systemctl stop {unit}: exit status: 1"));
        }
        if !self.stuck {
            self.live.retain(|live| live != unit);
        }
        Ok(if self.absent {
            Stopped::Absent
        } else {
            Stopped::Ended
        })
    }

    fn launched_over(&mut self, _: &str, state: (u64, u64), _: u64) -> Result<(), String> {
        assert_eq!(state, STATE);
        Ok(())
    }
}

fn record(open: Opened) -> OpenRecord {
    OpenRecord {
        open,
        reason_code: if open == Opened::Refused {
            "Layout"
        } else {
            "Open"
        }
        .to_owned(),
        reason: None,
        generation: Some(3),
        session: Some((3 << 32) + 2),
        owner_file: open == Opened::Warm,
        fallback: false,
        unproven: false,
        stop: None,
        cut: None,
    }
}

fn publish(dir: &Path, kind: &str, ordinal: u64, line: &str) {
    state::publish(dir, &record_name(kind, ordinal), line.as_bytes()).unwrap();
}

struct Unasked;

impl Units for Unasked {
    fn active(&mut self, _: &str, _: u64) -> Result<Vec<Live>, String> {
        panic!("a census behind a ready record that ends the wait")
    }

    fn stop(&mut self, unit: &str, _: u64) -> Result<Stopped, String> {
        panic!("a stop of {unit} behind a ready record that ends the wait")
    }

    fn launched_over(&mut self, unit: &str, _: (u64, u64), _: u64) -> Result<(), String> {
        panic!("a read of the launch of {unit} behind a ready record that ends the wait")
    }
}

#[test]
fn stop_exits_0_only_behind_a_clean_stop_on_record() {
    let scratch = Scratch::new();
    let (dir, base) = (scratch.path(), base(scratch.path()));
    assert_eq!(stop_exit(dir, &base, false), Ok(0));
    publish(
        &scratch.anchored(),
        "start",
        1,
        &start_record(&base, 1, "boot", (5, None, None), true),
    );
    assert_eq!(stop_exit(dir, &base, false), Ok(0));
    assert_eq!(stop_exit(dir, &base, true), Ok(1));
    publish(
        &scratch.anchored(),
        "open",
        1,
        &open_record(&base, 1, &record(Opened::Cold)),
    );
    for ended_now in [true, false, false] {
        assert_eq!(stop_exit(dir, &base, ended_now), Ok(1), "a killed owner");
    }
    publish(
        &scratch.anchored(),
        "end",
        1,
        &end_record(&base, 1, Ended::Failed),
    );
    assert_eq!(stop_exit(dir, &base, false), Ok(1));
    assert_eq!(stop_exit(dir, &base, true), Ok(1));
    publish(&scratch.anchored(), "end", 1, &pending_end_record(&base, 1));
    assert_eq!(
        stop_exit(dir, &base, false),
        Ok(1),
        "a pending clean record"
    );
    assert_eq!(stop_exit(dir, &base, true), Ok(1), "a pending clean record");
    publish(
        &scratch.anchored(),
        "end",
        1,
        &end_record(&base, 1, Ended::Clean),
    );
    assert_eq!(stop_exit(dir, &base, true), Ok(0));
    assert_eq!(stop_exit(dir, &base, false), Ok(0));
    publish(
        &scratch.anchored(),
        "start",
        2,
        &start_record(&base, 2, "boot", (9, None, None), true),
    );
    assert_eq!(
        stop_exit(dir, &base, false),
        Ok(1),
        "the last start left no end record"
    );
    publish(
        &scratch.anchored(),
        "open",
        2,
        &open_record(&base, 2, &record(Opened::Refused)),
    );
    publish(
        &scratch.anchored(),
        "end",
        2,
        &end_record(&base, 2, Ended::Failed),
    );
    assert_eq!(stop_exit(dir, &base, false), Ok(1));
    publish(
        &scratch.anchored(),
        "end",
        2,
        &end_record(&base, 3, Ended::Clean),
    );
    assert!(
        stop_exit(dir, &base, false).is_err(),
        "an end record of another ordinal"
    );

    let scratch = Scratch::new();
    let dir = scratch.path();
    let start = start_record(&base, 1, "boot", (5, None, None), true);
    publish(&scratch.anchored(), "start", 1, &start);
    publish(&scratch.anchored(), "tenure", 1, &tenure_record(&base, 1));
    for (text, exit) in [
        (end_record(&base, 1, Ended::Failed), Ok(0)),
        (pending_end_record(&base, 1), Err(())),
    ] {
        publish(&scratch.anchored(), "end", 1, &text);
        let read = stop_exit(dir, &base, false).map_err(drop);
        assert_eq!(read, exit, "no open record: {text}");
    }
    publish(
        &scratch.anchored(),
        "open",
        1,
        &open_record(&base, 1, &record(Opened::Refused)),
    );
    for (text, exit) in [
        (end_record(&base, 1, Ended::Failed), Ok(1)),
        (pending_end_record(&base, 1), Err(())),
    ] {
        publish(&scratch.anchored(), "end", 1, &text);
        let read = stop_exit(dir, &base, false).map_err(drop);
        assert_eq!(read, exit, "a refused open: {text}");
    }
}

#[test]
fn a_clean_end_record_beside_a_refused_open_is_no_clean_stop() {
    let scratch = Scratch::new();
    let (dir, base) = (scratch.path(), base(scratch.path()));
    let start = start_record(&base, 1, "boot", (5, None, None), true);
    publish(&scratch.anchored(), "start", 1, &start);
    publish(
        &scratch.anchored(),
        "end",
        1,
        &end_record(&base, 1, Ended::Clean),
    );
    for (open, exit) in [
        (Opened::Warm, Some(0)),
        (Opened::Cold, Some(0)),
        (Opened::Refused, None),
    ] {
        publish(
            &scratch.anchored(),
            "open",
            1,
            &open_record(&base, 1, &record(open)),
        );
        assert_eq!(stop_exit(dir, &base, false).ok(), exit, "{open:?}");
        assert_eq!(stop_exit(dir, &base, true).ok(), exit, "{open:?}");
    }
}

#[test]
fn the_refusals_of_a_clean_end_record_and_of_an_open_record_name_them() {
    let scratch = Scratch::new();
    let (dir, base) = (scratch.path(), base(scratch.path()));
    for ordinal in [1, 2] {
        let start = start_record(&base, ordinal, "boot", (5, None, None), true);
        publish(&scratch.anchored(), "start", ordinal, &start);
    }
    for end in [
        end_record(&base, 2, Ended::Clean),
        pending_end_record(&base, 2),
    ] {
        publish(&scratch.anchored(), "end", 2, &end);
        let alone = "a clean end record, cell-end.2, stands with no open record cell-open.2";
        assert_eq!(stop_exit(dir, &base, false), Err(alone.to_owned()), "{end}");
        let refused = open_record(&base, 2, &record(Opened::Refused));
        publish(&scratch.anchored(), "open", 2, &refused);
        let beside = "a clean end record, cell-end.2, stands beside a refused open, cell-open.2";
        assert_eq!(
            stop_exit(dir, &base, false),
            Err(beside.to_owned()),
            "{end}"
        );
        std::fs::remove_file(dir.join(record_name("open", 2))).unwrap();
    }
    publish(&scratch.anchored(), "open", 2, &tenure_record(&base, 2));
    let unparsed = "cell-open.2's fields do not parse".to_owned();
    assert_eq!(opening(dir, 2, &base).map(drop), Err(unparsed));
}

#[test]
fn stop_refuses_a_tenure_record_whose_text_is_not_its_ordinal() {
    let scratch = Scratch::new();
    let (dir, base) = (scratch.path(), base(scratch.path()));
    let start = start_record(&base, 1, "boot", (5, None, None), true);
    publish(&scratch.anchored(), "start", 1, &start);
    publish(
        &scratch.anchored(),
        "open",
        1,
        &open_record(&base, 1, &record(Opened::Warm)),
    );
    publish(
        &scratch.anchored(),
        "end",
        1,
        &end_record(&base, 1, Ended::Clean),
    );
    let rows = [
        (tenure_record(&base, 1), Some(0)),
        (tenure_record(&base, 2), None),
        (String::new(), None),
        ("1\n".to_owned(), None),
    ];
    for (text, exit) in rows {
        publish(&scratch.anchored(), "tenure", 1, &text);
        assert_eq!(stop_exit(dir, &base, false).ok(), exit, "{text:?}");
    }
}

#[test]
fn a_unit_is_a_start_s_own_only_with_its_state_directory_and_ordinal_in_its_environment() {
    let words = show_words("made-run-1-4-3");
    let shown = [
        "show",
        "--property=Environment",
        "--value",
        "--",
        "made-run-1-4-3.service",
    ];
    assert_eq!(words, shown);
    let state = Path::new("/var/lib/cell");
    let environment = "KESTRIKE_CELL_RUN=made-run-1 KESTRIKE_CELL_STATE=/var/lib/cell \
                       KESTRIKE_CELL_ORDINAL=3\n";
    assert!(own_unit(environment, state, 3, None));
    assert!(!own_unit(environment, state, 31, None), "another ordinal");
    assert!(!own_unit(environment, Path::new("/var/lib/cel"), 3, None));
    assert!(!own_unit(
        environment,
        Path::new("/var/lib/cell/2"),
        3,
        None
    ));
    assert!(
        !own_unit("KESTRIKE_CELL_ORDINAL=3\n", state, 3, None),
        "no state"
    );
    assert!(!own_unit("", state, 3, None), "a unit with no environment");
    let replaced = Path::new("/var/lib/cell\u{fffd}");
    let shown = |state: &str| format!("\"KESTRIKE_CELL_STATE={state}\" KESTRIKE_CELL_ORDINAL=3\n");
    let outside = own_unit(&shown("/var/lib/cell\\377"), replaced, 3, None);
    assert!(!outside, "a byte outside UTF-8 is no replacement character");
    let literal = own_unit(&shown("/var/lib/cell\u{fffd}"), replaced, 3, None);
    assert!(literal, "a shown replacement character is the path's own");
    let quoted = "KESTRIKE_CELL_STATE=/var/lib/other \
                  \"KESTRIKE_CELL_WORKLOAD=/w/a KESTRIKE_CELL_STATE=/var/lib/cell KESTRIKE_CELL_ORDINAL=3 b\" \
                  KESTRIKE_CELL_ORDINAL=4\n";
    assert!(
        !own_unit(quoted, state, 3, None),
        "assignments inside a quoted value"
    );
    assert!(own_unit(quoted, Path::new("/var/lib/other"), 4, None));
    let twice = format!("KESTRIKE_CELL_STATE=/var/lib/other {environment}");
    assert!(!own_unit(&twice, state, 3, None), "two state entries");
    let twice = format!("{} KESTRIKE_CELL_ORDINAL=3", environment.trim_end());
    assert!(!own_unit(&twice, state, 3, None), "two ordinal entries");
    let escaped = "\"KESTRIKE_CELL_STATE=/var/lib/cell\" \"KESTRIKE_CELL_X=a \\\" KESTRIKE_CELL_ORDINAL=9\" \
                   KESTRIKE_CELL_ORDINAL=3\n";
    assert!(
        own_unit(escaped, state, 3, None),
        "an escaped quote stays in its entry"
    );
    let printed = "\"KESTRIKE_CELL_STATE=/var/lib/ce\\$ll\" KESTRIKE_CELL_ORDINAL=3\n";
    assert!(
        own_unit(printed, Path::new("/var/lib/ce$ll"), 3, None),
        "a state path the service manager prints quoted"
    );
    let open = "KESTRIKE_CELL_STATE=/var/lib/cell \"KESTRIKE_CELL_ORDINAL=3\n";
    assert!(!own_unit(open, state, 3, None), "a quote that never closes");
}

#[test]
fn a_unit_s_environment_splits_at_space_tab_newline_and_carriage_return_alone() {
    let state = Path::new("/var/lib/cell");
    let each = "KESTRIKE_CELL_RUN=r\tKESTRIKE_CELL_STATE=/var/lib/cell\rKESTRIKE_CELL_ORDINAL=3\n";
    assert!(own_unit(each, state, 3, None));
    for wide in ['\u{a0}', '\u{85}', '\u{2003}', '\u{3000}', '\u{b}', '\u{c}'] {
        assert!(wide.is_whitespace());
        let joined = format!("KESTRIKE_CELL_STATE=/var/lib/cell{wide}KESTRIKE_CELL_ORDINAL=3\n");
        assert!(!own_unit(&joined, state, 3, None), "{wide:?} ends no entry");
        let held = format!(
            "KESTRIKE_CELL_X=a{wide}KESTRIKE_CELL_ORDINAL=9 KESTRIKE_CELL_STATE=/var/lib/cell \
             KESTRIKE_CELL_ORDINAL=3\n"
        );
        assert!(
            own_unit(&held, state, 3, None),
            "{wide:?} stays in its value"
        );
    }
}

/// A shown unit is a start's own only where its environment states the start's launch beside its path and ordinal: one entry of the launch's identifier and one of the held directory's identity, each with the launch's value. A unit of another identifier, of another directory identity, of no launch or of two entries of one variable is another start's, and a start with no launch owns no unit that states one.
#[test]
fn a_shown_unit_is_a_start_s_own_only_where_it_states_the_start_s_launch() {
    use super::inputs::Launch;
    let state = Path::new("/var/lib/cell");
    let launch = Launch {
        id: "0123456789abcdef0123456789abcdef".to_owned(),
        state: (5, 7),
    };
    let stated = "KESTRIKE_CELL_STATE=/var/lib/cell KESTRIKE_CELL_ORDINAL=3";
    let (id, held) = ("KESTRIKE_CELL_LAUNCH", "KESTRIKE_CELL_STATE_ID");
    let own = format!("{stated} {id}={} {held}=5:7\n", launch.id);
    assert!(own_unit(&own, state, 3, Some(&launch)));
    assert!(!own_unit(&own, state, 4, Some(&launch)), "another ordinal");
    let other = "fedcba9876543210fedcba9876543210";
    let rows = [
        (
            "another identifier",
            format!("{stated} {id}={other} {held}=5:7"),
        ),
        (
            "another directory",
            format!("{stated} {id}={} {held}=5:8", launch.id),
        ),
        ("no launch", stated.to_owned()),
        (
            "an identifier alone",
            format!("{stated} {id}={}", launch.id),
        ),
        ("a directory alone", format!("{stated} {held}=5:7")),
        (
            "two identifiers",
            format!("{own} {id}={other}").replace('\n', ""),
        ),
        (
            "two directories",
            format!("{own} {held}=5:7").replace('\n', ""),
        ),
    ];
    for (what, environment) in rows {
        assert!(!own_unit(&environment, state, 3, Some(&launch)), "{what}");
    }
    assert!(own_unit(stated, state, 3, None), "a start with no launch");
    assert!(!own_unit(&own, state, 3, None), "a unit of some launch");
}

#[test]
fn the_runner_of_systemd_names_a_launch_it_never_made_unstarted_and_holds_a_shown_unit_to_its_start()
 {
    let source = include_str!("units.rs");
    let tokens = |text: &str| crate::oracle::guard_tests::tokens(text).concat();
    let runner = &source[source.find("\nimpl Runner for Systemd {").unwrap()..];
    let raw = |name: &str| {
        let from = &runner[runner.find(name).unwrap()..];
        &from[..from.find("\n    }\n").unwrap()]
    };
    let body = |name: &str| tokens(raw(name));
    let literals = |name: &str| -> Vec<&str> { raw(name).split('"').skip(1).step_by(2).collect() };
    let run = concat!(
        "fnrun(&mutself,words:&[String])->Result<(),Unlaunched>{",
        "letlimit_us=self.deadline().map_err(Unlaunched::Unstarted)?;",
        "letmutcommand=system_tool(\"\").map_err(Unlaunched::Unstarted)?;",
        "command.args(words);",
        "launched(ran(\"\",command,false,(&mutclock_us,limit_us),))",
    );
    assert_eq!(body("\n    fn run("), run);
    assert_eq!(literals("\n    fn run("), ["systemd-run", "systemd-run"]);
    let shows = concat!(
        "fnshows(&mutself,unit:&str,state:&Path,ordinal:u64,launch:Option<&Launch>,)->Result<bool,String>{",
        "matchself.ran(\"\",&show_words(unit),(true,u64::MAX))?{",
        "(status,text)ifstatus.success()=>Ok(own_unit(&text,state,ordinal,launch)),",
        "(status,_)=>Err(format!(\"\")),}",
    );
    assert_eq!(body("\n    fn shows("), shows);
    let shown = ["systemctl", "systemctl show {unit}: {status}"];
    assert_eq!(literals("\n    fn shows("), shown);
    let unmade = Systemd::new(u64::MAX).run(&[]);
    assert!(
        matches!(&unmade, Err(Unlaunched::Unstarted(why)) if why == "the clock"),
        "a limit past the clock's range launches nothing: {unmade:?}"
    );
    let wrapping = (1_u64 << 58) + 160;
    assert_eq!(wrapping.wrapping_mul(1_000_000), 160_000_000);
    let unread = super::units::Runner::deadline(&Systemd::new(wrapping));
    assert_eq!(unread, Err("the clock".to_owned()), "a product that wraps");
    let summed = u64::MAX / 1_000_000;
    let window = summed.checked_mul(1_000_000).unwrap();
    let now = super::measure::clock_us().unwrap();
    assert!(
        now.checked_add(window).is_none(),
        "the row needs a clock past {}: {now}",
        u64::MAX - window
    );
    let unread = super::units::Runner::deadline(&Systemd::new(summed));
    assert_eq!(unread, Err("the clock".to_owned()), "a sum that wraps");
}

#[test]
fn a_refused_open_reads_1_and_a_clean_later_start_behind_it_reads_0() {
    let scratch = Scratch::new();
    let (dir, base) = (scratch.path(), base(scratch.path()));
    publish(
        &scratch.anchored(),
        "start",
        1,
        &start_record(&base, 1, "boot", (5, None, None), true),
    );
    publish(
        &scratch.anchored(),
        "open",
        1,
        &open_record(&base, 1, &record(Opened::Refused)),
    );
    publish(
        &scratch.anchored(),
        "end",
        1,
        &end_record(&base, 1, Ended::Failed),
    );
    assert_eq!(stop_exit(dir, &base, false), Ok(1), "a refused open");
    publish(
        &scratch.anchored(),
        "start",
        2,
        &start_record(&base, 2, "boot", (9, None, None), true),
    );
    publish(
        &scratch.anchored(),
        "open",
        2,
        &open_record(&base, 2, &record(Opened::Cold)),
    );
    publish(
        &scratch.anchored(),
        "end",
        2,
        &end_record(&base, 2, Ended::Clean),
    );
    assert_eq!(stop_exit(dir, &base, false), Ok(0), "a clean later start");
    assert_eq!(stop_exit(dir, &base, true), Ok(0));
}

#[test]
fn the_last_starts_clean_end_decides_ahead_of_an_older_open_record() {
    let scratch = Scratch::new();
    let (dir, base) = (scratch.path(), base(scratch.path()));
    let other = super::inputs::Base {
        run: "other-run".to_owned(),
        ..base.clone()
    };
    publish(
        &scratch.anchored(),
        "start",
        1,
        &start_record(&base, 1, "boot", (5, None, None), true),
    );
    publish(
        &scratch.anchored(),
        "open",
        1,
        &open_record(&other, 1, &record(Opened::Cold)),
    );
    assert!(
        stop_exit(dir, &base, false).is_err(),
        "an open record of another run"
    );
    assert_eq!(stop_exit(dir, &base, true), Ok(1), "a unit ended now");
    publish(
        &scratch.anchored(),
        "start",
        2,
        &start_record(&base, 2, "boot", (9, None, None), true),
    );
    publish(
        &scratch.anchored(),
        "end",
        2,
        &end_record(&base, 2, Ended::Clean),
    );
    assert!(
        stop_exit(dir, &base, false).is_err(),
        "a clean end with no open"
    );
    publish(
        &scratch.anchored(),
        "open",
        2,
        &open_record(&base, 2, &record(Opened::Cold)),
    );
    assert_eq!(stop_exit(dir, &base, false), Ok(0));
}

#[test]
fn stop_credits_a_clean_end_only_behind_the_cycles_own_start_and_open() {
    let scratch = Scratch::new();
    let (dir, base) = (scratch.path(), base(scratch.path()));
    let other = super::inputs::Base {
        run: "other-run".to_owned(),
        ..base.clone()
    };
    publish(
        &scratch.anchored(),
        "start",
        1,
        &start_record(&other, 1, "boot", (5, None, None), true),
    );
    publish(
        &scratch.anchored(),
        "open",
        1,
        &open_record(&base, 1, &record(Opened::Cold)),
    );
    publish(
        &scratch.anchored(),
        "end",
        1,
        &end_record(&base, 1, Ended::Clean),
    );
    let foreign = stop_exit(dir, &base, false).unwrap_err();
    assert!(foreign.contains("another"), "{foreign}");
    publish(
        &scratch.anchored(),
        "start",
        1,
        &start_record(&base, 1, "boot", (5, None, None), true),
    );
    assert_eq!(stop_exit(dir, &base, false), Ok(0));
    publish(
        &scratch.anchored(),
        "end",
        1,
        &end_record(&other, 1, Ended::Clean),
    );
    let foreign = stop_exit(dir, &base, false).unwrap_err();
    assert!(
        foreign.contains("end"),
        "a clean end of another run: {foreign}"
    );
    publish(
        &scratch.anchored(),
        "end",
        1,
        &end_record(&base, 1, Ended::Clean),
    );
    for kind in ["open", "end"] {
        let line = match kind {
            "open" => open_record(&base, 2, &record(Opened::Cold)),
            _ => end_record(&base, 2, Ended::Clean),
        };
        publish(&scratch.anchored(), kind, 2, &line);
        let orphan = stop_exit(dir, &base, false).unwrap_err();
        assert!(
            orphan.contains(&format!("cell-{kind}.2 stands above")),
            "{orphan}"
        );
        assert_eq!(none_above(dir, 1), Err(orphan));
        assert_eq!(none_above(dir, 2), Ok(()));
        std::fs::remove_file(dir.join(record_name(kind, 2))).unwrap();
    }
    assert_eq!(none_above(dir, 1), Ok(()));
}

#[test]
fn stop_reads_the_open_records_that_stand_and_refuses_a_name_the_other_commands_refuse() {
    let scratch = Scratch::new();
    let (dir, base) = (scratch.path(), base(scratch.path()));
    let last = u64::MAX;
    publish(
        &scratch.anchored(),
        "start",
        last,
        &start_record(&base, last, "boot", (5, None, None), true),
    );
    assert_eq!(stop_exit(dir, &base, false), Ok(0));
    for name in [
        "cell-open.03",
        "cell-open.0",
        "cell-tenure.03",
        "cell-tenure.0",
    ] {
        std::fs::write(dir.join(name), "no record\n").unwrap();
        let refused = stop_exit(dir, &base, false).unwrap_err();
        assert!(refused.contains("InvalidData"), "{name}: {refused}");
        std::fs::remove_file(dir.join(name)).unwrap();
    }
    for name in ["cell-open.2", "cell-tenure.1"] {
        std::fs::create_dir(dir.join(name)).unwrap();
        let refused = stop_exit(dir, &base, false).unwrap_err();
        assert!(
            refused.contains("InvalidData"),
            "a directory {name}: {refused}"
        );
        std::fs::remove_dir(dir.join(name)).unwrap();
    }
    publish(
        &scratch.anchored(),
        "open",
        3,
        &open_record(&base, 3, &record(Opened::Cold)),
    );
    assert_eq!(stop_exit(dir, &base, false), Ok(1));
}

#[test]
fn the_pinned_record_lines_read_back() {
    let scratch = Scratch::new();
    let (dir, base) = (scratch.path(), base(scratch.path()));
    let start = "{\"boot_id\":\"boot\",\"boottime_us\":null,\"cycle\":4,\"form\":1,\"host_time\":true,\"monotonic_us\":5,\"ordinal\":1,\"run\":\"made-run-1\",\"wall_us\":null}\n";
    let open = "{\"authority\":\"fixture\",\"coverage\":\"harness\",\"cycle\":4,\"fallback\":null,\"form\":1,\"format_version\":32772,\"generation\":3,\"open\":\"cold\",\"ordinal\":1,\"owner_file\":false,\"reason_code\":\"Open\",\"run\":\"made-run-1\",\"session\":12884901890}\n";
    let end = "{\"cycle\":4,\"form\":1,\"ordinal\":1,\"run\":\"made-run-1\",\"status\":1}\n";
    assert_eq!(start_record(&base, 1, "boot", (5, None, None), true), start);
    assert_eq!(open_record(&base, 1, &record(Opened::Cold)), open);
    assert_eq!(end_record(&base, 1, Ended::Failed), end);
    for (kind, line) in [("start", start), ("open", open), ("end", end)] {
        assert_eq!(record_name(kind, 1), format!("cell-{kind}.1"));
        std::fs::write(dir.join(record_name(kind, 1)), line).unwrap();
    }
    assert_eq!(started(dir, 1, &base).unwrap().monotonic_us, 5);
    assert_eq!(
        opening(dir, 1, &base).unwrap().unwrap().0.open,
        Opened::Cold
    );
    assert_eq!(end_status(dir, 1, &base), Ok(Some(1)));
    assert_eq!(stop_exit(dir, &base, false), Ok(1));
    let pending = "{\"cycle\":4,\"form\":1,\"ordinal\":1,\"pending\":true,\"run\":\"made-run-1\",\"status\":0}\n";
    assert_eq!(pending_end_record(&base, 1), pending);
    std::fs::write(dir.join(record_name("end", 1)), pending).unwrap();
    assert_eq!(
        end_status(dir, 1, &base),
        Ok(Some(1)),
        "the pending clean text"
    );
    for (from, to) in [
        ("\"run\":\"made-run-1\"", "\"run\":\"made-run-2\""),
        ("\"cycle\":4", "\"cycle\":5"),
        ("\"ordinal\":1", "\"ordinal\":2"),
    ] {
        let foreign = pending.replace(from, to);
        assert_ne!(foreign, pending, "{to}");
        std::fs::write(dir.join(record_name("end", 1)), foreign).unwrap();
        assert!(end_status(dir, 1, &base).is_err(), "a pending text of {to}");
    }
    let unmarked = pending.replace("\"pending\":true", "\"pending\":false");
    std::fs::write(dir.join(record_name("end", 1)), unmarked).unwrap();
    assert!(
        end_status(dir, 1, &base).is_err(),
        "a pending mark of false"
    );
    std::fs::write(dir.join(record_name("end", 1)), pending).unwrap();
    assert_eq!(
        stop_exit(dir, &base, false),
        Ok(1),
        "the pending clean text"
    );
    let digest = "0".repeat(64);
    let ready = format!(
        "{{\"cycle\":4,\"form\":1,\"ordinal\":1,\"pending\":true,\"run\":\"made-run-1\",\"workload_sha256\":\"{digest}\"}}\n"
    );
    assert_eq!(pending_ready_record(&base, 1, &digest), ready);
    std::fs::write(dir.join(record_name("ready", 1)), &ready).unwrap();
    assert_eq!(
        ready_digest(dir, 1, &base),
        Ok(None),
        "the pending ready text"
    );
    let confirmed = ready.replace("\"pending\":true,", "");
    assert_eq!(ready_record(&base, 1, &digest), confirmed);
    std::fs::write(dir.join(record_name("ready", 1)), confirmed).unwrap();
    assert_eq!(ready_digest(dir, 1, &base), Ok(Some(digest)));
}

#[test]
fn a_warm_open_record_prints_its_peak_and_reads_back() {
    let scratch = Scratch::new();
    let (dir, base) = (scratch.path(), base(scratch.path()));
    let warm = record(Opened::Warm);
    let line = open_row(&base, 1, warm.row(Some(8)));
    assert!(line.contains(",\"warm_reads_peak\":8}"), "{line}");
    std::fs::write(dir.join(record_name("open", 1)), &line).unwrap();
    let read = opening(dir, 1, &base).unwrap().unwrap();
    assert_eq!((read.0.open, read.1), (Opened::Warm, line.clone()));
    let bare = open_row(&base, 1, warm.row(None));
    assert_eq!(bare, line.replace(",\"warm_reads_peak\":8}", "}"));
    assert_eq!(bare, open_record(&base, 1, &warm));
    std::fs::write(dir.join(record_name("open", 1)), &bare).unwrap();
    let read = opening(dir, 1, &base).unwrap().unwrap();
    assert_eq!((read.0.open, read.1), (Opened::Warm, bare));
    let null = line.replace(",\"warm_reads_peak\":8}", ",\"warm_reads_peak\":null}");
    assert_ne!(null, line);
    std::fs::write(dir.join(record_name("open", 1)), &null).unwrap();
    assert!(opening(dir, 1, &base).is_err(), "{null}");
    for unwarmed in [Opened::Cold, Opened::Refused] {
        let cold = record(unwarmed);
        let line = open_row(&base, 1, cold.row(Some(8)));
        assert!(line.contains(",\"warm_reads_peak\":null}"), "{line}");
        assert_eq!(line, open_row(&base, 1, cold.row(None)));
        let bare = line.replace(",\"warm_reads_peak\":null}", "}");
        assert_eq!(bare, open_record(&base, 1, &cold));
    }
}

/// A start's wait admits the ready record and the open record of its own launch alone. A ready record of another launch, or one of no launch, ends the wait with an error that names the ready record, and so does an open record of another launch or of none beside a ready record of the launch. A reader of no launch reads the records of every launch.
#[test]
fn a_start_s_wait_admits_the_ready_and_open_records_of_its_own_launch_alone() {
    use super::inputs::{Base, Launch};
    let launched = |id: &str, base: &Base| Base {
        launch: Some(Launch {
            id: id.repeat(32),
            state: (1, 2),
        }),
        ..base.clone()
    };
    let ready = "cell-ready.1 is no ready record of this launch";
    let open = "cell-open.1 is no open record of this launch";
    for (ready_of, open_of, refused) in [
        (Some("a"), Some("a"), None),
        (Some("b"), Some("a"), Some(ready)),
        (None, Some("a"), Some(ready)),
        (Some("a"), Some("b"), Some(open)),
        (Some("a"), None, Some(open)),
    ] {
        let scratch = Scratch::new();
        let (dir, plain) = (scratch.path(), base(scratch.path()));
        let own = launched("a", &plain);
        let of = |id: Option<&str>| id.map_or(plain.clone(), |id| launched(id, &plain));
        let opened = open_record(&of(open_of), 1, &record(Opened::Cold));
        publish(&scratch.anchored(), "open", 1, &opened);
        publish(
            &scratch.anchored(),
            "ready",
            1,
            &ready_record(&of(ready_of), 1, SNAPSHOT),
        );
        let stated = |id: Option<&str>| id.map(|id| format!("\"launch\":\"{}\"", id.repeat(32)));
        let holds = |line: &str, id: Option<&str>| match stated(id) {
            Some(member) => line.contains(&member),
            None => !line.contains("\"launch\""),
        };
        assert!(holds(&opened, open_of), "{opened}");
        let at = (dir, &own, 1);
        let waited = awaited(at, SNAPSHOT, &mut Fake::default(), (&mut clock(), u64::MAX));
        match refused {
            None => {
                let (found, line) = waited.unwrap().expect("the open record of the launch");
                assert_eq!((found.open, line), (Opened::Cold, opened.clone()));
            }
            Some(why) => assert_eq!(waited, Err(why.to_owned()), "{ready_of:?} {open_of:?}"),
        }
        let digest = ready_digest(dir, 1, &plain);
        assert_eq!(digest, Ok(Some(SNAPSHOT.to_owned())), "{ready_of:?}");
        let read = opening(dir, 1, &plain).map(|read| read.map(|(_, line)| line));
        assert_eq!(read, Ok(Some(opened)), "{open_of:?}");
    }
}

#[test]
fn the_waits_on_a_unit_end_with_the_record_the_units_end_or_the_limit() {
    let scratch = Scratch::new();
    let (dir, base) = (scratch.path(), base(scratch.path()));
    let unit = unit_name(&base, 1);
    assert_eq!(unit, "made-run-1-4-1");
    let mut units = Fake::default();
    let waited = awaited(
        (dir, &base, 1),
        SNAPSHOT,
        &mut units,
        (&mut clock(), u64::MAX),
    );
    assert_eq!(waited, Ok(None));
    units.live = vec![unit.clone()];
    let waited = awaited((dir, &base, 1), SNAPSHOT, &mut units, (&mut clock(), 3));
    assert!(waited.unwrap_err().contains("limit"));
    publish(
        &scratch.anchored(),
        "open",
        1,
        &open_record(&base, 1, &record(Opened::Warm)),
    );
    let waited = awaited((dir, &base, 1), SNAPSHOT, &mut units, (&mut clock(), 3));
    assert!(
        waited.unwrap_err().contains("limit"),
        "a warm open record with no ready record"
    );
    let ended_unit = &mut Fake::default();
    let waited = awaited(
        (dir, &base, 1),
        SNAPSHOT,
        ended_unit,
        (
            &mut || panic!("clock read before refusing the missing ready record"),
            9,
        ),
    );
    let unready = waited.unwrap_err();
    assert!(unready.contains("left no ready record"), "{unready}");
    let (mut foreign, mut other_run) = (base.clone(), base.clone());
    foreign.cycle += 1;
    other_run.run = "made-run-2".to_owned();
    let digest = SNAPSHOT.to_owned();
    for (text, what) in [
        ("1\n".to_owned(), "other text"),
        (ready_record(&foreign, 1, &digest), "another cycle's record"),
        (ready_record(&base, 2, &digest), "another ordinal's record"),
        (
            ready_record(&base, 1, &"AB".repeat(32)),
            "an uppercase digest",
        ),
        (ready_record(&base, 1, &digest[..62]), "a short digest"),
        (
            pending_ready_record(&foreign, 1, &digest),
            "another cycle's pending record",
        ),
        (
            pending_ready_record(&base, 2, &digest),
            "another ordinal's pending record",
        ),
        (
            pending_ready_record(&other_run, 1, &digest),
            "another run's pending record",
        ),
        (
            pending_ready_record(&base, 1, &"AB".repeat(32)),
            "a pending record of an uppercase digest",
        ),
        (
            ready_record(&base, 1, &digest).replace("\"run\"", "\"pending\":false,\"run\""),
            "a pending mark of false",
        ),
    ] {
        publish(&scratch.anchored(), "ready", 1, &text);
        for units in [&mut units, &mut *ended_unit] {
            let refused = awaited((dir, &base, 1), SNAPSHOT, units, (&mut clock(), 9)).unwrap_err();
            assert!(refused.contains("cell-ready.1"), "{what}: {refused}");
        }
    }
    let ready = dir.join(record_name("ready", 1));
    std::fs::remove_file(&ready).unwrap();
    std::fs::create_dir(&ready).unwrap();
    let mut unread =
        || -> Option<u64> { panic!("a clock read behind a ready record that cannot be read") };
    let refused = awaited((dir, &base, 1), SNAPSHOT, &mut Unasked, (&mut unread, 9)).unwrap_err();
    assert!(refused.contains("cell-ready.1"), "a directory: {refused}");
    std::fs::remove_dir(&ready).unwrap();
    publish(
        &scratch.anchored(),
        "ready",
        1,
        &ready_record(&base, 1, &digest),
    );
    for units in [&mut units, ended_unit] {
        let waited = awaited((dir, &base, 1), SNAPSHOT, units, (&mut clock(), u64::MAX));
        assert_eq!(waited.unwrap().unwrap().0.open, Opened::Warm);
    }

    assert_eq!(
        ended(&base, STATE, &mut units, (&mut clock(), u64::MAX)),
        Ok(true)
    );
    assert_eq!(units.stopped, std::slice::from_ref(&unit));
    assert_eq!(
        ended(&base, STATE, &mut units, (&mut clock(), u64::MAX)),
        Ok(false)
    );
    assert_eq!(units.stopped.len(), 1);
    (units.live, units.stuck) = (vec![unit], true);
    assert!(ended(&base, STATE, &mut units, (&mut clock(), 3)).is_err());
}

#[test]
fn a_clock_that_cannot_be_read_ends_the_wait_as_past_its_deadline() {
    let scratch = Scratch::new();
    let (dir, base) = (scratch.path(), base(scratch.path()));
    let late = Err("the open record did not stand inside the limit".to_owned());
    let live = || Fake {
        live: vec![unit_name(&base, 1)],
        ..Fake::default()
    };
    let wait = |units: &mut dyn Units, limit: u64| {
        let mut reads = 0;
        let mut unread = || {
            reads += 1;
            (reads > 1).then_some(u64::MAX)
        };
        let waited = awaited((dir, &base, 1), SNAPSHOT, units, (&mut unread, limit));
        (waited, reads)
    };
    let mut once = ListedOnce(live());
    assert_eq!(wait(&mut once, 9), (late.clone(), 1), "a live unit");
    let refused = open_record(&base, 1, &record(Opened::Refused));
    publish(&scratch.anchored(), "open", 1, &refused);
    let ended = wait(&mut Fake::default(), u64::MAX);
    assert_eq!(ended, (late.clone(), 1), "a refused open at the unit's end");
    publish(
        &scratch.anchored(),
        "open",
        1,
        &open_record(&base, 1, &record(Opened::Warm)),
    );
    publish(
        &scratch.anchored(),
        "ready",
        1,
        &ready_record(&base, 1, SNAPSHOT),
    );
    for mut units in [live(), Fake::default()] {
        let waited = wait(&mut units, u64::MAX);
        assert_eq!(waited, (late.clone(), 1), "a confirmed record");
    }
    let waited = awaited((dir, &base, 1), SNAPSHOT, &mut live(), (&mut clock(), 9));
    assert_eq!(waited.unwrap().unwrap().0.open, Opened::Warm);
}

/// `ListedOnce` catches listing retries after an unreadable clock by panicking on a second `active` call.
struct ListedOnce(Fake);

impl Units for ListedOnce {
    fn active(&mut self, prefix: &str, limit_us: u64) -> Result<Vec<Live>, String> {
        assert_eq!(self.0.listings, 0, "a second listing of the cycle's units");
        self.0.active(prefix, limit_us)
    }

    fn stop(&mut self, unit: &str, limit_us: u64) -> Result<Stopped, String> {
        self.0.stop(unit, limit_us)
    }

    fn launched_over(
        &mut self,
        unit: &str,
        state: (u64, u64),
        limit_us: u64,
    ) -> Result<(), String> {
        self.0.launched_over(unit, state, limit_us)
    }
}

/// `awaited_by` returns the deadline error when the post-sleep clock reading equals `limit`, and caps each pause
/// at the smaller of `POLL` and the remaining time.
#[test]
fn the_start_wait_reads_nothing_behind_a_sleep_that_reaches_its_limit() {
    let late = Err("the open record did not stand inside the limit".to_owned());
    let poll_us = u64::try_from(super::units::POLL.as_micros()).unwrap();
    let (nine, poll) = (Duration::from_micros(9), super::units::POLL);
    for (readings, limit, pauses, what) in [
        (
            vec![Some(0), Some(9)],
            9,
            vec![nine],
            "at the limit behind the sleep",
        ),
        (
            vec![Some(0), None],
            9,
            vec![nine],
            "unreadable behind the sleep",
        ),
        (vec![Some(9)], 9, vec![], "a wait that enters at its limit"),
        (
            vec![Some(10)],
            9,
            vec![],
            "a wait that enters past its limit",
        ),
        (
            vec![Some(0), Some(10)],
            9,
            vec![nine],
            "past the limit behind the sleep",
        ),
        (
            vec![Some(0), Some(u64::MAX)],
            9,
            vec![nine],
            "the clock's last reading behind the sleep",
        ),
        (
            vec![Some(4), Some(9)],
            9,
            vec![Duration::from_micros(5)],
            "a first reading above zero, at the limit behind the sleep",
        ),
        (
            vec![Some(0), Some(2 * poll_us)],
            2 * poll_us,
            vec![poll],
            "more than a poll left, at the limit behind the sleep",
        ),
    ] {
        let scratch = Scratch::new();
        let (dir, base) = (scratch.path(), base(scratch.path()));
        let mut units = Fake {
            live: vec![unit_name(&base, 1)],
            ..Fake::default()
        };
        let taken = Cell::new(0);
        let mut scripted = || {
            let index = taken.get();
            taken.set(index + 1);
            if index == 0 {
                std::fs::create_dir(dir.join(record_name("ready", 1))).unwrap();
            }
            readings.get(index).copied().flatten()
        };
        let mut asked = Vec::new();
        let mut pause = |pause: Duration| {
            assert_eq!(
                taken.get(),
                1,
                "{what}: the second clock read follows the pause"
            );
            asked.push(pause);
        };
        let at = (dir, &base, 1);
        let waited = awaited_by(at, SNAPSHOT, &mut units, (&mut scripted, limit), &mut pause);
        assert_eq!((waited, units.listings), (late.clone(), 1), "{what}");
        assert_eq!(taken.get(), readings.len(), "{what}");
        assert_eq!(asked, pauses, "{what}");
    }
    let scratch = Scratch::new();
    let (dir, base) = (scratch.path(), base(scratch.path()));
    let mut units = Fake {
        live: vec![unit_name(&base, 1)],
        ..Fake::default()
    };
    let (limit, mut taken) = (20_000, 0);
    let mut scripted = || {
        taken += 1;
        Some(if taken == 1 { 0 } else { limit })
    };
    let began = Instant::now();
    let waited = awaited(
        (dir, &base, 1),
        SNAPSHOT,
        &mut units,
        (&mut scripted, limit),
    );
    let slept = began.elapsed();
    assert_eq!((waited, units.listings), (late, 1), "the wait's own pause");
    assert!(slept >= Duration::from_micros(limit), "slept {slept:?}");
}

#[test]
fn awaited_keeps_a_refusal_published_as_the_unit_ended() {
    let scratch = Scratch::new();
    let (dir, base) = (scratch.path(), base(scratch.path()));
    let line = open_record(&base, 1, &record(Opened::Refused));
    let mut units = Fake {
        live: vec![unit_name(&base, 1)],
        published: Some((scratch.anchored(), vec![("open", line.clone())])),
        ..Fake::default()
    };
    let waited = awaited(
        (dir, &base, 1),
        SNAPSHOT,
        &mut units,
        (&mut clock(), u64::MAX),
    );
    let (opening, read) = waited.unwrap().unwrap();
    assert_eq!((opening.open, read), (Opened::Refused, line));
}

#[test]
fn awaited_ends_on_a_confirmed_ready_record_of_another_digest_than_start_s_snapshot() {
    let scratch = Scratch::new();
    let (dir, base) = (scratch.path(), base(scratch.path()));
    let live = || Fake {
        live: vec![unit_name(&base, 1)],
        ..Fake::default()
    };
    let wait = |units: &mut Fake| awaited((dir, &base, 1), SNAPSHOT, units, (&mut clock(), 3));
    let other = "cd".repeat(32);
    publish(
        &scratch.anchored(),
        "ready",
        1,
        &ready_record(&base, 1, &other),
    );
    let loaded = "KESTRIKE_CELL_WORKLOAD: the owner of start 1 loaded another workload";
    assert!(
        !dir.join(record_name("open", 1)).try_exists().unwrap(),
        "the mismatch rows publish their own open records"
    );
    for open in [Opened::Warm, Opened::Cold, Opened::Refused] {
        publish(
            &scratch.anchored(),
            "open",
            1,
            &open_record(&base, 1, &record(open)),
        );
        for (mut units, unit) in [(live(), "a live unit"), (Fake::default(), "an ended unit")] {
            let waited = wait(&mut units);
            assert_eq!(waited, Err(loaded.to_owned()), "{open:?}: {unit}");
            assert!(units.stopped.is_empty(), "{unit}: the wait stops no unit");
        }
        let mut unread = || -> Option<u64> {
            panic!("a clock read behind a confirmed record of another digest")
        };
        let waited = awaited((dir, &base, 1), SNAPSHOT, &mut Unasked, (&mut unread, 9));
        assert_eq!(
            waited,
            Err(loaded.to_owned()),
            "{open:?}: no census and no clock"
        );
    }
    let warm = open_record(&base, 1, &record(Opened::Warm));
    publish(&scratch.anchored(), "open", 1, &warm);
    publish(
        &scratch.anchored(),
        "ready",
        1,
        &ready_record(&base, 1, SNAPSHOT),
    );
    for (mut units, unit) in [(live(), "a live unit"), (Fake::default(), "an ended unit")] {
        let waited = wait(&mut units);
        assert_eq!(
            waited,
            Ok(Some((
                super::rules::Opening::parse(&warm).unwrap(),
                warm.clone()
            ))),
            "{unit}"
        );
    }
}

#[test]
fn a_pending_ready_record_of_start_s_digest_or_another_leaves_the_wait_going() {
    let scratch = Scratch::new();
    let (dir, base) = (scratch.path(), base(scratch.path()));
    publish(
        &scratch.anchored(),
        "open",
        1,
        &open_record(&base, 1, &record(Opened::Warm)),
    );
    let late = Err("the open record did not stand inside the limit".to_owned());
    for digest in [SNAPSHOT.to_owned(), "cd".repeat(32)] {
        publish(
            &scratch.anchored(),
            "ready",
            1,
            &pending_ready_record(&base, 1, &digest),
        );
        let mut units = Fake {
            live: vec![unit_name(&base, 1)],
            ..Fake::default()
        };
        let waited = awaited((dir, &base, 1), SNAPSHOT, &mut units, (&mut clock(), 3));
        assert_eq!(
            waited, late,
            "a live unit over a pending record of {digest}"
        );
        let ended = &mut Fake::default();
        let waited = awaited(
            (dir, &base, 1),
            SNAPSHOT,
            ended,
            (
                &mut || panic!("clock read before refusing the pending ready record"),
                9,
            ),
        );
        let unready = waited.unwrap_err();
        assert!(
            unready.contains("left no ready record"),
            "{digest}: {unready}"
        );
    }
}

#[test]
fn awaited_reads_the_ready_record_again_when_the_unit_ends() {
    let loaded =
        Err("KESTRIKE_CELL_WORKLOAD: the owner of start 1 loaded another workload".to_owned());
    let malformed = Err("cell-ready.1 is no record".to_owned());
    let other = "cd".repeat(32);
    let unready =
        Err("the owner of start 1 ended and left no ready record behind its open".to_owned());
    let confirmed = |digest| Some((digest, true));
    let pending = Some((other.as_str(), false));
    let other = confirmed(other.as_str());
    for (open, digest, expected) in [
        (None, confirmed(SNAPSHOT), Ok(None)),
        (None, other, loaded.clone()),
        (Some(Opened::Warm), other, loaded.clone()),
        (Some(Opened::Cold), other, loaded.clone()),
        (Some(Opened::Refused), other, loaded),
        (None, None, malformed.clone()),
        (Some(Opened::Warm), None, malformed),
        (None, pending, Ok(None)),
        (Some(Opened::Warm), pending, unready.clone()),
        (Some(Opened::Cold), pending, unready),
        (Some(Opened::Refused), pending, Ok(Some(Opened::Refused))),
    ] {
        let scratch = Scratch::new();
        let (dir, base) = (scratch.path(), base(scratch.path()));
        publish(
            &scratch.anchored(),
            "ready",
            1,
            &pending_ready_record(&base, 1, SNAPSHOT),
        );
        let ready = match digest {
            Some((digest, true)) => ready_record(&base, 1, digest),
            Some((digest, false)) => pending_ready_record(&base, 1, digest),
            None => "{\n".to_owned(),
        };
        let mut records = vec![("ready", ready)];
        let line = open.map(|open| open_record(&base, 1, &record(open)));
        if let Some(line) = &line {
            records.push(("open", line.clone()));
        }
        let mut units = ListedOnce(Fake {
            live: vec![unit_name(&base, 1)],
            published: Some((scratch.anchored(), records)),
            ..Fake::default()
        });
        let (time, expected_reads) = if expected.is_ok() { (8, 1) } else { (9, 0) };
        let mut reads = 0;
        let mut clock = || {
            reads += 1;
            Some(time)
        };
        let waited = awaited_by(
            (dir, &base, 1),
            SNAPSHOT,
            &mut units,
            (&mut clock, 9),
            &mut |_| panic!("a pause after the unit ended"),
        );
        let row = format!("{open:?} beside a ready record of digest and confirmation {digest:?}");
        if let Ok(Some((opening, read))) = &waited {
            let published = line.as_ref().expect("an open record the census published");
            assert_eq!(read, published, "{row}: the published line");
            let parsed = super::rules::Opening::parse(published).unwrap();
            assert_eq!(opening, &parsed, "{row}: the published record");
        }
        let waited = waited.map(|found| found.map(|(opening, _)| opening.open));
        assert_eq!(waited, expected, "{row}");
        assert_eq!(reads, expected_reads, "{row}: clock reads");
        assert_eq!(units.0.listings, 1, "{row}");
        assert!(units.0.stopped.is_empty(), "{row}: the wait stops no unit");
    }
}

#[test]
fn awaited_checks_the_clock_after_an_ended_unit_confirms_start_s_digest() {
    let late = Err("the open record did not stand inside the limit".to_owned());
    for open in [Opened::Warm, Opened::Cold, Opened::Refused] {
        for reading in [Some(8), Some(9), Some(10), Some(u64::MAX), None] {
            let scratch = Scratch::new();
            let (dir, base) = (scratch.path(), base(scratch.path()));
            publish(
                &scratch.anchored(),
                "ready",
                1,
                &pending_ready_record(&base, 1, SNAPSHOT),
            );
            let line = open_record(&base, 1, &record(open));
            let confirmed = ready_record(&base, 1, SNAPSHOT);
            let records = vec![("open", line.clone()), ("ready", confirmed)];
            let recorded = Rc::new(RefCell::new(Vec::new()));
            let mut units = ListedOnce(Fake {
                live: vec![unit_name(&base, 1)],
                published: Some((scratch.anchored(), records)),
                recorded: Rc::clone(&recorded),
                ..Fake::default()
            });
            let mut reads = 0;
            let mut clock = || {
                reads += 1;
                assert_eq!(
                    *recorded.borrow(),
                    ["open", "ready"],
                    "{open:?}: the census publishes both records before the clock read"
                );
                publish(&scratch.anchored(), "ready", 1, "{\n");
                publish(&scratch.anchored(), "open", 1, "{\n");
                reading
            };
            let waited = awaited_by(
                (dir, &base, 1),
                SNAPSHOT,
                &mut units,
                (&mut clock, 9),
                &mut |_| panic!("a pause after the unit ended"),
            );
            let row = format!("{open:?} at clock reading {reading:?}");
            assert_eq!(units.0.listings, 1, "{row}");
            assert_eq!(reads, 1, "{row}: the clock was read once");
            if reading == Some(8) {
                let (opening, read) = waited.unwrap().unwrap();
                assert_eq!(
                    (opening.open, read),
                    (open, line),
                    "{row}: the open record as it stood ahead of the clock's read"
                );
            } else {
                assert_eq!(waited, late, "{row}");
            }
            let torn = state::read(dir, &record_name("open", 1)).unwrap();
            assert_eq!(
                torn.as_deref(),
                Some("{\n"),
                "{row}: the clock's read replaced the open record"
            );
            assert!(units.0.stopped.is_empty(), "{row}: the wait stops no unit");
        }
    }
}

#[test]
fn a_unit_gone_at_the_stop_request_is_no_unit_ended_now() {
    let scratch = Scratch::new();
    let (dir, base) = (scratch.path(), base(scratch.path()));
    publish(
        &scratch.anchored(),
        "start",
        1,
        &start_record(&base, 1, "boot", (5, None, None), true),
    );
    for (absent, exit) in [(true, 0), (false, 1)] {
        let mut units = Fake {
            live: vec![unit_name(&base, 1)],
            absent,
            ..Fake::default()
        };
        let ended_now = ended(&base, STATE, &mut units, (&mut clock(), u64::MAX)).unwrap();
        assert_eq!(ended_now, !absent);
        assert_eq!(
            stop_exit(dir, &base, ended_now),
            Ok(exit),
            "absent {absent}"
        );
    }
    let mut units = Fake {
        live: vec![unit_name(&base, 1), unit_name(&base, 2)],
        refused: Some(unit_name(&base, 1)),
        ..Fake::default()
    };
    let refused = ended(&base, STATE, &mut units, (&mut clock(), u64::MAX));
    assert!(refused.unwrap_err().contains("made-run-1-4-1"));
    assert_eq!(units.stopped, [unit_name(&base, 1), unit_name(&base, 2)]);
}

#[test]
fn the_listing_and_the_units_words() {
    let listing = "\
made-run-1-4-1.service loaded active running one
made-run-1-4-2.service loaded deactivating stop-sigterm two
made-run-1-4-3.service loaded inactive dead three
made-run-1-4-4.service loaded failed failed four
made-run-1-4-5-1.service loaded active running another run
made-run-1-4-x.service loaded active running no ordinal
made-run-1-4-6.scope loaded active running no service
made-run-1-4-07.service loaded active running leading zero
made-run-1-4-0.service loaded active running zero
made-run-1-4-99999999999999999999.service loaded active running past u64
other-4-1.service loaded active running other
";
    let live = |unit: &str, state: Option<&str>| Live {
        unit: unit.to_owned(),
        state: state.map(str::to_owned),
        named: true,
    };
    assert_eq!(
        live_units(listing, "made-run-1-4-"),
        [
            live("made-run-1-4-1", Some("active")),
            live("made-run-1-4-2", Some("deactivating")),
        ]
    );
    let unknown = "made-run-1-4-1.service loaded maintenance dead one\n";
    let short = "made-run-1-4-2.service loaded\n";
    let read = live_units(&format!("{unknown}{short}"), "made-run-1-4-");
    assert_eq!(
        read,
        [
            live("made-run-1-4-1", Some("maintenance")),
            live("made-run-1-4-2", None),
        ]
    );
    assert_eq!(
        named(&read),
        "made-run-1-4-1 in state maintenance, made-run-1-4-2 with no state column"
    );
    assert_eq!(
        list_words("-dash-1-4-"),
        [
            "list-units",
            "--all",
            "--plain",
            "--no-legend",
            "--full",
            "--type=service",
            "--",
            "-dash-1-4-*",
        ]
    );
    let jobs = "\
392338 made-run-1-4-3.service start waiting
392339 made-run-1-4-07.service start waiting
392340 other-4-1.service start running
";
    assert_eq!(
        queued_units(jobs, "made-run-1-4-"),
        [live("made-run-1-4-3", Some("start waiting job"))]
    );
    assert_eq!(
        jobs_words("-dash-1-4-"),
        [
            "list-jobs",
            "--plain",
            "--no-legend",
            "--full",
            "--",
            "-dash-1-4-*"
        ]
    );
    assert_eq!(
        stop_words("-dash-1-4-1"),
        ["stop", "--", "-dash-1-4-1.service"]
    );
    let env = [("KESTRIKE_CELL_RUN".to_owned(), "made-run-1".to_owned())];
    let words = run_words("made-run-1-4-1", 60, &env, "/opt/kestrike-test");
    assert_eq!(
        words,
        [
            "--unit=made-run-1-4-1",
            "--collect",
            "--quiet",
            "--property=LimitMEMLOCK=infinity",
            "--property=TimeoutStopSec=30000ms",
            "--property=NotifyAccess=main",
            "--setenv=KESTRIKE_CELL_RUN=made-run-1",
            "/opt/kestrike-test",
            "--exact",
            OWNER_CASE,
            "--test-threads=1",
            "--ignored",
            "--nocapture",
        ]
    );
    let owner = format!("{}::{OWNER_CASE}", env!("CARGO_CRATE_NAME"));
    let case = super::commands::owner;
    assert_eq!(owner, std::any::type_name_of_val(&case));
}

#[test]
fn the_owners_drain_ends_inside_half_the_stop_timeout_which_ends_inside_the_limit() {
    for limit_s in [1, 2, 3, 4, 5, 7, 59, 60, 61, 3_600, 604_800] {
        let drain_ms = limit_s * super::exercise::DRAIN_US_PER_LIMIT_S / 1_000;
        let stop_ms = stop_timeout_ms(limit_s);
        assert!(drain_ms * 2 <= stop_ms, "limit {limit_s}");
        assert!(stop_ms < limit_s * 1_000, "limit {limit_s}");
    }
    assert_eq!(
        (
            60 * super::exercise::DRAIN_US_PER_LIMIT_S,
            stop_timeout_ms(60)
        ),
        (15_000_000, 30_000)
    );
}

#[test]
fn the_census_keeps_a_unit_whose_start_job_runs_between_its_two_readings() {
    let unit = "made-run-1-4-3";
    let before = (
        format!("7 {unit}.service start waiting\n"),
        format!("{unit}.service loaded inactive dead three\n"),
    );
    let after = (
        String::new(),
        format!("{unit}.service loaded active running three\n"),
    );
    let mut asked = Vec::new();
    let mut listed = |name: &str, words: &[String]| {
        let state = if asked.is_empty() { &before } else { &after };
        asked.push(name.to_owned());
        Ok(match words[0].as_str() {
            "list-jobs" => state.0.clone(),
            _ => state.1.clone(),
        })
    };
    let live = census("made-run-1-4-", &mut listed).unwrap();
    assert_eq!(live.len(), 1, "{live:?}");
    assert_eq!(live[0].unit, unit);
    assert_eq!(asked, ["systemctl list-jobs", "systemctl list-units"]);

    let mut listed = |_: &str, words: &[String]| {
        Ok(match words[0].as_str() {
            "list-jobs" => {
                format!("7 {unit}.service start waiting\n8 made-run-1-4-1.service stop running\n")
            }
            _ => "made-run-1-4-1.service loaded deactivating stop-sigterm one\n".to_owned(),
        })
    };
    let live = census("made-run-1-4-", &mut listed).unwrap();
    let units: Vec<&str> = live.iter().map(|live| live.unit.as_str()).collect();
    assert_eq!(units, ["made-run-1-4-1", unit]);
    let mut refused = |name: &str, _: &[String]| Err(format!("{name}: exit status: 1"));
    assert!(census("made-run-1-4-", &mut refused).is_err());
}

#[test]
fn a_malformed_row_of_the_cycle_keeps_its_unit_live() {
    let prefix = "made-run-1-4-";
    let listing = "\
made-run-1-4-1.service bogus inactive dead one
made-run-1-4-2.service loaded inactive
made-run-1-4-3.service inactive dead three
made-run-1-4-4.service loaded inactive running four
made-run-1-4-5.service loaded failed dead five
made-run-1-4-6.service not-found inactive dead six
made-run-1-4-7.service loaded failed failed seven
";
    let units: Vec<String> = (live_units(listing, prefix).into_iter())
        .map(|live| live.unit)
        .collect();
    let expected: Vec<String> = (1..=5).map(|n| format!("{prefix}{n}")).collect();
    assert_eq!(units, expected);
    let unparsed = "\
\u{25cf} made-run-1-4-8.service loaded inactive dead eight
made-run-1-4-9 loaded inactive dead
made-run-1-4-10.servic loaded inactive dead
loaded inactive dead
";
    let unparsed = live_units(unparsed, prefix);
    assert!(
        unparsed
            .iter()
            .all(|live| !live.named && live.state.is_none())
    );
    let units: Vec<String> = unparsed.into_iter().map(|live| live.unit).collect();
    let rows = [
        "\u{25cf} made-run-1-4-8.service loaded inactive dead eight",
        "made-run-1-4-9 loaded inactive dead",
        "made-run-1-4-10.servic loaded inactive dead",
        "loaded inactive dead",
    ];
    assert_eq!(units, rows, "a row that names no unit counts as live");
    let scratch = Scratch::new();
    let base = base(scratch.path());
    let mut units = Fake {
        live: vec!["made-run-1-4-1".to_owned()],
        unnamed: vec![rows[3].to_owned()],
        ..Fake::default()
    };
    let unnamed = ended(&base, STATE, &mut units, (&mut clock(), 20)).unwrap_err();
    assert!(unnamed.contains(rows[3]), "{unnamed}");
    assert_eq!(
        units.stopped,
        ["made-run-1-4-1"],
        "the row's text is no unit to stop"
    );
    let jobs = "made-run-1-4-3.service start waiting\n";
    let queued = queued_units(jobs, prefix);
    assert_eq!(queued.len(), 1, "{queued:?}");
    assert_eq!(queued[0].unit, "made-run-1-4-3");
    assert_eq!(queued[0].state.as_deref(), Some("start waiting job"));

    let bare = live_units("made-run-1-4-1\n", prefix);
    assert_eq!(bare.len(), 1, "{bare:?}");
    assert_eq!(
        (bare[0].unit.as_str(), bare[0].named),
        ("made-run-1-4-1", false)
    );
    let mut units = Fake {
        unnamed: vec!["made-run-1-4-1".to_owned()],
        ..Fake::default()
    };
    let unnamed = ended(&base, STATE, &mut units, (&mut clock(), 20)).unwrap_err();
    assert!(unnamed.contains("names no unit"), "{unnamed}");
    assert!(
        units.stopped.is_empty(),
        "a row of one word is no stop target"
    );
    let dir = scratch.path();
    let waited = awaited((dir, &base, 2), SNAPSHOT, &mut units, (&mut clock(), 3));
    assert!(waited.unwrap_err().contains("limit"), "an unknown census");
    let waited = awaited(
        (dir, &base, 2),
        SNAPSHOT,
        &mut Fake::default(),
        (&mut clock(), 3),
    );
    assert_eq!(waited, Ok(None), "a census with no row");

    let jobs = "392338 start waiting\n \n392340 other-4-1.service start running\nstart\n";
    let queued = queued_units(jobs, prefix);
    let texts: Vec<_> = (queued.iter())
        .map(|live| (live.unit.as_str(), live.named))
        .collect();
    assert_eq!(texts, [("392338 start waiting", false), ("start", false)]);
    let mut listed = |name: &str, _: &[String]| {
        Ok::<_, String>(match name {
            "systemctl list-jobs" => "392338 start waiting\n".to_owned(),
            _ => String::new(),
        })
    };
    let merged = census(prefix, &mut listed).unwrap();
    assert_eq!(
        merged,
        queued[..1],
        "a job row that names no unit stays in the census"
    );
}

pub(crate) struct Listed(pub(crate) Vec<Live>, pub(crate) Vec<String>);

impl Units for Listed {
    fn active(&mut self, _: &str, _: u64) -> Result<Vec<Live>, String> {
        Ok(self.0.clone())
    }

    fn stop(&mut self, unit: &str, _: u64) -> Result<Stopped, String> {
        self.1.push(unit.to_owned());
        Ok(Stopped::Ended)
    }

    fn launched_over(&mut self, _: &str, _: (u64, u64), _: u64) -> Result<(), String> {
        Ok(())
    }
}

/// `stop_exit` answers a clean claim from the open record it validated, and counts each ready record's open record
/// toward exit 1. The validated status determines the claim's result; `opened` keeps the ready loop's observation
/// across the later scan.
/// If a listed open record is removed before the last scan reads it, `stop_exit_by` returns an error that names the
/// record.
#[test]
fn stop_exit_answers_from_the_open_records_it_read() {
    let scratch = Scratch::new();
    let (dir, base) = (scratch.path(), base(scratch.path()));
    let start = start_record(&base, 1, "boot", (5, None, None), true);
    publish(&scratch.held_at(dir), "start", 1, &start);
    let open = open_record(&base, 1, &record(Opened::Cold));
    let (pending, clean) = (
        pending_end_record(&base, 1),
        end_record(&base, 1, Ended::Clean),
    );
    let ready = ready_record(&base, 1, &"ab".repeat(32));
    for (records, exit) in [
        (vec![("end", &pending)], 1),
        (vec![("end", &clean)], 0),
        (vec![("ready", &ready), ("end", &pending)], 1),
        (vec![("ready", &ready)], 1),
        (vec![("ready", &ready), ("end", &clean)], 0),
    ] {
        for remove in [false, true] {
            publish(&scratch.held_at(dir), "open", 1, &open);
            for (kind, text) in &records {
                publish(&scratch.held_at(dir), kind, 1, text);
            }
            let mut reads = 0;
            let mut once = |dir: &Path, ordinal: u64, base: &super::inputs::Base| {
                reads += 1;
                let read = opening(dir, ordinal, base);
                if remove {
                    let _ = std::fs::remove_file(dir.join(record_name("open", ordinal)));
                }
                read
            };
            let read = stop_exit_by(dir, &base, false, &mut once);
            assert_eq!(
                (read, reads),
                (Ok(exit), 1),
                "one read of the open record, removed behind it: {remove}, beside {records:?}"
            );
            for (kind, _) in &records {
                std::fs::remove_file(dir.join(record_name(kind, 1))).unwrap();
            }
        }
    }

    publish(
        &scratch.held_at(dir),
        "start",
        2,
        &start_record(&base, 2, "boot", (5, None, None), true),
    );
    for ordinal in [1, 2] {
        let open = open_record(&base, ordinal, &record(Opened::Cold));
        publish(&scratch.held_at(dir), "open", ordinal, &open);
    }
    let mut reads = 0;
    let mut scripted = |dir: &Path, ordinal: u64, base: &super::inputs::Base| {
        reads += 1;
        match reads {
            1 => opening(dir, ordinal, base),
            _ => Err("the second open record".to_owned()),
        }
    };
    let read = stop_exit_by(dir, &base, false, &mut scripted);
    assert_eq!(
        (read, reads),
        (Err("the second open record".to_owned()), 2),
        "the last scan reads the open record behind one that parses"
    );

    let (mut got, mut want) = (Vec::new(), Vec::new());
    for listed in [1, 2] {
        let scratch = Scratch::new();
        let (dir, base) = (scratch.path(), super::exercise_tests::base(scratch.path()));
        for ordinal in 1..=listed {
            let start = start_record(&base, ordinal, "boot", (5, None, None), true);
            publish(&scratch.held_at(dir), "start", ordinal, &start);
            let open = open_record(&base, ordinal, &record(Opened::Cold));
            publish(&scratch.held_at(dir), "open", ordinal, &open);
        }
        let (mut reads, mut gone) = (0, 0);
        let mut last_gone = |dir: &Path, ordinal: u64, base: &super::inputs::Base| {
            reads += 1;
            if reads == listed {
                gone = ordinal;
                std::fs::remove_file(dir.join(record_name("open", ordinal))).unwrap();
            }
            opening(dir, ordinal, base)
        };
        got.push((stop_exit_by(dir, &base, false, &mut last_gone), reads));
        let named = format!("cell-open.{gone} was listed and its read found no record");
        want.push((Err(named), listed));
    }
    assert_eq!(
        got, want,
        "of one and of two listed open records, the last is removed ahead of its read"
    );

    let scratch = Scratch::new();
    let (dir, base) = (scratch.path(), super::exercise_tests::base(scratch.path()));
    for ordinal in [1, 2] {
        let start = start_record(&base, ordinal, "boot", (5, None, None), true);
        publish(&scratch.held_at(dir), "start", ordinal, &start);
        let open = open_record(&base, ordinal, &record(Opened::Cold));
        publish(&scratch.held_at(dir), "open", ordinal, &open);
    }
    publish(
        &scratch.held_at(dir),
        "ready",
        1,
        &ready_record(&base, 1, &"ab".repeat(32)),
    );
    let mut reads = 0;
    let mut between = |dir: &Path, ordinal: u64, base: &super::inputs::Base| {
        reads += 1;
        if reads == 1 {
            std::fs::remove_file(dir.join(record_name("open", 2))).unwrap();
        }
        opening(dir, ordinal, base)
    };
    let read = stop_exit_by(dir, &base, false, &mut between);
    let named = "cell-open.2 was listed and its read found no record".to_owned();
    assert_eq!(
        (read, reads),
        (Err(named), 2),
        "an open record removed behind the first listing, at the ready record's read of another"
    );

    for (removed, read) in [
        (false, Ok(1)),
        (
            true,
            Err("cell-tenure.1 was listed and its read found no record".to_owned()),
        ),
    ] {
        let scratch = Scratch::new();
        let (dir, base) = (scratch.path(), super::exercise_tests::base(scratch.path()));
        let start = start_record(&base, 1, "boot", (5, None, None), true);
        publish(&scratch.held_at(dir), "start", 1, &start);
        publish(&scratch.held_at(dir), "tenure", 1, &tenure_record(&base, 1));
        publish(
            &scratch.held_at(dir),
            "open",
            1,
            &open_record(&base, 1, &record(Opened::Cold)),
        );
        let mut reads = 0;
        let mut gone = |dir: &Path, ordinal: u64, base: &super::inputs::Base| {
            reads += 1;
            if removed {
                std::fs::remove_file(dir.join(record_name("tenure", ordinal))).unwrap();
            }
            super::exercise::entered(dir, ordinal, base)
        };
        let stop = super::units::stop_exit_with(dir, &base, false, (&mut opening, &mut gone));
        assert_eq!(
            (stop, reads),
            (read, 1),
            "a listed tenure record removed ahead of its read: {removed}"
        );
    }

    for (valid, torn) in [(1, 2), (2, 1)] {
        for valid_first in [true, false] {
            let scratch = Scratch::new();
            let (dir, base) = (scratch.path(), super::exercise_tests::base(scratch.path()));
            for ordinal in [1, 2] {
                let start = start_record(&base, ordinal, "boot", (5, None, None), true);
                publish(&scratch.held_at(dir), "start", ordinal, &start);
            }
            let open = open_record(&base, valid, &record(Opened::Cold));
            let mut opens = [(valid, open.as_str()), (torn, "{\n")];
            if !valid_first {
                opens.reverse();
            }
            for (ordinal, text) in opens {
                publish(&scratch.held_at(dir), "open", ordinal, text);
            }
            let what = format!("cell-open.{valid} parses, published first: {valid_first}");
            let named = Err(format!("cell-open.{torn} is no record"));
            assert_eq!(stop_exit(dir, &base, false), named, "{what}");
            let ready = ready_record(&base, valid, &"ab".repeat(32));
            publish(&scratch.held_at(dir), "ready", valid, &ready);
            let behind = format!("{what}, behind a ready record's open");
            assert_eq!(stop_exit(dir, &base, false), named, "{behind}");
            std::fs::remove_file(dir.join(record_name("open", torn))).unwrap();
            assert_eq!(stop_exit(dir, &base, false), Ok(1), "{what}");
        }
    }
}

/// The stop error reports unnamed rows and failed stops in census order.
#[test]
fn a_stop_reports_each_row_that_names_no_unit_and_each_failed_stop() {
    struct Refusing(Vec<Live>, Vec<String>);
    impl Units for Refusing {
        fn active(&mut self, _: &str, _: u64) -> Result<Vec<Live>, String> {
            Ok(self.0.clone())
        }

        fn stop(&mut self, unit: &str, _: u64) -> Result<Stopped, String> {
            self.1.push(unit.to_owned());
            Err(format!("systemctl stop {unit}: exit status: 1"))
        }

        fn launched_over(&mut self, _: &str, _: (u64, u64), _: u64) -> Result<(), String> {
            Ok(())
        }
    }
    let scratch = Scratch::new();
    let base = base(scratch.path());
    let row = |unit: &str, named: bool| Live {
        unit: unit.to_owned(),
        state: named.then(|| "active".to_owned()),
        named,
    };
    let text = |live: &Live| match live.named {
        true => format!("systemctl stop {}: exit status: 1", live.unit),
        false => format!(
            "the units' listing holds a row that names no unit of the cycle: {}",
            live.unit
        ),
    };
    let census = [
        row("made-run-1-4-1", true),
        row("loaded inactive dead", false),
        row("made-run-1-4-2", true),
        row("made-run-1-4-9 loaded", false),
    ];
    let mut reversed = census.clone();
    reversed.reverse();
    for rows in [census, reversed] {
        let mut units = Refusing(rows.to_vec(), Vec::new());
        let refused = ended(&base, STATE, &mut units, (&mut clock(), 20)).unwrap_err();
        let texts: Vec<String> = rows.iter().map(text).collect();
        assert_eq!(
            refused,
            texts.join("; "),
            "every diagnostic in census order"
        );
        let named: Vec<&str> = (rows.iter())
            .filter(|live| live.named)
            .map(|live| live.unit.as_str())
            .collect();
        assert_eq!(
            units.1, named,
            "one stop request of each named unit: {refused}"
        );
    }
}

/// `ended` stops the named unit before it reports the unnamed row with the same text, and `census` keeps a
/// unit's job beside that row.
#[test]
fn a_row_that_names_no_unit_is_reported_beside_a_unit_or_a_job_of_its_own_text() {
    let scratch = Scratch::new();
    let base = base(scratch.path());
    let (prefix, unit) = ("made-run-1-4-", "made-run-1-4-1");
    let named = Live {
        unit: unit.to_owned(),
        state: Some("active".to_owned()),
        named: true,
    };
    let unnamed = Live {
        unit: unit.to_owned(),
        state: None,
        named: false,
    };
    let mut units = Listed(vec![named, unnamed], Vec::new());
    let refused = ended(&base, STATE, &mut units, (&mut clock(), 20)).unwrap_err();
    assert!(refused.contains("names no unit"), "{refused}");
    assert_eq!(units.1, [unit], "the named unit alone is a stop's target");

    let mut listed = |name: &str, _: &[String]| {
        Ok::<_, String>(match name {
            "systemctl list-jobs" => format!("7 {unit}.service start waiting\n"),
            _ => format!("{unit}\n"),
        })
    };
    let live = census(prefix, &mut listed).unwrap();
    let rows: Vec<_> = (live.iter())
        .map(|live| (live.unit.as_str(), live.named))
        .collect();
    assert_eq!(
        rows,
        [(unit, false), (unit, true)],
        "the job of a unit stays beside a row of its text"
    );
}

#[test]
fn a_listing_past_its_budget_keeps_what_its_child_s_ending_left_unknown() {
    let name = "systemctl list-units";
    let budget = format!("{name}: past {LISTING_BYTES} bytes of output");
    let left = "no kill reached it (PermissionDenied): it still runs";
    let unknown = Ran::Unknown(format!("{name}: FileTooLarge; {left}"));
    assert_eq!(
        over_budget(name, unknown),
        Ran::Unknown(format!("{budget}; {left}"))
    );
    let ended = Ran::Unknown(format!("{name}: FileTooLarge"));
    assert_eq!(over_budget(name, ended), Ran::Unknown(budget));
}

struct Limits {
    live: bool,
    handed: Vec<u64>,
}

impl Units for Limits {
    fn active(&mut self, _: &str, limit_us: u64) -> Result<Vec<Live>, String> {
        self.handed.push(limit_us);
        let live = Live {
            unit: "made-run-1-4-1".to_owned(),
            state: Some("active".to_owned()),
            named: true,
        };
        Ok(Vec::from_iter(
            std::mem::take(&mut self.live).then_some(live),
        ))
    }

    fn stop(&mut self, _: &str, limit_us: u64) -> Result<Stopped, String> {
        self.handed.push(limit_us);
        Ok(Stopped::Ended)
    }

    fn launched_over(&mut self, _: &str, _: (u64, u64), _: u64) -> Result<(), String> {
        Ok(())
    }
}

#[test]
fn each_wait_hands_its_own_deadline_to_the_units_it_asks() {
    let scratch = Scratch::new();
    let (dir, base) = (scratch.path(), base(scratch.path()));
    let mut units = Limits {
        live: true,
        handed: Vec::new(),
    };
    assert_eq!(
        ended(&base, STATE, &mut units, (&mut clock(), 88)),
        Ok(true)
    );
    assert_eq!(units.handed, [88, 88, 88], "a census, a stop and a census");
    let mut units = Limits {
        live: true,
        handed: Vec::new(),
    };
    let waited = awaited((dir, &base, 1), SNAPSHOT, &mut units, (&mut clock(), 77));
    assert_eq!((waited, units.handed), (Ok(None), vec![77, 77]));

    let (live, ended) = (dir.join("live"), dir.join("ended"));
    std::fs::write(&live, "").unwrap();
    let units = Systemd::new(600);
    let started = dir.join("started");
    let words = |script: &str, paths: &[&Path]| -> Vec<String> {
        let paths = paths.iter().map(|path| path.to_str().unwrap());
        let words = ["-c", script, "sh"].into_iter().chain(paths);
        words.map(str::to_owned).collect()
    };
    let mark = words(": > \"$1\"", &[&started]);
    let unstarted = Err("sh: the limit passed ahead of its start".to_owned());
    let passed = clock_us().unwrap() - 1;
    assert_eq!(
        units.ran("sh", &mark, (false, passed)),
        unstarted,
        "an enclosing limit one microsecond back, under a deadline 600 s ahead"
    );
    assert_eq!(
        Systemd::new(0).ran("sh", &mark, (false, u64::MAX)),
        unstarted,
        "a deadline of now, under the largest enclosing limit"
    );
    assert!(!started.exists(), "no child starts past the lesser limit");
    let mut readings = [0, 0, 0, 0].into_iter();
    let mut fixed = || Some(readings.next().unwrap_or(1_000_000));
    let sleeping = ["-c".to_owned(), "sleep 5".to_owned()];
    assert_eq!(
        units.ran_by("sh", &sleeping, (false, 1_000_000), &mut fixed),
        Err("sh: unfinished at the limit".to_owned()),
        "a child on fixed readings is ended at the first reading of the enclosing limit it is handed"
    );
    let mut readings = [0, 0, 0, 0].into_iter();
    let mut fixed = || Some(readings.next().unwrap_or(1_000_000));
    assert_eq!(
        Systemd::new(1).ran_by("sh", &sleeping, (false, 2_000_000), &mut fixed),
        Err("sh: unfinished at the limit".to_owned()),
        "a child on fixed readings is ended at its own deadline where that deadline is the lesser limit"
    );
    let words = words(&starting(), &[&live, &ended, &started]);
    // The deadline can expire before `sh` starts, so the test retries to exercise the deadline on a running child.
    const HANDED_US: u64 = 300_000;
    const CALLS: u64 = 600_000_000 / HANDED_US;
    let mut calls = 0_u64;
    let (late, enclosing, returned) = loop {
        let enclosing = clock_us().unwrap() + HANDED_US;
        let late = units.ran("sh", &words, (false, enclosing)).unwrap_err();
        let returned = clock_us().unwrap();
        calls += 1;
        let refused = late == "sh: the limit passed ahead of its start";
        assert!(
            refused || returned.saturating_sub(enclosing) < 10_000_000,
            "call {calls}, not refused ahead of its start, ends at the limit it was handed: {returned} {enclosing}"
        );
        if started.exists() {
            break (late, enclosing, returned);
        }
        let unmarked = [
            "sh: the limit passed ahead of its start",
            "sh: unfinished at the limit",
        ];
        assert!(unmarked.contains(&late.as_str()), "{late}");
        assert!(
            calls < CALLS,
            "no child marked itself live in {calls} calls of {HANDED_US} us each, the last: {late}"
        );
    };
    assert_eq!(late, "sh: unfinished at the limit");
    let over = returned.checked_sub(enclosing);
    assert!(
        over.is_some_and(|over| over < 10_000_000),
        "the call ends at the limit it was handed: {returned} {enclosing}"
    );
    unended(&live, &ended);
}

#[test]
fn a_systemd_call_ends_at_the_deadline_of_the_wait_it_serves() {
    let mut units = Systemd::new(60);
    let late = units.active("made-run-1-4-", 0).unwrap_err();
    assert!(
        late.contains("the limit passed ahead of its start"),
        "{late}"
    );
    let late = units.stop("made-run-1-4-1", 0).unwrap_err();
    assert!(
        late.contains("the limit passed ahead of its start"),
        "{late}"
    );
    assert!(
        late.contains("made-run-1-4-1"),
        "the stop names its unit: {late}"
    );
}

#[test]
fn a_wait_reads_its_deadline_behind_the_census_or_record_that_ends_it() {
    let scratch = Scratch::new();
    let (dir, base) = (scratch.path(), base(scratch.path()));
    let mut units = Fake::default();
    let late = ended(&base, STATE, &mut units, (&mut clock(), 1)).unwrap_err();
    assert!(late.contains("at or past the limit"), "{late}");
    assert_eq!(
        ended(&base, STATE, &mut units, (&mut clock(), 2)),
        Ok(false)
    );
    publish(
        &scratch.anchored(),
        "open",
        1,
        &open_record(&base, 1, &record(Opened::Warm)),
    );
    publish(
        &scratch.anchored(),
        "ready",
        1,
        &ready_record(&base, 1, SNAPSHOT),
    );
    let late = awaited((dir, &base, 1), SNAPSHOT, &mut units, (&mut clock(), 1)).unwrap_err();
    assert!(late.contains("inside the limit"), "{late}");
    let waited = awaited((dir, &base, 1), SNAPSHOT, &mut units, (&mut clock(), 2));
    assert_eq!(waited.unwrap().unwrap().0.open, Opened::Warm);
}

#[test]
fn a_listing_s_read_returns_inside_its_wait_while_its_reader_is_stuck_in_the_pipe() {
    let (pipe, out) = std::io::pipe().unwrap();
    let out = std::sync::Arc::new(std::sync::Mutex::new(Some(out)));
    let held = out.clone();
    let guard = std::thread::spawn(move || {
        std::thread::sleep(Duration::from_secs(5));
        drop(held.lock().unwrap().take());
    });
    let began = Instant::now();
    let mut listing = Listing::over(pipe).unwrap();
    listing.read(Duration::from_millis(20)).unwrap();
    assert!(
        began.elapsed() < Duration::from_secs(2),
        "the read waited on the pipe"
    );
    assert!(!listing.ended && listing.text.is_empty());
    {
        use std::io::Write;
        let mut out = out.lock().unwrap();
        out.as_mut()
            .unwrap()
            .write_all(b"made-run-1-4-1.service\n")
            .unwrap();
        drop(out.take());
    }
    while !listing.ended {
        listing.read(Duration::from_millis(20)).unwrap();
        assert!(began.elapsed() < Duration::from_secs(2));
    }
    assert_eq!(listing.text, b"made-run-1-4-1.service\n");
    drop(guard);
}

#[test]
fn an_end_of_output_read_at_or_past_the_limit_is_no_timely_end() {
    for (limit, timely) in [(2, false), (3, true)] {
        let (handed, read) = std::sync::mpsc::channel();
        let mut listing = Listing::over(Emptied(handed)).unwrap();
        read.recv().unwrap();
        let ended = closed(&mut listing, "systemctl", (&mut clock(), limit));
        assert_eq!(ended.is_ok(), timely, "{ended:?}");
        assert!(listing.ended);
        if let Err(Ran::Unknown(late)) = ended {
            assert!(late.contains("ended at or past the limit"), "{late}");
        }
    }
}

struct Emptied(std::sync::mpsc::Sender<()>);

impl std::io::Read for Emptied {
    fn read(&mut self, _: &mut [u8]) -> std::io::Result<usize> {
        Ok(0)
    }
}

impl Drop for Emptied {
    fn drop(&mut self) {
        let _ = self.0.send(());
    }
}

struct Interrupted;

impl std::io::Read for Interrupted {
    fn read(&mut self, _: &mut [u8]) -> std::io::Result<usize> {
        std::thread::sleep(Duration::from_millis(1));
        Err(std::io::ErrorKind::Interrupted.into())
    }
}

#[test]
fn a_reader_that_every_read_interrupts_leaves_the_listing_s_wait_to_end_at_its_limit() {
    let mut listing = Listing::over(Interrupted).unwrap();
    let began = Instant::now();
    let limit = clock_us().unwrap() + 100_000;
    let late = closed(&mut listing, "systemctl", (&mut clock_us, limit)).unwrap_err();
    assert!(matches!(&late, Ran::Unknown(why) if why.contains("stayed open at the limit")));
    assert!(!listing.ended && began.elapsed() < Duration::from_secs(2));
}

#[test]
fn stop_refuses_a_tenure_took_or_ready_record_above_the_last_start_and_a_tenure_with_no_start() {
    let scratch = Scratch::new();
    let (dir, base) = (scratch.path(), base(scratch.path()));
    let start = start_record(&base, 1, "boot", (5, None, None), true);
    publish(&scratch.anchored(), "start", 1, &start);
    publish(
        &scratch.anchored(),
        "open",
        1,
        &open_record(&base, 1, &record(Opened::Warm)),
    );
    publish(
        &scratch.anchored(),
        "end",
        1,
        &end_record(&base, 1, Ended::Clean),
    );
    publish(&scratch.anchored(), "tenure", 1, &tenure_record(&base, 1));
    assert_eq!(stop_exit(dir, &base, false), Ok(0));
    for kind in ["tenure", "took", "ready"] {
        let line = tenure_record(&base, 2);
        publish(&scratch.anchored(), kind, 2, &line);
        let above = stop_exit(dir, &base, false).unwrap_err();
        assert!(
            above.contains(&format!("cell-{kind}.2 stands above")),
            "{above}"
        );
        assert_eq!(none_above(dir, 1), Err(above));
        std::fs::remove_file(dir.join(record_name(kind, 2))).unwrap();
    }
    publish(
        &scratch.anchored(),
        "start",
        3,
        &start_record(&base, 3, "boot", (9, None, None), true),
    );
    publish(&scratch.anchored(), "tenure", 2, &tenure_record(&base, 2));
    let orphan = stop_exit(dir, &base, false).unwrap_err();
    assert!(orphan.contains("no start record"), "{orphan}");
    std::fs::remove_file(dir.join(record_name("tenure", 2))).unwrap();
    assert_eq!(
        stop_exit(dir, &base, false),
        Ok(1),
        "a last start with no end record"
    );
    let digest = "ab".repeat(32);
    publish(
        &scratch.anchored(),
        "ready",
        3,
        &ready_record(&base, 3, &digest),
    );
    let orphan = stop_exit(dir, &base, false).unwrap_err();
    assert!(
        orphan.contains("cell-ready.3 stands with no open record"),
        "{orphan}"
    );
    publish(
        &scratch.anchored(),
        "ready",
        1,
        &ready_record(&base, 1, &digest),
    );
    std::fs::remove_file(dir.join(record_name("ready", 3))).unwrap();
    assert_eq!(
        stop_exit(dir, &base, false),
        Ok(1),
        "a ready record beside its open"
    );
}

/// An entered owner alone writes these records of its start, behind that start's tenure record: a gated owner ten
/// of them, and the fixture owner its hold record. So an entry at such a name above the last start is of a tenure
/// this history cannot place, empty or ending in a cut line. `none_above` refuses it by name, and stop returns that
/// refusal whether it ended a unit now or not, in the place of the 0 that the last start's clean end gives where no
/// such entry stands. The last start's own entry is none above it: beside that start's accepted open and clean
/// end, `none_above` passes it and stop answers 0, with its staging name beside it too, as they do for the staging
/// name of an entry above it.
#[test]
fn stop_refuses_an_owner_s_record_above_the_last_start_ahead_of_that_start_s_clean_end() {
    let scratch = Scratch::new();
    let (dir, base) = (scratch.path(), base(scratch.path()));
    let start = start_record(&base, 1, "boot", (5, None, None), true);
    publish(&scratch.anchored(), "start", 1, &start);
    publish(&scratch.anchored(), "tenure", 1, &tenure_record(&base, 1));
    let open = open_record(&base, 1, &record(Opened::Warm));
    publish(&scratch.anchored(), "open", 1, &open);
    let end = end_record(&base, 1, Ended::Clean);
    publish(&scratch.anchored(), "end", 1, &end);
    let read = || {
        let stop = |ended_now| stop_exit(dir, &base, ended_now);
        (none_above(dir, 1), stop(false), stop(true))
    };
    assert_eq!(read(), (Ok(()), Ok(0), Ok(0)), "no entry above the start 1");
    let (empty, cut) = (&b""[..], &b"{\"form\":1,\"run\":\"made"[..]);
    for kind in super::exercise_tests::ENTERED {
        let above = dir.join(record_name(kind, 2));
        let counted = [empty, cut].map(|held| {
            std::fs::write(&above, held).unwrap();
            read()
        });
        let refused = || {
            let why = format!("cell-{kind}.2 stands above the last start 1");
            (Err(why.clone()), Err(why.clone()), Err(why))
        };
        assert_eq!(
            counted,
            [refused(), refused()],
            "{kind}: an empty entry and one that ends in a cut line"
        );
        std::fs::remove_file(above).unwrap();
        assert_eq!(read(), (Ok(()), Ok(0), Ok(0)), "the {kind} entry gone");
        // A reader that takes the first ordinal it lists of the kind for one above the last start, with no
        // comparison, gives every answer above and refuses this entry, and with it the stop of a clean
        // run's one start.
        let own = dir.join(record_name(kind, 1));
        std::fs::write(&own, cut).unwrap();
        assert_eq!(
            read(),
            (Ok(()), Ok(0), Ok(0)),
            "the start 1's own {kind} entry"
        );
        let staging = dir.join(record_name(kind, 1) + ".tmp");
        std::fs::write(&staging, cut).unwrap();
        assert_eq!(
            read(),
            (Ok(()), Ok(0), Ok(0)),
            "the start 1's own {kind} entry beside its staging name"
        );
        std::fs::remove_file(staging).unwrap();
        std::fs::remove_file(own).unwrap();
        let staging = dir.join(record_name(kind, 2) + ".tmp");
        std::fs::write(&staging, cut).unwrap();
        assert_eq!(
            read(),
            (Ok(()), Ok(0), Ok(0)),
            "the staging name of a {kind} entry above the start 1"
        );
        std::fs::remove_file(staging).unwrap();
    }
    // The record of a takeover's form stands ahead of its start's tenure record and shows no entered tenure.
    std::fs::write(dir.join(record_name("takeover", 2)), empty).unwrap();
    assert_eq!(
        read(),
        (Ok(()), Ok(0), Ok(0)),
        "the form's record above the start 1"
    );
}

/// An owner writes a ready record, the fixture owner its hold record, and a gated owner's recording disk each of its
/// five, behind the start's accepted open. One that stands with no open record of its start, at the last start or
/// below it, is what a lost open left: stop refuses it by name, where the history reads otherwise as one that never
/// opened. Beside its open record it changes no answer. A loop over the ready records alone answers 0 for each of the
/// other six. The gated owner's other
/// seven are held to no open record: it writes its gated, loaded and successor records ahead of the open record, can write its
/// instant and status records there, and leaves its tenure record and its status record with no open record where it is
/// killed ahead of that one. A loop that took one of the seven would refuse the stop of such a start.
#[test]
fn stop_refuses_a_record_written_behind_an_open_that_its_start_does_not_hold() {
    for kind in [
        "ready",
        "hold",
        "pending",
        "fence",
        "overwrite",
        "readback",
        "late",
    ] {
        for ordinal in [1, 2] {
            let scratch = Scratch::new();
            let (dir, base) = (scratch.path(), base(scratch.path()));
            for start in [1, 2] {
                let line = start_record(&base, start, "boot", (5, None, None), true);
                publish(&scratch.anchored(), "start", start, &line);
                publish(
                    &scratch.anchored(),
                    "tenure",
                    start,
                    &tenure_record(&base, start),
                );
            }
            let stop = || stop_exit(dir, &base, false);
            assert_eq!(stop(), Ok(0), "no start opened");
            for free in [
                "endings",
                "instant",
                "loaded",
                "successor",
                "returned",
                "gated",
                "status",
            ] {
                publish(&scratch.anchored(), free, ordinal, "");
                assert_eq!(stop(), Ok(0), "{free}: no open record");
            }
            publish(&scratch.anchored(), kind, ordinal, "");
            let why = format!("cell-{kind}.{ordinal} stands with no open record of its start");
            assert_eq!(stop(), Err(why));
            let open = open_record(&base, ordinal, &record(Opened::Warm));
            publish(&scratch.anchored(), "open", ordinal, &open);
            let beside = stop();
            std::fs::remove_file(dir.join(record_name(kind, ordinal))).unwrap();
            assert_eq!((beside, stop()), (Ok(1), Ok(1)), "{kind} beside its open");
        }
    }
}

#[test]
fn each_systemd_call_takes_a_fresh_window_of_the_limit() {
    let units = Systemd::new(60);
    let before = clock_us().unwrap();
    let first = units.deadline().unwrap();
    std::thread::sleep(Duration::from_millis(20));
    let second = units.deadline().unwrap();
    assert!(first >= before + 60_000_000, "{first} {before}");
    assert!(second >= first + 20_000, "{second} {first}");
    assert!(Systemd::new(u64::MAX).deadline().is_err());
}

fn shell(script: &str) -> std::process::Command {
    let mut command = system_tool("sh").unwrap();
    command.args(["-c", script]);
    command
}

/// `shell_over` hands the shell `paths` as the arguments `$1`, `$2` and on of `script`, so the shell reads no
/// character of a path as source.
fn shell_over(script: &str, paths: &[&Path]) -> std::process::Command {
    let mut command = shell(script);
    command.arg("sh").args(paths);
    command
}

/// A clock for one call of `ran`. It reads 0 at its first two readings and `base`'s time since the second from then
/// on, so the limit handed to `ran` counts from `ran`'s second reading.
pub(crate) fn since_the_spawn(
    mut base: impl FnMut() -> Option<u64>,
) -> impl FnMut() -> Option<u64> {
    let (mut ahead, mut spawned) = (true, None);
    move || {
        let now = base()?;
        if std::mem::take(&mut ahead) {
            return Some(0);
        }
        now.checked_sub(*spawned.get_or_insert(now))
    }
}

/// # Panics
///
/// `ran_since_the_spawn` panics if `limit.as_micros()` exceeds `u64::MAX`.
pub(crate) fn ran_since_the_spawn(
    name: &str,
    command: std::process::Command,
    listing: bool,
    (base, limit): (impl FnMut() -> Option<u64>, Duration),
) -> Result<(ExitStatus, String), Ran> {
    let limit_us = u64::try_from(limit.as_micros()).unwrap();
    ran(
        name,
        command,
        listing,
        (&mut since_the_spawn(base), limit_us),
    )
}

/// `ran_within` measures `limit` on the monotonic clock.
pub(crate) fn ran_within(
    name: &str,
    command: std::process::Command,
    listing: bool,
    limit: Duration,
) -> Result<(ExitStatus, String), Ran> {
    ran_since_the_spawn(name, command, listing, (clock_us, limit))
}

#[test]
fn a_child_s_clock_reads_zero_through_its_second_reading_and_the_time_since_it_from_then_on() {
    let script = [
        Some(700),
        None,
        Some(61_000_700),
        Some(61_000_705),
        None,
        Some(121_000_700),
    ];
    let mut base = script.into_iter();
    let mut clock = since_the_spawn(|| base.next().unwrap());
    let read: Vec<Option<u64>> = (0..script.len()).map(|_| clock()).collect();
    let since = [Some(0), None, Some(0), Some(5), None, Some(60_000_000)];
    assert_eq!(
        read, since,
        "an unread clock stays unread and moves no reading"
    );
    let mut backwards = [Some(9), Some(9), Some(8)].into_iter();
    let mut clock = since_the_spawn(|| backwards.next().unwrap());
    assert_eq!([clock(), clock(), clock()], [Some(0), Some(0), None]);
}

/// A shell loop that ends once the file `$1` is gone, or behind 3,000 turns of 10 milliseconds.
const OUTLASTING: &str =
    "n=0; while [ -e \"$1\" ] && [ $n -lt 3000 ]; do sleep 0.01; n=$((n + 1)); done";

/// The script that runs [`OUTLASTING`] and makes the file `$2` at its own end.
fn marked() -> String {
    format!("{OUTLASTING}; : > \"$2\"")
}

/// The script that makes the file `$3` as it starts and then runs as [`marked`] does.
fn starting() -> String {
    format!(": > \"$3\"; {}", marked())
}

fn unended(live: &Path, ended: &Path) {
    let absent = matches!(ended.try_exists(), Ok(false));
    assert!(
        absent,
        "the call returned behind the end of the child's own run"
    );
    std::fs::remove_file(live).unwrap();
    let whole = shell_over(&marked(), &[live, ended]);
    let whole = ran("sh", whole, false, (&mut || Some(0), 1));
    assert!(
        matches!(&whole, Ok((status, _)) if status.success()),
        "{whole:?}"
    );
    let left = matches!(ended.try_exists(), Ok(true));
    assert!(left, "the script's own end leaves no `ended`");
}

fn running(file: &Path) -> Option<(u32, u64)> {
    let text = std::fs::read_to_string(file).ok()?;
    let pid: u32 = text.strip_suffix('\n')?.parse().ok()?;
    let stat = std::fs::read_to_string(format!("/proc/{pid}/stat")).ok()?;
    let (_, fields) = stat.rsplit_once(") ")?;
    let mut fields = fields.split(' ');
    let state = fields.next()?;
    let started = fields.nth(18)?.parse().ok()?;
    (state != "Z" && state != "X").then_some((pid, started))
}

#[test]
fn a_failed_wait_is_no_limit_and_only_a_running_child_at_the_limit_is_killed() {
    let error = || Err(std::io::Error::from(std::io::ErrorKind::NotFound));
    let exited = ExitStatus::from_raw(0);
    for timely in [true, false] {
        let failed = Waited::Failed(std::io::ErrorKind::NotFound);
        assert_eq!(waited(error(), timely), failed, "timely {timely}");
    }
    assert_eq!(waited(Ok(None), true), Waited::Running);
    assert_eq!(waited(Ok(None), false), Waited::Unfinished);
    assert_eq!(waited(Ok(Some(exited)), true), Waited::Exited(exited));
    assert_eq!(waited(Ok(Some(exited)), false), Waited::Late);
}

#[test]
fn a_listing_whose_pipe_outlives_the_child_ends_at_the_limit() {
    let scratch = Scratch::new();
    let exiting = scratch.path().join("exiting");
    let listing = shell_over("sleep 4 & echo listed; : > \"$1\"", &[&exiting]);
    // The clock starts when it first sees `exiting`, so startup delays do not consume the pipe timeout.
    let mut opened = None::<Instant>;
    let mut clock = || {
        if opened.is_none() && exiting.exists() {
            opened = Some(Instant::now());
        }
        Some(opened.map_or(0, |opened| opened.elapsed().as_micros() as u64))
    };
    let ran = ran("sh", listing, true, (&mut clock, 300_000));
    assert!(matches!(ran, Err(Ran::Unknown(why)) if why.contains("stayed open")));
    let since = opened.unwrap().elapsed();
    assert!(since < Duration::from_secs(3), "{since:?}");
}

#[test]
fn a_listing_child_beside_a_writer_that_never_pauses_ends_once_its_output_passes_the_budget() {
    let scratch = Scratch::new();
    let (live, ended) = (scratch.path().join("live"), scratch.path().join("ended"));
    std::fs::write(&live, "").unwrap();
    let writer = shell_over(&format!("yes & {}", marked()), &[&live, &ended]);
    let (mut since, mut last) = (since_the_spawn(clock_us), None);
    let mut clock = || {
        last = since();
        last
    };
    let limit = 10_000_000;
    let ran = ran("sh", writer, true, (&mut clock, limit));
    assert!(
        matches!(&ran, Err(Ran::Unknown(why)) if why.contains("bytes of output")),
        "{ran:?}"
    );
    let inside = last.is_some_and(|last| last < limit);
    assert!(inside, "the call ran to its limit: {last:?}");
    unended(&live, &ended);
}

#[test]
fn the_systemd_tools_run_from_the_tool_path_with_path_alone() {
    let env = system_tool("env").unwrap();
    let (status, text) = ran_within("env", env, true, Duration::from_secs(10)).unwrap();
    assert!(status.success());
    assert_eq!(text, format!("PATH={TOOL_PATH}\n"));
    let absent = system_tool("no-such-systemd-tool").unwrap_err();
    assert!(absent.contains(TOOL_PATH), "{absent}");
}

/// `marking` returns `command` with a `pre_exec` hook that writes one byte to `mark` between fork and exec, so the
/// length of the file behind `mark` shows whether a child has spawned. The command owns `mark`, so the descriptor
/// the hook writes stays open for as long as the command can spawn.
fn marking(mut command: std::process::Command, mark: std::fs::File) -> std::process::Command {
    use std::os::fd::AsRawFd;
    use std::os::unix::process::CommandExt;
    let spawned = move || {
        // SAFETY: The buffer remains valid for a one-byte read throughout `libc::write`. The hook owns `mark`,
        // keeping its descriptor open.
        let wrote = unsafe { libc::write(mark.as_raw_fd(), [1_u8].as_ptr().cast(), 1) };
        if wrote == 1 {
            Ok(())
        } else {
            Err(std::io::Error::last_os_error())
        }
    };
    // SAFETY: Between fork and exec, the hook uses only async-signal-safe operations: it calls `libc::write` once and reads `errno` if `wrote != 1`.
    unsafe { command.pre_exec(spawned) };
    command
}

#[derive(Debug, PartialEq, Eq)]
struct Reading {
    spawned: Option<u64>,
    guarded: bool,
    read: Option<u64>,
}

/// The test thread holds the spawn guard through `ran`'s first clock reading, and the child's `pre_exec` hook writes
/// a mark. The calling thread's `SPAWN_GUARDED` hook sets `guarded` once `ran` holds the guard.
#[test]
fn ran_reads_its_clock_ahead_of_the_spawn_guard_and_again_behind_it_ahead_of_the_spawn() {
    use std::sync::Arc;
    use std::sync::atomic::{AtomicBool, Ordering};
    for listing in [false, true] {
        let scratch = Scratch::new();
        let mark = std::fs::File::create_new(scratch.path().join("spawned")).unwrap();
        let command = marking(shell("exit 0"), mark.try_clone().unwrap());
        let guarded = Arc::new(AtomicBool::new(false));
        let (told, first) = std::sync::mpsc::channel();
        let guard = super::binding::spawn_quiet();
        let (mark, hooked) = (&mark, Arc::clone(&guarded));
        let (status, marked, taken) = std::thread::scope(|scope| {
            let call = scope.spawn(move || {
                let held = Arc::clone(&hooked);
                let hook = move || held.store(true, Ordering::SeqCst);
                super::units::SPAWN_GUARDED.set(Some(Box::new(hook)));
                let (mut since, mut marked) = (since_the_spawn(clock_us), Vec::new());
                let mut clock = || {
                    let read = since();
                    if marked.len() < 3 {
                        let spawned = mark.metadata().map(|mark| mark.len()).ok();
                        let guarded = hooked.load(Ordering::SeqCst);
                        marked.push(Reading {
                            spawned,
                            guarded,
                            read,
                        });
                        told.send(()).unwrap();
                    }
                    read
                };
                let ran = ran("sh", command, listing, (&mut clock, 10_000_000));
                let taken = super::units::SPAWN_GUARDED.take().is_none();
                (ran.unwrap().0, marked, taken)
            });
            let landed = first.recv_timeout(Duration::from_secs(60));
            drop(guard);
            assert!(
                landed.is_ok(),
                "the first reading lands while the test thread holds the spawn guard"
            );
            call.join().unwrap()
        });
        assert!(status.success(), "{status}");
        assert!(taken, "ran took the hook: listing: {listing}");
        assert!(guarded.load(Ordering::SeqCst), "listing: {listing}");
        let reading = |spawned, guarded| Reading {
            spawned: Some(spawned),
            guarded,
            read: Some(0),
        };
        let ahead = [reading(0, false), reading(0, true)];
        assert_eq!(marked[..2], ahead, "listing: {listing}");
        assert_eq!(marked[2].spawned, Some(1), "listing: {listing}");
    }
}

/// When the clock reaches `limit`, or reads nothing, after `ran` acquires the spawn guard, `ran` returns
/// `Ran::Unstarted` before spawning the child.
#[test]
fn a_limit_that_passes_behind_the_spawn_guard_starts_no_child() {
    for behind in [Some(1), None] {
        let scratch = Scratch::new();
        let touched = scratch.path().join("touched");
        let mark = std::fs::File::create_new(scratch.path().join("spawned")).unwrap();
        let command = marking(
            shell_over("touch \"$1\"", &[&touched]),
            mark.try_clone().unwrap(),
        );
        let mut readings = 0_u64;
        let mut clock = || {
            readings += 1;
            if readings == 1 { Some(0) } else { behind }
        };
        let late = ran("sh", command, false, (&mut clock, 1));
        let unstarted = "sh: the limit passed ahead of its start";
        assert!(
            matches!(&late, Err(Ran::Unstarted(why)) if why == unstarted),
            "{behind:?}: {late:?}"
        );
        assert_eq!(
            readings, 2,
            "{behind:?}: one reading ahead of the guard and one behind it"
        );
        assert_eq!(
            mark.metadata().unwrap().len(),
            0,
            "{behind:?}: a child spawned"
        );
        assert!(
            !touched.exists(),
            "{behind:?}: no child starts past the limit"
        );
    }
}

#[test]
fn ran_returns_the_exit_and_its_output_inside_the_limit_and_budget() {
    let limit = Duration::from_secs(10);
    let (status, text) = ran_within("sh", shell("echo listed; exit 3"), true, limit).unwrap();
    assert_eq!((status.code(), text.as_str()), (Some(3), "listed\n"));
    let (status, text) = ran_within("sh", shell("echo listed"), false, limit).unwrap();
    assert_eq!((status.code(), text.as_str()), (Some(0), ""));
    let over = format!("head -c {} /dev/zero", LISTING_BYTES + 1);
    let over = ran_within("sh", shell(&over), true, limit);
    assert!(matches!(over, Err(Ran::Unknown(why)) if why.contains("bytes of output")));
    let exact = format!("head -c {LISTING_BYTES} /dev/zero");
    let (_, text) = ran_within("sh", shell(&exact), true, limit).unwrap();
    assert_eq!(text.len(), LISTING_BYTES);
    let invalid = ran_within("sh", shell("printf '\\377'"), true, limit);
    assert!(matches!(invalid, Err(Ran::Unknown(why)) if why.contains("UTF-8")));

    let scratch = Scratch::new();
    let (live, ended) = (scratch.path().join("live"), scratch.path().join("ended"));
    std::fs::write(&live, "").unwrap();
    let started = scratch.path().join("started");
    let command = shell_over(&starting(), &[&live, &ended, &started]);
    let mut begun = || Some(u64::from(started.exists()));
    let unfinished = ran("sh", command, false, (&mut begun, 1));
    assert!(
        matches!(unfinished, Err(Ran::Unknown(why)) if why.contains("unfinished at the limit"))
    );
    unended(&live, &ended);

    let touched = scratch.path().join("touched");
    let command = shell_over("touch \"$1\"", &[&touched]);
    let passed = clock_us().unwrap();
    let late = ran("sh", command, false, (&mut clock_us, passed));
    assert!(matches!(late, Err(Ran::Unstarted(why)) if why.contains("ahead of its start")));
    assert!(!touched.exists(), "no child starts past the limit");
}

#[test]
fn stop_reads_exit_5_as_a_unit_not_loaded_and_any_other_failure_as_an_error() {
    let unit = "made-run-1-4-1";
    let status = |code: i32| ExitStatus::from_raw(code * 256);
    assert_eq!(stop_status(unit, status(0)), Ok(Stopped::Ended));
    assert_eq!(stop_status(unit, status(5)), Ok(Stopped::Absent));
    for raw in [status(1), status(4), ExitStatus::from_raw(libc::SIGKILL)] {
        let refused = stop_status(unit, raw).unwrap_err();
        assert!(refused.contains(unit), "{refused}");
    }
}

#[test]
fn a_systemd_run_that_never_started_or_was_refused_is_told_apart_from_an_unknown_end() {
    let missing = std::process::Command::new("/nonexistent/systemd-run");
    let limit = Duration::from_secs(10);
    let unstarted = ran_within("systemd-run", missing, false, limit);
    assert!(matches!(unstarted, Err(Ran::Unstarted(_))), "{unstarted:?}");
    assert!(matches!(launched(unstarted), Err(Unlaunched::Unstarted(_))));
    let refused = ran_within("sh", shell("exit 1"), false, limit);
    let status = ExitStatus::from_raw(256);
    assert_eq!(launched(refused), Err(Unlaunched::Refused(status)));
    assert_eq!(
        Unlaunched::Refused(status).to_string(),
        "systemd-run: exit status: 1"
    );
    let mut passed = [0, 0, 1].into_iter();
    let killed = ran(
        "sh",
        shell("exec sleep 4"),
        false,
        (&mut || passed.next(), 1),
    );
    assert!(matches!(launched(killed), Err(Unlaunched::Unknown(_))));
    let started = ran_within("sh", shell("exit 0"), false, limit);
    assert_eq!(launched(started), Ok(()));
}

#[derive(Default)]
struct Watch {
    ran: Vec<&'static str>,
    exits_after: Option<u32>,
    unkillable: bool,
}

impl Watched for Watch {
    fn try_wait(&mut self) -> std::io::Result<Option<ExitStatus>> {
        self.ran.push("try_wait");
        match &mut self.exits_after {
            None => Err(std::io::Error::from(std::io::ErrorKind::NotFound)),
            Some(0) => Ok(Some(ExitStatus::from_raw(0))),
            Some(left) => {
                *left -= 1;
                Ok(None)
            }
        }
    }

    fn pause(&mut self, _: Duration) {
        self.ran.push("pause");
    }

    fn kill(&mut self) -> std::io::Result<()> {
        self.ran.push("kill");
        match self.unkillable {
            true => Err(std::io::Error::from_raw_os_error(libc::EPERM)),
            false => Ok(()),
        }
    }

    fn wait(&mut self) -> std::io::Result<Option<ExitStatus>> {
        self.ran.push("wait");
        Ok(Some(ExitStatus::from_raw(9)))
    }
}

#[test]
fn a_failed_wait_in_ran_sends_no_signal_and_a_child_running_at_the_limit_is_killed() {
    for limit in [u64::MAX, 0] {
        let mut child = Watch::default();
        let failed = reaped(&mut child, "systemctl", (&mut clock(), limit), &mut || {
            Ok(())
        });
        assert_eq!(
            failed,
            Err(Ran::Unknown("systemctl: its wait: NotFound".to_owned()))
        );
        assert_eq!(child.ran, ["try_wait"], "limit {limit}");
    }
    let mut child = Watch {
        exits_after: Some(2),
        ..Watch::default()
    };
    let exited = reaped(
        &mut child,
        "systemctl",
        (&mut clock(), u64::MAX),
        &mut || Ok(()),
    );
    assert_eq!(exited, Ok(ExitStatus::from_raw(0)));
    assert_eq!(child.ran, ["try_wait"; 3]);
    let mut child = Watch {
        exits_after: Some(5),
        ..Watch::default()
    };
    let unfinished = reaped(&mut child, "systemctl", (&mut clock(), 3), &mut || Ok(()));
    assert!(matches!(unfinished, Err(Ran::Unknown(why)) if why.contains("unfinished")));
    assert_eq!(child.ran[child.ran.len() - 2..], ["kill", "wait"]);
}

#[test]
fn a_refused_kill_in_ran_is_named_with_one_more_reading_of_the_child_and_no_wait_that_can_sleep() {
    let unreached = "no kill reached it (PermissionDenied): it still runs";
    let unkillable = || Watch {
        exits_after: Some(9),
        unkillable: true,
        ..Watch::default()
    };
    let mut child = unkillable();
    let unfinished = reaped(&mut child, "systemctl", (&mut clock(), 3), &mut || Ok(()));
    let late = format!("systemctl: unfinished at the limit; {unreached}");
    assert_eq!(unfinished, Err(Ran::Unknown(late)));
    assert_eq!(child.ran[child.ran.len() - 2..], ["kill", "try_wait"]);
    let mut child = unkillable();
    let unread = reaped(
        &mut child,
        "systemctl",
        (&mut clock(), u64::MAX),
        &mut || Err(std::io::Error::from(std::io::ErrorKind::BrokenPipe)),
    );
    let broken = format!("systemctl: BrokenPipe; {unreached}");
    assert_eq!(unread, Err(Ran::Unknown(broken)));
    assert_eq!(child.ran, ["kill", "try_wait"]);
}

#[test]
fn a_listing_whose_child_runs_past_the_limit_while_a_grandchild_holds_its_pipe_ends_at_the_limit() {
    let scratch = Scratch::new();
    let (live, holder) = (scratch.path().join("live"), scratch.path().join("holder"));
    std::fs::write(&live, "").unwrap();
    let script = format!("({OUTLASTING}) & echo $! > \"$2\"; wait");
    let command = shell_over(&script, &[&live, &holder]);
    let mut held = None;
    let mut clock = || {
        held = held.or_else(|| running(&holder));
        Some(u64::from(held.is_some()))
    };
    let ran = ran("sh", command, true, (&mut clock, 1));
    assert!(
        matches!(&ran, Err(Ran::Unknown(why)) if why.contains("unfinished at the limit")),
        "{ran:?}"
    );
    assert!(held.is_some(), "the limit came with no grandchild seen");
    assert_eq!(
        running(&holder),
        held,
        "the grandchild that holds the pipe ended ahead of the return"
    );
}

struct Appearing {
    listings: u32,
    live: Vec<String>,
    stopped: Vec<String>,
}

impl Units for Appearing {
    fn active(&mut self, _: &str, _: u64) -> Result<Vec<Live>, String> {
        self.listings += 1;
        if self.listings == 2 {
            self.live.push("made-run-1-4-2".to_owned());
        }
        let live = |unit: &String| Live {
            unit: unit.clone(),
            state: Some("active".to_owned()),
            named: true,
        };
        Ok(self.live.iter().map(live).collect())
    }

    fn stop(&mut self, unit: &str, _: u64) -> Result<Stopped, String> {
        self.stopped.push(unit.to_owned());
        self.live.retain(|live| live != unit);
        Ok(Stopped::Ended)
    }

    fn launched_over(&mut self, _: &str, _: (u64, u64), _: u64) -> Result<(), String> {
        Ok(())
    }
}

#[test]
fn stop_asks_systemd_to_stop_a_unit_that_appears_in_a_later_census() {
    let scratch = Scratch::new();
    let base = base(scratch.path());
    let mut units = Appearing {
        listings: 0,
        live: vec!["made-run-1-4-1".to_owned()],
        stopped: Vec::new(),
    };
    assert_eq!(
        ended(&base, STATE, &mut units, (&mut clock(), 1_000)),
        Ok(true)
    );
    assert_eq!(units.stopped, ["made-run-1-4-1", "made-run-1-4-2"]);
    assert!(units.live.is_empty());
}

#[test]
fn the_unit_s_words_name_the_owner_case_they_are_given() {
    use super::units::cased_words;
    let env = [("KESTRIKE_CELL_RUN".to_owned(), "made-run-1".to_owned())];
    let executable = "/opt/kestrike-test";
    let words = run_words("made-run-1-4-1", 60, &env, executable);
    let ebs = cased_words(
        "made-run-1-4-1",
        60,
        (&env, &[]),
        executable,
        (OWNER_CASE, super::subcommands::Started::Case),
    )
    .unwrap();
    assert_eq!(words, ebs);
    let unset = ["KESTRIKE_CELL_KEYS", "KESTRIKE_CELL_EVENT"].map(str::to_owned);
    let mut unsetting = cased_words(
        "made-run-1-4-1",
        60,
        (&env, &unset),
        executable,
        (OWNER_CASE, super::subcommands::Started::Case),
    )
    .unwrap();
    let at = unsetting
        .iter()
        .position(|word| word == executable)
        .unwrap();
    let properties: Vec<String> = unsetting.drain(at - 2..at).collect();
    let named = [
        "--property=UnsetEnvironment=KESTRIKE_CELL_KEYS",
        "--property=UnsetEnvironment=KESTRIKE_CELL_EVENT",
    ];
    assert_eq!(
        properties, named,
        "one property a name, ahead of the executable"
    );
    assert_eq!(unsetting, words, "the other words stand as without them");
    let case = "storage::device::spdk::hardware_tests::cell::binding::kinds::owner";
    let mut other = cased_words(
        "made-run-1-4-1",
        60,
        (&env, &[]),
        executable,
        (case, super::subcommands::Started::Case),
    )
    .unwrap();
    let exact = other.iter().position(|word| word == "--exact").unwrap();
    assert_eq!(other[exact + 1], case);
    assert_eq!(
        other
            .iter()
            .filter(|word| word.ends_with("::owner"))
            .count(),
        1
    );
    other[exact + 1] = OWNER_CASE.to_owned();
    assert_eq!(other, words);
}

const UNLISTED: &str = "systemctl list-units: exit status: 1";

pub(crate) struct Unlisted {
    pub(crate) listings: u32,
    pub(crate) live: Vec<String>,
    pub(crate) stopped: Vec<String>,
}

impl Unlisted {
    pub(crate) fn behind(listings: u32, live: &[String]) -> Self {
        Self {
            listings,
            live: live.to_vec(),
            stopped: Vec::new(),
        }
    }
}

impl Units for Unlisted {
    fn active(&mut self, _: &str, _: u64) -> Result<Vec<Live>, String> {
        let Some(left) = self.listings.checked_sub(1) else {
            return Err(UNLISTED.to_owned());
        };
        self.listings = left;
        let live = |unit: &String| Live {
            unit: unit.clone(),
            state: Some("active".to_owned()),
            named: true,
        };
        Ok(self.live.iter().map(live).collect())
    }

    fn stop(&mut self, unit: &str, _: u64) -> Result<Stopped, String> {
        self.stopped.push(unit.to_owned());
        Ok(Stopped::Ended)
    }

    fn launched_over(&mut self, _: &str, _: (u64, u64), _: u64) -> Result<(), String> {
        Ok(())
    }

    fn version(&mut self) -> Result<String, String> {
        Ok("250".to_owned())
    }
}

#[test]
fn the_wait_for_the_open_record_ends_with_the_error_of_a_failed_listing() {
    let scratch = Scratch::new();
    let (dir, base) = (scratch.path(), base(scratch.path()));
    let unit = [unit_name(&base, 1)];
    for listings in [0, 1] {
        let mut units = Unlisted::behind(listings, &unit);
        let waited = awaited(
            (dir, &base, 1),
            SNAPSHOT,
            &mut units,
            (&mut clock(), u64::MAX),
        );
        assert_eq!(waited, Err(UNLISTED.to_owned()), "listings {listings}");
    }
    let line = open_record(&base, 1, &record(Opened::Refused));
    publish(&scratch.anchored(), "open", 1, &line);
    let mut units = Unlisted::behind(0, &[]);
    let waited = awaited(
        (dir, &base, 1),
        SNAPSHOT,
        &mut units,
        (&mut clock(), u64::MAX),
    );
    assert_eq!(waited, Err(UNLISTED.to_owned()), "an open record unready");
}

#[test]
fn the_wait_for_the_units_end_ends_with_the_error_of_a_failed_listing() {
    let scratch = Scratch::new();
    let base = base(scratch.path());
    let unit = [unit_name(&base, 1)];
    for listings in [0, 1] {
        let mut units = Unlisted::behind(listings, &unit);
        let waited = ended(&base, STATE, &mut units, (&mut clock(), u64::MAX));
        assert_eq!(waited, Err(UNLISTED.to_owned()), "listings {listings}");
        assert_eq!(units.stopped.len(), listings as usize);
    }
}

#[test]
fn a_failed_start_s_cleanup_ends_with_the_error_of_a_failed_listing() {
    let scratch = Scratch::new();
    let base = base(scratch.path());
    let unit = [unit_name(&base, 1)];
    for listings in [0, 1] {
        let mut units = Unlisted::behind(listings, &unit);
        let waited = super::commands::ceased(&mut units, &base, 1, &mut clock());
        assert_eq!(waited, Err(UNLISTED.to_owned()), "listings {listings}");
        assert_eq!(units.stopped, unit);
    }
}

pub(crate) struct Placed {
    pub(crate) live: Vec<(String, Result<String, String>)>,
    pub(crate) stopped: Vec<String>,
    pub(crate) read: Vec<(String, (u64, u64))>,
    pub(crate) listings: u32,
    pub(crate) stuck: bool,
}

impl Placed {
    pub(crate) fn of(live: Vec<(String, Result<String, String>)>) -> Self {
        Self {
            live,
            stopped: Vec::new(),
            read: Vec::new(),
            listings: 0,
            stuck: false,
        }
    }
}

impl Units for Placed {
    fn active(&mut self, _: &str, _: u64) -> Result<Vec<Live>, String> {
        self.listings += 1;
        let listed = |unit: &&String| self.stuck || !self.stopped.contains(unit);
        let shown = |unit: &String| Live {
            unit: unit.clone(),
            state: Some("active".to_owned()),
            named: true,
        };
        let units = self.live.iter().map(|(unit, _)| unit);
        Ok(units.filter(listed).map(shown).collect())
    }

    fn stop(&mut self, unit: &str, _: u64) -> Result<Stopped, String> {
        self.stopped.push(unit.to_owned());
        Ok(Stopped::Ended)
    }

    fn launched_over(&mut self, unit: &str, state: (u64, u64), _: u64) -> Result<(), String> {
        self.read.push((unit.to_owned(), state));
        let listed = self.live.iter().find(|(live, _)| live == unit);
        let (_, environment) = listed.expect("a listed unit");
        stated_over(environment.as_ref().map_err(Clone::clone)?, state)
    }
}

pub(crate) fn launched_at(state: (u64, u64)) -> String {
    let launch = super::inputs::Launch {
        id: "0123456789abcdef0123456789abcdef".to_owned(),
        state,
    };
    let passed = launch
        .passed()
        .map(|(name, value)| format!("{name}={value}"));
    let stated = "KESTRIKE_CELL_STATE=/var/lib/cell KESTRIKE_CELL_ORDINAL=1";
    format!("{stated} {}\n", passed.join(" "))
}

pub(crate) const UNSTATED: &str = "KESTRIKE_CELL_STATE=/var/lib/cell KESTRIKE_CELL_ORDINAL=1\n";

#[test]
fn a_unit_is_launched_over_a_state_directory_only_where_one_entry_states_its_device_and_inode() {
    let held = (64_768, 77);
    let own = launched_at(held);
    assert_eq!(own.matches("KESTRIKE_CELL_STATE_ID=64768:77").count(), 1);
    assert_eq!(
        stated_over(&own, held),
        Ok(()),
        "the launch data of a start"
    );
    let name = "KESTRIKE_CELL_STATE_ID";
    let another = "names another state directory";
    let none = "it states no KESTRIKE_CELL_STATE_ID";
    let rows = [
        ("another inode", launched_at((64_768, 78)), "\"64768:78\""),
        ("another device", launched_at((64_769, 77)), "\"64769:77\""),
        ("the pair turned", launched_at((77, 64_768)), another),
        ("no entry", UNSTATED.to_owned(), none),
        ("no environment", String::new(), none),
        ("a longer name", format!("{name}S=64768:77"), none),
        (
            "a shorter name",
            "KESTRIKE_CELL_STATE=64768:77".to_owned(),
            none,
        ),
        (
            "an entry inside another variable's quoted value",
            format!("\"KESTRIKE_CELL_WORKLOAD=/w {name}=64768:77\""),
            none,
        ),
        (
            "two equal entries",
            format!("{} {name}=64768:77", own.trim_end()),
            "it states KESTRIKE_CELL_STATE_ID 2 times",
        ),
        (
            "two entries, the first of another directory",
            format!("{name}=64768:78 {own}"),
            "2 times",
        ),
        ("a leading zero", format!("{name}=064768:77"), another),
        ("a sign", format!("{name}=+64768:77"), another),
        ("a trailing byte", format!("{name}=64768:77x"), another),
        ("an inode alone", format!("{name}=77"), another),
        ("an empty value", format!("{name}="), "directory, \"\""),
        (
            "a quote that never closes",
            format!("\"{name}=64768:77"),
            "a quote that never closes",
        ),
        (
            "each lettered escape",
            format!("\"{name}=\\a\\b\\t\\n\\v\\f\\r\""),
            "directory, \"\\u{7}\\u{8}\\t\\n\\u{b}\\u{c}\\r\"",
        ),
        (
            "each escaped printable byte",
            format!("\"{name}=\\\\\\\"\\`\\$\""),
            "directory, \"\\\\\\\"`$\"",
        ),
        (
            "the octal escapes at their bounds",
            format!("\"{name}=\\033\\037\\177\""),
            "directory, \"\\u{1b}\\u{1f}\\u{7f}\"",
        ),
        (
            "an octal escape of a byte outside UTF-8",
            format!("\"{name}=64768:7\\3777\""),
            "directory, \"64768:7\u{fffd}7\"",
        ),
    ];
    let shown = format!("\"{name}=64768:7\\0017\"");
    for held in [(64_768, 70_017), held] {
        let refused = stated_over(&shown, held).expect_err("an octal escape of a control byte");
        let another = format!("its {name} names another state directory, \"64768:7\\u{{1}}7\"");
        assert_eq!(refused, another, "{held:?}");
    }
    for (what, environment, why) in rows {
        let refused = stated_over(&environment, held).expect_err(what);
        assert!(refused.contains(why), "{what}: {refused}");
    }
    let unwritten = [
        "\\q", "\\'", "\\x01", "\\8", "\\04", "\\048", "\\400", "\\067", "\\012", "\\", "\\e",
        "\\040", "\\176",
    ];
    for escape in unwritten {
        let environment = format!("\"{name}=64768:7{escape}7\"");
        let refused = stated_over(&environment, held).expect_err(escape);
        assert!(
            refused.contains("an escape systemctl does not write"),
            "{escape}: {refused}"
        );
    }
    let quoted = format!("KESTRIKE_CELL_RUN=r\t\"{name}=64768:77\"\n");
    assert_eq!(stated_over(&quoted, held), Ok(()), "a quoted entry");
}

#[test]
fn ended_stops_the_units_launched_over_the_held_directory_and_names_each_unit_it_leaves() {
    let scratch = Scratch::new();
    let base = base(scratch.path());
    let other = (STATE.0, STATE.1 + 1);
    let unslept = |state, units: &mut Placed, clock: &mut dyn FnMut() -> Option<u64>| {
        ended_by(&base, state, units, (clock, 3), &mut |_| {})
    };
    let unit = |ordinal: u64| unit_name(&base, ordinal);
    let unread = "systemctl show made-run-1-4-6: exit status: 1";
    let twice = format!(
        "{} KESTRIKE_CELL_STATE_ID=64768:77",
        launched_at(STATE).trim_end()
    );
    let listed = || {
        vec![
            (unit(1), Ok(launched_at(STATE))),
            (unit(2), Ok(launched_at(other))),
            (unit(3), Ok(UNSTATED.to_owned())),
            (unit(4), Ok(twice.clone())),
            (unit(5), Ok(launched_at(STATE))),
            (unit(6), Err(unread.to_owned())),
        ]
    };
    let left = [
        (
            2,
            "its KESTRIKE_CELL_STATE_ID names another state directory, \"64768:78\"",
        ),
        (3, "it states no KESTRIKE_CELL_STATE_ID"),
        (4, "it states KESTRIKE_CELL_STATE_ID 2 times"),
        (6, unread),
    ];
    let named = |refusal: &str| {
        for (ordinal, why) in left {
            let clause = format!("stop left the unit {} running: {why}", unit(ordinal));
            assert_eq!(refusal.matches(&clause).count(), 1, "{ordinal}: {refusal}");
        }
        assert_eq!(
            refusal.matches("stop left the unit").count(),
            4,
            "{refusal}"
        );
    };

    let mut units = Placed::of(listed());
    let mut readings = 0_u64;
    let mut counted = || {
        readings += 1;
        Some(readings)
    };
    let refusal = unslept(STATE, &mut units, &mut counted).unwrap_err();
    named(&refusal);
    assert_eq!(units.stopped, [unit(1), unit(5)], "the held directory's");
    let read: Vec<String> = units.read.iter().map(|(unit, _)| unit.clone()).collect();
    assert_eq!(read, (1..=6).map(unit).collect::<Vec<_>>(), "one read each");
    assert!(units.read.iter().all(|(_, state)| *state == STATE));
    assert_eq!((units.listings, readings), (2, 2), "no wait on a unit left");

    let mut foreign = Placed::of(listed().into_iter().skip(1).take(3).collect());
    let refusal = unslept(STATE, &mut foreign, &mut clock()).unwrap_err();
    assert_eq!(
        refusal.matches("stop left the unit").count(),
        3,
        "{refusal}"
    );
    assert_eq!((foreign.stopped.len(), foreign.listings), (0, 2));

    let mut own = Placed::of(vec![(unit(1), Ok(launched_at(STATE)))]);
    assert_eq!(unslept(STATE, &mut own, &mut clock()), Ok(true));
    assert_eq!(own.stopped, [unit(1)]);
    let held_elsewhere = unslept(other, &mut Placed::of(listed()), &mut clock());
    let held_elsewhere = held_elsewhere.unwrap_err();
    assert!(held_elsewhere.contains(&format!("unit {} running", unit(1))));
    assert!(!held_elsewhere.contains(&format!("unit {} running", unit(2))));

    let mut stuck = Placed::of(listed());
    stuck.stuck = true;
    let late = unslept(STATE, &mut stuck, &mut clock()).unwrap_err();
    assert!(
        late.starts_with("a unit of the cycle stayed active past the limit; "),
        "{late}"
    );
    named(&late);
    assert_eq!(stuck.stopped, [unit(1), unit(5)], "one request a unit");
    assert_eq!(stuck.read.len(), 6, "one read a unit across the listings");
}

#[test]
fn a_unit_gone_behind_its_refused_read_is_no_unit_left_running() {
    let scratch = Scratch::new();
    let base = base(scratch.path());
    let (own, gone, stays) = (
        unit_name(&base, 1),
        unit_name(&base, 2),
        unit_name(&base, 3),
    );
    let left = format!("stop left the unit {stays} running: it states no KESTRIKE_CELL_STATE_ID");
    let held = launched_at(STATE);
    // The clock reads the count of listings, so a pause behind listing `n` is what is left of the limit there.
    let list = || "list".to_owned();
    let pause = |left_us: u64| format!("pause {:?}", Duration::from_micros(left_us));
    let read_of = |unit: &String| format!("read {unit}");
    let stop_of = |unit: &String| format!("stop {unit}");
    type Row<'r> = (
        &'r str,
        &'r [&'r [&'r String]],
        &'r [(&'r String, &'r str)],
        u64,
        Result<bool, String>,
        Vec<String>,
    );
    let listed_late = format!("the cycle's units were listed at or past the limit; {left}");
    let rows: [Row<'_>; 8] = [
        (
            "a unit unloaded at its read",
            &[&[&gone], &[]],
            &[(&gone, "")],
            3,
            Ok(false),
            vec![list(), read_of(&gone), pause(2), list()],
        ),
        (
            "the same unit read ahead of its end",
            &[&[&gone], &[]],
            &[(&gone, held.as_str())],
            3,
            Ok(true),
            vec![list(), read_of(&gone), stop_of(&gone), pause(2), list()],
        ),
        (
            "beside a unit it stops",
            &[&[&own, &gone], &[]],
            &[(&own, held.as_str()), (&gone, "")],
            3,
            Ok(true),
            vec![
                list(),
                read_of(&own),
                stop_of(&own),
                read_of(&gone),
                pause(2),
                list(),
            ],
        ),
        (
            "a refused unit still listed",
            &[&[&stays], &[&stays]],
            &[(&stays, "")],
            3,
            Err(left.clone()),
            vec![list(), read_of(&stays), pause(2), list()],
        ),
        (
            "beside a refused unit still listed",
            &[&[&gone, &stays], &[&stays]],
            &[(&gone, ""), (&stays, "")],
            3,
            Err(left.clone()),
            vec![list(), read_of(&gone), read_of(&stays), pause(2), list()],
        ),
        (
            "a refused unit still listed at the limit",
            &[&[&stays], &[&stays]],
            &[(&stays, "")],
            2,
            Err(listed_late),
            vec![list(), read_of(&stays), pause(1), list()],
        ),
        (
            "a refused unit that the listing at the limit first omits",
            &[&[&gone], &[]],
            &[(&gone, "")],
            2,
            Err("the cycle's units were listed at or past the limit".to_owned()),
            vec![list(), read_of(&gone), pause(1), list()],
        ),
        (
            "a gone unit at the limit",
            &[&[&own, &gone], &[&own], &[&own]],
            &[(&own, held.as_str()), (&gone, "")],
            3,
            Err("a unit of the cycle stayed active past the limit".to_owned()),
            vec![
                list(),
                read_of(&own),
                stop_of(&own),
                read_of(&gone),
                pause(2),
                list(),
                pause(1),
                list(),
            ],
        ),
    ];
    for (what, listings, launches, limit_us, outcome, log) in rows {
        let mut units = Scripted::of(listings, launches);
        assert_eq!(units.ended_within(&base, limit_us), outcome, "{what}");
        assert_eq!(*units.log.borrow(), log, "{what}");
        assert!(units.listings.is_empty(), "{what}: each scripted listing");
        assert!(units.launches.is_empty(), "{what}: each scripted read");
    }
    let (list, pause) = (list(), format!("pause {POLL:?}"));
    let read = format!("read {stays}");
    let mut unnamed = Scripted::of(&[&[&stays]], &[(&stays, "")]);
    let row = Live {
        unit: "loaded inactive dead".to_owned(),
        state: None,
        named: false,
    };
    unnamed.listings.push_back(Ok(vec![row]));
    let refusal =
        "the units' listing holds a row that names no unit of the cycle: loaded inactive dead";
    let unread = unnamed.ended(&base);
    assert_eq!(
        unread,
        Err(format!("{refusal}; {left}")),
        "a row that may be the unit"
    );
    assert_eq!(
        *unnamed.log.borrow(),
        [&list, &read, &pause, &list].map(String::clone)
    );
    let mut unlisted = Scripted::of(&[&[&stays]], &[(&stays, "")]);
    let unread = unlisted.ended(&base);
    assert_eq!(
        unread,
        Err(format!("{UNSCRIPTED}; {left}")),
        "a failed listing"
    );
    assert_eq!(
        *unlisted.log.borrow(),
        [&list, &read, &pause, &list].map(String::clone)
    );
    let mut failing = Scripted::of(
        &[&[&gone], &[&own]],
        &[(&gone, ""), (&own, &launched_at(STATE))],
    );
    let failed = format!("systemctl stop {own}: exit status: 1");
    failing.stops.push((own.clone(), Err(failed)));
    let refused = failing.ended(&base);
    assert_eq!(
        refused,
        Err(format!("systemctl stop {own}: exit status: 1")),
        "a failed stop request"
    );
    let log = [
        &list,
        &format!("read {gone}"),
        &pause,
        &list,
        &format!("read {own}"),
        &format!("stop {own}"),
    ];
    assert_eq!(*failing.log.borrow(), log.map(String::clone));
}

const UNSCRIPTED: &str = "the stand-in holds no further listing";

#[derive(Default)]
struct Scripted {
    listings: std::collections::VecDeque<Result<Vec<Live>, String>>,
    launches: Vec<(String, String)>,
    stops: Vec<(String, Result<Stopped, String>)>,
    log: Rc<RefCell<Vec<String>>>,
    listed: Rc<Cell<u64>>,
}

impl Scripted {
    fn of(listings: &[&[&String]], launches: &[(&String, &str)]) -> Self {
        let row = |unit: &&String| Live {
            unit: (*unit).clone(),
            state: Some("active".to_owned()),
            named: true,
        };
        let listing = |listed: &&[&String]| Ok(listed.iter().map(row).collect());
        let launch =
            |(unit, environment): &(&String, &str)| ((*unit).clone(), (*environment).to_owned());
        Self {
            listings: listings.iter().map(listing).collect(),
            launches: launches.iter().map(launch).collect(),
            ..Self::default()
        }
    }

    fn ended(&mut self, base: &super::inputs::Base) -> Result<bool, String> {
        self.ended_within(base, u64::MAX)
    }

    fn ended_within(&mut self, base: &super::inputs::Base, limit_us: u64) -> Result<bool, String> {
        let (log, listed) = (Rc::clone(&self.log), Rc::clone(&self.listed));
        let mut pause = |pause: Duration| log.borrow_mut().push(format!("pause {pause:?}"));
        let mut listings = || Some(listed.get());
        ended_by(base, STATE, self, (&mut listings, limit_us), &mut pause)
    }
}

impl Units for Scripted {
    fn active(&mut self, _: &str, _: u64) -> Result<Vec<Live>, String> {
        self.log.borrow_mut().push("list".to_owned());
        self.listed.set(self.listed.get() + 1);
        let next = self.listings.pop_front();
        next.unwrap_or_else(|| Err(UNSCRIPTED.to_owned()))
    }

    fn stop(&mut self, unit: &str, _: u64) -> Result<Stopped, String> {
        self.log.borrow_mut().push(format!("stop {unit}"));
        match self.stops.iter().position(|(stopped, _)| stopped == unit) {
            Some(at) => self.stops.remove(at).1,
            None => Ok(Stopped::Ended),
        }
    }

    fn launched_over(&mut self, unit: &str, state: (u64, u64), _: u64) -> Result<(), String> {
        self.log.borrow_mut().push(format!("read {unit}"));
        let at = self.launches.iter().position(|(read, _)| read == unit);
        let (_, environment) = self.launches.remove(at.expect("a scripted read"));
        stated_over(&environment, state)
    }
}

/// The second listing reaches the limit and is the first to show `own`. The queued reply for `own` verifies that `ended_by` returns the limit's error after listing `own` and before reading its launch state.
#[test]
fn a_unit_first_listed_at_the_limit_is_neither_read_nor_asked_to_stop() {
    let scratch = Scratch::new();
    let base = base(scratch.path());
    let (own, gone) = (unit_name(&base, 1), unit_name(&base, 2));
    let held = launched_at(STATE);
    let launches = [(&gone, ""), (&own, held.as_str())];
    let mut units = Scripted::of(&[&[&gone], &[&own]], &launches);
    assert_eq!(
        units.ended_within(&base, 2),
        Err("a unit of the cycle stayed active past the limit".to_owned())
    );
    // The first listing reads 1 of the limit's 2 us, so the pause is the 1 us that is left.
    let left = Duration::from_micros(1);
    let (list, pause) = ("list".to_owned(), format!("pause {left:?}"));
    let log = [&list, &format!("read {gone}"), &pause, &list];
    assert_eq!(*units.log.borrow(), log.map(String::clone));
    assert!(units.listings.is_empty(), "each scripted listing");
    assert_eq!(units.launches, [(own, held)], "the late unit's reply");
}

#[test]
fn a_stopped_name_that_leaves_the_listing_and_returns_is_read_again() {
    let scratch = Scratch::new();
    let base = base(scratch.path());
    let (named, other) = (unit_name(&base, 1), unit_name(&base, 2));
    let (own, foreign) = (launched_at(STATE), launched_at((STATE.0, STATE.1 + 1)));
    let refused = format!(
        "stop left the unit {named} running: its KESTRIKE_CELL_STATE_ID names another state directory, \"64768:78\""
    );
    let (list, pause) = ("list".to_owned(), format!("pause {POLL:?}"));
    let (read, stop) = (format!("read {named}"), format!("stop {named}"));
    let read_other = format!("read {other}");
    let first = [
        &list,
        &read,
        &stop,
        &pause,
        &list,
        &read_other,
        &pause,
        &list,
        &read,
    ];
    let rows = [
        (
            "a replacement over another directory",
            foreign.as_str(),
            &[&named][..],
            Err(refused),
            vec![&pause, &list],
        ),
        (
            "a replacement over the held directory",
            own.as_str(),
            &[][..],
            Ok(true),
            vec![&stop, &pause, &list],
        ),
    ];
    for (what, replacement, last, outcome, behind) in rows {
        let launches = [
            (&named, own.as_str()),
            (&other, foreign.as_str()),
            (&named, replacement),
        ];
        let mut units = Scripted::of(&[&[&named], &[&other], &[&named], last], &launches);
        assert_eq!(units.ended(&base), outcome, "{what}");
        let log: Vec<String> = first.into_iter().chain(behind).cloned().collect();
        assert_eq!(*units.log.borrow(), log, "{what}");
    }
}

#[test]
fn a_refused_name_that_leaves_the_listing_and_returns_is_read_again() {
    let scratch = Scratch::new();
    let base = base(scratch.path());
    let (own, named) = (unit_name(&base, 1), unit_name(&base, 2));
    let (held, foreign) = (launched_at(STATE), launched_at((STATE.0, STATE.1 + 1)));
    let listings: [&[&String]; 4] = [&[&own, &named], &[&own], &[&own, &named], &[&named]];
    let launches = [
        (&own, held.as_str()),
        (&named, UNSTATED),
        (&named, foreign.as_str()),
    ];
    let mut units = Scripted::of(&listings, &launches);
    let refused = format!(
        "stop left the unit {named} running: its KESTRIKE_CELL_STATE_ID names another state directory, \"64768:78\""
    );
    assert_eq!(units.ended(&base), Err(refused), "the second read's reason");
    let (list, pause) = ("list".to_owned(), format!("pause {POLL:?}"));
    let read = format!("read {named}");
    let log = [
        &list,
        &format!("read {own}"),
        &format!("stop {own}"),
        &read,
        &pause,
        &list,
        &pause,
        &list,
        &read,
        &pause,
        &list,
    ];
    assert_eq!(*units.log.borrow(), log.map(String::clone));
}

#[test]
fn of_two_stopped_names_the_one_that_leaves_the_listing_and_returns_is_read_again() {
    let scratch = Scratch::new();
    let base = base(scratch.path());
    let (left, stayed) = (unit_name(&base, 1), unit_name(&base, 2));
    let held = launched_at(STATE);
    let listings: [&[&String]; 4] = [&[&left, &stayed], &[&stayed], &[&left, &stayed], &[]];
    let launches = [
        (&left, held.as_str()),
        (&stayed, held.as_str()),
        (&left, held.as_str()),
    ];
    let mut units = Scripted::of(&listings, &launches);
    assert_eq!(units.ended(&base), Ok(true));
    let (list, pause) = ("list".to_owned(), format!("pause {POLL:?}"));
    let (read, stop) = (format!("read {left}"), format!("stop {left}"));
    let log = [
        &list,
        &read,
        &stop,
        &format!("read {stayed}"),
        &format!("stop {stayed}"),
        &pause,
        &list,
        &pause,
        &list,
        &read,
        &stop,
        &pause,
        &list,
    ];
    assert_eq!(*units.log.borrow(), log.map(String::clone));
}

#[test]
fn ended_sleeps_one_poll_between_two_listings() {
    let scratch = Scratch::new();
    let base = base(scratch.path());
    let own = unit_name(&base, 1);
    let mut units = Placed::of(vec![(own.clone(), Ok(launched_at(STATE)))]);
    let mut read_at = Vec::new();
    let mut stamped = || {
        read_at.push(Instant::now());
        u64::try_from(read_at.len()).ok()
    };
    let ended_now = ended(&base, STATE, &mut units, (&mut stamped, u64::MAX));
    assert_eq!(ended_now, Ok(true));
    assert_eq!((units.stopped.clone(), units.listings), (vec![own], 2));
    assert_eq!(read_at.len(), 2, "one reading behind each listing");
    let apart = read_at[1].duration_since(read_at[0]);
    assert!(apart >= POLL, "two listings {apart:?} apart");
}

/// A pause of a whole poll where less of the limit is left sleeps past the limit.
#[test]
fn ended_pauses_for_what_is_left_of_its_limit_where_that_is_less_than_a_poll() {
    let scratch = Scratch::new();
    let base = base(scratch.path());
    let gone = unit_name(&base, 2);
    // The clock reads 1 us behind the first listing.
    let rows = [
        (20_001, Duration::from_millis(20)),
        (50_001, POLL),
        (u64::MAX, POLL),
    ];
    for (limit_us, slept) in rows {
        let mut units = Scripted::of(&[&[&gone], &[]], &[(&gone, "")]);
        assert_eq!(units.ended_within(&base, limit_us), Ok(false), "{limit_us}");
        let log = [
            "list".to_owned(),
            format!("read {gone}"),
            format!("pause {slept:?}"),
            "list".to_owned(),
        ];
        assert_eq!(*units.log.borrow(), log, "{limit_us}");
    }
}

#[test]
fn a_name_whose_stop_answers_not_loaded_is_read_again_at_the_next_listing() {
    let scratch = Scratch::new();
    let base = base(scratch.path());
    let (named, other) = (unit_name(&base, 1), unit_name(&base, 2));
    let (own, foreign) = (launched_at(STATE), launched_at((STATE.0, STATE.1 + 1)));
    let ended_behind = |absent: usize, listings: &[&[&String]], launches: &[(&String, &str)]| {
        let mut units = Scripted::of(listings, launches);
        let absent = std::iter::repeat_n((named.clone(), Ok(Stopped::Absent)), absent);
        units.stops.extend(absent);
        let outcome = units.ended(&base);
        let log = units.log.borrow().clone();
        assert_eq!(units.stops, [], "each scripted answer");
        (outcome, log)
    };
    let ended =
        |listings: &[&[&String]], launches: &[(&String, &str)]| ended_behind(1, listings, launches);
    let (list, pause) = ("list".to_owned(), format!("pause {POLL:?}"));
    let (read, stop) = (format!("read {named}"), format!("stop {named}"));

    let (outcome, log) = ended(
        &[&[&named], &[&named], &[&named]],
        &[(&named, own.as_str()), (&named, foreign.as_str())],
    );
    let refused = format!(
        "stop left the unit {named} running: its KESTRIKE_CELL_STATE_ID names another state directory, \"64768:78\""
    );
    let what = "a replacement over another directory";
    assert_eq!(outcome, Err(refused.clone()), "{what}");
    let read_twice = [&list, &read, &stop, &pause, &list, &read, &pause, &list];
    assert_eq!(log, read_twice.map(String::clone), "{what}");

    let (outcome, log) = ended(
        &[&[&named], &[&named], &[]],
        &[(&named, own.as_str()), (&named, own.as_str())],
    );
    let what = "a replacement over the held directory";
    assert_eq!(outcome, Ok(true), "{what}");
    let stopped_twice = [
        &list, &read, &stop, &pause, &list, &read, &stop, &pause, &list,
    ];
    assert_eq!(log, stopped_twice.map(String::clone), "{what}");

    let launches = [(&named, own.as_str()), (&named, own.as_str())];
    let (outcome, log) = ended_behind(2, &[&[&named], &[&named], &[]], &launches);
    let what = "a listed name that answers not loaded twice";
    assert_eq!(outcome, Ok(false), "{what}");
    assert_eq!(log, stopped_twice.map(String::clone), "{what}");

    let (outcome, log) = ended(&[&[&named], &[]], &[(&named, own.as_str())]);
    assert_eq!(outcome, Ok(false), "a not-loaded answer ends no unit");
    let once = [&list, &read, &stop, &pause, &list];
    assert_eq!(
        log,
        once.map(String::clone),
        "a not-loaded answer ends no unit"
    );

    let (outcome, log) = ended(
        &[&[&other, &named], &[]],
        &[(&other, own.as_str()), (&named, own.as_str())],
    );
    let what = "a not-loaded answer behind a unit it ended";
    assert_eq!(outcome, Ok(true), "{what}");
    let (read_other, stop_other) = (format!("read {other}"), format!("stop {other}"));
    let both = [&list, &read_other, &stop_other, &read, &stop, &pause, &list];
    assert_eq!(log, both.map(String::clone), "{what}");

    let (outcome, log) = ended(
        &[&[&named, &other], &[]],
        &[(&named, own.as_str()), (&other, own.as_str())],
    );
    let what = "a not-loaded answer ahead of another unit of its listing";
    assert_eq!(outcome, Ok(true), "{what}");
    let ahead = [&list, &read, &stop, &read_other, &stop_other, &pause, &list];
    assert_eq!(log, ahead.map(String::clone), "{what}");

    let launches = [
        (&other, own.as_str()),
        (&named, own.as_str()),
        (&named, foreign.as_str()),
    ];
    let (outcome, log) = ended(&[&[&other, &named], &[&named], &[&named]], &launches);
    let what = "the not-loaded name listed again behind the other unit's end";
    assert_eq!(outcome, Err(refused), "{what}");
    let again = [
        &list,
        &read_other,
        &stop_other,
        &read,
        &stop,
        &pause,
        &list,
        &read,
        &pause,
        &list,
    ];
    assert_eq!(log, again.map(String::clone), "{what}");
}
#[test]
fn the_units_of_systemd_read_a_unit_s_launch_from_the_environment_systemctl_shows() {
    let source = include_str!("units.rs");
    let tokens = |text: &str| crate::oracle::guard_tests::tokens(text).concat();
    let units = &source[source.find("\nimpl Units for Systemd {").unwrap()..];
    let from = &units[units.find("\n    fn launched_over(").unwrap()..];
    let raw = &from[..from.find("\n    }\n").unwrap()];
    let body = concat!(
        "fnlaunched_over(&mutself,unit:&str,state:(u64,u64),limit_us:u64,)->Result<(),String>{",
        "matchself.ran(\"\",&show_words(unit),(true,limit_us))?{",
        "(status,text)ifstatus.success()=>stated_over(&text,state),",
        "(status,_)=>Err(format!(\"\")),}",
    );
    assert_eq!(tokens(raw), body);
    let literals: Vec<&str> = raw.split('"').skip(1).step_by(2).collect();
    assert_eq!(literals, ["systemctl", "systemctl show {unit}: {status}"]);
    let ended = &source[source.find("\npub(crate) fn ended_by(").unwrap()..];
    let ended = &ended[..ended.find("\n}\n").unwrap()];
    let read = ended.find("units.launched_over(&live.unit, state, limit_us)");
    let request = ended.find("units.stop(&live.unit, limit_us)");
    assert!(read.is_some() && read < request, "{ended}");
    assert_eq!(ended.matches("units.stop(").count(), 1, "{ended}");
}

/// What the stand-in manager holds of a unit: its `ActiveState`, its `SubState` and whether it shows a control
/// group for the unit. No unit of the stand-in has a job.
pub(crate) type Held = (&'static str, &'static str, bool);

pub(crate) const RUNS: Held = ("active", "running", true);
pub(crate) const STOPS: Held = ("deactivating", "stop-sigterm", true);
/// A unit whose stop the manager gave up: listed as failed, with its control group.
pub(crate) const GIVEN_UP: Held = ("failed", "failed", true);

/// A stand-in for the service manager and its `systemctl` over the units of a cycle, with a clock of its own in
/// microseconds, which the command under test reads as its clock. Each call takes `Manager::TICK` of that clock.
/// `rounds` holds the units of each census in turn, by name, and the last round stands for every later census;
/// a unit that a round leaves out is not loaded. The manager takes a stop request and a kill of a loaded unit,
/// which change nothing it holds, and answers one of a unit that is not loaded with exit 5. A loaded unit shows
/// an environment that states the directory `state`, which is `STATE` unless a case sets it, or the directory of
/// the next inode where `elsewhere` names the unit. As a `systemctl` of [`Systemd`] does, a call that comes at
/// or past its limit is not started.
pub(crate) struct Manager {
    pub(crate) now: Rc<Cell<u64>>,
    /// What the manager prints as its version, or why that query fails.
    pub(crate) version: Result<String, String>,
    rounds: Vec<Vec<(&'static str, Held)>>,
    /// The state directory that a loaded unit's environment states.
    pub(crate) state: (u64, u64),
    /// The units whose environment states another state directory than `state`.
    pub(crate) elsewhere: Vec<&'static str>,
    /// The count of the censuses that began.
    begun: usize,
    /// Whether a call with these words exits 1.
    pub(crate) fails: fn(&[String]) -> bool,
    /// The words of each call the manager took.
    pub(crate) seen: Vec<String>,
}

impl Manager {
    pub(crate) const TICK: u64 = 10;

    pub(crate) fn of(rounds: Vec<Vec<(&'static str, Held)>>) -> Self {
        Self {
            now: Rc::new(Cell::new(0)),
            version: Ok("252.23-16.amzn2023\n".to_owned()),
            rounds,
            state: STATE,
            elsewhere: Vec::new(),
            begun: 0,
            fails: |_| false,
            seen: Vec::new(),
        }
    }

    /// The calls the manager took whose first word is `word`.
    pub(crate) fn saw(&self, word: &str) -> Vec<&str> {
        let first = |call: &&str| call.split(' ').next() == Some(word);
        self.seen.iter().map(String::as_str).filter(first).collect()
    }

    /// One `systemctl` with `words` under the limit `limit_us`: its exit status and what it prints.
    fn systemctl(&mut self, words: &[String], limit_us: u64) -> Result<(i32, String), String> {
        let at = self.now.get();
        if at >= limit_us {
            return Err("systemctl: the limit passed ahead of its start".to_owned());
        }
        self.now.set(at + Self::TICK);
        self.seen.push(words.join(" "));
        if (self.fails)(words) {
            return Ok((1, String::new()));
        }
        self.begun += usize::from(words[0] == "list-jobs");
        let round = &self.rounds[self.begun.clamp(1, self.rounds.len()) - 1];
        let asks = |name: &str| words.contains(&format!("--property={name}"));
        let named = words.last().and_then(|word| word.strip_suffix(".service"));
        let held = round.iter().find(|(unit, _)| Some(*unit) == named);
        let held = held.map(|(_, held)| *held);
        let row = |(unit, (active, sub, _)): &(&str, Held)| {
            format!("{unit}.service loaded {active} {sub} the owner\n")
        };
        let printed = match words[0].as_str() {
            "list-jobs" => String::new(),
            "list-units" => round.iter().map(row).collect(),
            "show" if asks("Version") => return self.version.clone().map(|text| (0, text)),
            "show" if asks("Environment") => {
                let other = named.is_some_and(|unit| self.elsewhere.contains(&unit));
                let state = (self.state.0, self.state.1 + u64::from(other));
                held.map(|_| launched_at(state)).unwrap_or_default()
            }
            "show" => {
                let (active, sub, group) = held.unwrap_or(("inactive", "dead", false));
                let group = named.filter(|_| group);
                let group = group.map_or(String::new(), |name| {
                    format!("/system.slice/{name}.service")
                });
                format!("ControlGroup={group}\nActiveState={active}\nSubState={sub}\nJob=\n")
            }
            "stop" | "kill" if held.is_none() => return Ok((5, String::new())),
            "stop" | "kill" => String::new(),
            other => panic!("the stand-in manager holds no {other}"),
        };
        Ok((0, printed))
    }
}

impl Units for Manager {
    fn active(&mut self, prefix: &str, limit_us: u64) -> Result<Vec<Live>, String> {
        census(prefix, |name, words| {
            match self.systemctl(words, limit_us)? {
                (0, text) => Ok(text),
                (status, _) => Err(format!("{name}: exit status: {status}")),
            }
        })
    }

    fn stop(&mut self, unit: &str, limit_us: u64) -> Result<Stopped, String> {
        let (status, _) = self.systemctl(&stop_words(unit), limit_us)?;
        Ok(if status == 0 {
            Stopped::Ended
        } else {
            Stopped::Absent
        })
    }

    fn launched_over(
        &mut self,
        unit: &str,
        state: (u64, u64),
        limit_us: u64,
    ) -> Result<(), String> {
        match self.systemctl(&show_words(unit), limit_us)? {
            (0, shown) => stated_over(&shown, state),
            (status, _) => Err(format!("systemctl show {unit}: exit status: {status}")),
        }
    }

    fn version(&mut self) -> Result<String, String> {
        let words = ["show", "--property=Version", "--value"].map(str::to_owned);
        self.systemctl(&words, u64::MAX).map(|(_, text)| text)
    }
}

/// A unit that the units' listing shows in an ended state is in the census as its one `show` reads it: gone
/// where it has neither a control group nor a job, given up where it has a group and no job, and a unit that may
/// run, listed with what was read, where it has a job or reads in another state. The census asks each such
/// unit's state, group and job in one `show` and takes each by its name, whatever the order of the lines and
/// whatever stands beside them. A row in another state, a row of another cycle and a row that names no unit get
/// no `show`. A `show` that states one of the four in no one line fails the census, and so does a `show` that
/// fails: neither reads as a unit that is gone.
#[test]
fn a_unit_listed_as_ended_is_in_the_census_as_its_one_show_reads_its_state_its_group_and_its_job() {
    let prefix = "made-run-1-4-";
    let units = "made-run-1-4-1.service loaded failed failed the owner\n\
                 made-run-1-4-2.service loaded inactive dead the owner\n\
                 made-run-1-4-3.service loaded active running the owner\n\
                 made-run-1-4-4.service loaded failed failed the owner\n\
                 made-run-1-4-5.service loaded inactive dead the owner\n\
                 made-run-1-4-6.service loaded inactive dead the owner\n\
                 made-run-1-4-7.service loaded inactive dead the owner\n\
                 made-run-1-4-8.service loaded failed dead the owner\n\
                 made-run-1-4-9.service loaded failed failed the owner\n\
                 other-run-1-4-1.service loaded failed failed another\n\
                 a row that names no unit\n";
    let group = "ControlGroup=/system.slice/made-run-1-4.service";
    let shows = RefCell::new(vec![
        (
            1,
            format!("Job=\n{group}\nSubState=failed\nActiveState=failed\n"),
        ),
        (
            2,
            "ControlGroup=\nActiveState=inactive\nSubState=dead\nJob=\n".to_owned(),
        ),
        (
            4,
            format!("ActiveState=failed\nSubState=failed\n{group}\nJob=77\n"),
        ),
        (
            5,
            format!("SubState=start\nActiveState=activating\nJob=78\n{group}\n"),
        ),
        (
            6,
            "ActiveState=inactive\nSubState=dead\nControlGroup=\nJob=79\n".to_owned(),
        ),
        (
            7,
            format!(
                "JobTimeoutUSec=infinity\n{group}\nActiveState=inactive\nSubState=dead\nJob=\n"
            ),
        ),
        (
            9,
            "ControlGroup=\nActiveState=failed\nSubState=failed\nJob=\n".to_owned(),
        ),
    ]);
    let (jobs, asked) = (Cell::new(""), RefCell::new(Vec::new()));
    let listed = |name: &str, words: &[String]| match words[0].as_str() {
        "list-units" => Ok(units.to_owned()),
        "list-jobs" => Ok(jobs.get().to_owned()),
        _ => {
            asked.borrow_mut().push((name.to_owned(), words.join(" ")));
            let shows = shows.borrow();
            let of =
                |(ordinal, _): &&(u32, String)| name == format!("systemctl show {prefix}{ordinal}");
            Ok(shows
                .iter()
                .find(of)
                .expect("a show of an ended unit")
                .1
                .clone())
        }
    };
    let row = |ordinal: u32, state: &str| Live {
        unit: format!("{prefix}{ordinal}"),
        state: Some(state.to_owned()),
        named: true,
    };
    let unnamed = Live {
        unit: "a row that names no unit".to_owned(),
        state: None,
        named: false,
    };
    let census_of_eight = [
        row(3, "active"),
        row(8, "failed"),
        unnamed,
        row(1, "failed with a control group and no job"),
        row(4, "failed with the job 77"),
        row(5, "activating"),
        row(6, "inactive with the job 79"),
        row(7, "inactive with a control group and no job"),
    ];
    let live = census(prefix, listed).unwrap();
    assert_eq!(live, census_of_eight);
    assert!(live[3].may_be("made-run-1-4-1"), "a unit given up may run");
    let shown = "made-run-1-4-1 in state failed with a control group and no job";
    assert_eq!(live[3].to_string(), shown);
    let one = |ordinal: u32| {
        let properties =
            "--property=ActiveState --property=SubState --property=ControlGroup --property=Job";
        (
            format!("systemctl show {prefix}{ordinal}"),
            format!("show {properties} -- {prefix}{ordinal}.service"),
        )
    };
    let each = [1, 2, 4, 5, 6, 7, 9].map(one);
    assert_eq!(*asked.borrow(), each, "one show of each ended unit");

    jobs.set("77 made-run-1-4-1.service stop running\n");
    let merged = census(prefix, listed);
    assert_eq!(merged, Ok(census_of_eight.to_vec()), "a job of that unit");
    jobs.set("");
    let lacking = "systemctl show made-run-1-4-1: no one line of Job";
    shows.borrow_mut()[0].1 = format!("ActiveState=failed\nSubState=failed\n{group}\n");
    let unread = census(prefix, listed);
    assert_eq!(unread, Err(lacking.to_owned()), "a show with no job line");
    let twice = "systemctl show made-run-1-4-1: no one line of ControlGroup";
    shows.borrow_mut()[0].1 =
        format!("ActiveState=failed\nSubState=failed\n{group}\n{group}\nJob=\n");
    let unread = census(prefix, listed);
    assert_eq!(unread, Err(twice.to_owned()), "a show with two group lines");
    let failed = |name: &str, words: &[String]| match words[0].as_str() {
        "list-units" => Ok(units.to_owned()),
        "list-jobs" => Ok(String::new()),
        _ => Err(format!("{name}: exit status: 1")),
    };
    let unshown = Err("systemctl show made-run-1-4-1: exit status: 1".to_owned());
    assert_eq!(census(prefix, failed), unshown, "a show that fails");
}

/// What a stop says of a unit that the service manager gave up.
pub(crate) fn given_up(unit: &str) -> String {
    format!("the service manager lists the unit {unit} as ended and still shows its control group")
}

/// `ended_by` over the stand-in manager, on the manager's clock, which each pause moves on.
fn stopped_under(manager: &mut Manager, limit_us: u64) -> Result<bool, String> {
    let scratch = Scratch::new();
    let base = base(scratch.path());
    let (now, paused) = (Rc::clone(&manager.now), Rc::clone(&manager.now));
    let mut clock = || Some(now.get());
    let mut pause = |pause: Duration| {
        let pause = u64::try_from(pause.as_micros()).unwrap();
        paused.set(paused.get() + pause);
    };
    ended_by(&base, STATE, manager, (&mut clock, limit_us), &mut pause)
}

/// A stop reads the launch of a unit that the service manager gave up once, as it reads each listed unit's, and
/// sends the unit no request. A unit of the held state directory is named as given up, and the stop fails
/// where it waits for no other unit. It does so for a unit it meets given up, beside a unit it stops, and for a
/// unit that its own request met running and that the manager then gave up: that unit is waited for no longer
/// and gets no second read and no second request. A given-up unit of another state directory, and one whose
/// environment does not read, is named with that reason as a unit that stays running is. Ahead of the read no
/// word names the unit. A unit that leaves the listing is named no longer, and one that runs again is asked
/// with no second read.
#[test]
fn a_stop_sends_a_unit_the_manager_gave_up_no_request_names_it_and_fails() {
    let (own, other) = ("made-run-1-4-1", "made-run-1-4-2");
    let state =
        "show --property=ActiveState --property=SubState --property=ControlGroup --property=Job";
    let a_census = |shown: &[&str]| {
        let jobs = "list-jobs --plain --no-legend --full -- made-run-1-4-*".to_owned();
        let units = "list-units --all --plain --no-legend --full --type=service -- made-run-1-4-*";
        let shows = shown
            .iter()
            .map(|unit| format!("{state} -- {unit}.service"));
        let calls = [jobs, units.to_owned()].into_iter().chain(shows);
        calls.collect::<Vec<String>>()
    };
    let launch = |unit: &str| format!("show --property=Environment --value -- {unit}.service");
    let request = |unit: &str| format!("stop -- {unit}.service");
    let (far, given) = (u64::MAX, || vec![(own, GIVEN_UP)]);
    // A census of the given-up unit, the one read of its launch, and the census behind it.
    let read_once = || {
        let calls = a_census(&[own]).into_iter().chain([launch(own)]);
        calls.chain(a_census(&[own])).collect::<Vec<String>>()
    };

    let mut alone = Manager::of(vec![given()]);
    assert_eq!(stopped_under(&mut alone, far), Err(given_up(own)));
    assert_eq!(alone.seen, read_once(), "one read and no request");

    let mut late = Manager::of(vec![given()]);
    let stayed = Err("a unit of the cycle stayed active past the limit".to_owned());
    assert_eq!(stopped_under(&mut late, 3 * Manager::TICK), stayed);
    assert_eq!(late.seen, a_census(&[own]), "no word ahead of the read");

    let mut foreign = Manager::of(vec![given()]);
    foreign.elsewhere = vec![own];
    let another = "its KESTRIKE_CELL_STATE_ID names another state directory, \"64768:78\"";
    let left = |why: &str| Err(format!("stop left the unit {own} running: {why}"));
    assert_eq!(stopped_under(&mut foreign, far), left(another));
    assert_eq!(foreign.seen, read_once(), "another state directory");

    let mut unread = Manager::of(vec![given()]);
    unread.fails = |words| words.contains(&"--property=Environment".to_owned());
    let no_read = format!("systemctl show {own}: exit status: 1");
    assert_eq!(stopped_under(&mut unread, far), left(&no_read));
    assert_eq!(
        unread.seen,
        read_once(),
        "an environment that does not read"
    );

    let mut beside = Manager::of(vec![vec![(own, GIVEN_UP), (other, RUNS)], given()]);
    assert_eq!(stopped_under(&mut beside, far), Err(given_up(own)));
    let calls: Vec<String> = (a_census(&[own]).into_iter())
        .chain([launch(other), request(other), launch(own)])
        .chain(a_census(&[own]))
        .collect();
    assert_eq!(beside.seen, calls, "the other unit alone is asked");

    let stopping = || vec![(own, GIVEN_UP), (other, RUNS)];
    let stays = vec![stopping(), vec![(own, GIVEN_UP), (other, STOPS)], given()];
    let mut counted = Manager::of(stays);
    assert_eq!(stopped_under(&mut counted, far), Err(given_up(own)));
    let reads = |manager: &Manager, unit: &str| {
        let read = launch(unit);
        manager.seen.iter().filter(|call| **call == read).count()
    };
    assert_eq!(reads(&counted, own), 1, "one read over three listings");
    assert_eq!(counted.saw("stop"), [request(other)]);

    let asked = vec![vec![(own, RUNS)], vec![(own, STOPS)], given()];
    let mut asked = Manager::of(asked);
    assert_eq!(stopped_under(&mut asked, far), Err(given_up(own)));
    assert_eq!(asked.saw("stop"), [request(own)], "one request");
    let shows = [launch(own), format!("{state} -- {own}.service")];
    assert_eq!(asked.saw("show"), shows, "no second read of its launch");
    assert_eq!(
        asked.saw("list-jobs").len(),
        3,
        "no wait for a unit given up"
    );

    let leaves = vec![stopping(), vec![(own, GIVEN_UP), (other, STOPS)], vec![]];
    let mut gone = Manager::of(leaves);
    assert_eq!(stopped_under(&mut gone, far), Ok(true), "a unit that left");
    assert_eq!(gone.saw("stop"), [request(other)]);

    let runs = vec![stopping(), vec![(own, RUNS), (other, STOPS)], vec![]];
    let mut again = Manager::of(runs);
    assert_eq!(
        stopped_under(&mut again, far),
        Ok(true),
        "a unit that runs again"
    );
    assert_eq!(again.saw("stop"), [request(other), request(own)]);
    assert_eq!(reads(&again, own), 1, "no second read ahead of its request");

    let mut unshown = Manager::of(vec![given()]);
    unshown.fails = |words| words.contains(&"--property=Job".to_owned());
    let failed = Err(format!("systemctl show {own}: exit status: 1"));
    assert_eq!(
        stopped_under(&mut unshown, far),
        failed,
        "a show that fails"
    );
    let mut cut = Manager::of(vec![given()]);
    let unstarted = Err("systemctl: the limit passed ahead of its start".to_owned());
    let at_the_show = 2 * Manager::TICK;
    assert_eq!(stopped_under(&mut cut, at_the_show), unstarted);
    assert_eq!(cut.seen, a_census(&[]), "the show is not started");
}

/// A start's wait for its open record takes its unit for one that may run while the service manager, which
/// gave the unit up, still shows a control group for it: the wait goes on to its limit and reads no record as
/// the record of an ended owner.
#[test]
fn a_start_waits_on_for_its_unit_while_the_manager_that_gave_it_up_shows_its_control_group() {
    let scratch = Scratch::new();
    let (dir, base) = (scratch.path(), base(scratch.path()));
    let unit = "made-run-1-4-1";
    assert_eq!(unit_name(&base, 1), unit);
    let mut manager = Manager::of(vec![vec![(unit, GIVEN_UP)]]);
    let (now, paused) = (Rc::clone(&manager.now), Rc::clone(&manager.now));
    let mut clock = || Some(now.get());
    let mut pause = |pause: Duration| {
        let pause = u64::try_from(pause.as_micros()).unwrap();
        paused.set(paused.get() + pause);
    };
    let limit = 3 * u64::try_from(POLL.as_micros()).unwrap();
    let at = (dir, &base, 1);
    let waited = awaited_by(at, SNAPSHOT, &mut manager, (&mut clock, limit), &mut pause);
    let late = "the open record did not stand inside the limit".to_owned();
    assert_eq!(waited, Err(late));
    assert_eq!(manager.saw("list-units").len(), 3, "a listing each poll");
    assert_eq!(
        manager.saw("show").len(),
        3,
        "one show of the unit each listing"
    );
}

/// The units of systemd ask the service manager's version of one `systemctl show --property=Version --value`
/// and answer with what it prints, or with its status where it exits with another than 0.
#[test]
fn the_units_of_systemd_ask_the_manager_s_version_of_one_systemctl_show() {
    let source = include_str!("units.rs");
    let tokens = |text: &str| crate::oracle::guard_tests::tokens(text).concat();
    let units = &source[source.find("\nimpl Units for Systemd {").unwrap()..];
    let from = &units[units.find("\n    fn version(").unwrap()..];
    let raw = &from[..from.find("\n    }\n").unwrap()];
    let body = concat!(
        "fnversion(&mutself)->Result<String,String>{",
        "letwords=[\"\",\"\",\"\"].map(str::to_owned);",
        "matchself.ran(\"\",&words,(true,u64::MAX))?{",
        "(status,text)ifstatus.success()=>Ok(text),",
        "(status,_)=>Err(format!(\"\")),}",
    );
    assert_eq!(tokens(raw), body);
    let literals: Vec<&str> = raw.split('"').skip(1).step_by(2).collect();
    let query = ["show", "--property=Version", "--value", "systemctl"];
    assert_eq!(
        literals,
        [&query[..], &["systemctl show: {status}"]].concat()
    );
}
