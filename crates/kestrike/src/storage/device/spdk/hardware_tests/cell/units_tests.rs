use std::path::Path;

use super::exercise::{Ended, end_record, open_record, record_name, start_record};
use super::exercise_tests::base;
use super::owner::{OpenRecord, Opened};
use super::owner_tests::Scratch;
use super::state;
use super::units::{
    OWNER_CASE, Units, awaited, ended, list_words, live_units, run_words, stop_exit, stop_words,
    unit_name,
};

#[derive(Default)]
struct Fake {
    live: Vec<String>,
    stopped: Vec<String>,
    stuck: bool,
}

impl Units for Fake {
    fn active(&mut self, prefix: &str) -> Result<Vec<String>, String> {
        assert_eq!(prefix, "made-run-1-4-");
        Ok(self.live.clone())
    }

    fn run(&mut self, _: &[String]) -> Result<(), String> {
        Ok(())
    }

    fn stop(&mut self, unit: &str) -> Result<(), String> {
        self.stopped.push(unit.to_owned());
        if !self.stuck {
            self.live.retain(|live| live != unit);
        }
        Ok(())
    }
}

fn counting() -> impl FnMut() -> Option<u64> {
    let mut now = 0;
    move || {
        now += 1;
        Some(now)
    }
}

fn record(open: Opened) -> OpenRecord {
    OpenRecord {
        open,
        reason_code: "Open".to_owned(),
        generation: Some(3),
        session: Some((3 << 32) + 2),
        owner_file: false,
        fallback: false,
        unproven: false,
    }
}

fn publish(dir: &Path, kind: &str, ordinal: u64, line: &str) {
    state::publish(dir, &record_name(kind, ordinal), line.as_bytes()).unwrap();
}

#[test]
fn stop_exits_0_only_behind_a_clean_stop_on_record() {
    let scratch = Scratch::new();
    let (dir, base) = (scratch.path(), base(scratch.path()));
    assert_eq!(stop_exit(dir, &base, false), Ok(0));
    publish(
        dir,
        "start",
        1,
        &start_record(&base, 1, "boot", (5, None, None)),
    );
    assert_eq!(stop_exit(dir, &base, false), Ok(0));
    assert_eq!(stop_exit(dir, &base, true), Ok(1));
    publish(
        dir,
        "open",
        1,
        &open_record(&base, 1, &record(Opened::Cold)),
    );
    for ended_now in [true, false, false] {
        assert_eq!(stop_exit(dir, &base, ended_now), Ok(1), "a killed owner");
    }
    publish(dir, "end", 1, &end_record(1, Ended::Failed));
    assert_eq!(stop_exit(dir, &base, false), Ok(1));
    assert_eq!(stop_exit(dir, &base, true), Ok(1));
    publish(dir, "end", 1, &end_record(1, Ended::Clean));
    assert_eq!(stop_exit(dir, &base, true), Ok(0));
    assert_eq!(stop_exit(dir, &base, false), Ok(0));
    publish(
        dir,
        "start",
        2,
        &start_record(&base, 2, "boot", (9, None, None)),
    );
    assert_eq!(
        stop_exit(dir, &base, false),
        Ok(1),
        "the last start left no end record"
    );
    publish(
        dir,
        "open",
        2,
        &open_record(&base, 2, &record(Opened::Refused)),
    );
    publish(dir, "end", 2, &end_record(2, Ended::Failed));
    assert_eq!(stop_exit(dir, &base, false), Ok(1));
    publish(dir, "end", 2, &end_record(3, Ended::Clean));
    assert!(
        stop_exit(dir, &base, false).is_err(),
        "an end record of another ordinal"
    );
}

#[test]
fn the_waits_on_a_unit_end_with_the_record_the_units_end_or_the_limit() {
    let scratch = Scratch::new();
    let (dir, base) = (scratch.path(), base(scratch.path()));
    let unit = unit_name(&base, 1);
    assert_eq!(unit, "made-run-1-4-1");
    let mut units = Fake::default();
    let waited = awaited((dir, &base, 1), &mut units, (&mut counting(), u64::MAX));
    assert_eq!(waited, Ok(None));
    units.live = vec![unit.clone()];
    let waited = awaited((dir, &base, 1), &mut units, (&mut counting(), 3));
    assert!(waited.unwrap_err().contains("limit"));
    publish(
        dir,
        "open",
        1,
        &open_record(&base, 1, &record(Opened::Warm)),
    );
    let waited = awaited((dir, &base, 1), &mut units, (&mut counting(), u64::MAX));
    assert_eq!(waited.unwrap().unwrap().0.open, Opened::Warm);

    assert_eq!(
        ended(&base, &mut units, (&mut counting(), u64::MAX)),
        Ok(true)
    );
    assert_eq!(units.stopped, std::slice::from_ref(&unit));
    assert_eq!(
        ended(&base, &mut units, (&mut counting(), u64::MAX)),
        Ok(false)
    );
    assert_eq!(units.stopped.len(), 1);
    (units.live, units.stuck) = (vec![unit], true);
    assert!(ended(&base, &mut units, (&mut counting(), 3)).is_err());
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
    assert_eq!(
        live_units(listing, "made-run-1-4-"),
        ["made-run-1-4-1", "made-run-1-4-2"]
    );
    let unknown = "made-run-1-4-1.service loaded maintenance dead one\n";
    assert_eq!(live_units(unknown, "made-run-1-4-"), ["made-run-1-4-1"]);
    let short = "made-run-1-4-1.service loaded\n";
    assert_eq!(live_units(short, "made-run-1-4-"), ["made-run-1-4-1"]);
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
    assert_eq!(
        stop_words("-dash-1-4-1"),
        ["stop", "--", "-dash-1-4-1.service"]
    );
    let env = [("KESTRIKE_CELL_RUN".to_owned(), "made-run-1".to_owned())];
    let words = run_words("made-run-1-4-1", 60, &env, Path::new("/opt/kestrike-test"));
    assert_eq!(
        words,
        [
            "--unit=made-run-1-4-1",
            "--collect",
            "--quiet",
            "--property=LimitMEMLOCK=infinity",
            "--property=TimeoutStopSec=60",
            "--setenv=KESTRIKE_CELL_RUN=made-run-1",
            "/opt/kestrike-test",
            "--exact",
            OWNER_CASE,
            "--test-threads=1",
            "--ignored",
            "--nocapture",
        ]
    );
    assert!(OWNER_CASE.ends_with("::cell::commands::owner"));
}
