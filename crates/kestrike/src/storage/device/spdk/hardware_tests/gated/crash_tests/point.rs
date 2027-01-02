//! The crash tests kill the owner at selected write points on the simulated disk.

use super::super::super::cell::ops::key_bytes;
use super::super::commands::recorded;
use super::super::hold::{self, Arming, Recording, TRIP, Trip, WRITES};
use super::super::instant::Instant as State;
use super::super::ops::{Link, PLANT, Plant};
use super::super::owner::{BOUNDS, Inside, TIME_CEILING_NS};
use super::super::owner_tests::{Made, shard_record, tenured_by, widened};
use super::super::sizing;
use super::*;
use crate::failover::records::{CoveragePage, FIRST_SLOT_UNIT};
use crate::storage::page_coverage::{ENTRY_LEN, page_of};
use crate::storage::store::Key;

const CEILING_NS: u64 = 1_000_000_000;

fn given(point: State) -> Given {
    Given {
        instant: Some(Instant::Point(point)),
        ..Given::default()
    }
}

type Devices = Rc<RefCell<Vec<SimControl>>>;

fn served<'a, W: Inside<'a, Sim<'a>>, T: Send>(
    cycle: &Cycle,
    (rig, adapter): (&mut Sim<'a>, &mut W),
    (ordinal, ceiling_ns, devices): (u64, u64, &Devices),
    flags: &(Arc<AtomicBool>, Arc<AtomicBool>),
    commands: impl FnOnce(&AtomicBool, &PacedTicks) -> T + Send,
) -> (Tenured, T) {
    let (kill, stop) = flags;
    killable(rig, Arc::clone(kill), Arc::clone(stop), untouched());
    let (mut watched, attached) = (rig.watch.take(), Rc::clone(devices));
    rig.watch = Some(Box::new(move |control| {
        if let Some(watched) = watched.as_mut() {
            watched(control);
        }
        attached.borrow_mut().extend(control.cloned());
    }));
    let (requested, open) = (AtomicBool::new(false), AtomicBool::new(false));
    let turns = PacedTicks::default();
    let served = std::thread::scope(|threads| {
        let client = threads.spawn(|| {
            let _requested = Raised(&requested);
            while !open.load(Ordering::Acquire) && turns.spent() < SPAN {
                std::thread::sleep(Duration::from_millis(1));
            }
            commands(kill, &turns)
        });
        let run = Run {
            pattern: counted(&cycle.acts),
            keys: cycle.exercise.keys,
            stop: Some(stop),
            requested: Some(&requested),
            stops_at_open: false,
            opened: &|_| open.store(true, Ordering::Release),
            patience_us: if ordinal == 1 { 200_000 } else { 10_000_000 },
            serving_clock: &Paced::open,
            ticks_ns: &|| turns.read(),
            ceiling_ns,
            ..Run::of(ordinal)
        };
        let tenured = tenured_by(rig, adapter, &cycle.setup, run);
        open.store(true, Ordering::Release);
        (tenured, client.join().unwrap())
    });
    unhooked();
    served
}

fn flags() -> (Arc<AtomicBool>, Arc<AtomicBool>) {
    (
        Arc::new(AtomicBool::new(false)),
        Arc::new(AtomicBool::new(false)),
    )
}

fn ceiling(point: State) -> u64 {
    match point {
        State::CheckpointWrite | State::CheckpointLanded => CEILING_NS,
        _ => TIME_CEILING_NS,
    }
}

struct Killed<W> {
    tenured: Tenured,
    fill: (i32, String),
    live: bool,
    parks: u32,
    doubled: W,
}

fn killed<W: Made>(cycle: &Cycle, rig: &mut Sim<'_>, point: State) -> Killed<W> {
    killed_by(cycle, rig, point, hold::Armed::Pointed(point))
}

fn killed_by<W: Made>(
    cycle: &Cycle,
    rig: &mut Sim<'_>,
    point: State,
    armed: hold::Armed,
) -> Killed<W> {
    // A hold that a state arms behind a publication is the fill's by the word `publication`, with no
    // crash's instant: the start lodges no armed record.
    let beside = matches!(armed, hold::Armed::Behind(_)).then_some(point);
    let given = match beside {
        Some(_) => Given::default(),
        None => given(point),
    };
    cycle.started(1, &given);
    let flags = flags();
    let (parks, unkilled) = (Rc::new(Cell::new(0)), Rc::new(Cell::new(false)));
    let (parked, expired) = (Rc::clone(&parks), Rc::clone(&unkilled));
    let (killing, raised) = (Arc::clone(&flags.0), Arc::clone(&flags.1));
    let park = Box::new(move || {
        parked.set(parked.get() + 1);
        let begun = Reading::now();
        while !killing.load(Ordering::Acquire) && begun.elapsed() < SPAN {
            std::thread::sleep(Duration::from_millis(1));
        }
        expired.set(!killing.load(Ordering::Acquire));
        raised.store(true, Ordering::Release);
    });
    let armed = recorded(cycle.base(), 1, armed);
    let Ok(Arming::Recorded(mut writes)) = armed else {
        panic!("the cycle's first tenure begins the writes record");
    };
    let shape = shape();
    let sized = sizing::sized(&widened(&shape), counted(&cycle.acts), &BOUNDS).unwrap();
    let devices = Devices::default();
    let ticked = Rc::clone(&devices);
    let hold = writes.arm(&sized.layout, park).expect("a record's hold");
    hold.turn = Box::new(move || {
        (ticked.borrow().iter()).for_each(|device| device.tick(u32::MAX));
    });
    assert!(writes.regioned(), "the line of the hold's regions");
    let mut recording = Recording::new(W::made(), writes);
    let exercise = &cycle.exercise;
    let tenure = (1, ceiling(point), &devices);
    let commands = |kill: &AtomicBool, turns: &PacedTicks| {
        filled_until(exercise, (&given, beside), (kill, turns))
    };
    let (tenured, (fill, live)) = served(cycle, (rig, &mut recording), tenure, &flags, commands);
    assert!(
        !unkilled.get(),
        "the owner's hold ended at its bound: the fill raised no kill behind it"
    );
    Killed {
        tenured,
        fill,
        live,
        parks: parks.get(),
        doubled: recording.into_inner(),
    }
}

struct Cut<'k, C> {
    call: C,
    kill: &'k AtomicBool,
}

impl<C: Call> Call for Cut<'_, C> {
    fn call(&mut self, request: Request) -> Result<Reply, String> {
        let reply = self.call.call(request);
        match self.kill.load(Ordering::Acquire) {
            true => Err("the channel ended".to_owned()),
            false => reply,
        }
    }
}

fn filled_until(
    exercise: &Exercise,
    (given, beside): (&Given, Option<State>),
    (kill, turns): (&AtomicBool, &PacedTicks),
) -> ((i32, String), bool) {
    let instant = beside.map(Instant::Point).or(given.instant);
    let instant = instant.expect("a fill at a point");
    let (seen, returned) = (Arc::new(AtomicBool::new(false)), AtomicBool::new(false));
    let mut out = Relayed::of(instant, &seen);
    let connect = |exercise: &Exercise, acts: &Acts, opening: &Opening| {
        commands::remote(exercise, acts, opening).map(|call| Cut { call, kill })
    };
    let (exit, live) = std::thread::scope(|threads| {
        let fill = threads.spawn(|| {
            let _returned = Raised(&returned);
            let timing: Timing<'_> = (&mut clock_us, &mut |pace| std::thread::sleep(pace));
            let given = (given, beside);
            super::super::crash::filling_behind(
                exercise,
                own_euid(),
                given,
                connect,
                timing,
                &mut out,
            )
        });
        let begun = turns.spent();
        let within = |span: Duration| turns.spent().saturating_sub(begun) < span;
        let waits = || !(seen.load(Ordering::Acquire) || returned.load(Ordering::Acquire));
        while waits() && within(SPAN) {
            std::thread::sleep(Duration::from_millis(1));
        }
        let ends = matches!(
            instant.point(),
            Some(State::CheckpointWrite | State::CheckpointLanded)
        );
        while ends && !returned.load(Ordering::Acquire) && within(SPAN / 2) {
            std::thread::sleep(Duration::from_millis(1));
        }
        let live = seen.load(Ordering::Acquire) && !returned.load(Ordering::Acquire);
        kill.store(true, Ordering::Release);
        (fill.join().unwrap(), live)
    });
    ((exit, String::from_utf8(out.text).unwrap()), live)
}

fn recovered<W: Made, T: Send>(
    cycle: &Cycle,
    rig: &mut Sim<'_>,
    (doubled, point): (&mut W, State),
    commands: impl FnOnce() -> T + Send,
) -> (Tenured, T) {
    cycle.started(2, &given(point));
    let tenure = (2, TIME_CEILING_NS, &Devices::default());
    served(cycle, (rig, doubled), tenure, &flags(), |_, _| commands())
}

fn reuse(exercise: &Exercise) -> i32 {
    reusing(exercise, own_euid(), commands::remote, &mut clock_us)
}

fn check_with(
    exercise: &Exercise,
    plant: impl FnMut(Request, Replied) -> Replied,
) -> (i32, String) {
    let seen = Seen {
        boot: None,
        host_time: false,
    };
    let connect = |exercise: &Exercise, acts: &Acts, opening: &Opening| {
        commands::remote(exercise, acts, opening).map(|call| Planted { call, plant })
    };
    let mut out = Vec::new();
    let seams = (commands::answering, connect);
    let exercise = exercise.clone();
    let exit = checking(
        exercise,
        (own_euid(), None),
        &seen,
        seams,
        &mut clock_us,
        &mut out,
    );
    (exit, String::from_utf8(out).unwrap())
}

struct Planted<C, P> {
    call: C,
    plant: P,
}

impl<C: Call, P: FnMut(Request, Replied) -> Replied> Call for Planted<C, P> {
    fn call(&mut self, request: Request) -> Result<Reply, String> {
        let mut reply = self.call.call(request)?;
        reply.replied = (self.plant)(request, reply.replied);
        Ok(reply)
    }
}

const UNIT: u64 = 4096;

fn regions(cycle: &Cycle) -> (u64, u64) {
    let shape = shape();
    let sized = sizing::sized(&widened(&shape), counted(&cycle.acts), &BOUNDS).unwrap();
    let layout = sized.layout;
    let slots = u64::from(layout.slots) * u64::from(layout.slot_units);
    ((FIRST_SLOT_UNIT + slots) * UNIT, { layout.units } * UNIT)
}

fn lies(point: State, (delta, payload): (u64, u64), (start, len): (u64, u32)) -> bool {
    let end = start + u64::from(len);
    match point {
        State::SegmentWrite | State::SegmentLanded | State::HeaderWrite | State::HeaderLanded => {
            start >= payload
        }
        State::SuffixWrite
        | State::SuffixLanded
        | State::InvalidationWrite
        | State::InvalidationLanded => start >= delta && end <= payload && u64::from(len) == UNIT,
        State::CheckpointWrite | State::CheckpointLanded => {
            start >= FIRST_SLOT_UNIT * UNIT && end <= delta
        }
        _ => false,
    }
}

#[test]
fn a_kill_at_each_of_the_ten_points_recovers_warm_with_an_exact_hit() {
    a_kill_at_each_of_the_ten_points_recovers_warm_with_an_exact_hit_over::<Doubled>();
}

fn a_kill_at_each_of_the_ten_points_recovers_warm_with_an_exact_hit_over<W: Made>() {
    for point in State::POINTS {
        let name = point.name();
        let cycle = Cycle::new();
        let arena = shape().arena(TestPlatform::heap(4096));
        let (mut rig, _) = rig(&arena);
        let first = killed::<W>(&cycle, &mut rig, point);
        assert_eq!((first.fill.0, first.parks), (0, 1), "{name}");
        assert_eq!(first.tenured.open, Opened::Cold, "{name}");
        let trip = Trip::standing(cycle.dir()).unwrap().expect("a trip record");
        let held = (trip.of.ordinal, trip.of.instant, trip.kept);
        assert_eq!(held, (1, point, name.ends_with("-write")), "{name}");
        assert!(
            lies(point, regions(&cycle), (trip.start, trip.len)),
            "{name}: {trip:?}"
        );
        let lines: Vec<&str> = (first.fill.1.lines())
            .filter(|line| !line.is_empty())
            .collect();
        let relayed = [
            format!("HELD {}", trip.line().trim_end()),
            format!("INSTANT {name}"),
        ];
        assert_eq!(lines, relayed, "{name}");
        let written = cycle.ledger();
        let acked = filled(&written).len() as u64;
        let acts = cycle.acts.steps().count();
        let sent = written.lines.len() == acts;
        assert_eq!(first.live, !sent, "{name}: the fill at the kill");
        assert!(!sent || name.starts_with("checkpoint"), "{name}: every act");
        let fresh = shape().arena(TestPlatform::heap(4096));
        let mut rig = rebooted(&rig, &fresh);
        let (mut doubled, exercise) = (first.doubled, &cycle.exercise);
        let (second, (reused, (exit, out))) =
            recovered(&cycle, &mut rig, (&mut doubled, point), || {
                (reuse(exercise), check(exercise))
            });
        assert_eq!((second.open, reused), (Opened::Warm, 0), "{name}");
        let (result, report) = (tagged(&out, "RESULT"), cycle.report(2));
        let result = result.unwrap_or_else(|| panic!("{name}: no RESULT: {report}"));
        assert_eq!((exit, result["ok"].as_bool()), (0, Some(true)), "{name}");
        assert_eq!(
            (result_of(&report), &report["no_result"]),
            (&result, &Value::Null)
        );
        assert_eq!(
            (&report["interrupted"], &report["instant"]),
            (&json!(1), &json!(name))
        );
        let stated = &report["point"];
        let hold = json!([name, trip.kept, trip.start, trip.len, "warm"]);
        let members = ["word", "kept", "start", "len", "open"].map(|member| stated[member].clone());
        assert_eq!(json!(members), hold, "{name}: {stated}");
        let counts = ["published", "owed", "hit", "missing"].map(|member| stated[member].as_u64());
        let [Some(published), Some(owed), Some(hit), Some(missing)] = counts else {
            panic!("{name}: {stated}");
        };
        assert!(published >= 1 && hit >= 1, "{name}: {stated}");
        assert_eq!((owed, hit + missing), (acked, owed), "{name}: {stated}");
        let removed = &stated["invalidated"];
        if !name.starts_with("invalidation") {
            assert_eq!(*removed, Value::Null, "{name}");
            continue;
        }
        let at = cycle.acts.steps().position(|act| act.op == Op::Invalidate);
        let at = at.expect("the pattern invalidates a key");
        let act = cycle.acts.steps().nth(at).unwrap();
        assert!(written.lines.len() >= at, "{name}: {written:?}");
        let named = json!([act.key, act.version, written.lines.len() > at]);
        assert_eq!(
            removed.as_array().map(Vec::len),
            Some(1),
            "{name}: {removed}"
        );
        let removed = &removed[0];
        let members = ["key", "version", "acknowledged"].map(|member| removed[member].clone());
        assert_eq!(json!(members), named, "{name}: {removed}");
        let answer = removed["answer"].as_str();
        assert!([Some("miss"), Some("hit")].contains(&answer), "{removed}");
    }
}

fn report_in(dir: &Path) -> Value {
    let text = state::read(dir, &record_name("check", 2)).unwrap();
    serde_json::from_str(text.expect("the check report").trim_end()).unwrap()
}

fn unjudged(exercise: &Exercise) -> String {
    let (exit, out) = check(exercise);
    let report = report_in(&exercise.base.state);
    assert_eq!((exit, tagged(&out, "RESULT")), (1, None), "{report}");
    assert_eq!(*result_of(&report), Value::Null, "{report}");
    report["no_result"].as_str().expect("a reason").to_owned()
}

fn passed(exercise: &Exercise) {
    let (exit, out) = check(exercise);
    let result = tagged(&out, "RESULT").expect("a RESULT line");
    assert_eq!((exit, result["ok"].as_bool()), (0, Some(true)), "{out}");
}

fn planted(dir: &Path, name: &str, text: &str, exercise: &Exercise) -> String {
    let stood = std::fs::read(dir.join(name)).unwrap();
    state::publish(dir, name, text.as_bytes()).unwrap();
    let why = unjudged(exercise);
    state::publish(dir, name, &stood).unwrap();
    why
}

fn unpublished(writes: &str, (delta, payload): (u64, u64)) -> String {
    let stated = |line: &&str| -> Option<u64> {
        let value: Value = serde_json::from_str(line).ok()?;
        let (start, len) = (value["start"].as_u64()?, value["len"].as_u64()?);
        let block = start >= delta && start + len <= payload && len == UNIT;
        value["write"].as_u64().filter(|_| block)
    };
    let blocks: Vec<u64> = writes.lines().filter_map(|line| stated(&line)).collect();
    let landed = |line: &&str| {
        let value: Value = serde_json::from_str(line).unwrap();
        (value["completed"].as_u64()).is_some_and(|number| blocks.contains(&number))
    };
    let kept: Vec<&str> = writes.lines().filter(|line| !landed(line)).collect();
    assert!(kept.len() < writes.lines().count(), "a block completed");
    format!("{}\n", kept.join("\n"))
}

fn beyond(writes: &str, at: u64) -> String {
    let lines: Vec<&str> = writes.lines().collect();
    let values = lines.iter().map(|line| serde_json::from_str::<Value>(line));
    let values: Vec<Value> = values.map(Result::unwrap).collect();
    let number = values.iter().filter(|line| line.get("write").is_some());
    let number = Value::from(number.count());
    let unit = |line: &&Value| line.get("write").is_some() && line["len"] == json!(UNIT);
    let mut write = values
        .iter()
        .find(unit)
        .expect("a write of one unit")
        .clone();
    let stated = write["write"].clone();
    let done = |line: &&Value| line.get("completed") == Some(&stated) && line["ok"] == json!(true);
    let mut completed = (values.iter().find(done))
        .expect("that write's completion")
        .clone();
    (write["write"], write["start"]) = (number.clone(), at.into());
    write["qualified"] = (write["qualified"] == json!(false)).into();
    completed["completed"] = number;
    let (hold, ahead) = lines.split_last().expect("the hold's line");
    format!("{}\n{write}\n{completed}\n{hold}\n", ahead.join("\n"))
}

#[test]
fn a_point_s_check_is_no_result_where_the_writes_record_states_a_write_past_the_exercise_s_bytes() {
    a_point_s_check_is_no_result_where_the_writes_record_states_a_write_past_the_exercise_s_bytes_over::<Doubled>();
}

fn a_point_s_check_is_no_result_where_the_writes_record_states_a_write_past_the_exercise_s_bytes_over<
    W: Made,
>() {
    let point = State::HeaderWrite;
    let cycle = Cycle::new();
    let arena = shape().arena(TestPlatform::heap(4096));
    let (mut rig, _) = rig(&arena);
    let first = killed::<W>(&cycle, &mut rig, point);
    assert_eq!((first.fill.0, first.parks), (0, 1));
    let fresh = shape().arena(TestPlatform::heap(4096));
    let mut rig = rebooted(&rig, &fresh);
    let (mut doubled, exercise) = (first.doubled, &cycle.exercise);
    let (dir, bytes) = (exercise.base.state.as_path(), exercise.base.bytes);
    let (second, why) = recovered(&cycle, &mut rig, (&mut doubled, point), || {
        assert_eq!(reuse(exercise), 0);
        passed(exercise);
        let writes = std::fs::read_to_string(dir.join(WRITES)).unwrap();
        planted(dir, WRITES, &beyond(&writes, bytes), exercise)
    });
    assert_eq!(second.open, Opened::Warm);
    let past = format!("past the {bytes} bytes of the exercise");
    assert!(why.contains(&past), "{why}");
}

#[test]
fn a_point_s_check_withholds_its_result_for_each_record_that_does_not_show_the_hold_and_the_warm_hit()
 {
    a_point_s_check_withholds_its_result_for_each_record_that_does_not_show_the_hold_and_the_warm_hit_over::<Doubled>();
}

fn a_point_s_check_withholds_its_result_for_each_record_that_does_not_show_the_hold_and_the_warm_hit_over<
    W: Made,
>() {
    let point = State::SegmentWrite;
    let cycle = Cycle::new();
    let arena = shape().arena(TestPlatform::heap(4096));
    let (mut rig, _) = rig(&arena);
    let first = killed::<W>(&cycle, &mut rig, point);
    assert_eq!((first.fill.0, first.parks), (0, 1));
    let fresh = shape().arena(TestPlatform::heap(4096));
    let mut rig = rebooted(&rig, &fresh);
    let (mut doubled, exercise) = (first.doubled, &cycle.exercise);
    let (base, dir) = (&exercise.base, exercise.base.state.as_path());
    let regions = regions(&cycle);
    let (second, reasons) = recovered(&cycle, &mut rig, (&mut doubled, point), || {
        let open = record_name("open", 2);
        let warm = std::fs::read_to_string(dir.join(&open)).unwrap();
        refuse(dir, 2);
        let mut reasons = vec![("refused", unjudged(exercise))];
        state::publish(dir, &open, warm.as_bytes()).unwrap();
        reasons.push(("no reuse", unjudged(exercise)));
        assert_eq!(reuse(exercise), 0);
        passed(exercise);
        let trip = std::fs::read_to_string(dir.join(TRIP)).unwrap();
        std::fs::rename(dir.join(TRIP), dir.join("aside")).unwrap();
        reasons.push(("no trip", unjudged(exercise)));
        std::fs::rename(dir.join("aside"), dir.join(TRIP)).unwrap();
        let stated = Trip::parse(&trip).expect("the trip record");
        let mut other = stated.clone();
        other.of.ordinal = 3;
        reasons.push(("another start", planted(dir, TRIP, &other.line(), exercise)));
        let mut other = stated.clone();
        other.of.instant = State::HeaderWrite;
        reasons.push(("another point", planted(dir, TRIP, &other.line(), exercise)));
        let mut one = stated.clone();
        one.old = one.new.clone();
        reasons.push(("one image", planted(dir, TRIP, &one.line(), exercise)));
        let writes = std::fs::read_to_string(dir.join(WRITES)).unwrap();
        let bare = unpublished(&writes, regions);
        reasons.push(("no publication", planted(dir, WRITES, &bare, exercise)));
        let armed = record_name("armed", 1);
        let other = std::fs::read_to_string(dir.join(&armed)).unwrap();
        let other = other.replace("segment-write", "header-write");
        reasons.push((
            "another armed point",
            planted(dir, &armed, &other, exercise),
        ));
        let end = record_name("end", 1);
        let clean = end_record(base, 1, Ended::Clean);
        state::publish(dir, &end, clean.as_bytes()).unwrap();
        reasons.push(("clean stop", unjudged(exercise)));
        std::fs::remove_file(dir.join(&end)).unwrap();
        let mut cold: Value = serde_json::from_str(warm.trim_end()).unwrap();
        (cold["open"], cold["reason_code"]) = ("cold".into(), "opened cold".into());
        cold["warm_reads_peak"] = Value::Null;
        reasons.push(("cold", planted(dir, &open, &format!("{cold}\n"), exercise)));
        passed(exercise);
        assert_eq!(reuse(exercise), 0);
        reasons.push(("a refill ahead", unjudged(exercise)));
        reasons
    });
    assert_eq!(second.open, Opened::Warm);
    let expected = [
        ("refused", "reads refused"),
        ("no reuse", "no reuse record stands"),
        ("no trip", "no cell-trip stands"),
        ("another start", "cell-trip is of another tenure"),
        ("another point", "cell-trip is of another tenure"),
        ("one image", "one image of the held range"),
        ("no publication", "behind a publication"),
        ("another armed point", "was armed with header-write"),
        ("clean stop", "stands behind no interrupted start"),
        ("cold", "reads cold"),
        ("a refill ahead", "a refill stands ahead of a hit"),
    ];
    for ((plant, why), (name, part)) in reasons.iter().zip(expected) {
        assert_eq!(*plant, name);
        assert!(why.contains(part), "{plant}: {why}");
    }
    assert_eq!(reasons.len(), expected.len());
}

fn failed_with(exercise: &Exercise, plant: impl FnMut(Request, Replied) -> Replied) -> String {
    let (exit, out) = check_with(exercise, plant);
    let result = tagged(&out, "RESULT").expect("a RESULT line");
    let report = report_in(&exercise.base.state);
    assert_eq!((exit, result["ok"].as_bool()), (0, Some(false)), "{out}");
    assert_eq!(
        (result_of(&report), &report["no_result"]),
        (&result, &Value::Null)
    );
    result["reason_code"].as_str().unwrap().to_owned()
}

#[test]
fn a_point_s_check_fails_a_hit_of_other_bytes_or_metadata_and_a_hit_that_an_acknowledged_invalidation_covers()
 {
    a_point_s_check_fails_a_hit_of_other_bytes_or_metadata_and_a_hit_that_an_acknowledged_invalidation_covers_over::<Doubled>();
}

fn a_point_s_check_fails_a_hit_of_other_bytes_or_metadata_and_a_hit_that_an_acknowledged_invalidation_covers_over<
    W: Made,
>() {
    let point = State::InvalidationWrite;
    let cycle = Cycle::new();
    let arena = shape().arena(TestPlatform::heap(4096));
    let (mut rig, _) = rig(&arena);
    let first = killed::<W>(&cycle, &mut rig, point);
    assert_eq!((first.fill.0, first.parks), (0, 1));
    let at = cycle.acts.steps().position(|act| act.op == Op::Invalidate);
    let gone = cycle.acts.steps().nth(at.unwrap()).unwrap();
    let written = cycle.ledger();
    if written.lines.len() == at.unwrap() {
        let session = written.lines[0].session;
        let (_, mut book) = Book::open(cycle.dir(), &cycle.exercise.header())
            .unwrap()
            .expect("the cycle's ledger");
        book.append(gone.op, gone.key, gone.version, session)
            .unwrap();
        covers(&cycle, gone.key, gone.version);
    }
    let fresh = shape().arena(TestPlatform::heap(4096));
    let mut rig = rebooted(&rig, &fresh);
    let (mut doubled, exercise) = (first.doubled, &cycle.exercise);
    let acts = &cycle.acts;
    let (second, codes) = recovered(&cycle, &mut rig, (&mut doubled, point), || {
        assert_eq!(reuse(exercise), 0);
        let (live, issued) = filled(&cycle_ledger(exercise))[0];
        let hit = |request: Request| request.op == Op::Get && request.key == live;
        passed(exercise);
        let other_version = failed_with(exercise, |request, replied| match replied {
            Replied::Hit { version, .. } if hit(request) => Replied::Hit {
                version,
                bytes: acts.content(live, issued + 1),
                at_us: None,
                judged_error: false,
            },
            replied => replied,
        });
        let other_key = failed_with(exercise, |request, replied| match replied {
            Replied::Hit { version, bytes, .. } if hit(request) => {
                let mut other = acts.content(live + 1, issued);
                other.resize(bytes.len(), 0);
                Replied::Hit {
                    version,
                    bytes: other,
                    at_us: None,
                    judged_error: false,
                }
            }
            replied => replied,
        });
        let version = failed_with(exercise, |request, replied| match replied {
            Replied::Hit { version, bytes, .. } if hit(request) => Replied::Hit {
                version: version + 5,
                bytes,
                at_us: None,
                judged_error: false,
            },
            replied => replied,
        });
        let length = failed_with(exercise, |request, replied| match replied {
            Replied::Hit {
                version, mut bytes, ..
            } if hit(request) => {
                bytes.pop();
                Replied::Hit {
                    version,
                    bytes,
                    at_us: None,
                    judged_error: false,
                }
            }
            replied => replied,
        });
        let covered = failed_with(exercise, |request, replied| {
            match request.op == Op::Get && request.key == gone.key {
                true => Replied::Hit {
                    version: 0,
                    bytes: acts.content(gone.key, gone.version),
                    at_us: None,
                    judged_error: false,
                },
                false => replied,
            }
        });
        passed(exercise);
        let dir = exercise.base.state.as_path();
        let described = &report_in(dir)["point"]["invalidated"];
        let removal = json!([{ "key": gone.key, "version": gone.version, "acknowledged": true, "answer": "miss" }]);
        assert_eq!(
            *described, removal,
            "the acknowledged invalidation of the held removal"
        );
        std::fs::rename(dir.join(TRIP), dir.join("aside")).unwrap();
        let ahead = failed_with(exercise, |request, replied| match replied {
            Replied::Hit {
                version, mut bytes, ..
            } if hit(request) => {
                bytes.pop();
                Replied::Hit {
                    version,
                    bytes,
                    at_us: None,
                    judged_error: false,
                }
            }
            replied => replied,
        });
        std::fs::rename(dir.join("aside"), dir.join(TRIP)).unwrap();
        [other_version, other_key, version, length, covered, ahead]
    });
    assert_eq!(second.open, Opened::Warm);
    assert_eq!(
        codes,
        [
            "check:1", "check:1", "check:1", "check:1", "check:2", "check:1"
        ]
    );
}

#[test]
fn a_reuse_counts_a_hit_that_states_another_version_than_its_row_s_among_the_hits_with_other_bytes()
{
    let cycle = Cycle::new();
    let exercise = &cycle.exercise;
    let (key, exit, tally) = behind_a_kill(&cycle, || {
        let (key, issued) = filled(&cycle_ledger(exercise))[0];
        let restated = move |request: Request, replied: Replied| match replied {
            Replied::Hit { bytes, .. } if request.op == Op::Get => Replied::Hit {
                version: issued + 5,
                bytes,
                at_us: None,
                judged_error: false,
            },
            replied => replied,
        };
        let connect = |exercise: &Exercise, acts: &Acts, opening: &Opening| {
            commands::remote(exercise, acts, opening).map(|call| Planted {
                call,
                plant: restated,
            })
        };
        let exit = reusing(exercise, own_euid(), connect, &mut clock_us);
        let tally = Reused::read(exercise, 2)
            .unwrap()
            .expect("the reuse record");
        (key, exit, tally)
    });
    assert_eq!(
        (exit, tally.read, tally.exact, tally.other.as_slice()),
        (0, 1, 0, [key].as_slice()),
        "the pattern's bytes under a version the row does not state"
    );
}

fn covers(cycle: &Cycle, key: u64, version: u64) {
    let key = key_bytes(key);
    let (setup, mut entry) = (&cycle.setup, [0; ENTRY_LEN]);
    entry[..32].copy_from_slice(&key);
    entry[32..40].copy_from_slice(&1_u64.to_le_bytes());
    entry[40..].copy_from_slice(&version.to_le_bytes());
    let page = page_of(&key, shard_record(setup).pages);
    let (mut client, (shard, ..)) = crate::soak::gated_client(&setup.lock).unwrap();
    let read = client.read::<CoveragePage>(Key::Page(shard, page)).unwrap();
    let mut value = read.value().clone();
    if !value.entries.as_chunks().0.contains(&entry) {
        value.entries.extend_from_slice(&entry);
        client.replace(&read, value).unwrap();
    }
}

fn cycle_ledger(exercise: &Exercise) -> Ledger {
    let held = Book::open(&exercise.base.state, &exercise.header()).unwrap();
    held.expect("the cycle's ledger").0
}

#[test]
fn a_point_s_check_is_no_result_where_every_key_is_missing() {
    a_point_s_check_is_no_result_where_every_key_is_missing_over::<Doubled>();
}

fn a_point_s_check_is_no_result_where_every_key_is_missing_over<W: Made>() {
    let point = State::SegmentLanded;
    let cycle = Cycle::new();
    let arena = shape().arena(TestPlatform::heap(4096));
    let (mut rig, _) = rig(&arena);
    let first = killed::<W>(&cycle, &mut rig, point);
    assert_eq!((first.fill.0, first.parks), (0, 1));
    let fresh = shape().arena(TestPlatform::heap(4096));
    let mut rig = rebooted(&rig, &fresh);
    let (mut doubled, exercise) = (first.doubled, &cycle.exercise);
    let lost = |request: Request, replied: Replied| match request.op {
        Op::Get => Replied::Miss,
        _ => replied,
    };
    let (second, (reused, (exit, out))) =
        recovered(&cycle, &mut rig, (&mut doubled, point), || {
            let connect = |exercise: &Exercise, acts: &Acts, opening: &Opening| {
                let call = commands::remote(exercise, acts, opening)?;
                Ok(Planted { call, plant: lost })
            };
            let reused = reusing(exercise, own_euid(), connect, &mut clock_us);
            (reused, check_with(exercise, lost))
        });
    assert_eq!((second.open, reused), (Opened::Warm, 0));
    let report = cycle.report(2);
    assert_eq!((exit, tagged(&out, "RESULT")), (1, None), "{report}");
    assert_eq!(*result_of(&report), Value::Null, "{report}");
    let why = report["no_result"].as_str().expect("a reason");
    assert!(why.contains("is missing"), "{why}");
    let stated = &report["point"];
    let counts = ["owed", "hit", "missing"].map(|member| stated[member].as_u64());
    assert_eq!(counts, [Some(1), Some(0), Some(1)], "{stated}");
}

#[test]
fn a_point_s_check_is_no_result_where_the_reuse_ended_on_a_read_that_gave_neither_a_hit_nor_a_miss()
{
    a_point_s_check_is_no_result_where_the_reuse_ended_on_a_read_that_gave_neither_a_hit_nor_a_miss_over::<Doubled>();
}

fn a_point_s_check_is_no_result_where_the_reuse_ended_on_a_read_that_gave_neither_a_hit_nor_a_miss_over<
    W: Made,
>() {
    let point = State::InvalidationWrite;
    let cycle = Cycle::new();
    let arena = shape().arena(TestPlatform::heap(4096));
    let (mut rig, _) = rig(&arena);
    let first = killed::<W>(&cycle, &mut rig, point);
    assert_eq!((first.fill.0, first.parks), (0, 1));
    assert!(filled(&cycle.ledger()).len() >= 2, "two filled keys");
    let fresh = shape().arena(TestPlatform::heap(4096));
    let mut rig = rebooted(&rig, &fresh);
    let (mut doubled, exercise) = (first.doubled, &cycle.exercise);
    let mut reads = 0;
    let erred = move |request: Request, replied: Replied| {
        reads += u32::from(request.op == Op::Get);
        match (request.op, reads) {
            (Op::Get, 2) => Replied::Error,
            _ => replied,
        }
    };
    let (second, (reused, (exit, out))) =
        recovered(&cycle, &mut rig, (&mut doubled, point), || {
            let connect = |exercise: &Exercise, acts: &Acts, opening: &Opening| {
                let call = commands::remote(exercise, acts, opening)?;
                Ok(Planted { call, plant: erred })
            };
            let reused = reusing(exercise, own_euid(), connect, &mut clock_us);
            (reused, check(exercise))
        });
    assert_eq!((second.open, reused), (Opened::Warm, 1));
    let report = cycle.report(2);
    let stated = &report["point"];
    let counts = ["owed", "hit", "missing"].map(|member| stated[member].as_u64());
    assert_eq!(counts, [Some(2), Some(1), Some(0)], "{stated}");
    assert_eq!((exit, tagged(&out, "RESULT")), (1, None), "{report}");
    assert_eq!(*result_of(&report), Value::Null, "{report}");
    let why = report["no_result"].as_str().expect("a reason");
    assert!(why.contains("neither a hit nor a miss"), "{why}");
}

#[test]
fn a_pointed_start_behind_a_later_interruption_is_held_to_its_owner_s_record() {
    a_pointed_start_behind_a_later_interruption_is_held_to_its_owner_s_record_over::<Doubled>();
}

fn a_pointed_start_behind_a_later_interruption_is_held_to_its_owner_s_record_over<W: Made>() {
    let point = State::SuffixLanded;
    let cycle = Cycle::new();
    let arena = shape().arena(TestPlatform::heap(4096));
    let (mut rig, _) = rig(&arena);
    let first = killed::<W>(&cycle, &mut rig, point);
    assert_eq!((first.fill.0, first.parks), (0, 1));
    assert!(!filled(&cycle.ledger()).is_empty(), "an acknowledged fill");
    let (mut doubled, unworded) = (first.doubled, Given::default());
    let second = shape().arena(TestPlatform::heap(4096));
    let mut rig = rebooted(&rig, &second);
    cycle.started(2, &unworded);
    let tenure = (2, TIME_CEILING_NS, &Devices::default());
    let (silent, ()) = served(
        &cycle,
        (&mut rig, &mut doubled),
        tenure,
        &flags(),
        |kill, _| {
            kill.store(true, Ordering::Release);
        },
    );
    assert_eq!(silent.open, Opened::Warm, "{silent:?}");
    let third = shape().arena(TestPlatform::heap(4096));
    let mut rig = rebooted(&rig, &third);
    cycle.started(3, &unworded);
    let (tenure, exercise) = ((3, TIME_CEILING_NS, &Devices::default()), &cycle.exercise);
    let (last, (reused, (exit, out))) = served(
        &cycle,
        (&mut rig, &mut doubled),
        tenure,
        &flags(),
        |_, _| (reuse(exercise), check(exercise)),
    );
    assert_eq!((last.open, reused), (Opened::Warm, 0));
    let report = cycle.report(3);
    assert_eq!((exit, tagged(&out, "RESULT")), (1, None), "{report}");
    assert_eq!(*result_of(&report), Value::Null, "{report}");
    let why = report["no_result"].as_str().expect("a reason");
    let unrecorded = "the owner of start 1 acknowledged acts and left no record of what it owes";
    assert!(why.contains(unrecorded), "{why}");
}

#[test]
fn an_invalidation_s_point_is_no_result_where_the_ledger_lacks_an_act_ahead_of_the_invalidation() {
    an_invalidation_s_point_is_no_result_where_the_ledger_lacks_an_act_ahead_of_the_invalidation_over::<Doubled>();
}

fn an_invalidation_s_point_is_no_result_where_the_ledger_lacks_an_act_ahead_of_the_invalidation_over<
    W: Made,
>() {
    let point = State::InvalidationWrite;
    let cycle = Cycle::new();
    let arena = shape().arena(TestPlatform::heap(4096));
    let (mut rig, _) = rig(&arena);
    let first = killed::<W>(&cycle, &mut rig, point);
    assert_eq!((first.fill.0, first.parks), (0, 1));
    let path = cycle.dir().join(LEDGER);
    let rows = std::fs::read_to_string(&path).unwrap();
    let kept: Vec<&str> = rows.lines().collect();
    let at = cycle.acts.steps().position(|act| act.op == Op::Invalidate);
    assert_eq!(
        kept.len(),
        at.unwrap() + 1,
        "a header and each fill: {rows}"
    );
    let cut = format!("{}\n", kept[..kept.len() - 1].join("\n"));
    std::fs::write(&path, cut).unwrap();
    let fresh = shape().arena(TestPlatform::heap(4096));
    let mut rig = rebooted(&rig, &fresh);
    let (mut doubled, exercise) = (first.doubled, &cycle.exercise);
    let (second, (reused, why)) = recovered(&cycle, &mut rig, (&mut doubled, point), || {
        (reuse(exercise), unjudged(exercise))
    });
    assert_eq!((second.open, reused), (Opened::Warm, 0));
    assert!(
        why.contains("no invalidation that the ledger shows sent asked for"),
        "{why}"
    );
}

#[test]
fn a_hold_at_the_tenure_s_first_write_with_no_publication_ahead_is_no_result() {
    a_hold_at_the_tenure_s_first_write_with_no_publication_ahead_is_no_result_over::<Doubled>();
}

fn a_hold_at_the_tenure_s_first_write_with_no_publication_ahead_is_no_result_over<W: Made>() {
    let point = State::SegmentWrite;
    let cycle = Cycle::new();
    let arena = shape().arena(TestPlatform::heap(4096));
    let (mut rig, _) = rig(&arena);
    let first = killed_by::<W>(&cycle, &mut rig, point, hold::Armed::First(point));
    assert_eq!((first.fill.0, first.parks), (0, 1));
    assert_eq!(cycle.ledger().lines.len(), 0, "the first fill is held");
    let fresh = shape().arena(TestPlatform::heap(4096));
    let mut rig = rebooted(&rig, &fresh);
    let (mut doubled, exercise) = (first.doubled, &cycle.exercise);
    let (_, (reused, why)) = recovered(&cycle, &mut rig, (&mut doubled, point), || {
        (reuse(exercise), unjudged(exercise))
    });
    assert_eq!(reused, 0);
    assert!(why.contains("waited for no publication"), "{why}");
}

fn kept_trip(cycle: &Cycle, point: State) -> Trip {
    let (dir, base) = (cycle.dir(), cycle.base());
    let digest = "0".repeat(64);
    Trip {
        of: hold::Header {
            run: base.run.clone(),
            cycle: base.cycle,
            ordinal: 1,
            started: super::super::reading::launched(dir, 1).unwrap(),
            instant: point,
        },
        kept: true,
        start: 100 * UNIT,
        len: UNIT as u32,
        old: vec![digest.clone()],
        new: vec![digest],
        prefixes: Vec::new(),
        removed: Vec::new(),
    }
}

#[test]
fn the_fill_s_relay_takes_the_trip_record_of_its_own_start_and_point_alone() {
    let cycle = Cycle::new();
    let point = State::SegmentWrite;
    cycle.started(1, &given(point));
    let (dir, base) = (cycle.dir(), cycle.base());
    let held = |ordinal, point| super::super::point::held(dir, (base, ordinal), point);
    assert_eq!(held(1, point), Ok(None), "no trip record stands");
    let trip = kept_trip(&cycle, point);
    state::publish(dir, TRIP, trip.line().as_bytes()).unwrap();
    assert_eq!(held(1, point), Ok(Some(trip.line())));
    assert!(held(2, point).is_err(), "the trip record of another start");
    assert!(held(1, State::HeaderWrite).is_err(), "of another point");
    std::fs::write(dir.join(hold::PENDING), b"").unwrap();
    assert_eq!(held(1, point), Ok(None), "a publish that is not confirmed");
    std::fs::remove_file(dir.join(hold::PENDING)).unwrap();
    let again = start_record(base, 1, FIRST_BOOT, (2_000_000, None, None), true);
    state::publish(dir, &record_name("start", 1), again.as_bytes()).unwrap();
    assert!(
        held(1, point).is_err(),
        "another start record at the ordinal"
    );
}

/// The fill's word and the limit of the fill's wait bind the relay of a point's trip record as they bind the
/// owner's record. The clock's reading takes the record's entry away, so a watcher that read the clock ahead of the
/// record finds none.
#[test]
fn a_watcher_relays_a_point_s_trip_record_under_an_open_word_and_inside_the_limit_of_the_fill_s_wait_alone()
 {
    const LIMIT: u64 = 1_000_000;
    let cycle = Cycle::new();
    let point = State::SegmentWrite;
    cycle.started(1, &given(point));
    let (dir, entry) = (cycle.dir(), cycle.dir().join(TRIP));
    let trip = kept_trip(&cycle, point).line();
    let lines = format!("\nHELD {}\n\nINSTANT {}\n", trip.trim_end(), point.name());
    let rows = [
        (false, None, true),
        (true, None, false),
        (false, Some(Some(LIMIT - 1)), true),
        (false, Some(Some(LIMIT)), false),
        (false, Some(Some(LIMIT + 1)), false),
        (false, Some(None), false),
    ];
    for (closed, reading, relays) in rows {
        let limit = reading.map(|_| LIMIT);
        let row = format!("closed {closed}, the limit {limit:?}, the clock's reading {reading:?}");
        state::publish(dir, TRIP, trip.as_bytes()).unwrap();
        let word = std::sync::OnceLock::new();
        if closed {
            assert!(word.set(Word::Closed).is_ok());
        }
        let now = || {
            std::fs::remove_file(&entry).unwrap();
            reading.flatten()
        };
        let (relayed, out, _) = last_turn(&cycle, Instant::Point(point), &word, (limit, &now));
        let expected = if relays { lines.as_str() } else { "" };
        assert_eq!((relayed, out.as_str()), (Ok(relays), expected), "{row}");
        assert_eq!(
            matches!(word.get(), Some(Word::Taken)),
            relays,
            "{row}: the watcher takes the word that it relays under"
        );
    }
}

#[test]
fn an_invalidation_s_point_is_no_result_where_no_invalidation_the_ledger_shows_sent_asked_for_the_held_removal()
 {
    an_invalidation_s_point_is_no_result_where_no_invalidation_the_ledger_shows_sent_asked_for_the_held_removal_over::<Doubled>();
}

fn an_invalidation_s_point_is_no_result_where_no_invalidation_the_ledger_shows_sent_asked_for_the_held_removal_over<
    W: Made,
>() {
    let point = State::InvalidationWrite;
    let cycle = Cycle::new();
    let arena = shape().arena(TestPlatform::heap(4096));
    let (mut rig, _) = rig(&arena);
    let first = killed::<W>(&cycle, &mut rig, point);
    assert_eq!((first.fill.0, first.parks), (0, 1));
    let invalidations = (cycle.acts.steps()).filter(|act| act.op == Op::Invalidate);
    let [gone, later] = invalidations.take(2).collect::<Vec<_>>()[..] else {
        panic!("the pattern invalidates two keys");
    };
    let at = cycle.acts.steps().position(|act| act.op == Op::Invalidate);
    let acknowledged = cycle.ledger().lines.len() > at.unwrap();
    // The owner stored the page of an invalidation it acknowledged; the case stores the page of one that it did not.
    if !acknowledged {
        covers(&cycle, gone.key, gone.version);
    }
    let keyed = |key: u64| format!("63656c6c2d6b6579{}{key:016x}", "0".repeat(32));
    let fresh = shape().arena(TestPlatform::heap(4096));
    let mut rig = rebooted(&rig, &fresh);
    let (mut doubled, exercise) = (first.doubled, &cycle.exercise);
    let dir = exercise.base.state.as_path();
    let (second, reasons) = recovered(&cycle, &mut rig, (&mut doubled, point), || {
        assert_eq!(reuse(exercise), 0);
        let trip = std::fs::read_to_string(dir.join(TRIP)).unwrap();
        let stated = Trip::parse(&trip).expect("the trip record");
        let held = [hold::Removed {
            key: keyed(gone.key),
            version: gone.version,
        }];
        assert_eq!(stated.removed, held, "the removal of the pattern's first");
        passed(exercise);
        let removal = |key: u64, version: u64| hold::Removed {
            key: keyed(key),
            version,
        };
        let plants = [
            vec![removal(u64::MAX, gone.version)],
            vec![removal(later.key, later.version)],
            vec![removal(gone.key, gone.version + 1)],
            vec![
                removal(gone.key, gone.version),
                removal(later.key, later.version),
            ],
        ];
        plants.map(|removed| {
            let mut other = stated.clone();
            other.removed = removed;
            let why = planted(dir, TRIP, &other.line(), exercise);
            (why, report_in(dir)["point"]["invalidated"].clone())
        })
    });
    assert_eq!(second.open, Opened::Warm);
    let described = [
        json!([{ "key": null, "version": gone.version, "acknowledged": false, "answer": null }]),
        json!([{ "key": later.key, "version": later.version, "acknowledged": false, "answer": "hit" }]),
        json!([{ "key": gone.key, "version": gone.version + 1, "acknowledged": false, "answer": "miss" }]),
        json!([
            { "key": gone.key, "version": gone.version, "acknowledged": acknowledged, "answer": "miss" },
            { "key": later.key, "version": later.version, "acknowledged": false, "answer": "hit" },
        ]),
    ];
    for ((why, invalidated), described) in reasons.into_iter().zip(described) {
        assert!(why.contains("asked for"), "{why}");
        assert_eq!(
            invalidated, described,
            "the report describes the held removal"
        );
    }
}

#[test]
fn a_fill_whose_point_is_not_the_last_start_s_names_the_point_s_variable() {
    let (segment, header) = (State::SegmentWrite, State::HeaderWrite);
    let payload = Given {
        instant: Some(Instant::PayloadWrite),
        ..Given::default()
    };
    let suffix = Given {
        instant: Some(Instant::SuffixWrite),
        ..Given::default()
    };
    let rows = [
        (
            Some(given(segment)),
            Given::default(),
            Some("KESTRIKE_CELL_POINT"),
        ),
        (
            Some(given(segment)),
            given(header),
            Some("KESTRIKE_CELL_POINT"),
        ),
        (None, given(segment), Some("KESTRIKE_CELL_POINT")),
        (Some(payload), given(segment), Some("KESTRIKE_CELL_POINT")),
        (Some(given(segment)), payload, Some("KESTRIKE_CELL_POINT")),
        (Some(payload), suffix, Some("KESTRIKE_CELL_INSTANT")),
        (Some(given(segment)), given(segment), None),
        (Some(payload), payload, None),
    ];
    for (started, filled, named) in rows {
        let cycle = Cycle::new();
        cycle.started(1, &started.unwrap_or_default());
        let armed = Armed::read(cycle.dir(), cycle.base(), 1).unwrap();
        assert_eq!(armed.is_some(), started.is_some(), "{started:?}");
        let refused = super::super::crash::armed_as(&filled, armed.as_ref()).err();
        let variable = refused.as_deref().and_then(|why| why.split(':').next());
        assert_eq!(variable, named, "{started:?} and {filled:?}: {refused:?}");
        let standing = "KESTRIKE_CELL_INSTANT: the last start was armed with another instant or \
                        stream, or with none";
        if named == Some("KESTRIKE_CELL_INSTANT") {
            assert_eq!(refused.as_deref(), Some(standing));
        }
    }
}

#[test]
fn the_points_planted_forms_read_the_same_over_each_kind_of_disk_that_one_host_reaches() {
    use super::super::owner_reach_tests::Alone;
    use crate::bind::DeviceKind;
    for kind in [DeviceKind::Nvme, DeviceKind::Hdd] {
        let _reached = super::super::owner_tests::reached_by_one_host(kind);
        a_kill_at_each_of_the_ten_points_recovers_warm_with_an_exact_hit_over::<Alone>();
        a_point_s_check_withholds_its_result_for_each_record_that_does_not_show_the_hold_and_the_warm_hit_over::<Alone>();
        a_point_s_check_is_no_result_where_the_writes_record_states_a_write_past_the_exercise_s_bytes_over::<Alone>();
        a_point_s_check_fails_a_hit_of_other_bytes_or_metadata_and_a_hit_that_an_acknowledged_invalidation_covers_over::<Alone>();
        a_point_s_check_is_no_result_where_every_key_is_missing_over::<Alone>();
        a_point_s_check_is_no_result_where_the_reuse_ended_on_a_read_that_gave_neither_a_hit_nor_a_miss_over::<Alone>();
        a_pointed_start_behind_a_later_interruption_is_held_to_its_owner_s_record_over::<Alone>();
        an_invalidation_s_point_is_no_result_where_the_ledger_lacks_an_act_ahead_of_the_invalidation_over::<Alone>();
        a_hold_at_the_tenure_s_first_write_with_no_publication_ahead_is_no_result_over::<Alone>();
        an_invalidation_s_point_is_no_result_where_no_invalidation_the_ledger_shows_sent_asked_for_the_held_removal_over::<Alone>();
    }
}

/// A tenure reaches its point where the state directory's volume holds the owner's thread. Each of the first
/// three syncs of the writes record behind the first fill's start holds that thread for 1.1 s of the host's
/// clock ([`hold::SYNCING`]), longer than the Report's deadline of one second.
///
/// On a tenure whose serving authority reads the boot clock, the first two stalls make the owner's Report
/// due, and the turn that submits it syncs the line of the fill's next write: the third stall holds that
/// turn past the Report's deadline with the Report outstanding. A late Report leaves the serving window open
/// until its own end.
///
/// The fixture's tenure reads the paced clock ([`Paced`]) for its serving authority. Each stall advances that
/// clock by at most its pace, so no Report is held past its deadline on it. The case asserts that three
/// syncs stalled, that the fill command ends 0 and that the owner parks once: the first fill is
/// acknowledged, and the second fill's first payload write is the held one.
#[test]
fn a_tenure_reaches_its_point_where_three_syncs_of_the_writes_record_outlast_the_report_s_deadline()
{
    let (stalls, first) = stalled(3);
    assert_eq!(
        stalls, 3,
        "premise: three syncs behind the first fill's start stalled"
    );
    assert_eq!((first.fill.0, first.parks), (0, 1));
}

#[test]
fn a_fill_that_five_syncs_of_the_writes_record_hold_past_the_wire_s_wait_is_acknowledged() {
    let (stalls, first) = stalled(5);
    assert_eq!(
        stalls, 5,
        "premise: five syncs behind the first fill's start stalled, 5.5 s of the host's clock, where the wire \
         waits 5 s for a fill on the tenure's turn clock"
    );
    assert_eq!(
        (first.fill.0, first.parks),
        (0, 1),
        "the first fill is acknowledged: a stall advances the tenure's paced turn clock by its pace at the most"
    );
}

fn stalled(syncs: u32) -> (u32, Killed<Doubled>) {
    const STALL: Duration = Duration::from_millis(1_100);
    let cycle = Cycle::new();
    let arena = shape().arena(TestPlatform::heap(4096));
    let (mut rig, _) = rig(&arena);
    let (filling, stalls) = (Rc::new(Cell::new(false)), Rc::new(Cell::new(0)));
    let (begun, stalled) = (Rc::clone(&filling), Rc::clone(&stalls));
    let link: Link = Box::new(move |(flight, _), _| {
        begun.set(begun.get() || flight.is_some_and(|request| request.op == Op::Fill));
    });
    PLANT.set(Plant {
        link: Some(link),
        ..Plant::default()
    });
    hold::SYNCING.set(Some(Box::new(move || {
        if filling.get() && stalled.get() < syncs {
            stalled.set(stalled.get() + 1);
            std::thread::sleep(STALL);
        }
    })));
    let first = killed::<Doubled>(&cycle, &mut rig, State::SegmentWrite);
    hold::SYNCING.take();
    (stalls.get(), first)
}

/// A connection whose owner acknowledges every request under one session.
struct Acking(u64);

impl Call for Acking {
    fn call(&mut self, _: Request) -> Result<Reply, String> {
        Ok(Reply {
            session: self.0,
            replied: Replied::Acked,
        })
    }
}

/// A writer that keeps the bytes of each write apart.
#[derive(Default)]
struct Written(Vec<Vec<u8>>);

impl std::io::Write for Written {
    fn write(&mut self, bytes: &[u8]) -> std::io::Result<usize> {
        self.0.push(bytes.to_vec());
        Ok(bytes.len())
    }

    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

/// A row of what a fill was told: its name, the acts acknowledged in their order, and the counts that
/// the fill prints of them, or none where it prints no line.
type Heard<'r> = (&'r str, &'r [(Op, u64)], Option<(u64, u64)>);

/// The six states of a fill, which the word `publication` stands beside.
const FILLS: [State; 6] = [
    State::SegmentWrite,
    State::SegmentLanded,
    State::HeaderWrite,
    State::HeaderLanded,
    State::SuffixWrite,
    State::SuffixLanded,
];

/// The fill of a state behind a publication says what it was told, and says nothing where it was told
/// nothing. The relay takes an acknowledged act in only once the sender began its next request, which
/// it does behind that act's row: the act acknowledged last is no part of the counts while its row is
/// under way. Behind the look that finds the trip record of the fill's start and state, a watcher whose
/// fill was told of a fill writes `HELD` and then, as the bytes of one write, `ACKED` with the count of
/// the acknowledged fills and of the keys whose last acknowledged act is a fill, and `INSTANT`. A key
/// that a later acknowledged invalidation took away is none of those keys. A watcher whose fill was
/// told of no such key writes no byte, leaves the fill's word open and returns the reason, once the
/// fill has ended.
///
/// The wrong forms this turns away: a fill that prints with an empty ledger, whose cut shows nothing of
/// an acknowledged put, and a fill that counts an invalidated key among the keys a client was told
/// are stored.
#[test]
fn a_fill_behind_a_publication_says_what_it_was_told_in_one_write_ahead_of_its_instant() {
    use super::super::crash::{NOTHING_TOLD, Told, watched_telling};
    let cycle = Cycle::new();
    let state = State::SuffixWrite;
    cycle.started(1, &Given::default());
    let dir = cycle.dir();
    let trip = kept_trip(&cycle, state).line();
    state::publish(dir, TRIP, trip.as_bytes()).unwrap();
    let (fill, gone) = (Op::Fill, Op::Invalidate);
    let rows: [Heard<'_>; 6] = [
        ("nothing acknowledged", &[], None),
        ("two fills", &[(fill, 3), (fill, 4)], Some((2, 2))),
        (
            "a fill that a later invalidation takes away",
            &[(fill, 3), (fill, 4), (gone, 3)],
            Some((2, 1)),
        ),
        ("each filled key invalidated", &[(fill, 3), (gone, 3)], None),
        (
            "a key filled again behind its invalidation",
            &[(fill, 3), (gone, 3), (fill, 3)],
            Some((2, 1)),
        ),
        (
            "a read and an invalidation alone",
            &[(Op::Get, 3), (gone, 4)],
            None,
        ),
    ];
    for (what, acts, counts) in rows {
        let mut told = Told::default();
        for (op, key) in acts {
            told.take(*op, *key);
        }
        let told = Mutex::new(told);
        let (asked, raised) = (AtomicU64::new(1), AtomicBool::new(true));
        let word = std::sync::OnceLock::new();
        let mut out = Written::default();
        let relayed = watched_telling(
            (dir, cycle.base(), 1),
            (Instant::Point(state), Some(SESSION), cycle.exercise.keys),
            (&asked, &raised),
            (&raised, &word),
            (&Mutex::new(None), &|| Some(0)),
            &mut out,
            Some(&told),
        );
        let written: Vec<String> = (out.0.into_iter())
            .map(|bytes| String::from_utf8(bytes).unwrap())
            .collect();
        match counts {
            None => {
                assert_eq!(relayed, Err(NOTHING_TOLD.to_owned()), "{what}");
                assert!(written.is_empty(), "{what}: no byte: {written:?}");
                assert!(word.get().is_none(), "{what}: the word stays open");
            }
            Some((fills, keys)) => {
                assert_eq!(relayed, Ok(true), "{what}");
                let held = format!("\nHELD {}\n", trip.trim_end());
                let acked = json!({"fills": fills, "keys": keys});
                let both = format!("\nACKED {acked}\n\nINSTANT {}\n", state.name());
                assert_eq!(
                    written,
                    [held, both],
                    "{what}: two writes, the second of both lines"
                );
                assert!(matches!(word.get(), Some(Word::Taken)), "{what}");
            }
        }
    }
    // The relay: an acknowledged act is told once the sender began its next request.
    let noted = Noted::connected(Acking(SESSION), cycle.acts.clone(), SESSION);
    let counted = || noted.told.lock().unwrap().counts();
    let ask = |op, key| Request {
        op,
        key,
        version: 1,
        class: 0,
    };
    {
        let mut relay = noted.relay();
        relay.call(ask(fill, 3)).unwrap();
        assert_eq!(
            counted(),
            (0, 0),
            "the first acknowledgment, its row under way"
        );
        relay.call(ask(fill, 4)).unwrap();
        assert_eq!(
            counted(),
            (1, 1),
            "the second request stands behind the first act's row"
        );
        relay.call(ask(gone, 3)).unwrap();
        assert_eq!(counted(), (2, 2), "the invalidation's row is under way");
        relay.call(ask(fill, 5)).unwrap();
        assert_eq!(counted(), (2, 1), "the invalidated key is none of the keys");
    }
    // A reply of another session is no acknowledgment of the fill's, and is never told.
    let foreign = Noted::connected(Acking(SESSION + 1), cycle.acts.clone(), SESSION);
    let mut relay = foreign.relay();
    relay.call(ask(fill, 3)).unwrap();
    relay.call(ask(fill, 4)).unwrap();
    assert_eq!(foreign.told.lock().unwrap().counts(), (0, 0));
}

/// The fill of each of the six states behind a publication, through the owner's own tenure over the
/// simulated disk. The start is given no crash's instant and lodges no armed record; its tenure arms the
/// state behind a publication, and the fill, given the word, holds its start to that record, sends the
/// pattern and relays the trip record of the writes. It prints `HELD`, `ACKED` and `INSTANT`, in that
/// order, and ends with 0 behind the cut. `ACKED` counts one key or more, and no more fills and no more
/// keys than the ledger's rows hold: each counted act has its row, and the act acknowledged last can be
/// missing from the counts. A fill that is given no word behind the same start, and a fill that is
/// given a point, each end with 2 and send nothing.
#[test]
fn the_fill_of_each_state_behind_a_publication_prints_what_the_ledger_holds_of_its_tenure() {
    the_fill_of_each_state_behind_a_publication_prints_what_the_ledger_holds_of_its_tenure_over::<
        Doubled,
    >();
}

fn the_fill_of_each_state_behind_a_publication_prints_what_the_ledger_holds_of_its_tenure_over<
    W: Made,
>() {
    for state in FILLS {
        let name = state.name();
        let cycle = Cycle::new();
        let arena = shape().arena(TestPlatform::heap(4096));
        let (mut rig, _) = rig(&arena);
        let first = killed_by::<W>(&cycle, &mut rig, state, hold::Armed::Behind(state));
        assert_eq!(
            (first.fill.0, first.parks),
            (0, 1),
            "{name}: {}",
            first.fill.1
        );
        let dir = cycle.dir();
        assert!(
            !dir.join(record_name("armed", 1)).exists(),
            "{name}: no armed record"
        );
        let trip = Trip::standing(dir).unwrap().expect("a trip record");
        let held = (trip.of.ordinal, trip.of.instant, trip.kept);
        assert_eq!(held, (1, state, name.ends_with("-write")), "{name}");
        let lines: Vec<&str> = (first.fill.1.lines())
            .filter(|line| !line.is_empty())
            .collect();
        let [held, acked, instant] = lines.as_slice() else {
            panic!("{name}: three lines: {lines:?}");
        };
        assert_eq!(*held, format!("HELD {}", trip.line().trim_end()), "{name}");
        assert_eq!(*instant, format!("INSTANT {name}"), "{name}");
        let acked = acked
            .strip_prefix("ACKED ")
            .expect("the line of what the fill was told");
        let told: Value = serde_json::from_str(acked).unwrap();
        let (fills, keys) = (
            told["fills"].as_u64().unwrap(),
            told["keys"].as_u64().unwrap(),
        );
        assert_eq!(told.as_object().unwrap().len(), 2, "{name}: {told}");
        let written = cycle.ledger();
        let rows = written.lines.iter().filter(|line| line.op == Op::Fill);
        let (rowed, standing) = (rows.count() as u64, filled(&written).len() as u64);
        assert!(
            keys >= 1 && keys <= standing,
            "{name}: {told}, {standing} keys in the ledger"
        );
        assert!(
            fills <= rowed && rowed <= fills + 1,
            "{name}: {told}, {rowed} rows of a fill"
        );
        let both = format!("\nACKED {acked}\n\nINSTANT {name}\n");
        assert!(first.fill.1.ends_with(&both), "{name}: {:?}", first.fill.1);
        // A fill of another form behind this start is turned down ahead of its connection.
        let exercise = &cycle.exercise;
        let connected = Cell::new(false);
        let connect = |exercise: &Exercise, acts: &Acts, opening: &Opening| {
            connected.set(true);
            commands::remote(exercise, acts, opening)
        };
        for other in [Given::default(), given(state)] {
            let mut out = Vec::new();
            let timing: Timing<'_> = (&mut clock_us, &mut |pace| std::thread::sleep(pace));
            let exit = filling(exercise, own_euid(), &other, connect, timing, &mut out);
            assert_eq!((exit, out.is_empty()), (2, true), "{name}: {other:?}");
        }
        assert!(!connected.get(), "{name}: no connection");
    }
}
