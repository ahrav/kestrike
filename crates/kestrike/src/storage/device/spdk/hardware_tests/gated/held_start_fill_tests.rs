//! The held start and the case `fill`: the lines behind the trip record, and the ends with none.

use std::cell::Cell;
use std::ffi::OsString;
use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use super::super::cell::binding::Binder;
use super::super::cell::commands::{self, PATTERN, opened_by, submitted};
use super::super::cell::exercise::{Exercise, record_name};
use super::super::cell::inputs::Launch;
use super::super::cell::measure::clock_us;
use super::super::cell::state;
use super::super::cell::tools::sha256_of;
use super::super::cell::units::{Live, Runner, Stopped, Units, Unlaunched, unit_name};
use super::commands::Cased;
use super::commands_tests::custody::{Cycle, WORKLOAD};
use super::held_start_fill::{HOLD_STANDS, Tripping, fill_under, hold_of, reached};
use super::hold::{Header, PIECE, TRIP, Trip, WRITES};
use super::instant::{Instant, WORDS};
use super::instants::Given;
use super::reading::launched;
use crate::failover::records::{ACTIVATION_UNIT, FIRST_SLOT_UNIT};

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
    let mut tripping = Tripping::over(&mut units, &base, Some(Instant::ActivationWrite));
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
/// tenure it launched stands and a listing made behind that look shows the start's unit: the start prints
/// `HELD` and the state's name, ends 0, stops no unit and releases nothing, and no open record stands. With
/// no trip record the launch ends as the cell's does: a unit that ended with no open record is stopped
/// for, the device is released and the start ends 1 with no line. A trip record of another start's tenure,
/// by its ordinal or by its start record, one of another state than the start handed its unit, one beside
/// the writes record of another tenure and one beside none are none of this start's hold, and a later
/// start of the cycle prints no line for the hold of the first, which stands when it launches. A hold that
/// comes to stand behind the stop this start asked for is none it leaves its unit at, and neither is the
/// hold of a unit that ended behind its trip record, which no listing behind a look at that record shows:
/// each launch ends as the cell's.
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
            "a trip record of another state than the unit was handed",
            tenured(trip_of(&cycle, 1, own.clone(), Instant::RootSlotWrite)),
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
    // The start's own trip record stands and its unit has ended. In the first row the record comes to
    // stand at a listing that shows the unit, and the listing behind the look that finds it shows none. In
    // the second the record comes to stand at the listing that shows none, so the launch's wait ends at a
    // unit with no open record and the launch asks whose unit it is beside the record.
    let ended_behind = [
        ("a unit listed at its trip record and not behind it", 3),
        ("a unit not listed at its trip record", 2),
    ];
    for (what, ends) in ended_behind {
        std::fs::remove_file(dir.join(TRIP)).unwrap();
        let launch = launched_over(&mut cycle, 1, &mut |listing, live| {
            if listing == 2 {
                tripped_as(&dir, &held);
            }
            *live = listing < ends;
        });
        let standing = hold_of(&dir, ("made-run-1", 4), Instant::ActivationWrite);
        assert_eq!(standing.as_ref(), Some(&held), "{what}");
        unheld(launch, what);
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

/// A start refuses a segment state where a class of its workload gives a record that is no fill of more
/// than one write command in one extent: the fixture's first class is 4,160 bytes, under the buffer's
/// 16,384. A record of exactly the buffer's bytes and one a byte past an extent's payload are refused, and
/// one a byte past the buffer and one of exactly an extent's payload pass: both segment states then pass,
/// and every other state passes each workload. A workload that is no longer the bytes the start read first
/// is refused. The start's own launch asks for the state it hands its unit, ahead of the cell's launch,
/// and ends 2 on the refusal.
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
            let reached = reached(Some(instant), &exercise, &digest);
            let segment = instant.name().starts_with("segment");
            let passes = short.is_none() || !segment;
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
    let exercise = Exercise::read(&var).unwrap();
    let changed = reached(
        Some(Instant::SegmentWrite),
        &exercise,
        &sha256_of(b"another"),
    );
    let changed = changed.expect_err("a workload of other bytes");
    assert!(
        changed.contains("changed behind its first read"),
        "{changed}"
    );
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
        "if let Err(why) = reached(state, exercise, workload_sha256) {\n        return usage(&why);",
        "Tripping::over(units, base, state)",
        "commands::launched(",
        "&mut units,",
        "units.ended(exit, &mut PrintedWithin { clock, limit_s })",
    ];
    let places = steps.map(|step| launched.find(step).unwrap_or_else(|| panic!("{step}")));
    assert!(places.is_sorted(), "{launched}");
    assert!(
        launched.ends_with(steps[5]),
        "the start's tail call: {launched}"
    );
}
