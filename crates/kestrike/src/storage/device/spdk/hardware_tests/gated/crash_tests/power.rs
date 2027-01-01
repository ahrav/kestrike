//! The line a command prints while the gated owner is parked at a state of the exercise `power-interruption`:
//! the cell's `fill` at the six states of a fill, over the simulated disk, and the gated `start` at the two
//! states of the open.

use std::ffi::OsString;
use std::io::{Read, Write};
use std::os::unix::net::UnixStream;

use super::super::super::cell::binding::{Binder, Host};
use super::super::super::cell::commands::{Begun, Owner, exit_told, opened_by, submitted};
use super::super::super::cell::exercise::{SCAN_ENTRIES, composing, open_record};
use super::super::super::cell::owner::OpenRecord;
use super::super::super::cell::rules::{Composition, OPENED_COLD};
use super::super::super::cell::units::{Hold, unit_name};
use super::super::clock::Provider;
use super::super::commands::{Cased, Worded, recorded};
use super::super::commands_tests::Lingering;
use super::super::crash::{Shared, held_fill, held_fill_over, powered};
use super::super::hold::{self, Arming, Recording, TRIP, Trip, WRITES};
use super::super::instant::Instant as State;
use super::super::owner::{BOUNDS, TIME_CEILING_NS};
use super::super::owner_tests::{Made, tenured_by, widened};
use super::super::sizing;
use super::point::{Devices, flags, served};
use super::*;

const UNIT: u64 = 4096;

/// The six states of a fill, behind the open, each with its word as the guide writes it.
const FILLS: [(State, &str); 6] = [
    (State::SegmentWrite, "segment-write"),
    (State::SegmentLanded, "segment-landed"),
    (State::HeaderWrite, "header-write"),
    (State::HeaderLanded, "header-landed"),
    (State::SuffixWrite, "suffix-write"),
    (State::SuffixLanded, "suffix-landed"),
];

/// The two states of the open that the network-disk kind admits, each with its word as the guide writes it.
const OPENS: [(State, &str); 2] = [
    (State::ActivationWrite, "activation-write"),
    (State::RootSlotWrite, "root-slot-write"),
];

/// The acts of the fixture's pattern over its eight keys, counted by hand from the keys' fates: eight fills; an
/// invalidation and a second fill for each of the four keys that are filled twice, keys 1, 3, 4 and 5; and one
/// invalidation for key 7, which is invalidated. Keys 0, 2 and 6 are filled once.
const ACTS: usize = 17;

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
/// the word, and nothing else.
struct Lined<'s> {
    text: Vec<u8>,
    line: String,
    seen: &'s AtomicBool,
}

impl<'s> Lined<'s> {
    fn of(word: &str, seen: &'s AtomicBool) -> Self {
        Self {
            text: Vec::new(),
            line: format!("\nINSTANT {word}\n"),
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

    fn ending(&self) -> Option<Box<dyn Fn() -> Result<bool, String> + Send>> {
        self.call.ending()
    }
}

/// `filled_until` runs the cell's fill under the state of the word `name`, [`commands::filled_on`], over the
/// owner's own connection, and raises `kill` once the fill's one line stands on its output and the owner stands
/// parked, or the fill returned. Behind the kill the fill's call ends with `error`. It returns the fill's exit,
/// what it wrote, and whether the line stood with the owner parked while the fill had not returned and no kill
/// was raised.
///
/// The wait for the line and the park ends at [`SPAN`] of the real clock, which bounds a fill that never prints:
/// the callers hold the flag it returns, so a line that came no sooner fails them and passes none.
fn filled_until(
    exercise: &Exercise,
    name: &str,
    (kill, parked): (&AtomicBool, &AtomicBool),
    error: &'static str,
) -> (i32, String, bool) {
    let (seen, returned) = (AtomicBool::new(false), AtomicBool::new(false));
    let mut out = Lined::of(name, &seen);
    let word = [("INSTANT", name)];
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
/// line of its own, and the line stands with the owner parked at the hold while the fill has not returned.
/// It prints nothing else: no `HELD` line, and no `FILLED` line, since the hold leaves the pattern short. The
/// interruption then ends the fill's outstanding call with no reply, and the fill exits 0.
#[test]
fn the_cell_s_fill_prints_one_instant_line_while_the_gated_owner_is_parked_at_each_state_of_a_fill()
{
    for (state, name) in FILLS {
        let cycle = Cycle::new();
        let arena = shape().arena(TestPlatform::heap(4096));
        let (mut rig, _) = rig(&arena);
        let exercise = &cycle.exercise;
        let (first, (exit, out, read_parked), parks) =
            held(&cycle, &mut rig, (state, false), |kill, parked| {
                filled_until(exercise, name, (kill, parked), "the channel ended")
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
        let (rows, acts) = (cycle.ledger().lines.len(), ACTS);
        assert!(
            rows < acts,
            "{name}: {rows} rows of {acts} acts, so no FILLED"
        );
    }
}

/// Behind its line the fill exits 0 only for a call that ended with no reply or at its limit: another error of
/// the outstanding call exits 1.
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
                "segment-write",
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

/// `out` is the one line of a fill that sent the whole pattern of `acts` acts: `FILLED` with that count and the
/// session, and no `INSTANT`.
fn assert_filled(out: &str, acts: u64) {
    let line = out.strip_prefix("\nFILLED ").expect("a FILLED line alone");
    let line = line.strip_suffix('\n').expect("a whole line");
    assert!(!line.contains('\n'), "one line: {out}");
    let line: serde_json::Value = serde_json::from_str(line).unwrap();
    assert_eq!(line["acts"], acts, "{out}");
    assert!(line["session"].is_u64(), "{out}");
}

/// `out` is the two whole lines of a fill that sent the whole pattern of `acts` acts beside a hold at `word`: the
/// `INSTANT` line ahead of the `FILLED` line or behind it, each once. The `INSTANT` line is taken off the
/// output's start or its end alone, so an output that holds it inside the `FILLED` line is refused.
fn assert_both(out: &str, word: &str, acts: u64) {
    let instant = format!("\nINSTANT {word}\n");
    let filled =
        (out.strip_prefix(instant.as_str())).or_else(|| out.strip_suffix(instant.as_str()));
    let filled = filled.unwrap_or_else(|| {
        panic!("INSTANT stands whole ahead of the FILLED line or behind it: {out:?}")
    });
    assert_filled(filled, acts);
}

/// Where the start armed the state and no trip record comes, the fill prints no `INSTANT` line and exits 1 at
/// the limit of its wait, at each of the six states: the armed word alone gives no line. The connection
/// acknowledges each act itself, so the owner takes no fill and holds nothing, and the fill's own output takes
/// the `FILLED` line of the whole pattern.
#[test]
fn a_fill_whose_hold_does_not_stand_inside_its_limit_prints_no_instant_line_and_exits_1() {
    for (state, name) in FILLS {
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
            let fill = (exercise, own_euid());
            let exit =
                held_fill_over(Some(state), fill, counting, &mut out, &passing()).map_err(drop);
            kill.store(true, Ordering::Release);
            (exit, String::from_utf8(out).unwrap(), sent.get())
        });
        assert_eq!((exit, parks), (Ok(1), 0), "{name}");
        let acts = ACTS as u64;
        assert_filled(&out, acts);
        assert_eq!(sent, acts, "{name}: the fill sent every act");
        assert_eq!(Trip::standing(cycle.dir()), Ok(None), "{name}");
    }
}

/// An arming that ended unheld is a miss: the owner acknowledges every act, the fill sends the whole pattern,
/// prints `FILLED` and exits 1 with no `INSTANT` line. The hold here was armed by another layout than the tenure's, so its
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
        let fill = (exercise, own_euid());
        let relayed = held_fill_over(Some(state), fill, commands::remote, &mut out, &passing());
        let exit = relayed.map_err(drop);
        kill.store(true, Ordering::Release);
        (exit, String::from_utf8(out).unwrap())
    });
    assert_eq!((exit, parks), (Ok(1), 0), "{out}");
    let (rows, acts) = (cycle.ledger().lines.len(), ACTS);
    assert_filled(&out, acts as u64);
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

/// A connection to no owner whose first call runs `plant` behind the fill's whole request. Each call is then
/// acknowledged by `acks`, or with none ends as a channel that ended. Its look at the peer's end is `ended`'s.
struct Planting<'c, P> {
    plant: Option<P>,
    acks: Option<Counting<'c>>,
    ended: Option<Ended>,
}

/// What a connection's look at its peer's end gives, and the flags it raises.
#[derive(Clone, Default)]
struct Ended {
    /// Whether the peer has ended.
    gone: Arc<AtomicBool>,
    /// Raised by each look.
    looked: Arc<AtomicBool>,
    /// Raised as the thread that looked ends: the fill's watcher has then decided.
    left: Arc<AtomicBool>,
    look: Looks,
}

#[derive(Clone, Copy, Default)]
enum Looks {
    #[default]
    Reads,
    Fails(&'static str),
    Panics,
    /// Panics with a payload whose drop panics.
    Bursts,
}

/// The payload of a look's panic whose drop panics in its turn.
struct Bursting;

impl Drop for Bursting {
    fn drop(&mut self) {
        panic!("the payload of a case's look panics at its drop");
    }
}

impl<P: FnOnce()> Call for Planting<'_, P> {
    fn call(&mut self, request: Request) -> Result<Reply, String> {
        if let Some(plant) = self.plant.take() {
            plant();
        }
        match &mut self.acks {
            Some(acks) => acks.call(request),
            None => Err("the channel ended".to_owned()),
        }
    }

    fn ending(&self) -> Option<Box<dyn Fn() -> Result<bool, String> + Send>> {
        let Ended {
            gone,
            looked,
            left,
            look,
        } = self.ended.clone()?;
        Some(Box::new(move || {
            looked.store(true, Ordering::Release);
            at_end(&left);
            match look {
                Looks::Reads => Ok(gone.load(Ordering::Acquire)),
                Looks::Fails(why) => Err(why.to_owned()),
                Looks::Panics => panic!("the look of a case panics"),
                Looks::Bursts => std::panic::panic_any(Bursting),
            }
        }))
    }
}

/// `planted` runs the cell's fill under the state and word `at`, [`commands::filled_on`], behind a first tenure
/// that armed the state, over a connection to no owner whose first call runs `plant` with the cycle's state
/// directory and base and the flag that the fill's one line raises, and that acknowledges every act where
/// `acks` is set. With a clock `now` the fill is the relay's on that clock, [`held_fill_over`], and with `ended`
/// the connection gives that look at its peer's end. It returns the fill's exit and what it wrote.
fn planted(
    ((state, name), acks): ((State, &str), bool),
    (now, ended): (Option<Shared<'_>>, Option<Ended>),
    plant: impl FnOnce((&Path, &Base), &AtomicBool) + Send,
) -> (i32, String) {
    let seen = AtomicBool::new(false);
    let mut out = Lined::of(name, &seen);
    let exit = planted_to(
        ((state, name), acks),
        (now, ended),
        (&mut out, &seen),
        plant,
    );
    (exit, String::from_utf8(out.text).unwrap())
}

fn planted_to(
    ((state, name), acks): ((State, &str), bool),
    (now, ended): (Option<Shared<'_>>, Option<Ended>),
    (out, seen): (&mut (impl Write + Send), &AtomicBool),
    plant: impl FnOnce((&Path, &Base), &AtomicBool) + Send,
) -> i32 {
    let cycle = Cycle::new();
    let arena = shape().arena(TestPlatform::heap(4096));
    let (mut rig, _) = rig(&arena);
    let exercise = &cycle.exercise;
    let (_, exit, parks) = held(&cycle, &mut rig, (state, false), |kill, _| {
        let at = (exercise.base.state.as_path(), &exercise.base);
        let sent = Cell::new(0);
        let connect = |_: &Exercise, _: &Acts, opening: &Opening| {
            let session = opening.session.ok_or("the open record names no session")?;
            Ok(Planting {
                plant: Some(|| plant(at, seen)),
                acks: acks.then_some(Counting(&sent, session)),
                ended,
            })
        };
        let word = [("INSTANT", name)];
        let var = words(&exercise.base.state, &word);
        let fill = (exercise, own_euid());
        let exit = match now {
            None => commands::filled_on(&var, fill, connect, out),
            Some(now) => {
                let relayed = held_fill_over(Some(state), fill, connect, out, now);
                relayed.map_err(drop).expect("the relay's fill")
            }
        };
        kill.store(true, Ordering::Release);
        exit
    });
    assert_eq!(parks, 0, "the owner took no act and held nothing");
    exit
}

/// While a call is outstanding the fill takes a hold only inside the end of that call: one limit, 160 s here,
/// behind the reading of the fill's clock ahead of the request. A confirmed trip record that the watcher first
/// reads at that end gives no `INSTANT` line, and the fill exits 1 behind the call's error. The same record read
/// a microsecond inside the end gives the line, and the fill exits 0 behind its cut. The clock reads 0 ahead of
/// the request, on the fill's thread, and the row's reading on every other thread, where the watcher takes it
/// behind the record. The call stays outstanding until the line stands or the watcher's thread has ended, so
/// its error closes the word behind the watcher's decision alone: a watcher that took the record at the end
/// finds the word open and prints. [`SPAN`] of the real clock bounds a watcher that does neither, and the row
/// holds that the call was released ahead of that bound.
#[test]
fn a_fill_prints_no_line_for_a_hold_first_read_at_the_end_of_its_outstanding_call_and_its_line_a_microsecond_inside()
 {
    const END: u64 = 160_000_000;
    let at = FILLS[0];
    for (reading, exit, line) in [(END, 1, ""), (END - 1, 0, "\nINSTANT segment-write\n")] {
        let (read, decided) = (AtomicBool::new(false), AtomicBool::new(false));
        let ended = Arc::new(AtomicBool::new(false));
        let fill = std::sync::OnceLock::new();
        let now = || {
            let thread = std::thread::current().id();
            if *fill.get_or_init(|| thread) == thread {
                return Some(0);
            }
            at_end(&ended);
            read.store(true, Ordering::Release);
            Some(reading)
        };
        let filled = planted(
            (at, false),
            (Some(&now), Some(Ended::default())),
            |(dir, base), seen| {
                let trip = trip_of((dir, base), (1, at.0));
                state::publish(dir, TRIP, trip.line().as_bytes()).unwrap();
                let begun = Reading::now();
                let released = || match exit {
                    0 => seen.load(Ordering::Acquire),
                    _ => seen.load(Ordering::Acquire) || ended.load(Ordering::Acquire),
                };
                while !released() && begun.elapsed() < SPAN {
                    std::thread::sleep(Duration::from_millis(1));
                }
                decided.store(released(), Ordering::Release);
            },
        );
        assert_eq!(filled, (exit, line.to_owned()), "read at {reading}");
        assert!(
            read.load(Ordering::Acquire),
            "read at {reading}: the watcher read the clock behind the record"
        );
        assert!(
            decided.load(Ordering::Acquire),
            "read at {reading}: the call stayed outstanding until the watcher had decided"
        );
    }
}

/// Each flag that a clock or a look of a case lodges with the watcher's thread is raised as that thread ends, so
/// a call that stays outstanding until its flag stands is released behind the watcher's decision. One fill here
/// runs over a clock that stays inside the call's end and lodges its own flag, and over a look that fails and
/// lodges the look's flag: the fill exits 1 with no line, and both flags stand behind it. A lodging that kept
/// one flag a thread would leave the look's flag down, and a call that waited on it would fall back to its
/// bound. [`SPAN`] of the real clock bounds the wait for the two flags, which a thread's end raises behind the
/// fill's return: the bound is one inside which the right lodging must act, and the wait ends at the flags.
#[test]
fn a_clock_and_a_look_of_one_watcher_each_raise_their_flag_as_the_watcher_s_thread_ends() {
    let at = FILLS[0];
    let ended = Ended {
        look: Looks::Fails("the poll of the connection: InvalidInput"),
        ..Ended::default()
    };
    let (looked, left) = (Arc::clone(&ended.looked), Arc::clone(&ended.left));
    let (asked, timed) = (Arc::clone(&looked), Arc::new(AtomicBool::new(false)));
    let fill = std::sync::OnceLock::new();
    let now = || {
        let thread = std::thread::current().id();
        if *fill.get_or_init(|| thread) == thread {
            return Some(0);
        }
        at_end(&timed);
        Some(1)
    };
    // The first call stays outstanding until the watcher looked, so the watcher reads the record under that
    // call's end and asks the clock ahead of its look.
    let (exit, out) = planted((at, true), (Some(&now), Some(ended)), |(dir, base), _| {
        let trip = trip_of((dir, base), (1, at.0));
        state::publish(dir, TRIP, trip.line().as_bytes()).unwrap();
        let begun = Reading::now();
        while !asked.load(Ordering::Acquire) && begun.elapsed() < SPAN {
            std::thread::sleep(Duration::from_millis(1));
        }
    });
    assert_eq!(exit, 1, "{out}");
    assert!(!out.contains("INSTANT"), "{out}");
    assert!(
        looked.load(Ordering::Acquire),
        "the watcher looked at the connection's end, behind its reading of the clock"
    );
    let raised = || (timed.load(Ordering::Acquire), left.load(Ordering::Acquire));
    let begun = Reading::now();
    while raised() != (true, true) && begun.elapsed() < SPAN {
        std::thread::sleep(Duration::from_millis(1));
    }
    assert_eq!(
        raised(),
        (true, true),
        "the clock's flag and the look's, each raised as the watcher's thread ended"
    );
}

/// The observer models a competing fill thread at `RecordStep::DirectorySync`.
/// The watcher holds `limit` through `RecordStep::DirectorySync`, so `try_lock` fails for both proposed changes.
#[test]
fn a_fill_s_watcher_holds_a_record_to_the_end_that_stood_ahead_of_its_read_though_the_fill_clears_or_replaces_it_under_the_sync()
 {
    use super::super::super::cell::binding::{RecordStep, SCRIPT, Script};
    const END: u64 = 160_000_000;
    let state = State::SegmentWrite;
    let rows = [(None, END), (Some(2 * END), END), (None, END - 1)];
    let turns = rows.map(|(change, reading)| {
        let cycle = Cycle::new();
        launched(&cycle, 1);
        let dir = cycle.dir();
        let trip = trip_of((dir, cycle.base()), (1, state));
        state::publish(dir, TRIP, trip.line().as_bytes()).unwrap();
        let limit = Arc::new(Mutex::new(Some(END)));
        let refused = Rc::new(Cell::new(None));
        let (shared, noted) = (Arc::clone(&limit), Rc::clone(&refused));
        SCRIPT.set(Some(Script {
            outcomes: Vec::new(),
            reached: Vec::new(),
            observe: Box::new(move |step| {
                if step == RecordStep::DirectorySync {
                    let held = shared.try_lock();
                    noted.set(Some(held.is_err()));
                    if let Ok(mut limit) = held {
                        *limit = change;
                    }
                }
            }),
        }));
        let (asked, raised) = (AtomicU64::new(1), AtomicBool::new(true));
        let (word, mut out) = (std::sync::OnceLock::new(), Vec::new());
        let relayed = watched(
            (dir, cycle.base(), 1),
            (Instant::Point(state), Some(SESSION), cycle.exercise.keys),
            (&asked, &raised),
            (&raised, &word),
            (&limit, &move || Some(reading), &|| Ok(false)),
            (Lines::Instant, &mut out),
        );
        SCRIPT.take();
        let out = String::from_utf8(out).unwrap();
        (relayed, out, word.get().is_none(), refused.get())
    });
    let line = "\nINSTANT segment-write\n".to_owned();
    let expected = [
        (Ok(false), String::new(), true, Some(true)),
        (Ok(false), String::new(), true, Some(true)),
        (Ok(true), line, false, Some(true)),
    ];
    assert_eq!(
        turns, expected,
        "what the turn returned, what it wrote, whether it left the word open, and whether the limit's lock \
         refused the fill's write under the sync: for an end cleared and an end replaced with the clock at \
         the end, and for an end cleared with the clock a microsecond inside it"
    );
}

/// Under [`Lines::Instant`] the watcher takes the limit's lock ahead of its read of the trip record, so the fill
/// changes no end between that read and the watcher's look at the limit. The case holds the lock with the end
/// in place and the clock at that end while the watcher runs on another thread, and counts no open of the
/// trip record while it holds it. It then clears the end, or replaces it by a later one, and frees the lock:
/// the watcher reads the record under the end that then stands and prints its line.
///
/// The bound is one inside which a wrong watcher must act: a watcher that reads the record ahead of the lock
/// opens it inside those 300 ms, and a right one opens nothing under the case's lock whatever the scheduling is.
#[test]
fn a_fill_s_watcher_opens_no_trip_record_while_the_fill_holds_the_limit_s_lock() {
    const END: u64 = 160_000_000;
    const BOUND: Duration = Duration::from_millis(300);
    let state = State::SegmentWrite;
    let turns = [None, Some(2 * END)].map(|change| {
        let cycle = Cycle::new();
        launched(&cycle, 1);
        let (dir, base, keys) = (cycle.dir(), cycle.base(), cycle.exercise.keys);
        let trip = trip_of((dir, base), (1, state));
        state::publish(dir, TRIP, trip.line().as_bytes()).unwrap();
        let opens = Opens::watching(&dir.join(TRIP));
        let limit = Mutex::new(Some(END));
        let (asked, raised) = (AtomicU64::new(1), AtomicBool::new(true));
        let (word, mut out) = (std::sync::OnceLock::new(), Vec::new());
        let (under, relayed) = std::thread::scope(|threads| {
            let mut held = limit.lock().unwrap();
            let watcher = threads.spawn(|| {
                watched(
                    (dir, base, 1),
                    (Instant::Point(state), Some(SESSION), keys),
                    (&asked, &raised),
                    (&raised, &word),
                    (&limit, &|| Some(END), &|| Ok(false)),
                    (Lines::Instant, &mut out),
                )
            });
            std::thread::sleep(BOUND);
            let under = opens.taken();
            *held = change;
            drop(held);
            (under, watcher.join().unwrap())
        });
        (under, relayed, String::from_utf8(out).unwrap())
    });
    let line = "\nINSTANT segment-write\n".to_owned();
    assert_eq!(
        turns,
        [(0, Ok(true), line.clone()), (0, Ok(true), line)],
        "the opens of the trip record while the case held the limit's lock, what the turn behind the lock \
         returned and what it wrote, under the end that then stood: for an end cleared and for an end replaced"
    );
}

/// Under [`Lines::Both`], the crash exercise's fill, the watcher reads its record ahead of the limit's lock, so
/// its read never keeps the fill's last wait from starting: that wait takes the lock ahead of its clock. The
/// case holds the lock of an empty limit while the watcher runs on another thread, and the watcher opens the
/// standing trip record while the case still holds it. Behind the lock it relays both lines.
///
/// The bound is one inside which a right watcher must act: 10 s of the real clock, and the wait ends at the
/// first open. A watcher that takes the lock ahead of its read opens nothing inside it.
#[test]
fn the_crash_exercise_s_watcher_reads_its_record_while_the_limit_s_lock_is_held() {
    const BOUND: Duration = Duration::from_secs(10);
    let state = State::SegmentWrite;
    let cycle = Cycle::new();
    launched(&cycle, 1);
    let (dir, base, keys) = (cycle.dir(), cycle.base(), cycle.exercise.keys);
    let trip = trip_of((dir, base), (1, state));
    state::publish(dir, TRIP, trip.line().as_bytes()).unwrap();
    let opens = Opens::watching(&dir.join(TRIP));
    let limit = Mutex::new(None);
    let (asked, raised) = (AtomicU64::new(1), AtomicBool::new(true));
    let (word, mut out) = (std::sync::OnceLock::new(), Vec::new());
    let (under, relayed) = std::thread::scope(|threads| {
        let held = limit.lock().unwrap();
        let watcher = threads.spawn(|| {
            watched(
                (dir, base, 1),
                (Instant::Point(state), Some(SESSION), keys),
                (&asked, &raised),
                (&raised, &word),
                (&limit, &clock_us, &|| Ok(false)),
                (Lines::Both, &mut out),
            )
        });
        let (begun, mut under) = (Reading::now(), 0);
        while under == 0 && begun.elapsed() < BOUND {
            std::thread::sleep(Duration::from_millis(1));
            under += opens.taken();
        }
        drop(held);
        (under, watcher.join().unwrap())
    });
    assert!(
        under >= 1,
        "the watcher opened the trip record while the case held the limit's lock"
    );
    let lines = format!(
        "\nHELD {}\n\nINSTANT segment-write\n",
        trip.line().trim_end()
    );
    assert_eq!(
        (relayed, String::from_utf8(out).unwrap()),
        (Ok(true), lines)
    );
}

/// A connection that notes the watcher's limit as it stands inside its call, and acknowledges the call.
struct Limited<'l> {
    limit: &'l Mutex<Option<u64>>,
    stood: &'l Mutex<Option<Option<u64>>>,
}

impl Call for Limited<'_> {
    fn call(&mut self, _: Request) -> Result<Reply, String> {
        *self.stood.lock().unwrap() = Some(*self.limit.lock().unwrap());
        Ok(Reply {
            session: SESSION,
            replied: Replied::Acked,
        })
    }
}

/// The one fill of key 0 that the cases of the relay send.
fn one_fill() -> Request {
    Request {
        op: Op::Fill,
        key: 0,
        version: 1,
        class: 0,
    }
}

/// The relay of a power fill reads the end of its next call under the limit's lock: the end it writes for the
/// watcher is one limit, 160 s here, behind a reading of the clock that follows its wait for the watcher's turn.
/// The case holds the lock as the relay's call begins on another thread, moves the clock on by 7 s and frees
/// the lock, and the connection finds that later reading's end in the limit. A relay that read the clock ahead
/// of its wait would write an end that the clock had passed by the length of the watcher's turn.
///
/// The bound is one inside which a wrong relay must act: the clock raises a flag at each reading, and the case
/// moves the clock at that flag or behind 300 ms. A right relay reads no clock while the case holds the lock,
/// whatever the scheduling is.
#[test]
fn a_power_fill_s_relay_reads_the_end_of_its_call_behind_its_wait_for_the_limit_s_lock() {
    const BOUND: Duration = Duration::from_millis(300);
    const MOVED: u64 = 7_000_000;
    const LIMIT_S: u64 = 160;
    let acts = Cycle::new().acts.clone();
    let (limit, stood) = (Mutex::new(None), Mutex::new(None));
    let (clock, read) = (AtomicU64::new(0), AtomicBool::new(false));
    let now = || {
        read.store(true, Ordering::Release);
        Some(clock.load(Ordering::Acquire))
    };
    let replied = std::thread::scope(|threads| {
        let held = limit.lock().unwrap();
        let call = threads.spawn(|| {
            let connection = Limited {
                limit: &limit,
                stood: &stood,
            };
            let noted = Noted::connected(connection, acts, SESSION);
            let mut relay = Relay::bounding(&noted, (&limit, &now, LIMIT_S));
            relay.call(one_fill()).map(|reply| reply.replied)
        });
        let begun = Reading::now();
        while !read.load(Ordering::Acquire) && begun.elapsed() < BOUND {
            std::thread::sleep(Duration::from_millis(1));
        }
        clock.store(MOVED, Ordering::Release);
        drop(held);
        call.join().unwrap()
    });
    assert_eq!(replied, Ok(Replied::Acked));
    assert_eq!(
        *stood.lock().unwrap(),
        Some(Some(MOVED + LIMIT_S * 1_000_000)),
        "the end that stood in the limit inside the call"
    );
    assert_eq!(
        *limit.lock().unwrap(),
        None,
        "behind an acknowledgment the word is open, and the relay took the end back"
    );
}

/// A connection whose call waits for `locked` and then ends as a channel that ended.
struct Failing<'f> {
    entered: &'f AtomicBool,
    locked: &'f AtomicBool,
}

impl Call for Failing<'_> {
    fn call(&mut self, _: Request) -> Result<Reply, String> {
        self.entered.store(true, Ordering::Release);
        let begun = Reading::now();
        while !self.locked.load(Ordering::Acquire) && begun.elapsed() < SPAN {
            std::thread::sleep(Duration::from_millis(1));
        }
        Err("the channel ended".to_owned())
    }
}

/// A call of a power fill that closed the word returns with no wait for the limit's lock: no line can follow,
/// so the fill keeps neither its ledger's lock nor its look's copy of the connection for the watcher's turn.
/// The connection's call fails once the case holds the lock, and the relay's call returns while the case still
/// holds it. The end of that call stays in the limit, and a turn of the watcher behind it, over a confirmed
/// record inside that end, finds the word closed and writes nothing.
///
/// The bound is one inside which a right relay must act: 10 s of the real clock, and the wait ends at the
/// call's return. A relay that waits for the lock behind a closed word does not return inside it.
#[test]
fn a_power_fill_s_relay_whose_call_closed_the_word_returns_while_the_limit_s_lock_is_held() {
    const BOUND: Duration = Duration::from_secs(10);
    const LIMIT_S: u64 = 160;
    let state = State::SegmentWrite;
    let cycle = Cycle::new();
    launched(&cycle, 1);
    let (dir, base, keys) = (cycle.dir(), cycle.base(), cycle.exercise.keys);
    let acts = cycle.acts.clone();
    let limit = Mutex::new(None);
    let (entered, locked) = (AtomicBool::new(false), AtomicBool::new(false));
    let returned = AtomicBool::new(false);
    let now = || Some(0);
    let (inside, ended) = std::thread::scope(|threads| {
        let call = threads.spawn(|| {
            let connection = Failing {
                entered: &entered,
                locked: &locked,
            };
            let noted = Noted::connected(connection, acts, SESSION);
            let mut relay = Relay::bounding(&noted, (&limit, &now, LIMIT_S));
            let reply = relay.call(one_fill());
            returned.store(true, Ordering::Release);
            (reply, matches!(noted.word.get(), Some(Word::Closed)))
        });
        let begun = Reading::now();
        while !entered.load(Ordering::Acquire) && begun.elapsed() < SPAN {
            std::thread::sleep(Duration::from_millis(1));
        }
        let held = limit.lock().unwrap();
        locked.store(true, Ordering::Release);
        let begun = Reading::now();
        while !returned.load(Ordering::Acquire) && begun.elapsed() < BOUND {
            std::thread::sleep(Duration::from_millis(1));
        }
        let inside = returned.load(Ordering::Acquire);
        drop(held);
        (inside, call.join().unwrap())
    });
    assert!(
        inside,
        "the relay's call returned while the case held the limit's lock"
    );
    assert_eq!(
        ended,
        (Err("the channel ended".to_owned()), true),
        "the call's error, and the word closed behind it"
    );
    let end = LIMIT_S * 1_000_000;
    assert_eq!(*limit.lock().unwrap(), Some(end), "the end stays");
    let trip = trip_of((dir, base), (1, state));
    state::publish(dir, TRIP, trip.line().as_bytes()).unwrap();
    let (asked, raised) = (AtomicU64::new(1), AtomicBool::new(true));
    let (word, mut out) = (std::sync::OnceLock::new(), Vec::new());
    assert!(
        word.set(Word::Closed).is_ok(),
        "the word as the call left it"
    );
    let turn = watched(
        (dir, base, 1),
        (Instant::Point(state), Some(SESSION), keys),
        (&asked, &raised),
        (&raised, &word),
        (&limit, &|| Some(end - 1), &|| Ok(false)),
        (Lines::Instant, &mut out),
    );
    assert_eq!((turn, out.len()), (Ok(false), 0), "a turn behind the call");
}

/// Ahead of its take of the word the fill looks once whether its owner has ended, by the end of its own
/// connection. An owner that ended behind its confirmed record and ahead of that look gives no `INSTANT` line,
/// and the fill exits 1 behind its call, which ends with no reply. Beside an owner that has not ended at the
/// look, the same record gives the line and the fill exits 0 behind its cut. The connection's flag of the end
/// stands ahead of the record here, so the look that follows the record's read finds it. The call stays
/// outstanding until the line stands or the watcher's thread has ended, so its error closes the word behind the
/// watcher's decision alone: a watcher that passed over the look's answer finds the word open and prints.
/// [`SPAN`] of the real clock bounds a watcher that does neither, and the row holds that the look was taken and
/// that the call was released ahead of that bound.
#[test]
fn a_fill_prints_no_line_for_an_owner_that_ended_behind_its_confirmed_record_and_ahead_of_the_fill_s_look()
 {
    let at = FILLS[0];
    for (ends, exit, line) in [(true, 1, ""), (false, 0, "\nINSTANT segment-write\n")] {
        let ended = Ended::default();
        let (gone, looked) = (Arc::clone(&ended.gone), Arc::clone(&ended.looked));
        let (left, decided) = (Arc::clone(&ended.left), AtomicBool::new(false));
        let filled = planted((at, false), (None, Some(ended)), |(dir, base), seen| {
            gone.store(ends, Ordering::Release);
            let trip = trip_of((dir, base), (1, at.0));
            state::publish(dir, TRIP, trip.line().as_bytes()).unwrap();
            let begun = Reading::now();
            let released = || match ends {
                true => seen.load(Ordering::Acquire) || left.load(Ordering::Acquire),
                false => seen.load(Ordering::Acquire),
            };
            while !released() && begun.elapsed() < SPAN {
                std::thread::sleep(Duration::from_millis(1));
            }
            decided.store(released(), Ordering::Release);
        });
        assert_eq!(filled, (exit, line.to_owned()), "the owner ended: {ends}");
        assert!(
            looked.load(Ordering::Acquire),
            "the owner ended: {ends}: the fill looked at its connection's end"
        );
        assert!(
            decided.load(Ordering::Acquire),
            "the owner ended: {ends}: the call stayed outstanding until the watcher had decided"
        );
    }
}

/// `Dropping` models a failed call while the `ending()` probe holds a clone of the socket endpoint.
/// The first call runs `plant`, drops the connection's own endpoint, and reports channel closure.
struct Dropping<P> {
    stream: Option<UnixStream>,
    plant: Option<P>,
}

impl<P: FnOnce()> Call for Dropping<P> {
    fn call(&mut self, _: Request) -> Result<Reply, String> {
        if let Some(plant) = self.plant.take() {
            plant();
        }
        self.stream = None;
        Err("the channel ended".to_owned())
    }

    fn ending(&self) -> Option<Box<dyn Fn() -> Result<bool, String> + Send>> {
        let copy = self.stream.as_ref()?.try_clone();
        let copy = copy.expect("a copy of the connection's end");
        Some(Box::new(move || {
            let _held = &copy;
            Ok(false)
        }))
    }
}

/// During its first write, `Hearing` uses EOF on `far` to detect that the fill closed its endpoint.
struct Hearing<'f> {
    text: Vec<u8>,
    far: &'f UnixStream,
    entered: &'f AtomicBool,
    ended: Option<bool>,
}

impl Write for Hearing<'_> {
    fn write(&mut self, bytes: &[u8]) -> std::io::Result<usize> {
        if self.ended.is_none() {
            self.entered.store(true, Ordering::Release);
            let mut far = self.far;
            self.ended = Some(matches!(far.read(&mut [0]), Ok(0)));
        }
        self.text.extend_from_slice(bytes);
        Ok(bytes.len())
    }

    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

/// `Dropping` closes its own endpoint at the failed call, and the look's copy then keeps the socket open.
#[test]
fn a_fill_whose_call_failed_closes_its_look_s_copy_of_the_connection_ahead_of_its_join_of_the_watcher()
 {
    let (state, _) = FILLS[0];
    let cycle = Cycle::new();
    let arena = shape().arena(TestPlatform::heap(4096));
    let (mut rig, _) = rig(&arena);
    let exercise = &cycle.exercise;
    let (near, far) = UnixStream::pair().unwrap();
    far.set_read_timeout(Some(SPAN)).unwrap();
    let entered = AtomicBool::new(false);
    let (_, (exit, out, ended), parks) = held(&cycle, &mut rig, (state, false), |kill, _| {
        let mut out = Hearing {
            text: Vec::new(),
            far: &far,
            entered: &entered,
            ended: None,
        };
        let at = (exercise.base.state.as_path(), &exercise.base);
        let plant = || {
            let trip = trip_of(at, (1, state));
            state::publish(at.0, TRIP, trip.line().as_bytes()).unwrap();
            let begun = Reading::now();
            while !entered.load(Ordering::Acquire) && begun.elapsed() < SPAN {
                std::thread::sleep(Duration::from_millis(1));
            }
        };
        let connect = |_: &Exercise, _: &Acts, _: &Opening| {
            Ok(Dropping {
                stream: Some(near),
                plant: Some(plant),
            })
        };
        let fill = (exercise, own_euid());
        let exit = held_fill_over(Some(state), fill, connect, &mut out, &clock_us).map_err(drop);
        kill.store(true, Ordering::Release);
        (exit, String::from_utf8(out.text).unwrap(), out.ended)
    });
    assert_eq!(
        ended,
        Some(true),
        "the far end read the connection's end inside the watcher's write of the line, which the fill's join \
         waits for: the fill dropped its look's copy of the connection ahead of that join"
    );
    assert_eq!((exit, parks), (Ok(0), 0), "a cut behind the line");
    assert_eq!(out, "\nINSTANT segment-write\n");
}

/// A look at the owner's end that fails is no knowledge that the owner stands. Behind a confirmed record the fill
/// prints no `INSTANT` line for it, tells the look's words on its error stream and exits 1, for a descriptor
/// that was not copied and for a poll that failed alike, though the owner acknowledged every act; a turn of its
/// watcher returns those words, writes nothing and leaves the fill's word open. No call's error closes the word
/// here, so a watcher that took the failed look for an owner that stands would print the line and the fill
/// would exit 0, and one that took it for an owner that ended would leave the words untold. The child writes
/// the cell's lines to its own descriptors, so its standard error holds what the fill told.
#[test]
fn a_fill_prints_no_line_behind_a_look_at_its_owner_s_end_that_failed_and_exits_1_with_the_look_s_words()
 {
    crate::exact_child::run(
        "storage::device::spdk::hardware_tests::gated::crash_tests::power::a_fill_prints_no_line_behind_a_look_at_its_owner_s_end_that_failed_and_exits_1_with_the_look_s_words",
        Duration::from_secs(120),
        || {
            let at = FILLS[0];
            for failure in [
                "the connection's descriptor was not copied: InvalidInput",
                "the poll of the connection: InvalidInput",
            ] {
                let words = format!("the fill's look at its owner's end: {failure}");
                let ended = Ended {
                    look: Looks::Fails(failure),
                    ..Ended::default()
                };
                let looked = Arc::clone(&ended.looked);
                let fill = || {
                    planted((at, true), (None, Some(ended)), |(dir, base), _| {
                        let trip = trip_of((dir, base), (1, at.0));
                        state::publish(dir, TRIP, trip.line().as_bytes()).unwrap();
                    })
                };
                let (filled, told) = heard(fill);
                let (exit, out) = filled.unwrap_or_else(|| panic!("{failure}: {told}"));
                assert_eq!(exit, 1, "{failure}: {out}: {told}");
                assert!(!out.contains("INSTANT"), "{failure}: {out}");
                assert!(
                    looked.load(Ordering::Acquire),
                    "{failure}: the fill looked at its connection's end"
                );
                let line = format!("cell: {words}");
                let lines = told.lines().filter(|told| *told == line);
                assert_eq!(lines.count(), 1, "{failure}: {told}");
                let cycle = Cycle::new();
                launched(&cycle, 1);
                let (dir, word) = (cycle.dir(), std::sync::OnceLock::new());
                let trip = trip_of((dir, cycle.base()), (1, at.0));
                state::publish(dir, TRIP, trip.line().as_bytes()).unwrap();
                let of = (Instant::Point(at.0), Lines::Instant);
                let timed = (None, &clock_us as Shared<'_>);
                let turn =
                    super::looked_turn(&cycle, of, &word, timed, &|| Err(failure.to_owned()));
                assert_eq!(
                    turn,
                    (Err(words), String::new(), true),
                    "{failure}: the watcher's turn"
                );
            }
        },
    );
}

/// A connection that hands out no look gives the fill no knowledge of its owner's end. Behind a confirmed record
/// the fill prints no `INSTANT` line over such a connection, tells that the connection gives no look on its error
/// stream and exits 1, though the connection acknowledged every act and the fill's own output took the `FILLED`
/// line. A fill that read the missing look as an owner that stands would print the line and exit 0. The child
/// writes the cell's lines to its own descriptors, so its standard error holds what the fill told.
#[test]
fn a_fill_over_a_connection_that_gives_no_look_prints_no_line_and_exits_1_with_the_look_s_words() {
    crate::exact_child::run(
        "storage::device::spdk::hardware_tests::gated::crash_tests::power::a_fill_over_a_connection_that_gives_no_look_prints_no_line_and_exits_1_with_the_look_s_words",
        Duration::from_secs(120),
        || {
            let at = FILLS[0];
            let fill = || {
                planted((at, true), (None, None), |(dir, base), _| {
                    let trip = trip_of((dir, base), (1, at.0));
                    state::publish(dir, TRIP, trip.line().as_bytes()).unwrap();
                })
            };
            let (filled, told) = heard(fill);
            let (exit, out) = filled.unwrap_or_else(|| panic!("{told}"));
            assert_eq!(exit, 1, "{out}: {told}");
            assert!(!out.contains("INSTANT"), "{out}");
            assert_filled(&out, ACTS as u64);
            let line = "cell: the fill's look at its owner's end: the connection gives no look";
            let lines = told.lines().filter(|told| *told == line);
            assert_eq!(lines.count(), 1, "{told}");
        },
    );
}

/// If the watcher's look panics, the fill observes the panic at `watcher.join()` and exits with status 1. The
/// fill forgets the panic's payload there: a payload whose drop panics would otherwise end the fill's own thread
/// in that panic, behind the watcher's.
#[test]
fn a_fill_whose_watcher_panics_in_its_look_exits_1_behind_its_join_with_the_watcher_s_words_and_no_instant_line()
 {
    crate::exact_child::run(
        "storage::device::spdk::hardware_tests::gated::crash_tests::power::a_fill_whose_watcher_panics_in_its_look_exits_1_behind_its_join_with_the_watcher_s_words_and_no_instant_line",
        Duration::from_secs(120),
        || {
            let at = FILLS[0];
            for (bursts, acks) in [(false, false), (false, true), (true, false), (true, true)] {
                let ended = Ended {
                    look: [Looks::Panics, Looks::Bursts][usize::from(bursts)],
                    ..Ended::default()
                };
                let looked = Arc::clone(&ended.looked);
                let fill = || {
                    planted((at, acks), (None, Some(ended)), |(dir, base), _| {
                        let trip = trip_of((dir, base), (1, at.0));
                        state::publish(dir, TRIP, trip.line().as_bytes()).unwrap();
                        let begun = Reading::now();
                        while !looked.load(Ordering::Acquire) && begun.elapsed() < SPAN {
                            std::thread::sleep(Duration::from_millis(1));
                        }
                    })
                };
                let (filled, told) = heard(fill);
                let (exit, out) = filled.unwrap_or_else(|| {
                    panic!(
                        "a payload that panics at its drop {bursts}, acknowledged {acks}: the fill ended in a panic of its own thread: {told}"
                    )
                });
                assert!(
                    looked.load(Ordering::Acquire),
                    "a payload that panics at its drop {bursts}, acknowledged {acks}: the watcher looked at the connection's end"
                );
                assert_eq!(
                    exit, 1,
                    "a payload that panics at its drop {bursts}, acknowledged {acks}: {out}: {told}"
                );
                match acks {
                    false => assert_eq!(
                        out, "",
                        "a payload that panics at its drop {bursts}, acknowledged {acks}: nothing written"
                    ),
                    true => assert_filled(&out, ACTS as u64),
                }
                let line = "cell: the fill's watcher ended in a panic";
                let lines = told.lines().filter(|told| *told == line);
                assert_eq!(
                    lines.count(),
                    1,
                    "a payload that panics at its drop {bursts}, acknowledged {acks}: {told}"
                );
            }
        },
    );
}

struct Tearing<'e> {
    text: Vec<u8>,
    entered: &'e AtomicBool,
}

impl Write for Tearing<'_> {
    fn write(&mut self, bytes: &[u8]) -> std::io::Result<usize> {
        if !self.entered.swap(true, Ordering::AcqRel) {
            panic!("the output of a case panics");
        }
        self.text.extend_from_slice(bytes);
        Ok(bytes.len())
    }

    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

#[test]
fn a_fill_whose_output_panics_inside_its_watcher_s_line_exits_1_behind_its_join_with_nothing_written_and_its_own_line_s_failure_told()
 {
    crate::exact_child::run(
        "storage::device::spdk::hardware_tests::gated::crash_tests::power::a_fill_whose_output_panics_inside_its_watcher_s_line_exits_1_behind_its_join_with_nothing_written_and_its_own_line_s_failure_told",
        Duration::from_secs(120),
        || {
            let at = FILLS[0];
            let entered = AtomicBool::new(false);
            let mut out = Tearing {
                text: Vec::new(),
                entered: &entered,
            };
            let fill = || {
                let plant = |(dir, base): (&Path, &Base), entered: &AtomicBool| {
                    let trip = trip_of((dir, base), (1, at.0));
                    state::publish(dir, TRIP, trip.line().as_bytes()).unwrap();
                    let begun = Reading::now();
                    while !entered.load(Ordering::Acquire) && begun.elapsed() < SPAN {
                        std::thread::sleep(Duration::from_millis(1));
                    }
                };
                let look = (None, Some(Ended::default()));
                planted_to((at, true), look, (&mut out, &entered), plant)
            };
            let (exit, told) = heard(fill);
            let exit = exit
                .unwrap_or_else(|| panic!("the fill ended in a panic of its own thread: {told}"));
            assert!(
                entered.load(Ordering::Acquire),
                "the watcher entered its write of the line"
            );
            assert_eq!(exit, 1, "{told}");
            let written = String::from_utf8(out.text).unwrap();
            assert_eq!(written, "", "nothing written behind the panic");
            for line in [
                "cell: standard output: Other; the fill's acts stand in the ledger",
                "cell: the fill's watcher ended in a panic",
            ] {
                let lines = told.lines().filter(|told| *told == line);
                assert_eq!(lines.count(), 1, "{line}: {told}");
            }
        },
    );
}

/// `turned` gives the fill's watcher one turn over `cycle`, its last, with a whole request written and `word` as
/// the fill left it: the watcher that prints `INSTANT` alone for `state`. It returns what the watcher returned,
/// what it wrote and whether it left the word open.
fn turned(
    cycle: &Cycle,
    state: State,
    word: &std::sync::OnceLock<super::Word>,
) -> (Result<bool, String>, String, bool) {
    let of = (Instant::Point(state), Lines::Instant);
    super::last_turn(cycle, of, word, (None, &clock_us))
}

/// One fill can print both of its lines: where the owner acknowledges every act and the confirmed record of the
/// hold stands, the fill's own output takes the `FILLED` line of the whole pattern and the `INSTANT` line, each
/// whole and once, in either order, and the fill exits 0. A hold behind the held act's acknowledgment, as a
/// suffix state's, gives such a fill. The connection acknowledges each act itself and its first call publishes
/// the record.
#[test]
fn a_fill_that_sends_its_whole_pattern_beside_a_confirmed_hold_prints_filled_and_instant_and_exits_0()
 {
    let at = FILLS[0];
    let look = (None, Some(Ended::default()));
    let (exit, out) = planted((at, true), look, |(dir, base), _| {
        let trip = trip_of((dir, base), (1, at.0));
        state::publish(dir, TRIP, trip.line().as_bytes()).unwrap();
    });
    assert_eq!(exit, 0, "{out}");
    assert_both(&out, "segment-write", ACTS as u64);
}

/// An output that takes one byte of each write. Behind its first byte it answers every write as interrupted for
/// [`Short::STUTTER`] of the real clock and takes nothing meanwhile, so its writer retries: a writer that holds
/// one lock for its whole line retries under it, and one that takes its lock anew for each write leaves the lock
/// free between two retries. It raises `partly` at its first byte and waits for no writer.
struct Short<'p> {
    text: Vec<u8>,
    partly: &'p AtomicBool,
    since: Option<Reading>,
}

impl Short<'_> {
    const STUTTER: Duration = Duration::from_millis(200);
}

impl Write for Short<'_> {
    fn write(&mut self, bytes: &[u8]) -> std::io::Result<usize> {
        if (self.since).is_some_and(|since| since.elapsed() < Self::STUTTER) {
            return Err(std::io::ErrorKind::Interrupted.into());
        }
        let taken = bytes.len().min(1);
        self.text.extend_from_slice(&bytes[..taken]);
        if self.since.is_none() {
            self.since = Some(Reading::now());
            self.partly.store(true, Ordering::Release);
        }
        Ok(taken)
    }

    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

/// The fill and its watcher each write a whole line under one hold of the output's lock, also over an output
/// that takes fewer bytes than it is given. The output here takes one byte a write and stutters behind its
/// first byte, which is the first of the watcher's `INSTANT` line; the fill's first call returns at that byte,
/// the connection acknowledges the pattern's other acts, and the fill comes to its `FILLED` line while the
/// `INSTANT` line is partly written. The output is the two whole lines, and the fill exits 0.
///
/// A right form passes whatever the scheduling is: the lock is held from a line's first byte to its last, and
/// the output waits for no writer. A writer that takes the lock anew for each short write frees it between the
/// retries of the stutter, and the `FILLED` line that begins inside them lands inside the `INSTANT` line.
#[test]
fn a_fill_s_two_lines_stand_whole_over_an_output_that_takes_one_byte_a_write() {
    let at = FILLS[0];
    let partly = AtomicBool::new(false);
    let mut out = Short {
        text: Vec::new(),
        partly: &partly,
        since: None,
    };
    let look = (None, Some(Ended::default()));
    let plant = |(dir, base): (&Path, &Base), partly: &AtomicBool| {
        let trip = trip_of((dir, base), (1, at.0));
        state::publish(dir, TRIP, trip.line().as_bytes()).unwrap();
        let begun = Reading::now();
        while !partly.load(Ordering::Acquire) && begun.elapsed() < SPAN {
            std::thread::sleep(Duration::from_millis(1));
        }
    };
    let exit = planted_to((at, true), look, (&mut out, &partly), plant);
    let out = String::from_utf8(out.text).unwrap();
    assert!(
        partly.load(Ordering::Acquire),
        "the watcher's line began while the fill's first call was outstanding: {out:?}"
    );
    assert_eq!(exit, 0, "{out:?}");
    assert_both(&out, "segment-write", ACTS as u64);
}

/// The fill takes a trip record only as a confirmed one: beside the mark of a pending publish, and beside that
/// mark moved aside, a turn of its watcher that read the record prints no line and leaves the fill's word open,
/// and the next turn prints the line once the entry is gone. The fill itself then exits 0 behind its cut.
///
/// The fill's first call stays outstanding until the line stands, or until [`SPAN`] of the real clock, which
/// bounds a fill that never prints: a call that ended at that bound fails the row.
#[test]
fn a_fill_prints_no_line_for_a_trip_record_beside_its_pending_mark_and_its_line_once_the_mark_is_gone()
 {
    let at = FILLS[0];
    let state = at.0;
    let aside = format!("{}.4242.aside", hold::PENDING);
    for mark in [hold::PENDING, aside.as_str()] {
        let cycle = Cycle::new();
        launched(&cycle, 1);
        let (dir, word) = (cycle.dir(), std::sync::OnceLock::new());
        std::fs::write(dir.join(mark), b"").unwrap();
        let trip = trip_of((dir, cycle.base()), (1, state));
        state::publish(dir, TRIP, trip.line().as_bytes()).unwrap();
        let beside = turned(&cycle, state, &word);
        assert_eq!(beside, (Ok(false), String::new(), true), "{mark}: beside");
        std::fs::remove_file(dir.join(mark)).unwrap();
        let line = "\nINSTANT segment-write\n".to_owned();
        let gone = turned(&cycle, state, &word);
        assert_eq!(gone, (Ok(true), line.clone(), false), "{mark}: gone");
        let outstanding = AtomicBool::new(false);
        let look = (None, Some(Ended::default()));
        let (exit, out) = planted((at, false), look, |(dir, base), seen| {
            std::fs::write(dir.join(mark), b"").unwrap();
            let trip = trip_of((dir, base), (1, state));
            state::publish(dir, TRIP, trip.line().as_bytes()).unwrap();
            std::fs::remove_file(dir.join(mark)).unwrap();
            let begun = Reading::now();
            while !seen.load(Ordering::Acquire) && begun.elapsed() < SPAN {
                std::thread::sleep(Duration::from_millis(1));
            }
            outstanding.store(seen.load(Ordering::Acquire), Ordering::Release);
        });
        assert!(
            outstanding.load(Ordering::Acquire),
            "{mark}: the line stood while the call was outstanding"
        );
        assert_eq!((exit, out), (0, line), "{mark}: the fill");
    }
}

/// The fill takes the trip record of its own run, cycle, last start and state alone, by the start record's
/// digest. A turn of its watcher that read one of another refuses it, prints no line and leaves the word open,
/// and the fill exits 1 though every act was acknowledged.
#[test]
fn a_fill_prints_no_line_for_a_trip_record_of_another_run_cycle_start_state_or_start_record() {
    let state = State::SegmentWrite;
    for (row, name) in FOREIGN.into_iter().enumerate() {
        let cycle = Cycle::new();
        launched(&cycle, 1);
        let (dir, word) = (cycle.dir(), std::sync::OnceLock::new());
        let trip = foreign((dir, cycle.base()), state)[row].clone();
        state::publish(dir, TRIP, trip.line().as_bytes()).unwrap();
        assert!(Trip::standing(dir).unwrap().is_some(), "{name}: premise");
        let (refused, out, open) = turned(&cycle, state, &word);
        let why = refused.expect_err(name);
        assert!(why.starts_with(TRIP) || why.starts_with(WRITES), "{why}");
        assert_eq!((out.as_str(), open), ("", true), "{name}");
        let look = (None, Some(Ended::default()));
        let (exit, out) = planted((FILLS[0], true), look, |(dir, base), _| {
            let trip = foreign((dir, base), state)[row].clone();
            state::publish(dir, TRIP, trip.line().as_bytes()).unwrap();
        });
        assert_eq!(exit, 1, "{name}");
        assert!(!out.contains("INSTANT"), "{name}: {out}");
    }
}

/// The failure of the next sync of the directory at `dir` on this thread, with the count of the syncs of any
/// directory that this thread made ahead of `act`'s end.
fn failing_sync<T>(dir: &Path, act: impl FnOnce() -> T) -> (T, usize) {
    syncing(Some(dir), act)
}

/// The count of the syncs of any directory that this thread made ahead of `act`'s end, with the failure of the
/// next sync of the directory at `failing` on this thread where one is named.
fn syncing<T>(failing: Option<&Path>, act: impl FnOnce() -> T) -> (T, usize) {
    use super::super::super::cell::binding::{RecordStep, SCRIPT, Script, Scripted};
    use std::os::unix::fs::MetadataExt;
    let failure = failing.map(|dir| {
        let meta = std::fs::metadata(dir).unwrap();
        let failure = Scripted::ErrnoOn {
            errno: libc::EIO,
            device: meta.dev(),
            inode: meta.ino(),
        };
        (RecordStep::DirectorySync, failure)
    });
    SCRIPT.set(Some(Script {
        outcomes: failure.into_iter().collect(),
        reached: Vec::new(),
        observe: Box::new(|_| {}),
    }));
    let value = act();
    let reached = SCRIPT.take().expect("the script set here").reached;
    let syncs = reached
        .iter()
        .filter(|(step, _)| *step == RecordStep::DirectorySync);
    (value, syncs.count())
}

/// The line that times a power cut comes only behind a sync of the state directory that succeeded, by the reader
/// itself and behind the record it read: where that sync fails, the fill's watcher prints no line and leaves the
/// word open, and the first start prints none, unwinds and exits 1. The same records with no failure give the
/// line. The reader confirms the record ahead of its sync: beside the mark of a pending publish a turn of the
/// watcher makes no sync of any directory, and with the mark gone the same record takes one sync and gives the
/// line. The crash exercise's lines, which a killed process answers, ask for no such sync.
#[test]
fn each_line_for_a_power_cut_comes_behind_the_reader_s_own_sync_and_not_behind_a_failed_one() {
    let state = State::SegmentWrite;
    let cycle = Cycle::new();
    launched(&cycle, 1);
    let (dir, word) = (cycle.dir(), std::sync::OnceLock::new());
    let trip = trip_of((dir, cycle.base()), (1, state));
    std::fs::write(dir.join(hold::PENDING), b"").unwrap();
    state::publish(dir, TRIP, trip.line().as_bytes()).unwrap();
    let (unconfirmed, syncs) = syncing(None, || turned(&cycle, state, &word));
    assert_eq!(
        (unconfirmed, syncs),
        ((Ok(false), String::new(), true), 0),
        "a record beside its pending mark is synced by no reader"
    );
    std::fs::remove_file(dir.join(hold::PENDING)).unwrap();
    let failed = "the state directory's sync: ";
    let ((relayed, out, open), syncs) = failing_sync(dir, || turned(&cycle, state, &word));
    let why = relayed.expect_err("a failed sync");
    assert!(why.starts_with(failed), "{why}");
    assert_eq!((out.as_str(), open, syncs), ("", true, 1));
    let both = (Instant::Point(state), Lines::Both);
    let point = std::sync::OnceLock::new();
    let turn = || super::last_turn(&cycle, both, &point, (None, &clock_us));
    let ((relayed, ..), syncs) = failing_sync(dir, turn);
    assert_eq!((relayed, syncs), (Ok(true), 0), "the crash's lines");
    let (relayed, out, _) = turned(&cycle, state, &word);
    assert_eq!(
        (relayed, out.as_str()),
        (Ok(true), "\nINSTANT segment-write\n")
    );
    let again = std::sync::OnceLock::new();
    let ((relayed, ..), syncs) = syncing(None, || turned(&cycle, state, &again));
    assert_eq!(
        (relayed, syncs),
        (Ok(true), 1),
        "the confirmed record's one sync"
    );

    for fails in [true, false] {
        let state = State::ActivationWrite;
        let cycle = Cycle::new();
        launched(&cycle, 1);
        let (dir, unit) = (cycle.dir(), unit_name(cycle.base(), 1));
        let trip = trip_of((dir, cycle.base()), (1, state));
        state::publish(dir, TRIP, trip.line().as_bytes()).unwrap();
        let mut out = Vec::new();
        let start = (1, hold::Armed::First(state));
        let units = lingering(&cycle, 1);
        let at = (dir, &launched_base(&cycle));
        let wait = || waited_at(at, start, units, &stepping(), &mut out);
        let started = match fails {
            true => {
                let (started, syncs) = failing_sync(dir, wait);
                assert_eq!(syncs, 1, "the start's one sync");
                started
            }
            false => wait(),
        };
        let out = String::from_utf8(out).unwrap();
        if !fails {
            assert_eq!(
                (started.exit, out.as_str()),
                (3, "\nINSTANT activation-write\n")
            );
            continue;
        }
        assert_eq!((started.exit, out.as_str()), (1, ""));
        let first = started.reasons.first().map(String::as_str);
        assert!(
            first.is_some_and(|why| why.starts_with(failed)),
            "{first:?}"
        );
        assert_eq!(
            (started.released, &started.units.stopped[..]),
            (1, &[unit][..])
        );
    }
}

/// A successor's start reads the hold that the start it wraps arms: with no trip record it awaits it, and beside the
/// record of that hold it reads it as standing. Under no instant it awaits none.
#[test]
fn a_successor_s_start_reads_the_hold_that_the_start_it_wraps_arms() {
    use super::super::successor::{OWNER_CASE, Succeeding};
    let state = State::ActivationWrite;
    let cycle = Cycle::new();
    launched(&cycle, 1);
    let (dir, at) = (cycle.dir(), (cycle.dir(), cycle.base(), 1));
    let read = |armed| {
        let inner = armed_owner(dir, armed);
        let owner = Succeeding {
            inner: &inner,
            case: OWNER_CASE,
            passed: Vec::new(),
        };
        owner.hold(at)
    };
    let armed = hold::Armed::First(state);
    assert_eq!(read(armed), Ok(Hold::Awaited));
    let trip = trip_of((dir, cycle.base()), (1, state));
    state::publish(dir, TRIP, trip.line().as_bytes()).unwrap();
    assert_eq!(read(armed), Ok(Hold::Standing("activation-write")));
    assert_eq!(read(hold::Armed::Nothing), Ok(Hold::Unarmed));
}

/// The owner object of a fixture start wraps the kind's own and reads the hold that the wrapped one arms: over
/// a gated owner whose confirmed trip record stands it reads that hold as standing. A wrapper that kept the
/// trait's own answer would read no hold, and its start would wait for an open record that a parked owner
/// never writes.
#[test]
fn a_fixture_start_s_owner_reads_the_hold_that_the_owner_it_wraps_arms() {
    use super::super::super::cell::holds::owning;
    let state = State::ActivationWrite;
    let cycle = Cycle::new();
    launched(&cycle, 1);
    let (dir, at) = (cycle.dir(), (cycle.dir(), cycle.base(), 1));
    let trip = trip_of((dir, cycle.base()), (1, state));
    state::publish(dir, TRIP, trip.line().as_bytes()).unwrap();
    let armed = hold::Armed::First(state);
    let standing: Result<_, String> = Ok(Hold::Standing("activation-write"));
    assert_eq!(
        armed_owner(dir, armed).hold(at),
        standing,
        "premise: the wrapped owner"
    );
    let kind = |_: Binder, _: Option<&str>| -> Result<Box<dyn Owner>, String> {
        Ok(Box::new(armed_owner(dir, armed)))
    };
    let var = words(dir, &[]);
    let binder = Binder::new(Host::system(), dir.to_owned());
    let wrapped = owning(&var, &kind)(binder, None).unwrap();
    assert_eq!(wrapped.hold(at), standing, "the wrapper of a fixture start");
}

/// An owner that reads its hold as standing at `activation-write`, for a wrapper to hand that read on to. A
/// case asks it for nothing else.
struct Standing;

impl super::super::super::cell::measure::Reads for Standing {
    fn host(&self) -> &Host {
        unreachable!("the case reads the hold alone")
    }

    fn held(
        &self,
        _: &super::super::super::cell::binding::OwnerLock,
        _: (&str, &str),
    ) -> Result<Option<(super::super::super::cell::binding::Recorded, bool)>, String> {
        unreachable!("the case reads the hold alone")
    }

    fn resolved(&self, _: &str) -> Result<super::super::super::cell::binding::Resolved, String> {
        unreachable!("the case reads the hold alone")
    }
}

impl super::super::super::cell::measure::Steps for Standing {
    fn attached(&self, _: &str) -> Result<(), String> {
        unreachable!("the case reads the hold alone")
    }

    fn state_dir(&self) -> &Path {
        unreachable!("the case reads the hold alone")
    }

    fn bind(
        &self,
        _: &str,
        _: &super::super::super::cell::binding::Manifest,
        _: bool,
    ) -> Result<
        Option<super::super::super::cell::binding::Recorded>,
        super::super::super::cell::binding::Unbound,
    > {
        unreachable!("the case reads the hold alone")
    }

    fn bound(
        &self,
        _: &Path,
        _: &super::super::super::cell::binding::Recorded,
        _: &str,
        _: Option<super::super::super::cell::owner::Cpus>,
    ) -> Result<
        (
            super::super::super::cell::binding::OwnerLock,
            crate::native::Environment,
        ),
        super::super::super::cell::measure::Untenured,
    > {
        unreachable!("the case reads the hold alone")
    }

    fn release(
        &self,
        _: &str,
        _: Option<&super::super::super::cell::binding::Recorded>,
        _: super::super::super::cell::measure::Left<'_>,
    ) -> Result<super::super::super::cell::binding::Recorded, String> {
        unreachable!("the case reads the hold alone")
    }
}

impl Owner for Standing {
    fn admitted(
        &self,
        _: &super::super::super::cell::binding::OwnerLock,
        _: (&str, &str),
        _: &str,
        _: Option<&super::super::super::cell::binding::Recorded>,
    ) -> Result<
        super::super::super::cell::binding::Recorded,
        super::super::super::cell::owner::Refused,
    > {
        unreachable!("the case reads the hold alone")
    }

    fn case(&self) -> &'static str {
        unreachable!("the case reads the hold alone")
    }

    fn passed(&self) -> Vec<(String, String)> {
        unreachable!("the case reads the hold alone")
    }

    fn read_names(&self) -> Vec<String> {
        unreachable!("the case reads the hold alone")
    }

    fn recorded_serial(&self) -> Result<Option<String>, String> {
        unreachable!("the case reads the hold alone")
    }

    fn hold(&self, _: (&Path, &Base, u64)) -> Result<Hold<&'static str>, String> {
        Ok(Hold::Standing("activation-write"))
    }

    fn release_within(
        &self,
        _: super::super::super::cell::binding::OwnerLock,
        _: &str,
        _: Option<&super::super::super::cell::binding::Recorded>,
        _: super::super::super::cell::measure::Left<'_>,
        _: super::super::super::cell::measure::Ahead<'_>,
    ) -> Result<super::super::super::cell::binding::Recorded, String> {
        unreachable!("the case reads the hold alone")
    }

    fn waits_behind_its_bind(&self) -> bool {
        unreachable!("the case reads the hold alone")
    }
}

impl super::super::commands::Cast for Standing {
    const OWNER: &'static str = super::super::commands::OWNER_CASE;
}

/// The binder of the gated cases hands the read of a hold on to the owner it wraps: over an inner owner that
/// reads a hold as standing, `Cased` reads that hold too. A wrapper that kept the trait's own answer would read
/// no hold there, and a start over it would wait for an open record that a parked owner never writes. Neither
/// owner that the cell casts arms a hold, so the case brings an inner owner of its own.
#[test]
fn the_gated_cases_binder_reads_the_hold_that_the_owner_it_wraps_arms() {
    let cycle = Cycle::new();
    let at = (cycle.dir(), cycle.base(), 1);
    let standing: Result<_, String> = Ok(Hold::Standing("activation-write"));
    assert_eq!(Standing.hold(at), standing, "premise: the wrapped owner");
    assert_eq!(
        Cased(Standing, Given::default()).hold(at),
        standing,
        "the wrapper of the gated cases"
    );
}

/// Records that leave open what the last start armed refuse the fill with exit 2, ahead of its connection and with
/// no line: a writes record with no header, one whose arming line names another state than its header, one with no
/// whole arming line, and one whose start record is another than the one that stands. The records as the tenure left
/// them select the relay.
/// A whole arming line must match the serialization of its parsed value byte for byte, with `armed` as its one key.
/// When the header's start ordinal (2) exceeds the last start ordinal (1), the fill exits with status 2 before
/// connecting.
#[test]
fn a_fill_exits_2_ahead_of_its_connection_where_the_records_leave_open_what_the_last_start_armed() {
    let state = State::SegmentWrite;
    let cycle = Cycle::new();
    let arena = shape().arena(TestPlatform::heap(4096));
    let (mut rig, _) = rig(&arena);
    let _ = held(&cycle, &mut rig, (state, true), |kill, _| {
        kill.store(true, Ordering::Release);
    });
    let (dir, base, exercise) = (cycle.dir(), cycle.base(), &cycle.exercise);
    let powers = || powered(state, (dir, base, 1));
    assert_eq!(powers(), Ok(true), "premise: the tenure's records");
    let writes = state::read(dir, WRITES).unwrap().unwrap();
    let start = state::read(dir, &record_name("start", 1)).unwrap().unwrap();
    let (header, behind) = writes.split_once('\n').unwrap();
    let (armed, _) = behind.split_once('\n').unwrap();
    let another = armed.replace("segment-write", "header-write");
    assert_ne!(another, armed, "premise: the arming line names the state");
    let inner = armed
        .strip_prefix('{')
        .and_then(|open| open.strip_suffix('}'));
    let inner = inner.expect("premise: the arming line is one object");
    let second = inner.replace("segment-write", "header-write");
    let stated = "\"instant\":\"segment-write\"";
    let twice = armed.replacen(stated, &format!("\"instant\":\"header-write\",{stated}"), 1);
    assert_ne!(twice, armed, "premise: the arming line states its instant");
    let spaced = armed.replacen("\"armed\":", "\"armed\": ", 1);
    assert_ne!(spaced, armed, "premise: the arming line's member");
    let unwhole = Some("cell-writes holds no whole arming line");
    // The first line remains a valid header, but its ordinal (2) exceeds the last start (1).
    let above = writes.replacen("\"ordinal\":1,", "\"ordinal\":2,", 1);
    assert_ne!(above, writes, "premise: the header states its start");
    let later = Some("cell-writes states the start 2, above the last start 1");
    let other = start_record(base, 1, FIRST_BOOT, (3_000_000, None, None), true);
    assert_ne!(other, start, "premise: another start record");
    let rows = [
        ("no header", "no header\n".to_owned(), &start, None),
        (
            "another state's arming",
            format!("{header}\n{another}\n"),
            &start,
            None,
        ),
        ("no arming line", format!("{header}\n"), &start, None),
        (
            "a torn arming line",
            format!("{header}\n{armed}"),
            &start,
            unwhole,
        ),
        (
            "two members named armed",
            format!("{header}\n{{{second},{inner}}}\n"),
            &start,
            unwhole,
        ),
        (
            "a member beside armed",
            format!("{header}\n{{{inner},\"more\":0}}\n"),
            &start,
            unwhole,
        ),
        (
            "an instant stated twice",
            format!("{header}\n{twice}\n"),
            &start,
            unwhole,
        ),
        (
            "a space behind the member's name",
            format!("{header}\n{spaced}\n"),
            &start,
            unwhole,
        ),
        ("a writer above the last start", above, &start, later),
        ("another start record", writes.clone(), &other, None),
    ];
    for (name, record, started, refusal) in rows {
        state::publish(dir, WRITES, record.as_bytes()).unwrap();
        state::publish(dir, &record_name("start", 1), started.as_bytes()).unwrap();
        let asked = Cell::new(0);
        let connect = |_: &Exercise, _: &Acts, _: &Opening| {
            asked.set(asked.get() + 1);
            Err::<Counting<'_>, _>("no owner".to_owned())
        };
        let word = [("INSTANT", "segment-write")];
        let (var, mut out) = (words(dir, &word), Vec::new());
        let exit = commands::filled_on(&var, (exercise, own_euid()), connect, &mut out);
        assert_eq!((exit, asked.get(), out.len()), (2, 0, 0), "{name}");
        if let Some(why) = refusal {
            assert_eq!(powers(), Err(why.to_owned()), "{name}: the look");
        }
    }
    state::publish(dir, WRITES, writes.as_bytes()).unwrap();
    state::publish(dir, &record_name("start", 1), start.as_bytes()).unwrap();
    assert_eq!(powers(), Ok(true), "the records as they stood");
}

/// This watcher masks `IN_OPEN | IN_CLOSE`: `IN_CLOSE_NOWRITE` events separate successive `IN_OPEN` events for
/// read-only opens, preventing the kernel from coalescing them.
struct Opens(std::fs::File);

impl Opens {
    fn watching(file: &Path) -> Self {
        use std::os::fd::{AsRawFd, FromRawFd, OwnedFd};
        use std::os::unix::ffi::OsStrExt;
        let refused = || -> ! {
            let error = std::io::Error::last_os_error();
            let named = file.display();
            panic!(
                "premise: the kernel grants an inotify watch of {named}; it refused one: {error}"
            )
        };
        // SAFETY: `inotify_init1` takes its flags by value.
        let created = unsafe { libc::inotify_init1(libc::IN_NONBLOCK | libc::IN_CLOEXEC) };
        if created < 0 {
            refused();
        }
        // SAFETY: `inotify_init1` returned `created` as a fresh descriptor, and `OwnedFd` takes sole ownership.
        let queue = unsafe { OwnedFd::from_raw_fd(created) };
        let name = std::ffi::CString::new(file.as_os_str().as_bytes()).unwrap();
        let mask = libc::IN_OPEN | libc::IN_CLOSE;
        // SAFETY: `name` is a NUL-terminated string that outlives the call.
        if unsafe { libc::inotify_add_watch(queue.as_raw_fd(), name.as_ptr(), mask) } < 0 {
            refused();
        }
        Self(queue.into())
    }

    /// An inotify event for a watched file has a zero-length name field, so the 16-byte header is the entire
    /// record. The mask occupies bytes 4..8.
    fn taken(&self) -> usize {
        let mut events = [0u8; 4096];
        let read = match (&self.0).read(&mut events) {
            Ok(read) => read,
            Err(error) if error.kind() == std::io::ErrorKind::WouldBlock => 0,
            Err(error) => panic!("the watch's queue: {:?}", error.kind()),
        };
        let opened = |event: &&[u8; 16]| {
            let mask = u32::from_ne_bytes([event[4], event[5], event[6], event[7]]);
            mask & libc::IN_OPEN != 0
        };
        let (whole, _) = events[..read].as_chunks::<16>();
        whole.iter().filter(opened).count()
    }
}

/// One look at what the last start armed opens the writes record as often as one low-level read of the file
/// does, so its header and its arming line come from one file. The figure comes from a read that passes through
/// neither `standing` nor `standing_armed`, which the look calls too: a reader that opened the record once for
/// the header and once more for the arming line would double the look's count and not the figure.
#[test]
fn a_look_at_what_the_last_start_armed_opens_the_writes_record_once() {
    let state = State::SegmentWrite;
    let cycle = Cycle::new();
    let arena = shape().arena(TestPlatform::heap(4096));
    let (mut rig, _) = rig(&arena);
    let _ = held(&cycle, &mut rig, (state, true), |kill, _| {
        kill.store(true, Ordering::Release);
    });
    let (dir, base) = (cycle.dir(), cycle.base());
    let opens = Opens::watching(&dir.join(WRITES));
    let read = state::read_bounded(dir, WRITES, 0).unwrap();
    assert!(read.is_some(), "premise: the writes record stands");
    let one = opens.taken();
    assert!(one >= 1, "premise: the watch counts a read of the record");
    assert_eq!(powered(state, (dir, base, 1)), Ok(true), "the look");
    assert_eq!(
        opens.taken(),
        one,
        "the look's opens of the writes record, against those of one read of the file"
    );
}

/// The plain fill's second look reads the last start's open record once: it opens the record as often as one
/// low-level read of the file does, so the session it holds to the fill's admission and the owner's kind that
/// selects the arming are one reading's. A look that read the record once for the session and again for the kind
/// opens it twice as often, and an open record that left its name between the two reads would let the fill
/// connect to an armed owner with no watcher.
#[test]
fn a_plain_fill_s_second_look_opens_the_last_start_s_open_record_once() {
    let state = State::SegmentWrite;
    let cycle = Cycle::new();
    let arena = shape().arena(TestPlatform::heap(4096));
    let (mut rig, _) = rig(&arena);
    let _ = held(&cycle, &mut rig, (state, true), |kill, _| {
        kill.store(true, Ordering::Release);
    });
    let (dir, exercise) = (cycle.dir(), &cycle.exercise);
    let name = record_name("open", 1);
    let open = state::read(dir, &name).unwrap().unwrap();
    let opening = Opening::parse(&open).unwrap();
    std::fs::remove_file(dir.join(&name)).unwrap();
    let asked = Cell::new(0);
    let connect = |_: &Exercise, _: &Acts, _: &Opening| {
        asked.set(asked.get() + 1);
        Err::<Counting<'_>, _>("no owner".to_owned())
    };
    let set = [("INSTANT", "segment-write")];
    let (var, mut out) = (words(dir, &set), Vec::new());
    let handed = held_fill(&var, (exercise, own_euid()), connect, &mut out);
    let Err(connect) = handed else {
        panic!("with no open record the plain fill is due");
    };
    state::publish(dir, &name, open.as_bytes()).unwrap();
    let opens = Opens::watching(&dir.join(&name));
    let read = state::read(dir, &name).unwrap();
    assert!(read.is_some(), "premise: the open record stands");
    let one = opens.taken();
    assert!(one >= 1, "premise: the watch counts a read of the record");
    let why = connect(exercise, &cycle.acts, &opening).err().unwrap();
    let armed = "start 1 armed segment-write behind this fill's first look: the fill sent no act";
    assert_eq!(
        (asked.get(), why.as_str()),
        (0, armed),
        "the connections made and the second look's answer"
    );
    assert_eq!(
        opens.taken(),
        one,
        "the second look's opens of the open record, against those of one read of the file"
    );
}

/// A later start's admission takes the header of the writes record and the mode of its arming line from one
/// read of the record: `arms` opens the record as often as one low-level read of the file does. An admission
/// that read the header and then opened the record again for the arming line opens it twice as often, and a
/// record replaced between the two gives a header and a mode that no one record states.
#[test]
fn a_later_start_s_admission_opens_the_writes_record_once() {
    use super::super::commands::arms;
    let state = State::SegmentWrite;
    let cycle = Cycle::new();
    let arena = shape().arena(TestPlatform::heap(4096));
    let (mut rig, _) = rig(&arena);
    let _ = held(&cycle, &mut rig, (state, true), |kill, _| {
        kill.store(true, Ordering::Release);
    });
    let (dir, base) = (cycle.dir(), cycle.base());
    let word = [("INSTANT", "segment-write")];
    let var = words(dir, &word);
    let opens = Opens::watching(&dir.join(WRITES));
    let read = state::read_bounded(dir, WRITES, 0).unwrap();
    assert!(read.is_some(), "premise: the writes record stands");
    let one = opens.taken();
    assert!(one >= 1, "premise: the watch counts a read of the record");
    assert_eq!(
        arms(&var, dir, (base.run.as_str(), base.cycle)),
        Ok(hold::Armed::Later(state, 1)),
        "the admission of a later start under the state that armed the record"
    );
    assert_eq!(
        opens.taken(),
        one,
        "the admission's opens of the writes record, against those of one read of the file"
    );
}

/// A later start and the owner of a later tenure hold their variable to the one that armed the hold of the
/// cycle's writes record, by the record's arming line. A second line that states `armed` and is not the line the
/// wrapper appends leaves open which variable armed the hold: both commands refuse it under either variable,
/// with the words of the fill's refusal behind the variable's name, where a reader that took such a line for no
/// arming would admit the other exercise's variable. The start's refusal is that of `arms`, which its owner
/// object is made behind, ahead of its bind; the owner's is that of `admitted`, ahead of its lock and every
/// custody step. The wrapper's own line is admitted under its variable and refused under the other, and a record
/// with no second line, with a torn one or with an attach's line there is admitted as one that states no arming.
#[test]
fn a_later_start_and_its_owner_refuse_a_writes_record_whose_arming_line_is_not_whole() {
    use super::super::commands::{admitted, arms};
    use super::super::instant::WORDS;
    let state = State::SegmentWrite;
    let cycle = Cycle::new();
    let arena = shape().arena(TestPlatform::heap(4096));
    let (mut rig, _) = rig(&arena);
    let _ = held(&cycle, &mut rig, (state, true), |kill, _| {
        kill.store(true, Ordering::Release);
    });
    let (dir, base) = (cycle.dir(), cycle.base());
    let scope = (base.run.as_str(), base.cycle);
    let writes = state::read(dir, WRITES).unwrap().unwrap();
    let (header, behind) = writes.split_once('\n').unwrap();
    let (armed, behind) = behind.split_once('\n').unwrap();
    let (attach, _) = behind.split_once('\n').unwrap();
    assert!(
        attach.starts_with("{\"attach\":"),
        "premise: the record's third line is an attach's: {attach}"
    );
    let inner = armed
        .strip_prefix('{')
        .and_then(|open| open.strip_suffix('}'));
    let inner = inner.expect("premise: the arming line is one object");
    let stated = "\"instant\":\"segment-write\"";
    let twice = armed.replacen(stated, &format!("\"instant\":\"header-write\",{stated}"), 1);
    assert_ne!(twice, armed, "premise: the arming line states its instant");
    let spaced = armed.replacen("\"armed\":", "\"armed\": ", 1);
    assert_ne!(spaced, armed, "premise: the arming line's member");
    let sets = [[("INSTANT", "segment-write")], [("POINT", "segment-write")]];
    let names = ["KESTRIKE_CELL_INSTANT", "KESTRIKE_CELL_POINT"];
    let admissions = |second: &str| {
        let record = format!("{header}\n{second}");
        state::publish(dir, WRITES, record.as_bytes()).unwrap();
        [0, 1].map(|own| {
            let var = words(dir, &sets[own]);
            (arms(&var, dir, scope), admitted(&var, base, 2))
        })
    };
    let unwhole = [
        ("a space behind the member's name", format!("{spaced}\n")),
        ("a member beside armed", format!("{{{inner},\"more\":0}}\n")),
        ("an instant stated twice", format!("{twice}\n")),
    ];
    for (row, second) in &unwhole {
        for (own, (start, owner)) in admissions(second).into_iter().enumerate() {
            let refusal = format!(
                "{}: cell-writes holds no whole arming line\n{WORDS}",
                names[own]
            );
            assert_eq!(
                (start, owner),
                (Err(refusal.clone()), Err(refusal)),
                "{row}, under {}: the start's refusal and the owner's",
                names[own]
            );
        }
    }
    let later = Ok(hold::Armed::Later(state, 1));
    let [(own, _), (other, _)] = admissions(&format!("{armed}\n"));
    assert_eq!(own, later, "the wrapper's line under the state's variable");
    let other = other.expect_err("the wrapper's line under the point's variable");
    let mixed = "KESTRIKE_CELL_POINT: cell-writes states a hold that KESTRIKE_CELL_INSTANT armed, and this \
                 command names KESTRIKE_CELL_POINT: both starts of a cycle take the same words\n";
    assert!(other.starts_with(mixed), "{other}");
    let none = [
        ("no second line", String::new()),
        ("a torn arming line", armed.to_owned()),
        ("an attach's line", format!("{attach}\n")),
    ];
    for (row, second) in &none {
        for (own, (start, _)) in admissions(second).into_iter().enumerate() {
            assert_eq!(start, later, "{row}, under {}", names[own]);
        }
    }
    state::publish(dir, WRITES, writes.as_bytes()).unwrap();
}

/// A fill that found no matching arming asks once more as the plain fill connects: where the start's open record
/// came to stand in between, it refuses there, with no connection made. Under a word that the start did not arm the
/// connection is made. The whole command then exits 1 with nothing written: the refusal is the error of the plain
/// fill's connection, where the first look's refusals exit 2.
/// When the writes header's start ordinal (2) exceeds the last start ordinal (1), the callback returned by `held_fill`
/// returns the ordinal-mismatch error for both `segment-write` and `header-write` before invoking the supplied
/// `connect`.
#[test]
fn a_plain_fill_refuses_at_its_connection_where_the_armed_open_came_to_stand_behind_the_first_look()
{
    let state = State::SegmentWrite;
    let cycle = Cycle::new();
    let arena = shape().arena(TestPlatform::heap(4096));
    let (mut rig, _) = rig(&arena);
    let _ = held(&cycle, &mut rig, (state, true), |kill, _| {
        kill.store(true, Ordering::Release);
    });
    let (dir, exercise) = (cycle.dir(), &cycle.exercise);
    let name = record_name("open", 1);
    let open = state::read(dir, &name).unwrap().unwrap();
    let opening = Opening::parse(&open).unwrap();
    let writes = state::read(dir, WRITES).unwrap().unwrap();
    let above = writes.replacen("\"ordinal\":1,", "\"ordinal\":2,", 1);
    assert_ne!(above, writes, "premise: the header states its start");
    let armed = "start 1 armed segment-write behind this fill's first look: the fill sent no act";
    let later = "cell-writes states the start 2, above the last start 1";
    for (word, record, made, reason) in [
        ("segment-write", &writes, 0, armed),
        ("header-write", &writes, 1, "no owner"),
        ("segment-write", &above, 0, later),
        ("header-write", &above, 0, later),
    ] {
        std::fs::remove_file(dir.join(&name)).unwrap();
        let asked = Cell::new(0);
        let connect = |_: &Exercise, _: &Acts, _: &Opening| {
            asked.set(asked.get() + 1);
            Err::<Counting<'_>, _>("no owner".to_owned())
        };
        let set = [("INSTANT", word)];
        let (var, mut out) = (words(dir, &set), Vec::new());
        let handed = held_fill(&var, (exercise, own_euid()), connect, &mut out);
        let Err(connect) = handed else {
            panic!("{word}: with no open record the plain fill is due");
        };
        state::publish(dir, &name, open.as_bytes()).unwrap();
        state::publish(dir, WRITES, record.as_bytes()).unwrap();
        let why = connect(exercise, &cycle.acts, &opening).err().unwrap();
        assert_eq!((asked.get(), why.as_str()), (made, reason), "{word}");
        state::publish(dir, WRITES, writes.as_bytes()).unwrap();
    }
    // The whole command: the open record comes to stand at the second read of the instant's variable, the plain
    // fill's first, behind the one read of the relay's first look.
    std::fs::remove_file(dir.join(&name)).unwrap();
    let (asked, reads) = (Cell::new(0), Cell::new(0));
    let connect = |_: &Exercise, _: &Acts, _: &Opening| {
        asked.set(asked.get() + 1);
        Err::<Counting<'_>, _>("no owner".to_owned())
    };
    let set = [("INSTANT", "segment-write")];
    let given = words(dir, &set);
    let var = |variable: &str| {
        if variable == "KESTRIKE_CELL_INSTANT" {
            reads.set(reads.get() + 1);
            if reads.get() == 2 {
                state::publish(dir, &name, open.as_bytes()).unwrap();
            }
        }
        given(variable)
    };
    let mut out = Vec::new();
    let exit = commands::filled_on(&var, (exercise, own_euid()), connect, &mut out);
    assert!(reads.get() >= 2, "the plain fill read the word");
    assert_eq!((exit, asked.get(), out.len()), (1, 0, 0), "the second look");
}

/// `held_fill` reads `KESTRIKE_CELL_INSTANT` once; the returned callback checks whether the last start armed the
/// state named by that read.
#[test]
fn a_plain_fill_s_second_look_takes_the_state_that_the_first_look_read() {
    let state = State::SegmentWrite;
    let cycle = Cycle::new();
    let arena = shape().arena(TestPlatform::heap(4096));
    let (mut rig, _) = rig(&arena);
    let _ = held(&cycle, &mut rig, (state, true), |kill, _| {
        kill.store(true, Ordering::Release);
    });
    let (dir, exercise) = (cycle.dir(), &cycle.exercise);
    let name = record_name("open", 1);
    let open = state::read(dir, &name).unwrap().unwrap();
    let opening = Opening::parse(&open).unwrap();
    let armed = "start 1 armed segment-write behind this fill's first look: the fill sent no act";
    for later in [Some("header-write"), Some(""), None] {
        std::fs::remove_file(dir.join(&name)).unwrap();
        let (asked, reads) = (Cell::new(0), Cell::new(0));
        let connect = |_: &Exercise, _: &Acts, _: &Opening| {
            asked.set(asked.get() + 1);
            Err::<Counting<'_>, _>("no owner".to_owned())
        };
        let given = words(dir, &[]);
        let var = |variable: &str| {
            if variable != "KESTRIKE_CELL_INSTANT" {
                return given(variable);
            }
            reads.set(reads.get() + 1);
            match reads.get() {
                1 => Some(OsString::from("segment-write")),
                _ => later.map(OsString::from),
            }
        };
        let mut out = Vec::new();
        let handed = held_fill(&var, (exercise, own_euid()), connect, &mut out);
        let Err(connect) = handed else {
            panic!("{later:?}: with no open record the plain fill is due");
        };
        state::publish(dir, &name, open.as_bytes()).unwrap();
        let why = connect(exercise, &cycle.acts, &opening).err().unwrap();
        assert_eq!(
            (asked.get(), why.as_str(), reads.get()),
            (0, armed, 1),
            "a later word of {later:?}: the connections made, the second look's answer and the reads of the \
             instant's variable"
        );
    }
}

/// The callback returned by `held_fill` refuses before `connect` when the last start's open record is missing or
/// names a session other than `opening.session`, for both `segment-write` and `header-write`. It tells a later
/// start by the start and not by its session: a start 2 whose open record names the session of start 1, the one
/// the fill admitted, is refused as well, at the look ahead of the dial and, where that start comes to stand
/// while the fill dials, at the look behind it, with the connection made and no act sent. A look that
/// compared the session alone would hand the fill's acts to the owner of start 2. The looks hold the last start
/// to the one that the first look read, so a start 2 that opened ahead of the fill's admission is refused too,
/// though the fill admitted that start's own open record. A first look that could not read hands no connection
/// back: where the listing of the starts fails once, over its budget of entries, the fill exits 1 there and
/// dials nothing, though each later read would succeed. A look that then held the fill to the last start it
/// read itself would pass a start 2 of the admitted session.
#[test]
fn a_plain_fill_refuses_at_its_connection_where_the_last_start_s_open_is_not_the_one_it_admitted() {
    let state = State::SegmentWrite;
    let cycle = Cycle::new();
    let arena = shape().arena(TestPlatform::heap(4096));
    let (mut rig, _) = rig(&arena);
    let _ = held(&cycle, &mut rig, (state, true), |kill, _| {
        kill.store(true, Ordering::Release);
    });
    let (dir, exercise) = (cycle.dir(), &cycle.exercise);
    let name = record_name("open", 1);
    let open = state::read(dir, &name).unwrap().unwrap();
    let opening = Opening::parse(&open).unwrap();
    // The open record of start 1 under the ordinal of start 2: another start's record of the same session.
    let same = open.replacen("\"ordinal\":1,", "\"ordinal\":2,", 1);
    assert_ne!(same, open, "premise: the open record states its start");
    let armed = "start 1 armed segment-write behind this fill's first look: the fill sent no act";
    let refused =
        "start 2 holds no open record, or another than this fill admitted: the fill sent no act";
    let later = "start 2 came to stand behind this fill's first look, which read start 1: the fill \
                 sent no act";
    let rows = [
        ("start 2 with no open record", true, false, false),
        (
            "start 2 with another session's open record",
            true,
            true,
            false,
        ),
        (
            "start 2 with an open record of the admitted session",
            true,
            false,
            true,
        ),
        ("start 1 alone", false, false, false),
    ];
    for (row, started, opened, equal) in rows {
        for word in ["segment-write", "header-write"] {
            std::fs::remove_file(dir.join(&name)).unwrap();
            let asked = Cell::new(0);
            let connect = |_: &Exercise, _: &Acts, _: &Opening| {
                asked.set(asked.get() + 1);
                Err::<Counting<'_>, _>("no owner".to_owned())
            };
            let set = [("INSTANT", word)];
            let (var, mut out) = (words(dir, &set), Vec::new());
            let handed = held_fill(&var, (exercise, own_euid()), connect, &mut out);
            let Err(connect) = handed else {
                panic!("{row}, {word}: with no open record the plain fill is due");
            };
            state::publish(dir, &name, open.as_bytes()).unwrap();
            if started {
                launched(&cycle, 2);
            }
            if opened {
                opened_cold(&cycle, 2);
                let second = state::read(dir, &record_name("open", 2)).unwrap().unwrap();
                let second = Opening::parse(&second).unwrap();
                assert_ne!(second.session, opening.session, "premise: {row}");
            }
            if equal {
                state::publish(dir, &record_name("open", 2), same.as_bytes()).unwrap();
                let second = state::read(dir, &record_name("open", 2)).unwrap().unwrap();
                let second = Opening::parse(&second).unwrap();
                assert_eq!(second.session, opening.session, "premise: {row}");
            }
            let why = connect(exercise, &cycle.acts, &opening).err().unwrap();
            let expected = match (started, word) {
                (true, _) if equal => (0, later),
                (true, _) => (0, refused),
                (false, "segment-write") => (0, armed),
                (false, _) => (1, "no owner"),
            };
            assert_eq!((asked.get(), why.as_str()), expected, "{row}, {word}");
            let planted = [
                (started, "start"),
                (opened || equal, "open"),
                (opened, "ready"),
            ];
            for (_, kind) in planted.into_iter().filter(|(stands, _)| *stands) {
                std::fs::remove_file(dir.join(record_name(kind, 2))).unwrap();
            }
        }
    }
    // A start that opens between the first look and the admission: the fill admits the open record of start 2
    // itself, and the looks still hold the last start to start 1, whose arming the first look judged.
    for word in ["segment-write", "header-write"] {
        std::fs::remove_file(dir.join(&name)).unwrap();
        let asked = Cell::new(0);
        let connect = |_: &Exercise, _: &Acts, _: &Opening| {
            asked.set(asked.get() + 1);
            Err::<Counting<'_>, _>("no owner".to_owned())
        };
        let set = [("INSTANT", word)];
        let (var, mut out) = (words(dir, &set), Vec::new());
        let handed = held_fill(&var, (exercise, own_euid()), connect, &mut out);
        let Err(connect) = handed else {
            panic!("ahead of the admission, {word}: with no open record the plain fill is due");
        };
        state::publish(dir, &name, open.as_bytes()).unwrap();
        launched(&cycle, 2);
        opened_cold(&cycle, 2);
        let second = state::read(dir, &record_name("open", 2)).unwrap().unwrap();
        let second = Opening::parse(&second).unwrap();
        let why = connect(exercise, &cycle.acts, &second).err().unwrap();
        assert_eq!(
            (asked.get(), why.as_str()),
            (0, later),
            "start 2 opened ahead of the admission, and the fill admitted its open record, {word}"
        );
        for kind in ["start", "open", "ready"] {
            std::fs::remove_file(dir.join(record_name(kind, 2))).unwrap();
        }
    }
    // The look behind the dial: start 2 comes to stand under the admitted session while the fill dials. Under a
    // word that start 1 did not arm the look ahead of the dial passes, the connection is made, and the look
    // behind it ends the fill ahead of its first act.
    std::fs::remove_file(dir.join(&name)).unwrap();
    let (asked, sent) = (Cell::new(0), Cell::new(0));
    let session = opening
        .session
        .expect("premise: the open record names its session");
    let connect = |_: &Exercise, _: &Acts, _: &Opening| {
        asked.set(asked.get() + 1);
        launched(&cycle, 2);
        state::publish(dir, &record_name("open", 2), same.as_bytes()).unwrap();
        Ok(Counting(&sent, session))
    };
    let set = [("INSTANT", "header-write")];
    let (var, mut out) = (words(dir, &set), Vec::new());
    let handed = held_fill(&var, (exercise, own_euid()), connect, &mut out);
    let Err(connect) = handed else {
        panic!("behind the dial: with no open record the plain fill is due");
    };
    state::publish(dir, &name, open.as_bytes()).unwrap();
    let why = connect(exercise, &cycle.acts, &opening).err();
    assert_eq!(
        (asked.get(), sent.get(), why.as_deref()),
        (1, 0, Some(later)),
        "start 2 behind the dial: the connections made, the acts sent and the look's answer"
    );
    for kind in ["start", "open"] {
        std::fs::remove_file(dir.join(record_name(kind, 2))).unwrap();
    }
    // A first look that could not read: the listing of the starts fails once, over its budget of entries, and
    // reads again ahead of the admission. Start 2 then stands under the admitted session. The fill has ended at
    // its first look with exit 1: it was handed no connection, so it dials nothing and sends nothing.
    for word in ["segment-write", "header-write"] {
        let (asked, sent) = (Cell::new(0), Cell::new(0));
        let connect = |_: &Exercise, _: &Acts, _: &Opening| {
            asked.set(asked.get() + 1);
            Ok(Counting(&sent, session))
        };
        let over: Vec<_> = (0..=SCAN_ENTRIES)
            .map(|entry| dir.join(format!("over-{entry}")))
            .collect();
        for entry in &over {
            std::fs::write(entry, b"").unwrap();
        }
        let set = [("INSTANT", word)];
        let (var, mut out) = (words(dir, &set), Vec::new());
        let handed = held_fill(&var, (exercise, own_euid()), connect, &mut out);
        for entry in &over {
            std::fs::remove_file(entry).unwrap();
        }
        launched(&cycle, 2);
        state::publish(dir, &record_name("open", 2), same.as_bytes()).unwrap();
        let exit = match handed {
            Ok(exit) => Some(exit),
            Err(connect) => {
                let _ = connect(exercise, &cycle.acts, &opening);
                None
            }
        };
        assert_eq!(
            (exit, asked.get(), sent.get()),
            (Some(1), 0, 0),
            "a first look that could not read, {word}: the fill's exit, the connections made and the acts sent"
        );
        for kind in ["start", "open"] {
            std::fs::remove_file(dir.join(record_name(kind, 2))).unwrap();
        }
    }
}

/// The relay is the fill's only for a state of a fill that the last start armed as a state: behind a start
/// that armed another state, a later start than the record's writer and an arming by a crash's point, and
/// under every other word, the fill is handed back as the plain one, with no connection made and no byte
/// written. The words are read while the start that armed the state is the last one, so the word alone tells each
/// row from the fill that the relay takes.
#[test]
fn a_fill_under_another_word_or_behind_another_arming_is_handed_back_as_the_plain_fill() {
    let state = State::SegmentWrite;
    let cycle = Cycle::new();
    let arena = shape().arena(TestPlatform::heap(4096));
    let (mut rig, _) = rig(&arena);
    let exercise = &cycle.exercise;
    let (_, (exit, _, read_parked), _) = held(&cycle, &mut rig, (state, false), |kill, parked| {
        filled_until(
            exercise,
            "segment-write",
            (kill, parked),
            "the channel ended",
        )
    });
    assert!(
        read_parked && exit == 0,
        "premise: the start's arming is a matching one, and the fill read its hold"
    );
    let (dir, base) = (cycle.dir(), cycle.base());
    let powers = |state, last| powered(state, (dir, base, last));
    assert_eq!(powers(state, 1), Ok(true), "the state the start armed");
    assert_eq!(powers(State::HeaderWrite, 1), Ok(false), "another state");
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
    let start = start_record(base, 2, FIRST_BOOT, (2_000_000, None, None), true);
    state::publish(dir, &record_name("start", 2), start.as_bytes()).unwrap();
    let open = state::read(dir, &record_name("open", 1)).unwrap().unwrap();
    let later = open.replace("\"ordinal\":1,", "\"ordinal\":2,");
    assert_ne!(later, open, "premise: the open record states its ordinal");
    state::publish(dir, &record_name("open", 2), later.as_bytes()).unwrap();
    assert_eq!(powers(state, 2), Ok(false), "a later start than the writer");
    assert_eq!(powers(state, 1), Ok(true), "the writer's own ordinal still");
    let writes = state::read(dir, WRITES).unwrap().unwrap();
    let (own, next) = (format!("\"cycle\":{CYCLE},"), CYCLE + 1);
    let cycled = writes.replacen(&own, &format!("\"cycle\":{next},"), 1);
    assert_ne!(cycled, writes, "premise: the header states its cycle");
    for stated in ["\"ordinal\":1,", "\"ordinal\":2,"] {
        let record = cycled.replacen("\"ordinal\":1,", stated, 1);
        state::publish(dir, WRITES, record.as_bytes()).unwrap();
        let look = powers(state, 1);
        assert_eq!(look, Ok(false), "another cycle's record, {stated}");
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
    assert_eq!(
        powered(state, (dir, base, 1)),
        Ok(false),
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
    let filled = format!("\nFILLED {{\"acts\":{ACTS},");
    assert!(out.starts_with(&filled), "{out}");
    assert!(!out.contains("INSTANT"), "{out}");
    assert_eq!(cycle.ledger().lines.len(), ACTS, "the pattern's rows");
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

/// The base of `cycle` as a command's start holds it: with a launch over the cycle's state directory. The wait of
/// a start takes a hold for such a base alone, so each case whose wait reads a hold, to take it or to pass it
/// over, hands this base to [`waited_at`]; the cases through [`waited`] keep the cycle's base, under which the
/// open records they lay read.
fn launched_base(cycle: &Cycle) -> Base {
    use super::super::super::cell::inputs::Launch;
    use std::os::unix::fs::MetadataExt;
    let held = std::fs::metadata(cycle.dir()).expect("the cycle's state directory");
    let launch = Launch {
        id: "0123456789abcdef0123456789abcdef".to_owned(),
        state: (held.dev(), held.ino()),
    };
    Base {
        launch: Some(launch),
        ..cycle.base().clone()
    }
}

/// The gated owner object of a start in the state directory `dir` whose words armed `armed`.
fn armed_owner(dir: &Path, armed: hold::Armed) -> Worded {
    let binder = Binder::new(Host::system(), dir.to_owned());
    let cased = Cased(binder, Given::default());
    Worded(cased, armed, None, Provider::Scripted)
}

/// `waited_at` is [`waited`] for the cycle of `base` in the state directory `dir`.
fn waited_at(
    (dir, base): (&Path, &Base),
    (ordinal, armed): (u64, hold::Armed),
    mut units: Lingering,
    clock: &dyn Fn() -> Option<u64>,
    out: &mut impl Write,
) -> Waited {
    let binder = armed_owner(dir, armed);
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
        exit: exit_told(unopened.map(Begun::exit)),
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
/// line, behind the trip record that the owner's hold wrote and with no open record. It sends the unit no stop,
/// releases nothing and exits 3. The owner's tenure runs over the simulated disk on the calling thread, and its
/// park stands until the start returned and the state directory was read for an open record; the start waits on a
/// thread of its own, on a clock that stays inside its limit until the tenure returned.
///
/// The park also ends at [`SPAN`] of the real clock and where the start's thread ends, so that a start that never
/// returns ends the case. A park that ended ahead of the look for an open record fails the case, whatever ended
/// it: no open record at that look shows nothing of a start beside an owner that was freed.
#[test]
fn the_first_start_prints_its_instant_line_behind_the_owner_s_hold_at_each_state_of_the_open_and_exits_3()
 {
    for (state, name) in OPENS {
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
        let (freed, over) = (Arc::new(AtomicBool::new(false)), AtomicBool::new(false));
        let looked = Arc::new(AtomicBool::new(false));
        let (parks, unread) = (Rc::new(Cell::new(0)), Rc::new(Cell::new(false)));
        let early = Rc::new(Cell::new(false));
        let (parked, expired) = (Rc::clone(&parks), Rc::clone(&unread));
        let (read, raised) = (Arc::clone(&seen), Arc::clone(&stop));
        let (ended, made, unlooked) = (Arc::clone(&freed), Arc::clone(&looked), Rc::clone(&early));
        let park = Box::new(move || {
            parked.set(parked.get() + 1);
            let begun = Reading::now();
            let waits = || !(made.load(Ordering::Acquire) || ended.load(Ordering::Acquire));
            while waits() && begun.elapsed() < SPAN {
                std::thread::sleep(Duration::from_millis(1));
            }
            unlooked.set(!made.load(Ordering::Acquire));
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
        let launched = launched_base(&cycle);
        let (at, line) = ((cycle.dir(), &launched), &seen);
        let (freed, over, looked) = (&freed, &over, &looked);
        let units = lingering(&cycle, 1);
        let started = std::thread::scope(|threads| {
            let start = threads.spawn(move || {
                let _freed = Raised(freed);
                let clock = || match over.load(Ordering::Acquire) {
                    true => Some(u64::MAX),
                    false => Some(0),
                };
                let mut out = Lined::of(name, line);
                let armed = hold::Armed::First(state);
                let waited = waited_at(at, (1, armed), units, &clock, &mut out);
                let open = at.0.join(record_name("open", 1)).exists();
                looked.store(true, Ordering::Release);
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
            let ended = Raised(over);
            let _ = tenured_by(&mut rig, &mut recording, &cycle.setup, run);
            drop(ended);
            start.join().unwrap()
        });
        let (waited, out, open) = started;
        assert_eq!(out, format!("\nINSTANT {name}\n"), "{name}: the one line");
        assert!(
            !unread.get(),
            "{name}: the line was flushed ahead of the park's end"
        );
        assert!(
            !early.get(),
            "{name}: the owner was freed ahead of the look for an open record"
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
    for ((state, name), at_limit) in [(OPENS[0], false), (OPENS[1], false), (OPENS[0], true)] {
        let row = format!("{name}, a trip record in the last turn: {at_limit}");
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
        let at = (cycle.dir(), &launched_base(&cycle));
        let waited = waited_at(at, (1, armed), lingering(&cycle, 1), &clock, &mut out);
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
        let at = (cycle.dir(), &launched_base(&cycle));
        let waited = waited_at(at, (1, armed), lingering(&cycle, 1), &clock, &mut out);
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
    for (state, name) in OPENS {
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
    assert_eq!(Trip::standing(dir), Ok(Some(trip)), "premise");
    let ended = Lingering {
        stopped: vec![unit_name(cycle.base(), 1)],
        ..lingering(&cycle, 1)
    };
    let mut out = Vec::new();
    let armed = hold::Armed::First(state);
    let at = (dir, &launched_base(&cycle));
    let waited = waited_at(at, (1, armed), ended, &stepping(), &mut out);
    assert_eq!(String::from_utf8(out).unwrap(), "", "no line");
    let ended = "the unit ended with no open record".to_owned();
    assert_eq!((waited.exit, waited.reasons.first()), (1, Some(&ended)));
    assert_eq!(waited.released, 1, "the unwind's release");
}

/// A first start that armed a state of the open and whose owner opened with no hold is a miss: no `OPEN`, no
/// `INSTANT`, its own unit stopped, the device released, exit 1. The same records under no instant are an open
/// that stands, and so they are under each state of a fill, whose hold comes behind the open: `OPEN` and exit 0.
#[test]
fn an_armed_first_start_whose_owner_opened_with_no_hold_prints_no_line_unwinds_and_exits_1() {
    let missed = OPENS.map(|(state, _)| (hold::Armed::First(state), 1));
    let opens = FILLS.map(|(state, _)| (hold::Armed::First(state), 0));
    let rows = missed.into_iter().chain(opens);
    for (armed, exit) in rows.chain([(hold::Armed::Nothing, 0)]) {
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
/// and the device released. The start takes its hold for a base with a launch, so the case hands it one.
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
    let waited = waited_at(
        (dir, &launched_base(&cycle)),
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
