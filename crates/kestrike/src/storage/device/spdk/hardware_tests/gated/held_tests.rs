//! The held start and the case `fill`: the lines behind the trip record, and the ends with none.

use std::cell::Cell;
use std::ffi::OsString;
use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use serde_json::{Value, json};

use super::super::cell::binding::Binder;
use super::super::cell::commands::{self, opened_by, submitted};
use super::super::cell::exercise::{Exercise, record_name};
use super::super::cell::inputs::Launch;
use super::super::cell::measure::clock_us;
use super::super::cell::state;
use super::super::cell::tools::sha256_of;
use super::super::cell::units::{Live, Runner, Stopped, Units, Unlaunched, unit_name};
use super::check::{RETAINED_CODE, ended, resulted};
use super::commands::{Cased, reached};
use super::commands_tests::custody::{Cycle, WORKLOAD};
use super::held::{
    HOLD_STANDS, PATTERN, REFUSAL, RETAINED, Refusal, Tripping, fill_under, hold_of, refusal,
    refusal_noted, refused_end,
};
use super::hold::{Header, PIECE, TRIP, Trip, WRITES};
use super::instant::{Instant, WORDS};
use super::instants::Given;
use super::reading::{UNHELD, UNREAD, launched};

/// The units of one start. Its unit is listed as active while `live`. `listed` runs at each listing, with
/// the count of the listings so far and whether the unit is live, which it may change, and at a stop, with
/// the count 0, ahead of the unit's end.
struct Fake<'f> {
    unit: String,
    live: bool,
    listings: u32,
    stops: u32,
    listed: &'f mut dyn FnMut(u32, &mut bool),
}

impl Units for Fake<'_> {
    fn active(&mut self, _: &str, _: u64) -> Result<Vec<Live>, String> {
        self.listings += 1;
        (self.listed)(self.listings, &mut self.live);
        let live = self.live.then(|| Live {
            unit: self.unit.clone(),
            state: Some("active".to_owned()),
            named: true,
        });
        Ok(live.into_iter().collect())
    }

    fn stop(&mut self, _: &str, _: u64) -> Result<Stopped, String> {
        self.stops += 1;
        (self.listed)(0, &mut self.live);
        self.live = false;
        Ok(Stopped::Ended)
    }

    fn launched_over(&mut self, _: &str, _: (u64, u64), _: u64) -> Result<(), String> {
        Ok(())
    }
}

impl Runner for Fake<'_> {
    fn run(&mut self, _: &[String]) -> Result<(), Unlaunched> {
        Ok(())
    }

    fn deadline(&self) -> Result<u64, String> {
        Ok(clock_us().unwrap() + 20_000_000)
    }

    fn shows(&mut self, _: &str, _: &Path, _: u64, _: Option<&Launch>) -> Result<bool, String> {
        Ok(true)
    }
}

/// The trip record of a hold of `instant` by the tenure of the start `ordinal` of `cycle`, whose start
/// record's digest is `started`.
fn trip_of(cycle: &Cycle, ordinal: u64, started: String, instant: Instant) -> Trip {
    let base = cycle.base();
    Trip {
        of: Header {
            run: base.run,
            cycle: base.cycle,
            ordinal,
            started,
            instant,
        },
        kept: instant.keeps(),
        start: 8 * PIECE as u64,
        len: PIECE as u32,
        old: vec![sha256_of(&[0; PIECE])],
        new: vec![sha256_of(b"the held write's bytes")],
    }
}

/// Lays the hold of `trip` in `dir` as the wrapper leaves it: the writes record of the trip's tenure, here
/// its header alone, and the trip record behind it.
fn tripped_as(dir: &Path, trip: &Trip) {
    laid(dir, trip, Some(&trip.of));
}

/// Lays the trip record `trip` in `dir` beside a writes record of the header `of`, or beside none.
fn laid(dir: &Path, trip: &Trip, of: Option<&Header>) {
    let _ = std::fs::remove_file(dir.join(WRITES));
    if let Some(of) = of {
        std::fs::write(dir.join(WRITES), of.line()).unwrap();
    }
    state::publish(dir, TRIP, trip.line().as_bytes()).unwrap();
}

/// What one launch of a start of `cycle` gave: the reasons the cell's launch told, whether it released
/// the device, the units' stops, the start's exit and its output.
struct Launched {
    told: Vec<String>,
    released: bool,
    stops: u32,
    exit: i32,
    out: String,
}

/// `launched_over` runs the submission of the cell's own launch for the start `ordinal` of `cycle`, as
/// `commands::launched` does behind its bind, over [`Tripping`] and the units `listed` drives, and ends the
/// start as its command does. The start's record is published behind the making of the start's units, as
/// the cell's launch publishes it.
fn launched_over(
    cycle: &mut Cycle,
    ordinal: u64,
    listed: &mut dyn FnMut(u32, &mut bool),
) -> Launched {
    let base = cycle.base();
    let mut units = Fake {
        unit: unit_name(&base, ordinal),
        live: true,
        listings: 0,
        stops: 0,
        listed,
    };
    let binder = Cased(
        Binder::new(cycle.host.clone(), cycle.state.clone()),
        Given::default(),
    );
    let (released, mut printed) = (Cell::new(false), Vec::new());
    let mut tripping = Tripping::over(&mut units, &base);
    cycle.started(ordinal);
    let unopened = submitted(
        &cycle.var(),
        &binder,
        (&base, ordinal, "/the/test/executable", &"00".repeat(32)),
        &mut tripping,
        &clock_us,
        |opened| opened_by(opened, &mut printed),
        |_| {
            released.set(true);
            true
        },
    );
    let told = unopened.err().unwrap_or_default();
    let exit = tripping.ended(i32::from(!told.is_empty()), &mut printed);
    Launched {
        told,
        released: released.get(),
        stops: units.stops,
        exit,
        out: String::from_utf8(printed).unwrap(),
    }
}

/// A held start runs the cell's own launch. Its wait for the open record ends once the trip record of the
/// tenure it launched stands: the start prints `HELD` and the state's name, ends 0, stops no unit and
/// releases nothing, and no open record stands. With no trip record the launch ends as the cell's does: a
/// unit that ended with no open record is stopped for, the device is released and the start ends 1 with no
/// line. A trip record of another start's tenure, by its ordinal or by its start record, one beside the
/// writes record of another tenure and one beside none are none of this start's hold, and a later start of
/// the cycle prints no line for the hold of the first, which stands when it launches. A hold that comes to
/// stand behind the stop this start asked for is none it leaves its unit at: the launch ends as the cell's.
#[test]
fn a_held_start_prints_its_line_behind_its_tenure_s_trip_record_and_leaves_its_unit() {
    let mut cycle = Cycle::new();
    cycle.started(1);
    let dir = cycle.state.clone();
    let own = launched(&dir, 1).expect("the start's record");
    let held = trip_of(&cycle, 1, own.clone(), Instant::ActivationWrite);
    let entries = || {
        let names = std::fs::read_dir(&dir).unwrap();
        let mut names: Vec<_> = names.map(|entry| entry.unwrap().file_name()).collect();
        names.sort();
        names
    };
    let before = entries();
    // The hold comes to stand while the start waits: the unit is listed twice ahead of it.
    let launch = launched_over(&mut cycle, 1, &mut |listing, _| {
        if listing == 2 {
            tripped_as(&dir, &held);
        }
    });
    assert_eq!(launch.out, "\nHELD activation-write\n");
    assert_eq!((launch.exit, launch.stops, launch.released), (0, 0, false));
    let kept = "start releases nothing while the unit made-run-1-4-1 may run";
    assert_eq!(launch.told[0], HOLD_STANDS, "{:?}", launch.told);
    assert!(launch.told[1].contains(kept), "{:?}", launch.told);
    let (mut after, hold) = (entries(), [TRIP, WRITES]);
    after.retain(|name| !before.contains(name));
    assert_eq!(
        after, hold,
        "the launch left no record, an open record among them"
    );
    // The first start's hold stands: the cycle's second start launches a tenure of its own and prints no line.
    let ended = |listing: u32, live: &mut bool| *live = listing < 3;
    let unheld = |launch: Launched, what: &str| {
        assert_eq!(launch.out, "", "{what}");
        assert_eq!(
            (launch.exit, launch.stops, launch.released),
            (1, 1, true),
            "{what}"
        );
        assert_eq!(
            launch.told,
            ["the unit ended with no open record"],
            "{what}"
        );
    };
    unheld(
        launched_over(&mut cycle, 2, &mut { ended }),
        "a second start",
    );
    std::fs::remove_file(dir.join(record_name("start", 2))).unwrap();
    // No trip record: the unit ends with no open record, and the start ends as the cell's does.
    for name in [TRIP, WRITES] {
        std::fs::remove_file(dir.join(name)).unwrap();
    }
    let later = Header {
        ordinal: 2,
        ..held.of.clone()
    };
    let tenured = |trip: Trip| Some((trip.clone(), Some(trip.of)));
    let foreign = [
        ("no trip record", None),
        (
            "a trip record of another start",
            tenured(trip_of(&cycle, 2, own.clone(), Instant::ActivationWrite)),
        ),
        (
            "a trip record of another start record",
            tenured(trip_of(
                &cycle,
                1,
                sha256_of(b"another start 1"),
                Instant::ActivationWrite,
            )),
        ),
        (
            "beside another tenure's writes",
            Some((held.clone(), Some(later))),
        ),
        ("beside no writes record", Some((held.clone(), None))),
    ];
    for (what, hold) in foreign {
        if let Some((trip, beside)) = &hold {
            laid(&dir, trip, beside.as_ref());
        }
        unheld(launched_over(&mut cycle, 1, &mut { ended }), what);
    }
    // The start's own hold comes to stand at the stop the start asked for, behind a unit that ended.
    std::fs::remove_file(dir.join(TRIP)).unwrap();
    let stopped = launched_over(&mut cycle, 1, &mut |listing, live| {
        if listing == 0 {
            tripped_as(&dir, &held);
        }
        *live = listing < 3;
    });
    unheld(stopped, "a hold behind the start's stop");
}

/// The words of `cycle` with `instant` as the instant's word, under `arm` or with no arm's word.
fn words<'c>(
    cycle: &'c Cycle,
    arm: Option<&'static str>,
    instant: Instant,
) -> impl Fn(&str) -> Option<OsString> + 'c {
    let given = cycle.var();
    move |name| match name {
        "KESTRIKE_CELL_ARM" => arm.map(OsString::from),
        "KESTRIKE_CELL_INSTANT" => Some(OsString::from(instant.name())),
        name => given(name),
    }
}

/// The output of a fill, which notes that a write came: a case's fill waits for the line by it.
struct Noted<'n>(Vec<u8>, &'n AtomicBool);

impl std::io::Write for Noted<'_> {
    fn write(&mut self, bytes: &[u8]) -> std::io::Result<usize> {
        self.1.store(true, Ordering::SeqCst);
        self.0.write(bytes)
    }

    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

/// One run of the gated fill over `cell`, the cell's fill, under `var`: its exit, its output and the count
/// of its park's calls. `cell` is handed whether the fill's output took a write yet. The exercise is read
/// with no rule on the caller, which the command adds.
fn filled(
    var: &dyn Fn(&str) -> Option<OsString>,
    cell: impl FnOnce(&AtomicBool) -> i32,
) -> (i32, String, u32) {
    let (written, mut parks) = (AtomicBool::new(false), 0);
    let mut out = Noted(Vec::new(), &written);
    let stated = |var: commands::Var<'_>| Exercise::read(var);
    let park = &mut || parks += 1;
    let exit = fill_under(var, stated, |_| cell(&written), &mut out, park);
    (exit, String::from_utf8(out.0).unwrap(), parks)
}

/// The fill of a state of a fill runs the cell's fill beside a watcher of the cycle's trip record. Where the
/// hold comes to stand under the fill, the line `INSTANT` and the state's name is printed once, behind the
/// trip record, and the fill does not end by itself: its park is called. A fill whose operations ended
/// beside no trip record prints no line and ends with the cell fill's status, or 1 for a 0. A trip record
/// that stood ahead of the fill is another fill's, and one of another instant, cycle or run, one beside
/// the writes record of another tenure and one beside none are no hold of this cycle's: no line. Under the
/// control arm, and with no instant, the case is the cell's fill.
#[test]
fn a_fill_prints_its_line_once_behind_the_trip_record_and_ends_with_none_where_no_hold_stood() {
    let mut cycle = Cycle::new();
    cycle.started(1);
    let dir = cycle.state.clone();
    let own = launched(&dir, 1).expect("the start's record");
    let state = Instant::SegmentLanded;
    let held = trip_of(&cycle, 1, own.clone(), state);
    let var = words(&cycle, None, state);
    // The owner reaches its hold under the fill, whose operations end behind the line, here at 20 s at
    // the latest.
    let (exit, out, parks) = filled(&var, |written| {
        tripped_as(&dir, &held);
        let began = std::time::Instant::now();
        while !written.load(Ordering::SeqCst) && began.elapsed() < Duration::from_secs(20) {
            std::thread::sleep(Duration::from_millis(5));
        }
        1
    });
    assert_eq!(
        (exit, out.as_str(), parks),
        (0, "\nINSTANT segment-landed\n", 1)
    );
    assert_eq!(hold_of(&dir, ("made-run-1", 4), state), Some(held.clone()));
    // The hold stands already: a second fill of the cycle runs no fill and prints no line.
    let again = filled(&var, |_| panic!("no fill behind a standing hold"));
    assert_eq!(again, (1, String::new(), 0), "a second fill");
    for name in [TRIP, WRITES] {
        std::fs::remove_file(dir.join(name)).unwrap();
    }
    for (status, exit) in [(0, 1), (3, 3)] {
        let ended = filled(&var, |_| status);
        assert_eq!(ended, (exit, String::new(), 0), "no hold, status {status}");
    }
    let of = |of: Header| {
        (
            Trip {
                of: of.clone(),
                ..held.clone()
            },
            Some(of),
        )
    };
    let (own, instant) = (held.of.clone(), Instant::HeaderWrite);
    let foreign = [
        (
            "another instant's hold",
            of(Header {
                instant,
                ..own.clone()
            }),
        ),
        (
            "another cycle's hold",
            of(Header {
                cycle: 5,
                ..own.clone()
            }),
        ),
        (
            "another run's hold",
            of(Header {
                run: "another".to_owned(),
                ..own.clone()
            }),
        ),
        (
            "beside another tenure's writes",
            (held.clone(), Some(Header { ordinal: 2, ..own })),
        ),
        ("beside no writes record", (held.clone(), None)),
    ];
    for (what, (trip, beside)) in foreign {
        let unreached = filled(&var, |_| {
            laid(&dir, &trip, beside.as_ref());
            std::thread::sleep(Duration::from_millis(200));
            0
        });
        assert_eq!(unreached, (1, String::new(), 0), "{what}");
    }
    // Under control, and with a word that names no state, the cell's fill runs and no line is printed,
    // whatever stands in the state directory.
    tripped_as(&dir, &held);
    let control = filled(&words(&cycle, Some("control"), state), |_| 0);
    assert_eq!(control, (0, String::new(), 0), "the control arm");
    let unarmed = filled(&cycle.var(), |_| 7);
    assert_eq!(unarmed, (7, String::new(), 0), "no instant");
    // A word neither reader takes, and a state this kind refuses, exit 2 ahead of the fill.
    let refused = filled(&words(&cycle, None, Instant::RootSlotLanded), |_| {
        panic!("no fill behind a refused word")
    });
    assert_eq!(refused, (2, String::new(), 0));
}

/// The fill of a cycle whose hold stands in its first start runs no fill: the owner is at its hold. Behind
/// the cycle's trip record it publishes the pattern record that the cell's fill would publish, which the
/// cell's check demands of an opened owner, prints its line and parks. Beside no trip record it ends 1 and
/// publishes nothing, and beside a pattern record that stands the cycle's fill ran: no second line.
#[test]
fn a_fill_of_a_cycle_held_in_its_start_publishes_the_pattern_record_behind_the_trip_record() {
    let mut cycle = Cycle::new();
    cycle.started(1);
    let dir = cycle.state.clone();
    let state = Instant::RootSlotWrite;
    let var = words(&cycle, Some("event"), state);
    let run = || filled(&var, |_| panic!("a cycle held in its start runs no fill"));
    assert_eq!(run(), (1, String::new(), 0), "no trip record");
    assert!(!dir.join(PATTERN).exists(), "nothing is published");
    let own = launched(&dir, 1).expect("the start's record");
    tripped_as(&dir, &trip_of(&cycle, 1, own, state));
    assert_eq!(run(), (0, "\nINSTANT root-slot-write\n".to_owned(), 1));
    let exercise = Exercise::read(&var).unwrap();
    let published = std::fs::read_to_string(dir.join(PATTERN)).unwrap();
    let cell = commands::patterned(&exercise, WORKLOAD).unwrap();
    assert_eq!(
        cell,
        (published, true),
        "the record the cell's fill publishes"
    );
    assert_eq!(run(), (1, String::new(), 0), "the cycle's fill ran");
}

/// The name of the pattern record is the one value of the cell's private items that this module spells
/// again: the cell's commands declare it, publish the record under it and read it back under it.
#[test]
fn the_pattern_record_s_name_is_the_cell_s_own() {
    let cell = include_str!("../cell/commands.rs");
    let declared = format!("\nconst PATTERN: &str = \"{PATTERN}\";\n");
    assert_eq!(cell.matches(&declared).count(), 1, "{declared}");
    for used in [
        "state::read(&exercise.base.state, PATTERN)",
        "state::publish(dir, PATTERN, record.as_bytes())",
    ] {
        assert_eq!(cell.matches(used).count(), 1, "{used}");
    }
}

/// A start refuses a segment state where a class of its workload gives a record that is no fill of more
/// than one write command in one extent: the fixture's first class is 4,160 bytes, under the buffer's
/// 16,384. A record of exactly the buffer's bytes and one a byte past an extent's payload are refused, and
/// one a byte past the buffer and one of exactly an extent's payload pass: both segment states then pass,
/// and every other state passes each workload. A workload that is no longer the bytes the start read first
/// is refused. The start's own composition asks ahead of its launch and ends 2 on the refusal.
#[test]
fn a_start_refuses_a_segment_state_that_its_workload_cannot_reach() {
    let cycle = Cycle::new();
    let fixture = String::from_utf8(WORKLOAD.to_vec()).unwrap();
    // The fixture's two classes carry 64 and 256 bytes of metadata: a record is its class and those. The
    // second class is the workload's large object.
    let classes = |first: usize, second: usize| {
        let (first, second) = (first - 64, (second - 256).to_string());
        let sized = fixture.replace("200000", &second);
        sized.replace("[4096,", &format!("[{first},"))
    };
    let path = cycle.state.parent().unwrap().join("workload.json");
    let rows = [
        (Some(4160), fixture.clone()),
        (Some(16384), classes(16384, 200_256)),
        (None, classes(16385, 253_952)),
        (Some(253_953), classes(16385, 253_953)),
    ];
    for (short, workload) in &rows {
        std::fs::write(&path, workload).unwrap();
        let digest = sha256_of(workload.as_bytes());
        for instant in Instant::ALL {
            let var = words(&cycle, None, instant);
            let exercise = Exercise::read(&var).unwrap();
            let reached = reached(&var, &exercise, &digest);
            let segment = instant.name().starts_with("segment");
            let passes = (short.is_none() || !segment) && instant != Instant::RootSlotLanded;
            assert_eq!(reached.is_ok(), passes, "{}: {reached:?}", instant.name());
            if let (Err(why), true, Some(short)) = (&reached, segment, short) {
                let bound = "above the buffer's 16384 bytes and at most 253952";
                let record = format!("a record of {short} bytes");
                assert!(why.contains(&record) && why.contains(bound), "{why}");
                assert!(why.ends_with(WORDS), "{why}");
            }
        }
    }
    let var = words(&cycle, None, Instant::SegmentWrite);
    let changed = reached(&var, &Exercise::read(&var).unwrap(), &sha256_of(b"another"));
    let changed = changed.expect_err("a workload of other bytes");
    assert!(
        changed.contains("changed behind its first read"),
        "{changed}"
    );
    let source = include_str!("commands.rs");
    let (_, start) = source.split_once("pub(crate) fn start_under<").unwrap();
    let (start, _) = start.split_once("\n}\n").unwrap();
    let refusal = "if let Err(why) = reached(var, exercise, workload_sha256) {\n                return usage(&why);";
    let asked = start.find(refusal).expect("the refusal");
    let launch = start.find("launch(exercise, held, manifest, units, binder, workload_sha256)");
    assert!(
        Some(asked) < launch,
        "the refusal stands ahead of the launch: {start}"
    );
    // The start's command runs the cell's own launch over the units that carry the hold, and ends by them.
    let (_, command) = source.split_once("\nfn start_command(").unwrap();
    let (command, _) = command.split_once("\n}\n").unwrap();
    let steps = [
        "Tripping::over(units, &exercise.base)",
        "commands::launched(",
        "&mut units,",
        "let exit = units.ended(exit, &mut out);",
        "super::held::refused_end(exit, &exercise.base, instant, &mut out)\n        }",
    ];
    let places = steps.map(|step| command.find(step).unwrap_or_else(|| panic!("{step}")));
    assert!(places.is_sorted(), "{command}");
}

/// STATED-END, the start: a later start at `activation-write` whose launch ended other than 0 prints its
/// owner's recorded refusal as one line, and ends 0 only where that refusal is the retained one, `local`
/// with `Retained`, behind the cycle's hold of that state. Another reason and another code print their
/// line and keep the launch's status. No line is printed, and the status stands, at another state, behind
/// a launch that returned 0, beside no hold of the cycle, for the start whose own tenure holds, beside no
/// refusal record, beside one of another start record and beside one that is not the owner's line.
#[test]
fn a_later_start_at_activation_write_states_its_owner_s_refusal_and_ends_0_by_the_retained_one_alone()
 {
    let mut cycle = Cycle::new();
    cycle.started(1);
    let (dir, base) = (cycle.state.clone(), cycle.base());
    let state = Instant::ActivationWrite;
    let held = trip_of(&cycle, 1, launched(&dir, 1).unwrap(), state);
    tripped_as(&dir, &held);
    cycle.started(2);
    let ended = |exit: i32, instant: Instant| {
        let mut out = Vec::new();
        let exit = refused_end(exit, &base, Some(instant), &mut out);
        (exit, String::from_utf8(out).unwrap())
    };
    let lined = |code: &str, reason: &str| {
        format!("\nREFUSED {{\"code\":\"{code}\",\"reason\":{reason}}}\n")
    };
    assert_eq!(ended(1, state), (1, String::new()), "no refusal record");
    let rows = [
        (("local", Some("Retained")), 0),
        (("local", Some("Absent")), 1),
        (("pair", None), 1),
    ];
    for (refused, exit) in rows {
        refusal_noted(&base, 2, refused);
        let reason = refused
            .1
            .map_or("null".to_owned(), |reason| format!("\"{reason}\""));
        assert_eq!(
            ended(1, state),
            (exit, lined(refused.0, &reason)),
            "{refused:?}"
        );
        let recorded = (refused.0.to_owned(), refused.1.map(str::to_owned));
        assert_eq!(refusal(&dir, ("made-run-1", 4), 2), Some(recorded));
    }
    refusal_noted(&base, 2, (RETAINED.0, Some(RETAINED.1)));
    assert_eq!(ended(7, state), (0, lined("local", "\"Retained\"")));
    assert_eq!(
        ended(1, Instant::RootSlotWrite),
        (1, String::new()),
        "another state"
    );
    assert_eq!(
        ended(0, state),
        (0, String::new()),
        "a launch that returned 0"
    );
    // The record is the owner's line for the start record that stands, byte for byte.
    let name = format!("{REFUSAL}.2");
    let own = std::fs::read_to_string(dir.join(&name)).unwrap();
    let spaced = own.replace("\"form\":1", "\"form\": 1");
    for (what, altered) in [
        ("no owner's line", spaced),
        ("another run's", own.replace("made-run-1", "made-run-2")),
    ] {
        state::publish(&dir, &name, altered.as_bytes()).unwrap();
        assert_eq!(ended(1, state), (1, String::new()), "{what}");
    }
    state::publish(&dir, &name, own.as_bytes()).unwrap();
    let start = record_name("start", 2);
    let record = std::fs::read(dir.join(&start)).unwrap();
    state::publish(&dir, &start, b"another start 2\n").unwrap();
    assert_eq!(ended(1, state), (1, String::new()), "another start record");
    state::publish(&dir, &start, &record).unwrap();
    assert_eq!(ended(1, state).0, 0, "the start's own record again");
    // The hold is the cycle's by an earlier start: the start whose own tenure holds ends by no refusal.
    let own_hold = trip_of(&cycle, 2, launched(&dir, 2).unwrap(), state);
    tripped_as(&dir, &own_hold);
    assert_eq!(ended(1, state), (1, String::new()), "the start's own hold");
    std::fs::remove_file(dir.join(TRIP)).unwrap();
    assert_eq!(ended(1, state), (1, String::new()), "no hold of the cycle");
    // The owner's command records the refusal of a later tenure at this state, and the start's command
    // ends by it behind the held start's own end.
    let source = include_str!("commands.rs");
    let noted = "if let hold::Armed::Later(Instant::ActivationWrite, _) = armed\n        && tenured.open == Opened::Refused\n    {\n        let refused = (tenured.code.as_str(), tenured.reason.as_deref());\n        super::held::refusal_noted(base, ordinal, refused);";
    assert_eq!(source.matches(noted).count(), 1, "the owner's record");
}

/// STATED-END, the check: at `activation-write` the result passes only where the cell's result reads the
/// failed rule `open` over a refused open, the judged start's owner recorded the retained refusal, and no
/// fact of the reading fails; `reason_code` then names that refusal and the members stay the cell's six.
/// A failing fact, another refusal, no refusal record, a failed rule other than `open` and a passing open
/// each read `ok` false. At every other state the result is the one the reading's fact gives.
#[test]
fn a_check_at_activation_write_passes_by_the_retained_refusal_alone_and_fails_an_open() {
    let cell = |ok: bool, open: &str, reason: &str| {
        json!({
            "ok": ok, "open": open, "reason_code": reason, "format_version": 32772,
            "first_hit_ms": null, "refill_s": null,
        })
    };
    let (refused, opened) = (
        cell(false, "refused", "check:open"),
        cell(true, "cold", "opened cold"),
    );
    let (unruled, superseded) = (
        cell(false, "cold", "check:3"),
        cell(false, "refused", "check:5"),
    );
    let retained: Refusal = (RETAINED.0.to_owned(), Some(RETAINED.1.to_owned()));
    let absent: Refusal = ("local".to_owned(), Some("Absent".to_owned()));
    let verdict = |result: Option<Value>| {
        let result = result.expect("a result");
        let code = result["reason_code"].as_str().unwrap().to_owned();
        (
            result["ok"].as_bool().unwrap(),
            code,
            result.as_object().unwrap().len(),
        )
    };
    let read = |ok: bool, code: &str| (ok, code.to_owned(), 6);
    let passed = ended(&refused, None, Some(Some(&retained)));
    assert_eq!(
        passed.as_ref().map(|result| &result["open"]),
        Some(&json!("refused"))
    );
    assert_eq!(verdict(passed), read(true, RETAINED_CODE));
    let rows = [
        (
            "a failing fact",
            &refused,
            Some(UNHELD),
            Some(&retained),
            "check:held-unit",
        ),
        ("no refusal record", &refused, None, None, "check:open"),
        (
            "another refusal",
            &refused,
            None,
            Some(&absent),
            "check:open",
        ),
        (
            "another failed rule",
            &unruled,
            None,
            Some(&retained),
            "check:3",
        ),
        (
            "a refused open by another rule",
            &superseded,
            None,
            Some(&retained),
            "check:5",
        ),
        ("an open", &opened, None, Some(&retained), "check:open"),
        (
            "an open beside no record",
            &opened,
            None,
            None,
            "check:open",
        ),
        (
            "an open with a failing fact",
            &opened,
            Some(UNREAD),
            None,
            "check:reading",
        ),
    ];
    for (what, cell, fact, refusal, code) in rows {
        assert_eq!(
            verdict(ended(cell, fact, Some(refusal))),
            read(false, code),
            "{what}"
        );
    }
    // At every other state the stated end is none, and the result is the reading's.
    for cell in [&refused, &opened, &unruled] {
        for fact in [None, Some(UNHELD)] {
            assert_eq!(
                ended(cell, fact, None),
                resulted(cell, fact),
                "{cell} {fact:?}"
            );
        }
    }
    assert_eq!(verdict(resulted(&refused, None)), read(false, "check:open"));
    // The check's judgment reads the held start's refusal at this state alone and prints by it.
    let source = include_str!("check.rs");
    let (_, judged) = source.split_once("\npub(crate) fn judged(").unwrap();
    let (judged, _) = judged.split_once("\n}\n").unwrap();
    let steps = [
        "let refused = || held.and_then(Held::refused);",
        "(instant == Instant::ActivationWrite).then(refused)",
        "printed_under(cell, read.as_ref(), stated_end, out)",
    ];
    let places = steps.map(|step| judged.find(step).unwrap_or_else(|| panic!("{step}")));
    assert!(places.is_sorted(), "{judged}");
}
