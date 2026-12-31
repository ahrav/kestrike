//! The held start and the case `fill`: the lines behind the trip record, and the ends with none.

use std::cell::Cell;
use std::ffi::OsString;
use std::path::Path;
use std::time::Duration;

use super::super::cell::binding::Binder;
use super::super::cell::commands::{self, PATTERN, opened_by, submitted};
use super::super::cell::exercise::Exercise;
use super::super::cell::inputs::Launch;
use super::super::cell::measure::clock_us;
use super::super::cell::state;
use super::super::cell::tools::sha256_of;
use super::super::cell::units::{Live, Runner, Stopped, Units, Unlaunched, unit_name};
use super::commands::Cased;
use super::commands_tests::custody::{Cycle, WORKLOAD};
use super::held_start_fill::{HOLD_STANDS, Tripping, fill_under, reached, tripped};
use super::hold::{Header, PIECE, TRIP, Trip, WRITES};
use super::instant::{Instant, WORDS};
use super::instants::Given;
use super::reading::launched;
use crate::failover::records::{ACTIVATION_UNIT, FIRST_SLOT_UNIT};

/// The units of one start. The unit of the start 1 is listed as active while `live`. `listed` runs at each
/// listing, with the count of the listings so far and whether the unit is live, which it may change.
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
/// record's digest is `started`: one unit where the state's write stands, the activation record's at its
/// unit, a root slot's at byte 0 and a fill's at the first unit behind the activation record's, kept or
/// landed as the state has it, with the prefixes a landed hold records.
fn trip_of(cycle: &Cycle, ordinal: u64, started: String, instant: Instant) -> Trip {
    let base = cycle.base();
    let unit = match instant {
        Instant::ActivationWrite => ACTIVATION_UNIT,
        Instant::RootSlotWrite | Instant::RootSlotLanded => 0,
        _ => FIRST_SLOT_UNIT,
    };
    Trip {
        of: Header {
            run: base.run,
            cycle: base.cycle,
            ordinal,
            started,
            instant,
        },
        kept: instant.keeps(),
        start: unit * PIECE as u64,
        len: PIECE as u32,
        old: vec![sha256_of(&[0; PIECE])],
        new: vec![sha256_of(b"the held write's bytes")],
        prefixes: match instant.keeps() {
            true => Vec::new(),
            false => Trip::prefixes(&[0; PIECE]),
        },
        removed: Vec::new(),
    }
}

/// Lays the hold of `trip` in `dir` as the wrapper leaves it: the writes record of the trip's tenure, here
/// its header alone, and the trip record behind it.
fn tripped_as(dir: &Path, trip: &Trip) {
    std::fs::write(dir.join(WRITES), trip.of.line()).unwrap();
    state::publish(dir, TRIP, trip.line().as_bytes()).unwrap();
}

/// What one launch of the start 1 of `cycle` gave: the reasons the cell's launch told, whether it released
/// the device, the units' stops, the start's exit and its output.
struct Launched {
    told: Vec<String>,
    released: bool,
    stops: u32,
    exit: i32,
    out: String,
}

/// `launched_over` runs the submission of the cell's own launch for the start 1 of `cycle`, as
/// `commands::launched` does behind its bind, over [`Tripping`] and the units `listed` drives, and ends the
/// start as its command does.
fn launched_over(cycle: &Cycle, listed: &mut dyn FnMut(u32, &mut bool)) -> Launched {
    let base = cycle.base();
    let mut units = Fake {
        unit: unit_name(&base, 1),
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
    let mut tripping = Tripping::over(&mut units, &base, Some(Instant::ActivationWrite));
    let unopened = submitted(
        &cycle.var(),
        &binder,
        (&base, 1, "/the/test/executable", &"00".repeat(32)),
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
/// line. A trip record of another start's tenure, by its ordinal or by its start record, is none of this
/// start's: a later start of the cycle prints no line for the hold of the first. A hold of another state
/// than the start handed its unit is none it waits for: a start that names a crash's point looks for no
/// hold, and its launch is the cell's.
#[test]
fn a_held_start_prints_its_line_behind_its_tenure_s_trip_record_and_leaves_its_unit() {
    let mut cycle = Cycle::new();
    cycle.started(1);
    let dir = cycle.state.clone();
    let own = launched(&dir, 1).expect("the start's record");
    let held = trip_of(&cycle, 1, own.clone(), Instant::ActivationWrite);
    // The hold comes to stand while the start waits: the unit is listed twice ahead of it.
    let launch = launched_over(&cycle, &mut |listing, _| {
        if listing == 2 {
            tripped_as(&dir, &held);
        }
    });
    assert_eq!(launch.out, "\nHELD activation-write\n");
    assert_eq!((launch.exit, launch.stops, launch.released), (0, 0, false));
    let kept = "start releases nothing while the unit made-run-1-4-1 may run";
    assert_eq!(launch.told[0], HOLD_STANDS, "{:?}", launch.told);
    assert!(launch.told[1].contains(kept), "{:?}", launch.told);
    assert!(!dir.join("cell-open.1").exists(), "no open record");
    // No trip record: the unit ends with no open record, and the start ends as the cell's does.
    for name in [TRIP, WRITES] {
        std::fs::remove_file(dir.join(name)).unwrap();
    }
    let ended = |listing: u32, live: &mut bool| *live = listing < 3;
    let foreign = [
        ("no trip record", None),
        (
            "a trip record of another start",
            Some(trip_of(&cycle, 2, own.clone(), Instant::ActivationWrite)),
        ),
        (
            "a trip record of another start record",
            Some(trip_of(
                &cycle,
                1,
                sha256_of(b"another start 1"),
                Instant::ActivationWrite,
            )),
        ),
        (
            "a trip record of another state than the unit was handed",
            Some(trip_of(&cycle, 1, own.clone(), Instant::RootSlotWrite)),
        ),
    ];
    for (what, trip) in foreign {
        if let Some(trip) = &trip {
            tripped_as(&dir, trip);
        }
        let launch = launched_over(&cycle, &mut { ended });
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
    }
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

/// One run of the gated fill over `cell`, the cell's fill, under `var`: its exit, its output and the count
/// of its park's calls. The exercise is read with no rule on the caller, which the command adds.
fn filled(
    var: &dyn Fn(&str) -> Option<OsString>,
    cell: impl FnOnce() -> i32,
) -> (i32, String, u32) {
    let (mut out, mut parks) = (Vec::new(), 0);
    let stated = |var: commands::Var<'_>| Exercise::read(var);
    let exit = fill_under(var, stated, |_| cell(), &mut out, &mut || parks += 1);
    (exit, String::from_utf8(out).unwrap(), parks)
}

/// The fill of a state of a fill runs the cell's fill beside a watcher of the cycle's trip record. Where the
/// hold comes to stand under the fill, the line `INSTANT` and the state's name is printed once, behind the
/// trip record, and the fill does not end by itself: its park is called. A fill whose operations ended
/// beside no trip record prints no line and ends with the cell fill's status, or 1 for a 0. A trip record
/// that stood ahead of the fill is another fill's, and one of another instant or cycle is none of this
/// cycle's: no line. Under the control arm, and with no instant, the case is the cell's fill.
#[test]
fn a_fill_prints_its_line_once_behind_the_trip_record_and_ends_with_none_where_no_hold_stood() {
    let mut cycle = Cycle::new();
    cycle.started(1);
    let dir = cycle.state.clone();
    let own = launched(&dir, 1).expect("the start's record");
    let state = Instant::SegmentLanded;
    let held = trip_of(&cycle, 1, own.clone(), state);
    let var = words(&cycle, None, state);
    // The owner reaches its hold under the fill, whose operations then end at their limit.
    let (exit, out, parks) = filled(&var, || {
        tripped_as(&dir, &held);
        std::thread::sleep(Duration::from_millis(400));
        1
    });
    assert_eq!(
        (exit, out.as_str(), parks),
        (0, "\nINSTANT segment-landed\n", 1)
    );
    assert_eq!(tripped(&dir, ("made-run-1", 4), state), Some(held.clone()));
    // The hold stands already: a second fill of the cycle runs no fill and prints no line.
    let again = filled(&var, || panic!("no fill behind a standing hold"));
    assert_eq!(again, (1, String::new(), 0), "a second fill");
    for name in [TRIP, WRITES] {
        std::fs::remove_file(dir.join(name)).unwrap();
    }
    for (status, exit) in [(0, 1), (3, 3)] {
        let ended = filled(&var, || status);
        assert_eq!(ended, (exit, String::new(), 0), "no hold, status {status}");
    }
    let other = trip_of(&cycle, 1, own.clone(), Instant::HeaderWrite);
    let unreached = filled(&var, || {
        tripped_as(&dir, &other);
        std::thread::sleep(Duration::from_millis(200));
        0
    });
    assert_eq!(unreached, (1, String::new(), 0), "another instant's hold");
    // Under control, and with a word that names no state, the cell's fill runs and no line is printed,
    // whatever stands in the state directory.
    tripped_as(&dir, &held);
    let control = filled(&words(&cycle, Some("control"), state), || 0);
    assert_eq!(control, (0, String::new(), 0), "the control arm");
    let unarmed = filled(&cycle.var(), || 7);
    assert_eq!(unarmed, (7, String::new(), 0), "no instant");
    // A word neither reader takes, and a state this kind refuses, exit 2 ahead of the fill.
    let refused = filled(&words(&cycle, None, Instant::RootSlotLanded), || {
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
    let run = || filled(&var, || panic!("a cycle held in its start runs no fill"));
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

/// A start refuses a segment state where a class of its workload gives a record that is no fill of more
/// than one write command in one extent: the fixture's first class is 4,160 bytes, under the buffer's
/// 16,384. With each class above the buffer both segment states pass, and every other state passes
/// either workload. The start's own launch asks for the state it hands its unit, ahead of the cell's
/// launch.
#[test]
fn a_start_refuses_a_segment_state_that_its_workload_cannot_reach() {
    let cycle = Cycle::new();
    let fixture = String::from_utf8(WORKLOAD.to_vec()).unwrap();
    let longer = fixture.replace("[4096, 200000]", "[16384, 200000]");
    let path = cycle.state.parent().unwrap().join("workload.json");
    for (reachable, workload) in [(false, &fixture), (true, &longer)] {
        std::fs::write(&path, workload).unwrap();
        for instant in Instant::ALL {
            let var = words(&cycle, None, instant);
            let exercise = Exercise::read(&var).unwrap();
            let reached = reached(Some(instant), &exercise);
            let segment = instant.name().starts_with("segment");
            let passes = reachable || !segment;
            assert_eq!(reached.is_ok(), passes, "{}: {reached:?}", instant.name());
            if let (Err(why), true) = (&reached, segment) {
                let bound = "above the buffer's 16384 bytes and at most 253952";
                assert!(why.contains("4160 bytes") && why.contains(bound), "{why}");
                assert!(why.ends_with(WORDS), "{why}");
            }
        }
    }
    // The start's command runs the held launch, which refuses ahead of the cell's own launch, runs that
    // launch over the units that carry the hold, and ends by them.
    let source = include_str!("commands.rs");
    let (_, command) = source.split_once("\nfn start_command(").unwrap();
    let (command, _) = command.split_once("\n}\n").unwrap();
    let held = "&super::held_start_fill::launched::<Systemd>,\n    )";
    assert_eq!(command.matches(held).count(), 1, "{command}");
    assert_eq!(command.matches("    hosted_over(").count(), 1, "{command}");
    let (_, launched) = (include_str!("held_start_fill.rs"))
        .split_once("\npub(crate) fn launched<")
        .unwrap();
    let (launched, _) = launched.split_once("\n}\n").unwrap();
    let steps = [
        "let state = handed(binder);",
        "if let Err(why) = reached(state, exercise) {",
        "Tripping::over(units, base, state)",
        "commands::launched(",
        "&mut units,",
        "units.ended(exit, ",
    ];
    let places = steps.map(|step| launched.find(step).unwrap_or_else(|| panic!("{step}")));
    assert!(places.is_sorted(), "{launched}");
}
