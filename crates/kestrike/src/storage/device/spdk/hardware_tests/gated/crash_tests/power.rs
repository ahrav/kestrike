//! The line a command prints while the gated owner is parked at a state of the exercise `power-interruption`:
//! the cell's `fill` at the six states of a fill, over the simulated disk, and the gated `start` at the two
//! states of the open.

use std::ffi::OsString;
use std::io::Write;

use super::super::super::cell::binding::{Binder, Host};
use super::super::super::cell::commands::{exit_told, opened_by, submitted};
use super::super::super::cell::exercise::{composing, open_record};
use super::super::super::cell::owner::OpenRecord;
use super::super::super::cell::rules::{Composition, OPENED_COLD};
use super::super::super::cell::units::unit_name;
use super::super::clock::Provider;
use super::super::commands::{Cased, Worded, recorded};
use super::super::commands_tests::Lingering;
use super::super::crash::{held_fill, held_fill_at, powered};
use super::super::hold::{self, Arming, Recording, TRIP, Trip, WRITES};
use super::super::instant::Instant as State;
use super::super::owner::{BOUNDS, TIME_CEILING_NS};
use super::super::owner_tests::{Made, widened};
use super::super::sizing;
use super::point::{Devices, flags, served};
use super::*;

const UNIT: u64 = 4096;

/// The six states of a fill, behind the open.
const FILLS: [State; 6] = [
    State::SegmentWrite,
    State::SegmentLanded,
    State::HeaderWrite,
    State::HeaderLanded,
    State::SuffixWrite,
    State::SuffixLanded,
];

/// The two states of the open that the network-disk kind admits.
const OPENS: [State; 2] = [State::ActivationWrite, State::RootSlotWrite];

/// The words of a cell command over the state directory `dir`, with `more` set beside them.
fn words<'w>(
    dir: &'w Path,
    more: &'w [(&'w str, &'w str)],
) -> impl Fn(&str) -> Option<OsString> + Sync + 'w {
    move |name: &str| {
        let cycle = CYCLE.to_string();
        let set = more
            .iter()
            .find(|(short, _)| name == format!("KESTRIKE_CELL_{short}"));
        let value = match (set, name) {
            (Some((_, value)), _) => *value,
            (None, "KESTRIKE_CELL_RUN") => RUN,
            (None, "KESTRIKE_CELL_CYCLE") => cycle.as_str(),
            (None, "KESTRIKE_CELL_DEVICE") => "/dev/nvme1n1",
            (None, "KESTRIKE_CELL_BYTES") => "1073741824",
            (None, "KESTRIKE_CELL_STATE") => dir.to_str().expect("a state path of UTF-8 text"),
            (None, "KESTRIKE_CELL_LIMIT_S") => "160",
            (None, "KESTRIKE_CELL_WC_MANIFEST") => "/etc/kestrike/wc.json",
            (None, _) => return None,
        };
        Some(OsString::from(value))
    }
}

/// What a command wrote, with `seen` raised at the flush behind which the text is the one line `INSTANT` and
/// the state's word, and nothing else.
struct Lined<'s> {
    text: Vec<u8>,
    line: String,
    seen: &'s AtomicBool,
}

impl<'s> Lined<'s> {
    fn of(state: State, seen: &'s AtomicBool) -> Self {
        Self {
            text: Vec::new(),
            line: format!("\nINSTANT {}\n", state.name()),
            seen,
        }
    }
}

impl Write for Lined<'_> {
    fn write(&mut self, bytes: &[u8]) -> std::io::Result<usize> {
        self.text.extend_from_slice(bytes);
        Ok(bytes.len())
    }

    fn flush(&mut self) -> std::io::Result<()> {
        if self.text == self.line.as_bytes() {
            self.seen.store(true, Ordering::Release);
        }
        Ok(())
    }
}

/// `held` runs the cycle's first tenure over the simulated disk with the hold of `state` armed as a state's is,
/// ahead of every publication, while `commands` runs on a thread of its own once the open record stands. The
/// hold is armed by the tenure's own layout, or, where `void`, by another, so that the arming ends unheld. The
/// park raises the flag `commands` is handed second and stands until `commands` raises the first, the kill. It
/// returns the tenure, what `commands` returned and how often the owner parked.
fn held<T: Send>(
    cycle: &Cycle,
    rig: &mut Sim<'_>,
    (state, void): (State, bool),
    commands: impl FnOnce(&AtomicBool, &AtomicBool) -> T + Send,
) -> (Tenured, T, u32) {
    cycle.started(1, &Given::default());
    let flags = flags();
    let standing = Arc::new(AtomicBool::new(false));
    let (parks, unkilled) = (Rc::new(Cell::new(0)), Rc::new(Cell::new(false)));
    let (parked, expired, stood) = (
        Rc::clone(&parks),
        Rc::clone(&unkilled),
        Arc::clone(&standing),
    );
    let (killing, raised) = (Arc::clone(&flags.0), Arc::clone(&flags.1));
    let park = Box::new(move || {
        parked.set(parked.get() + 1);
        stood.store(true, Ordering::Release);
        let begun = Reading::now();
        while !killing.load(Ordering::Acquire) && begun.elapsed() < SPAN {
            std::thread::sleep(Duration::from_millis(1));
        }
        expired.set(!killing.load(Ordering::Acquire));
        raised.store(true, Ordering::Release);
    });
    let armed = recorded(cycle.base(), 1, hold::Armed::First(state));
    let Ok(Arming::Recorded(mut writes)) = armed else {
        panic!("the cycle's first tenure begins the writes record");
    };
    let sized = sizing::sized(&widened(&shape()), counted(&cycle.acts), &BOUNDS).unwrap();
    let mut layout = sized.layout;
    if void {
        layout.units += 1;
    }
    let devices = Devices::default();
    let ticked = Rc::clone(&devices);
    let hold = writes.arm(&layout, park).expect("a record's hold");
    hold.turn = Box::new(move || {
        (ticked.borrow().iter()).for_each(|device| device.tick(u32::MAX));
    });
    assert!(writes.regioned(), "the line of the hold's regions");
    let mut recording = Recording::new(Doubled::made(), writes);
    let tenure = (1, TIME_CEILING_NS, &devices);
    let (tenured, done) = served(cycle, (rig, &mut recording), tenure, &flags, |kill, _| {
        commands(kill, &standing)
    });
    assert!(
        !unkilled.get(),
        "the owner's hold ended at its bound: the commands raised no kill behind it"
    );
    (tenured, done, parks.get())
}

/// A connection that ends each call with `error` once `kill` is raised, as a channel does behind an owner that
/// was interrupted.
struct Ending<'k, C> {
    call: C,
    kill: &'k AtomicBool,
    error: &'static str,
}

impl<C: Call> Call for Ending<'_, C> {
    fn call(&mut self, request: Request) -> Result<Reply, String> {
        let reply = self.call.call(request);
        match self.kill.load(Ordering::Acquire) {
            true => Err(self.error.to_owned()),
            false => reply,
        }
    }
}

/// `filled_until` runs the cell's fill under `state`, [`commands::filled_on`], over the owner's own connection,
/// and raises `kill` once the fill's one line stands on its output and the owner stands parked, or the fill
/// returned. Behind the kill the fill's call ends with `error`. It returns the fill's exit, what it wrote, and
/// whether the line stood with the owner parked while the fill had not returned and no kill was raised.
fn filled_until(
    exercise: &Exercise,
    state: State,
    (kill, parked): (&AtomicBool, &AtomicBool),
    error: &'static str,
) -> (i32, String, bool) {
    let (seen, returned) = (AtomicBool::new(false), AtomicBool::new(false));
    let mut out = Lined::of(state, &seen);
    let word = [("INSTANT", state.name())];
    let var = words(&exercise.base.state, &word);
    let connect = |exercise: &Exercise, acts: &Acts, opening: &Opening| {
        commands::remote(exercise, acts, opening).map(|call| Ending { call, kill, error })
    };
    let (exit, read_parked) = std::thread::scope(|threads| {
        let fill = threads.spawn(|| {
            let _returned = Raised(&returned);
            commands::filled_on(&var, (exercise, own_euid()), connect, &mut out)
        });
        let begun = Reading::now();
        let returns = || returned.load(Ordering::Acquire);
        let stands = || seen.load(Ordering::Acquire) && parked.load(Ordering::Acquire);
        while !(stands() || returns()) && begun.elapsed() < SPAN {
            std::thread::sleep(Duration::from_millis(1));
        }
        let read_parked = stands() && !returns();
        kill.store(true, Ordering::Release);
        (fill.join().unwrap(), read_parked)
    });
    (exit, String::from_utf8(out.text).unwrap(), read_parked)
}

/// At each of the six states of a fill the cell's fill prints `INSTANT` and the state's word once, as a whole
/// line of its own, while the owner stands parked at the hold, and nothing else: no `HELD` line, and no `FILLED`
/// line, since the held act leaves the pattern short. The interruption then ends the held act's call with no
/// reply, and the fill exits 0.
#[test]
fn the_cell_s_fill_prints_one_instant_line_while_the_gated_owner_is_parked_at_each_state_of_a_fill()
{
    for state in FILLS {
        let name = state.name();
        let cycle = Cycle::new();
        let arena = shape().arena(TestPlatform::heap(4096));
        let (mut rig, _) = rig(&arena);
        let exercise = &cycle.exercise;
        let (first, (exit, out, read_parked), parks) =
            held(&cycle, &mut rig, (state, false), |kill, parked| {
                filled_until(exercise, state, (kill, parked), "the channel ended")
            });
        assert_eq!(out, format!("\nINSTANT {name}\n"), "{name}: the one line");
        assert!(
            read_parked,
            "{name}: the line was read with the owner parked"
        );
        assert_eq!((exit, parks), (0, 1), "{name}: a cut behind the line");
        assert_eq!(first.open, Opened::Cold, "{name}");
        let trip = Trip::standing(cycle.dir()).unwrap().expect("a trip record");
        let held = (trip.of.ordinal, trip.of.instant, trip.kept);
        assert_eq!(held, (1, state, name.ends_with("-write")), "{name}");
        let (rows, acts) = (cycle.ledger().lines.len(), cycle.acts.steps().count());
        assert!(
            rows < acts,
            "{name}: {rows} rows of {acts} acts, so no FILLED"
        );
    }
}

/// Behind its line the fill exits 0 only for a call that ended with no reply or at its limit: another error of
/// the held act's call exits 1.
#[test]
fn a_fill_whose_held_call_ends_in_another_error_behind_its_line_exits_1() {
    let state = State::SegmentWrite;
    let cycle = Cycle::new();
    let arena = shape().arena(TestPlatform::heap(4096));
    let (mut rig, _) = rig(&arena);
    let exercise = &cycle.exercise;
    let (_, (exit, out, read_parked), parks) =
        held(&cycle, &mut rig, (state, false), |kill, parked| {
            filled_until(
                exercise,
                state,
                (kill, parked),
                "the reply is no line of the wire",
            )
        });
    assert_eq!(out, "\nINSTANT segment-write\n");
    assert!(read_parked, "the line was read with the owner parked");
    assert_eq!((exit, parks), (1, 1), "an error that is no cut");
}

/// A clock that reads 0 once and the end of time behind it: the fill's wait for its relay begins and is over.
fn passing() -> impl Fn() -> Option<u64> + Sync {
    let reads = AtomicU64::new(0);
    move || match reads.fetch_add(1, Ordering::AcqRel) {
        0 => Some(0),
        _ => Some(u64::MAX),
    }
}

/// Where the start armed the state and no trip record comes, the fill prints no `INSTANT` line and exits 1 at
/// the limit of its wait, at each of the six states: the armed word alone gives no line. The connection
/// acknowledges each act itself, so the owner takes no fill and holds nothing.
#[test]
fn a_fill_whose_hold_does_not_stand_inside_its_limit_prints_no_instant_line_and_exits_1() {
    for state in FILLS {
        let name = state.name();
        let cycle = Cycle::new();
        let arena = shape().arena(TestPlatform::heap(4096));
        let (mut rig, _) = rig(&arena);
        let exercise = &cycle.exercise;
        let (_, (exit, out, sent), parks) = held(&cycle, &mut rig, (state, false), |kill, _| {
            let (sent, mut out) = (Cell::new(0), Vec::new());
            let counting = |_: &Exercise, _: &Acts, opening: &Opening| {
                let session = opening.session.ok_or("the open record names no session")?;
                Ok(Counting(&sent, session))
            };
            let word = [("INSTANT", name)];
            let var = words(&exercise.base.state, &word);
            let fill = (exercise, own_euid());
            let exit = held_fill_at(&var, fill, counting, &mut out, &passing()).map_err(drop);
            kill.store(true, Ordering::Release);
            (exit, String::from_utf8(out).unwrap(), sent.get())
        });
        assert_eq!((exit, out.as_str(), parks), (Ok(1), "", 0), "{name}");
        let acts = cycle.acts.steps().count() as u64;
        assert_eq!(sent, acts, "{name}: the fill sent every act");
        assert_eq!(Trip::standing(cycle.dir()), Ok(None), "{name}");
    }
}

/// An arming that ended unheld is a miss: the owner acknowledges every act, the fill sends the whole pattern
/// and exits 1 with no `INSTANT` line. The hold here was armed by another layout than the tenure's, so its
/// first write passes on behind an `unheld` line.
#[test]
fn a_fill_behind_an_arming_that_ended_unheld_sends_every_act_and_exits_1_with_no_instant_line() {
    let state = State::SegmentWrite;
    let cycle = Cycle::new();
    let arena = shape().arena(TestPlatform::heap(4096));
    let (mut rig, _) = rig(&arena);
    let exercise = &cycle.exercise;
    let (_, (exit, out), parks) = held(&cycle, &mut rig, (state, true), |kill, _| {
        let mut out = Vec::new();
        let word = [("INSTANT", state.name())];
        let var = words(&exercise.base.state, &word);
        let fill = (exercise, own_euid());
        let exit = held_fill_at(&var, fill, commands::remote, &mut out, &passing()).map_err(drop);
        kill.store(true, Ordering::Release);
        (exit, String::from_utf8(out).unwrap())
    });
    assert_eq!((exit, out.as_str(), parks), (Ok(1), "", 0));
    let (rows, acts) = (cycle.ledger().lines.len(), cycle.acts.steps().count());
    assert_eq!(rows, acts, "the owner acknowledged every act");
    let writes = std::fs::read_to_string(cycle.dir().join(WRITES)).unwrap();
    assert!(
        writes.contains("\"unheld\""),
        "the arming ended unheld: {writes}"
    );
    assert_eq!(Trip::standing(cycle.dir()), Ok(None));
}

/// The trip record that a kept hold of `state` leaves for the start `ordinal` of the cycle of `base` in `dir`,
/// whose start record stands: a range of the state's shape, and one image of it.
fn trip_of((dir, base): (&Path, &Base), (ordinal, state): (u64, State)) -> Trip {
    let start = match state {
        State::ActivationWrite => 8 * UNIT,
        State::RootSlotWrite => 0,
        _ => 100 * UNIT,
    };
    let digest = "0".repeat(64);
    Trip {
        of: hold::Header {
            run: base.run.clone(),
            cycle: base.cycle,
            ordinal,
            started: super::super::reading::launched(dir, ordinal).expect("the start record"),
            instant: state,
        },
        kept: true,
        start,
        len: UNIT as u32,
        old: vec![digest.clone()],
        new: vec![digest],
        prefixes: Vec::new(),
        removed: Vec::new(),
    }
}

/// What each trip record of [`foreign`] is the hold of.
const FOREIGN: [&str; 5] = [
    "another run",
    "another cycle",
    "another start",
    "another state",
    "another start record",
];

/// The five trip records that are not the hold of start 1 at `state`, in the order of [`FOREIGN`]: of another
/// run, another cycle, another start, another state, and of another start record than the one that stands at
/// the ordinal. The record of another start states start 2 by its own start record, which this publishes, so
/// that record differs from the hold of start 1 by its ordinal alone.
fn foreign(at: (&Path, &Base), state: State) -> [Trip; 5] {
    let (dir, base) = at;
    let second = start_record(base, 2, FIRST_BOOT, (2_000_000, None, None), true);
    state::publish(dir, &record_name("start", 2), second.as_bytes()).unwrap();
    let own = trip_of(at, (1, state));
    let of = |change: &dyn Fn(&mut hold::Header)| {
        let mut trip = own.clone();
        change(&mut trip.of);
        trip
    };
    let other = match state {
        State::ActivationWrite => State::RootSlotWrite,
        State::SegmentWrite => State::HeaderWrite,
        _ => State::SegmentWrite,
    };
    [
        of(&|header| header.run.push('x')),
        of(&|header| header.cycle += 1),
        trip_of(at, (2, state)),
        trip_of(at, (1, other)),
        of(&|header| header.started = "1".repeat(64)),
    ]
}

/// A connection to no owner whose first call runs `plant` behind the fill's whole request and then ends as a
/// channel that ended, as every later call does.
struct Planting<P> {
    plant: Option<P>,
}

impl<P: FnOnce()> Call for Planting<P> {
    fn call(&mut self, _: Request) -> Result<Reply, String> {
        if let Some(plant) = self.plant.take() {
            plant();
        }
        Err("the channel ended".to_owned())
    }
}

/// `planted` runs the cell's fill under `state`, [`commands::filled_on`], behind a first tenure that armed it,
/// over a connection to no owner whose first call runs `plant` with the cycle's state directory and base and
/// the flag that the fill's one line raises. It returns the fill's exit and what it wrote.
fn planted(state: State, plant: impl FnOnce((&Path, &Base), &AtomicBool) + Send) -> (i32, String) {
    let cycle = Cycle::new();
    let arena = shape().arena(TestPlatform::heap(4096));
    let (mut rig, _) = rig(&arena);
    let exercise = &cycle.exercise;
    let (_, filled, parks) = held(&cycle, &mut rig, (state, false), |kill, _| {
        let seen = AtomicBool::new(false);
        let mut out = Lined::of(state, &seen);
        let at = (exercise.base.state.as_path(), &exercise.base);
        let connect = |_: &Exercise, _: &Acts, _: &Opening| {
            Ok(Planting {
                plant: Some(|| plant(at, &seen)),
            })
        };
        let word = [("INSTANT", state.name())];
        let var = words(&exercise.base.state, &word);
        let exit = commands::filled_on(&var, (exercise, own_euid()), connect, &mut out);
        kill.store(true, Ordering::Release);
        (exit, String::from_utf8(out.text).unwrap())
    });
    assert_eq!(parks, 0, "the owner took no act and held nothing");
    filled
}

/// The fill takes a trip record only as a confirmed one: beside the mark of a pending publish, and beside that
/// mark moved aside, it prints no line while the entry stands, and its line once the entry is gone.
#[test]
fn a_fill_prints_no_line_for_a_trip_record_beside_its_pending_mark_and_its_line_once_the_mark_is_gone()
 {
    let state = State::SegmentWrite;
    let aside = format!("{}.4242.aside", hold::PENDING);
    for mark in [hold::PENDING, aside.as_str()] {
        let (exit, out) = planted(state, |(dir, base), seen| {
            std::fs::write(dir.join(mark), b"").unwrap();
            let trip = trip_of((dir, base), (1, state));
            state::publish(dir, TRIP, trip.line().as_bytes()).unwrap();
            std::thread::sleep(Duration::from_millis(300));
            assert!(
                !seen.load(Ordering::Acquire),
                "{mark}: a line beside the mark"
            );
            std::fs::remove_file(dir.join(mark)).unwrap();
            let begun = Reading::now();
            while !seen.load(Ordering::Acquire) && begun.elapsed() < SPAN {
                std::thread::sleep(Duration::from_millis(1));
            }
        });
        assert_eq!(
            out, "\nINSTANT segment-write\n",
            "{mark}: the line behind the mark's end"
        );
        assert_eq!(exit, 0, "{mark}");
    }
}

/// The fill takes the trip record of its own run, cycle, last start and state alone, by the start record's
/// digest: one of another prints no line and exits 1.
#[test]
fn a_fill_prints_no_line_for_a_trip_record_of_another_run_cycle_start_state_or_start_record() {
    let state = State::SegmentWrite;
    for (row, name) in FOREIGN.into_iter().enumerate() {
        let (exit, out) = planted(state, |(dir, base), _| {
            let trip = foreign((dir, base), state)[row].clone();
            state::publish(dir, TRIP, trip.line().as_bytes()).unwrap();
            std::thread::sleep(Duration::from_millis(100));
        });
        assert_eq!((exit, out.as_str()), (1, ""), "{name}");
    }
}

/// The relay is the fill's only for a state of a fill that the last start armed as a state: behind a start
/// that armed another state, a later start than the record's writer and an arming by a crash's point, and
/// under every other word, the fill is handed back as the plain one, with no connection made and no byte
/// written.
#[test]
fn a_fill_under_another_word_or_behind_another_arming_is_handed_back_as_the_plain_fill() {
    let state = State::SegmentWrite;
    let cycle = Cycle::new();
    let arena = shape().arena(TestPlatform::heap(4096));
    let (mut rig, _) = rig(&arena);
    let exercise = &cycle.exercise;
    let (_, (exit, ..), _) = held(&cycle, &mut rig, (state, false), |kill, parked| {
        filled_until(exercise, state, (kill, parked), "the channel ended")
    });
    assert_eq!(exit, 0, "premise: the start's arming is a matching one");
    let (dir, base) = (cycle.dir(), cycle.base());
    assert!(powered(state, (dir, base, 1)), "the state the start armed");
    assert!(
        !powered(State::HeaderWrite, (dir, base, 1)),
        "another state"
    );
    let start = start_record(base, 2, FIRST_BOOT, (2_000_000, None, None), true);
    state::publish(dir, &record_name("start", 2), start.as_bytes()).unwrap();
    let open = state::read(dir, &record_name("open", 1)).unwrap().unwrap();
    let later = open.replace("\"ordinal\":1,", "\"ordinal\":2,");
    assert_ne!(later, open, "premise: the open record states its ordinal");
    state::publish(dir, &record_name("open", 2), later.as_bytes()).unwrap();
    assert!(
        !powered(state, (dir, base, 2)),
        "a later start than the writer"
    );
    assert!(
        powered(state, (dir, base, 1)),
        "the writer's own ordinal still"
    );
    let rows = [
        (None, "activation-write"),
        (None, "root-slot-write"),
        (None, "root-slot-landed"),
        (None, "header-write"),
        (None, "acked"),
        (None, "published"),
        (None, "streaming"),
        (None, "payload-write-outstanding"),
        (None, ""),
        (None, "none"),
        (Some("control"), "segment-write"),
    ];
    for (arm, word) in rows {
        let asked = Cell::new(0);
        let connect = |_: &Exercise, _: &Acts, _: &Opening| {
            asked.set(asked.get() + 1);
            Err::<Counting<'_>, _>("no owner".to_owned())
        };
        let set: Vec<(&str, &str)> = (arm.map(|arm| ("ARM", arm)).into_iter())
            .chain([("INSTANT", word)])
            .collect();
        let var = words(dir, &set);
        let mut out = Vec::new();
        let handed = held_fill(&var, (exercise, own_euid()), connect, &mut out);
        assert!(handed.is_err(), "{arm:?} {word:?}: the plain fill");
        assert_eq!((asked.get(), out.len()), (0, 0), "{arm:?} {word:?}");
    }
    let pointed = Cycle::new();
    let arena = shape().arena(TestPlatform::heap(4096));
    let (mut second, _) = super::rig(&arena);
    let _ = super::point::killed::<Doubled>(&pointed, &mut second, state);
    let (dir, base) = (pointed.dir(), pointed.base());
    assert_eq!(
        hold::pointing(dir),
        Ok(Some(true)),
        "premise: a point's arming"
    );
    assert!(
        !powered(state, (dir, base, 1)),
        "an arming by a crash's point"
    );
}

/// Behind a start that armed another state than the fill's word names, the cell's fill is the plain fill: it
/// sends the pattern, prints `FILLED` and exits 0, with no `INSTANT` line. The start's arming here ended
/// unheld, so the owner acknowledges every act.
#[test]
fn a_fill_under_a_state_that_the_last_start_did_not_arm_prints_filled_and_exits_0() {
    let cycle = Cycle::new();
    let arena = shape().arena(TestPlatform::heap(4096));
    let (mut rig, _) = rig(&arena);
    let exercise = &cycle.exercise;
    let armed = (State::SegmentWrite, true);
    let (_, (exit, out), parks) = held(&cycle, &mut rig, armed, |kill, _| {
        let mut out = Vec::new();
        let word = [("INSTANT", "header-write")];
        let var = words(&exercise.base.state, &word);
        let fill = (exercise, own_euid());
        let exit = commands::filled_on(&var, fill, commands::remote, &mut out);
        kill.store(true, Ordering::Release);
        (exit, String::from_utf8(out).unwrap())
    });
    assert_eq!((exit, parks), (0, 0), "{out}");
    let acts = cycle.acts.steps().count();
    let filled = format!("\nFILLED {{\"acts\":{acts},");
    assert!(out.starts_with(&filled), "{out}");
    assert!(!out.contains("INSTANT"), "{out}");
    assert_eq!(cycle.ledger().lines.len(), acts, "the pattern's rows");
}

/// What the wait of a gated start left: its exit, its reasons, its units, and how often it released.
struct Waited {
    exit: i32,
    reasons: Vec<String>,
    units: Lingering,
    released: u32,
}

/// The units of a start of `cycle` at `ordinal`: its unit is listed as active from its launch to its stop.
fn lingering(cycle: &Cycle, ordinal: u64) -> Lingering {
    Lingering {
        ran: Vec::new(),
        stopped: Vec::new(),
        unit: unit_name(cycle.base(), ordinal),
    }
}

/// The start record of start `ordinal`, which a gated start publishes ahead of its bind.
fn launched(cycle: &Cycle, ordinal: u64) {
    let start = start_record(
        cycle.base(),
        ordinal,
        FIRST_BOOT,
        (1_000_000, None, None),
        true,
    );
    let name = record_name("start", ordinal);
    state::publish(cycle.dir(), &name, start.as_bytes()).unwrap();
}

/// The open record and the ready record of a gated owner of start `ordinal` that opened cold.
fn opened_cold(cycle: &Cycle, ordinal: u64) {
    let _words = composing(Composition::Cache { named: None });
    let record = OpenRecord {
        open: Opened::Cold,
        reason_code: OPENED_COLD.to_owned(),
        reason: None,
        generation: Some(3),
        session: Some((3 << 32) + 2),
        owner_file: false,
        fallback: false,
        unproven: false,
        stop: None,
        cut: None,
    };
    let text = open_record(cycle.base(), ordinal, &record);
    state::publish(cycle.dir(), &record_name("open", ordinal), text.as_bytes()).unwrap();
    readied(cycle.base(), ordinal, &sha256_of(WORKLOAD)).unwrap();
}

/// `waited` runs the wait of the gated start `ordinal` of `cycle` whose words armed `armed`: the launch of its
/// unit over `units`, the wait on `clock` under the units' deadline of 5,000,000, and the line on `out`.
fn waited(
    cycle: &Cycle,
    start: (u64, hold::Armed),
    units: Lingering,
    clock: &dyn Fn() -> Option<u64>,
    out: &mut impl Write,
) -> Waited {
    waited_at((cycle.dir(), cycle.base()), start, units, clock, out)
}

/// `waited_at` is [`waited`] for the cycle of `base` in the state directory `dir`.
fn waited_at(
    (dir, base): (&Path, &Base),
    (ordinal, armed): (u64, hold::Armed),
    mut units: Lingering,
    clock: &dyn Fn() -> Option<u64>,
    out: &mut impl Write,
) -> Waited {
    let binder = Worded(
        Cased(
            Binder::new(Host::system(), dir.to_owned()),
            Given::default(),
        ),
        armed,
        None,
        Provider::Scripted,
    );
    let digest = sha256_of(WORKLOAD);
    let released = Cell::new(0);
    let unopened = submitted(
        &words(dir, &[]),
        &binder,
        (base, ordinal, "/usr/bin/true", &digest),
        &mut units,
        clock,
        |opened| opened_by(opened, out),
        |_| {
            released.set(released.get() + 1);
            true
        },
    );
    Waited {
        reasons: unopened.clone().err().unwrap_or_default(),
        exit: exit_told(unopened),
        units,
        released: released.get(),
    }
}

/// A clock that reads one second more at each reading, so the wait of [`waited`] takes three turns and its
/// fifth reading is its limit.
fn stepping() -> impl Fn() -> Option<u64> {
    let now = Cell::new(0_u64);
    move || {
        now.set(now.get() + 1_000_000);
        Some(now.get())
    }
}

/// At each of the two states of the open the cycle's first start prints `INSTANT` and the state's word as its one
/// line, behind the trip record that the owner's hold wrote and with no open record, while the owner stands
/// parked. It sends the unit no stop, releases nothing and exits 3. The owner's tenure runs over the simulated
/// disk on the calling thread, and its park stands until the start's line is flushed; the start waits on a
/// thread of its own.
#[test]
fn the_first_start_prints_its_instant_line_behind_the_owner_s_hold_at_each_state_of_the_open_and_exits_3()
 {
    for state in OPENS {
        let name = state.name();
        let cycle = Cycle::new();
        let arena = shape().arena(TestPlatform::heap(4096));
        let (mut rig, _) = rig(&arena);
        launched(&cycle, 1);
        let tenure = tenure_record(cycle.base(), 1);
        state::publish(cycle.dir(), &record_name("tenure", 1), tenure.as_bytes()).unwrap();
        let (seen, stop) = (
            Arc::new(AtomicBool::new(false)),
            Arc::new(AtomicBool::new(false)),
        );
        let (parks, unread) = (Rc::new(Cell::new(0)), Rc::new(Cell::new(false)));
        let (parked, expired) = (Rc::clone(&parks), Rc::clone(&unread));
        let (read, raised) = (Arc::clone(&seen), Arc::clone(&stop));
        let park = Box::new(move || {
            parked.set(parked.get() + 1);
            let begun = Reading::now();
            while !read.load(Ordering::Acquire) && begun.elapsed() < SPAN {
                std::thread::sleep(Duration::from_millis(1));
            }
            expired.set(!read.load(Ordering::Acquire));
            raised.store(true, Ordering::Release);
        });
        let armed = recorded(cycle.base(), 1, hold::Armed::First(state));
        let Ok(Arming::Recorded(mut writes)) = armed else {
            panic!("the cycle's first tenure begins the writes record");
        };
        let sized = sizing::sized(&widened(&shape()), counted(&cycle.acts), &BOUNDS).unwrap();
        let devices = Devices::default();
        let (attached, ticked) = (Rc::clone(&devices), Rc::clone(&devices));
        rig.watch = Some(Box::new(move |control| {
            attached.borrow_mut().extend(control.cloned());
        }));
        let hold = writes.arm(&sized.layout, park).expect("a record's hold");
        hold.turn = Box::new(move || {
            (ticked.borrow().iter()).for_each(|device| device.tick(u32::MAX));
        });
        assert!(writes.regioned(), "the line of the hold's regions");
        let mut recording = Recording::new(Doubled::made(), writes);
        let (at, line) = ((cycle.dir(), cycle.base()), &seen);
        let units = lingering(&cycle, 1);
        let started = std::thread::scope(|threads| {
            let start = threads.spawn(move || {
                let begun = Reading::now();
                let clock = || Some(u64::try_from(begun.elapsed().as_micros()).unwrap());
                let mut out = Lined::of(state, line);
                let armed = hold::Armed::First(state);
                let waited = waited_at(at, (1, armed), units, &clock, &mut out);
                let open = at.0.join(record_name("open", 1)).exists();
                (waited, String::from_utf8(out.text).unwrap(), open)
            });
            let turns = PacedTicks::default();
            let run = Run {
                pattern: counted(&cycle.acts),
                keys: cycle.exercise.keys,
                stop: Some(&stop),
                stops_at_open: true,
                patience_us: 200_000,
                serving_clock: &Paced::open,
                ticks_ns: &|| turns.read(),
                ..Run::of(1)
            };
            let _ = tenured_by(&mut rig, &mut recording, &cycle.setup, run);
            start.join().unwrap()
        });
        let (waited, out, open) = started;
        assert_eq!(out, format!("\nINSTANT {name}\n"), "{name}: the one line");
        assert!(
            !unread.get(),
            "{name}: the park stood until the line was flushed"
        );
        assert_eq!((waited.exit, &waited.reasons[..]), (3, &[][..]), "{name}");
        assert!(!open, "{name}: no open record stands");
        assert_eq!(parks.get(), 1, "{name}");
        assert_eq!(
            waited.units.stopped,
            Vec::<String>::new(),
            "{name}: no stop"
        );
        assert_eq!(waited.released, 0, "{name}: no release");
        let trip = Trip::standing(cycle.dir())
            .unwrap()
            .expect("the hold's trip record");
        assert_eq!((trip.of.ordinal, trip.of.instant), (1, state), "{name}");
    }
}

/// With no hold inside the limit the first start prints no line, stops its own unit, releases and exits 1, at
/// each of the two states of the open: the armed word alone gives no line. A trip record that the wait first
/// reads in the turn whose clock reading is the limit gives none either.
#[test]
fn a_first_start_whose_hold_does_not_stand_inside_its_limit_prints_no_line_unwinds_and_exits_1() {
    for (state, at_limit) in [(OPENS[0], false), (OPENS[1], false), (OPENS[0], true)] {
        let row = format!(
            "{}, a trip record in the last turn: {at_limit}",
            state.name()
        );
        let cycle = Cycle::new();
        launched(&cycle, 1);
        let unit = unit_name(cycle.base(), 1);
        let (step, readings) = (stepping(), Cell::new(0));
        let clock = || {
            readings.set(readings.get() + 1);
            if at_limit && readings.get() == 4 {
                let trip = trip_of((cycle.dir(), cycle.base()), (1, state));
                state::publish(cycle.dir(), TRIP, trip.line().as_bytes()).unwrap();
            }
            step()
        };
        let mut out = Vec::new();
        let armed = hold::Armed::First(state);
        let waited = waited(&cycle, (1, armed), lingering(&cycle, 1), &clock, &mut out);
        assert_eq!(String::from_utf8(out).unwrap(), "", "{row}: no line");
        assert_eq!(waited.exit, 1, "{row}");
        let late = |why: &String| why.contains("did not stand inside the limit");
        assert!(
            waited.reasons.iter().any(late),
            "{row}: {:?}",
            waited.reasons
        );
        assert_eq!(
            (waited.released, &waited.units.stopped[..]),
            (1, &[unit][..]),
            "{row}"
        );
        assert!(readings.get() >= 5, "{row}: the wait ran to its limit");
        let stands = Trip::standing(cycle.dir()).unwrap().is_some();
        assert_eq!(stands, at_limit, "{row}: premise");
    }
}

/// The first start takes a trip record only as a confirmed one: beside the mark of a pending publish, and
/// beside that mark moved aside, its wait goes on with no line, and it prints its line once the entry is
/// gone. The clock takes the entry away at its third reading, in the wait's second turn, so the hold stands
/// confirmed from the third turn on, whose reading is the clock's fifth.
#[test]
fn a_first_start_prints_no_line_for_a_trip_record_beside_its_pending_mark_and_its_line_once_the_mark_is_gone()
 {
    let state = State::ActivationWrite;
    let aside = format!("{}.4242.aside", hold::PENDING);
    for mark in [hold::PENDING, aside.as_str()] {
        let cycle = Cycle::new();
        launched(&cycle, 1);
        let dir = cycle.dir();
        std::fs::write(dir.join(mark), b"").unwrap();
        let trip = trip_of((dir, cycle.base()), (1, state));
        state::publish(dir, TRIP, trip.line().as_bytes()).unwrap();
        let readings = Cell::new(0_u64);
        let clock = || {
            readings.set(readings.get() + 1);
            if readings.get() == 3 {
                std::fs::remove_file(dir.join(mark)).unwrap();
            }
            Some(readings.get())
        };
        let mut out = Vec::new();
        let armed = hold::Armed::First(state);
        let waited = waited(&cycle, (1, armed), lingering(&cycle, 1), &clock, &mut out);
        let out = String::from_utf8(out).unwrap();
        assert_eq!(out, "\nINSTANT activation-write\n", "{mark}");
        assert_eq!(
            (waited.exit, readings.get()),
            (3, 5),
            "{mark}: the turn that took it"
        );
        assert_eq!(
            (waited.released, waited.units.stopped.len()),
            (0, 0),
            "{mark}"
        );
    }
}

/// The first start takes the trip record of its own run, cycle, ordinal and state alone, by its start record's
/// digest: beside one of another it prints no line, stops its own unit, releases and exits 1.
#[test]
fn a_first_start_prints_no_line_for_a_trip_record_of_another_run_cycle_start_state_or_start_record()
{
    let state = State::ActivationWrite;
    for (row, name) in FOREIGN.into_iter().enumerate() {
        let cycle = Cycle::new();
        launched(&cycle, 1);
        let (dir, unit) = (cycle.dir(), unit_name(cycle.base(), 1));
        let trip = foreign((dir, cycle.base()), state)[row].clone();
        state::publish(dir, TRIP, trip.line().as_bytes()).unwrap();
        assert!(Trip::standing(dir).unwrap().is_some(), "{name}: premise");
        let mut out = Vec::new();
        let armed = hold::Armed::First(state);
        let waited = waited(
            &cycle,
            (1, armed),
            lingering(&cycle, 1),
            &stepping(),
            &mut out,
        );
        assert_eq!(String::from_utf8(out).unwrap(), "", "{name}: no line");
        assert_eq!(waited.exit, 1, "{name}: {:?}", waited.reasons);
        let another = |why: &String| why.starts_with(TRIP) || why.starts_with(WRITES);
        assert!(
            waited.reasons.iter().any(another),
            "{name}: {:?}",
            waited.reasons
        );
        assert_eq!(
            (waited.released, &waited.units.stopped[..]),
            (1, &[unit][..]),
            "{name}"
        );
    }
}

/// The second start of a cycle asks for no hold: with the same words, behind the first start's trip record, it
/// waits for its open record, prints `OPEN` and exits 0.
#[test]
fn the_second_start_of_a_cycle_opens_beside_the_first_start_s_trip_record_and_prints_no_instant_line()
 {
    for state in OPENS {
        let name = state.name();
        let cycle = Cycle::new();
        launched(&cycle, 1);
        launched(&cycle, 2);
        let dir = cycle.dir();
        let trip = trip_of((dir, cycle.base()), (1, state));
        state::publish(dir, TRIP, trip.line().as_bytes()).unwrap();
        opened_cold(&cycle, 2);
        let mut out = Vec::new();
        let armed = hold::Armed::Later(state, 1);
        let waited = waited(
            &cycle,
            (2, armed),
            lingering(&cycle, 2),
            &stepping(),
            &mut out,
        );
        let out = String::from_utf8(out).unwrap();
        assert!(out.starts_with("\nOPEN {"), "{name}: {out}");
        assert!(!out.contains("INSTANT"), "{name}: {out}");
        assert_eq!((waited.exit, &waited.reasons[..]), (0, &[][..]), "{name}");
        assert_eq!(
            (waited.released, waited.units.stopped.len()),
            (0, 0),
            "{name}"
        );
    }
}

/// A confirmed trip record beside a unit that ended gives no line: the start reads the units' listing behind
/// the record, ends as with no open record and exits 1.
#[test]
fn a_first_start_prints_no_line_for_a_confirmed_trip_record_beside_a_unit_that_ended() {
    let state = State::RootSlotWrite;
    let cycle = Cycle::new();
    launched(&cycle, 1);
    let dir = cycle.dir();
    let trip = trip_of((dir, cycle.base()), (1, state));
    state::publish(dir, TRIP, trip.line().as_bytes()).unwrap();
    let ended = Lingering {
        stopped: vec![unit_name(cycle.base(), 1)],
        ..lingering(&cycle, 1)
    };
    let mut out = Vec::new();
    let armed = hold::Armed::First(state);
    let waited = waited(&cycle, (1, armed), ended, &stepping(), &mut out);
    assert_eq!(String::from_utf8(out).unwrap(), "", "no line");
    let ended = "the unit ended with no open record".to_owned();
    assert_eq!((waited.exit, waited.reasons.first()), (1, Some(&ended)));
    assert_eq!(waited.released, 1, "the unwind's release");
}

/// A first start that armed a state of the open and whose owner opened with no hold is a miss: no `OPEN`, no
/// `INSTANT`, its own unit stopped, the device released, exit 1. The same records under no instant are an open
/// that stands: `OPEN` and exit 0.
#[test]
fn an_armed_first_start_whose_owner_opened_with_no_hold_prints_no_line_unwinds_and_exits_1() {
    let state = State::ActivationWrite;
    let rows = [(hold::Armed::First(state), 1), (hold::Armed::Nothing, 0)];
    for (armed, exit) in rows {
        let cycle = Cycle::new();
        launched(&cycle, 1);
        opened_cold(&cycle, 1);
        let unit = unit_name(cycle.base(), 1);
        let mut out = Vec::new();
        let waited = waited(
            &cycle,
            (1, armed),
            lingering(&cycle, 1),
            &stepping(),
            &mut out,
        );
        let out = String::from_utf8(out).unwrap();
        assert_eq!(waited.exit, exit, "{armed:?}: {:?}", waited.reasons);
        if exit == 0 {
            assert!(out.starts_with("\nOPEN {"), "{armed:?}: {out}");
            assert_eq!((waited.released, waited.units.stopped.len()), (0, 0));
            continue;
        }
        assert_eq!(out, "", "{armed:?}: neither line");
        let missed = "the owner of start 1 opened, and its words arm a hold ahead of its open";
        assert_eq!(waited.reasons.first().map(String::as_str), Some(missed));
        assert_eq!(
            (waited.released, &waited.units.stopped[..]),
            (1, &[unit][..])
        );
    }
}

/// A line that standard output does not take ends the held start as a failed wait: exit 1, its own unit stopped
/// and the device released.
#[test]
fn a_held_start_whose_instant_line_is_not_taken_stops_its_unit_releases_and_exits_1() {
    let state = State::ActivationWrite;
    let cycle = Cycle::new();
    launched(&cycle, 1);
    let (dir, unit) = (cycle.dir(), unit_name(cycle.base(), 1));
    let trip = trip_of((dir, cycle.base()), (1, state));
    state::publish(dir, TRIP, trip.line().as_bytes()).unwrap();
    let mut full: &mut [u8] = &mut [];
    let armed = hold::Armed::First(state);
    let waited = waited(
        &cycle,
        (1, armed),
        lingering(&cycle, 1),
        &stepping(),
        &mut full,
    );
    let unwritten = "standard output: WriteZero".to_owned();
    assert_eq!((waited.exit, waited.reasons.first()), (1, Some(&unwritten)));
    assert_eq!(
        (waited.released, &waited.units.stopped[..]),
        (1, &[unit][..])
    );
}
