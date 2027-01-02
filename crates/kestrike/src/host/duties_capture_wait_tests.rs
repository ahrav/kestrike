//! A capture pass beside the suffix's blocks. The unit cells refuse its commands on no turn while records arrive,
//! and the duty counts each turn on which a cell that another command holds refuses one `Busy`. The age of the
//! checkpoint that the tenure's entry reports restarts on each turn that finds the checkpoint current, whether the
//! duty defers a start there or reaches no decision, and counts on for a tenure that has a pass to make or owes a
//! publication.

use std::cell::Cell;
use std::rc::Rc;
use std::sync::atomic::Ordering;

use super::{
    Arm, Open, Pass, Unanswered, Unit, content, object_key, pass_slot, policy_every, published,
    staged_over, warm_volume_certified,
};
use crate::host::Exit;
use crate::host::duties::step_tests::{NEVER, fill, step_duties_on, tick_fills};
use crate::host::duties::tests::Filling;
use crate::host::serve::loop_tests::ROUND_US;
use crate::storage::{UnitDone, WorkBudget};

/// The objects each tenure FILLs and then INVALIDATEs, one a turn. Their records fit the warm volume's suffix, which
/// holds 21 blocks ahead of its first Publish.
const OBJECTS: u8 = 6;
/// The first object's number, above the warm volume's own.
const FIRST: u8 = 11;
/// The turns of the pass's first unit write over which [`Keeps::Mutex`] holds the capture mutex.
const HELD: u64 = 3;
/// The turns over which [`Keeps::Cell`] keeps a unit cell from the pass's first unit write.
const REFUSED: u64 = 4;

/// What arrives beside the unit command of a tenure's pass, or keeps it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Keeps {
    /// Nothing: the tenure's INVALIDATEs run ahead of the pass, which starts once every record is durable.
    Nothing,
    /// The suffix, with one INVALIDATE a turn from the turn the pass holds its first unit write to stage.
    Write,
    /// The suffix, with one INVALIDATE a turn from the turn the pass's first unit write is outstanding, so its
    /// read-back waits.
    ReadBack,
    /// The capture mutex, which the case holds over [`HELD`] turns on which the pass holds its first unit write to
    /// stage. The INVALIDATEs run ahead of the pass.
    Mutex,
    /// A unit cell: on the turn the pass first holds its first unit write to stage, the case stages a read-back of
    /// its own in another slot and leaves the result untaken until the pass kept that write over [`REFUSED`]
    /// turns. The INVALIDATEs run ahead of the pass.
    Cell,
}

/// What a tenure's pass left of its wait for the unit cells.
#[derive(Debug, PartialEq, Eq)]
struct Waits {
    /// The duty's count of refused turns at the tenure's end.
    busy: u64,
    /// The turns the pass entered and left with the same unit write to stage, and with the same read-back, read
    /// from the pass alone.
    kept: (u64, u64),
    /// Whether the suffix held a record not yet durable on every turn the count rose.
    behind: bool,
    published: u64,
}

/// The unit command `pass` holds, while it writes.
fn staging(pass: &Pass) -> Option<Unit> {
    match pass {
        Pass::Writing { unit, .. } => Some(*unit),
        _ => None,
    }
}

/// Runs a capturing tenure over the warm volume whose one pass starts on the byte trigger, once the tenure's
/// [`OBJECTS`] FILLs are durable in its suffix. The tenure INVALIDATEs one of those objects a turn from where
/// `keeps` says, and ends once the pass has ended and every INVALIDATE has run. The storage's clock reads each
/// poll's own time, so a record a turn appended is one round old at the next poll, past the suffix's flush interval
/// of one nanosecond, and that poll seals its block. A suffix step every second round keeps the log's reserved end
/// ahead of a block a turn. The duties step at the period alone (`period_only`): the case holds the period's
/// schedule, and under the deployed schedule an early suffix step can hold the set on a turn the pass keeps its
/// command, which the count leaves out by its own text. The count rises by at most one a turn, and only on a turn
/// that kept a command to stage. Under [`Keeps::Cell`] the case holds a unit cell by a read-back of its own, which
/// it stages through the owner as the duty stages its commands, and frees the cell once the pass kept its first
/// write over [`REFUSED`] turns, which the case counts from the pass alone.
fn pass_with(keeps: Keeps) -> Waits {
    staged_over(warm_volume_certified(0), |mut stage| {
        let policy = Some(policy_every(NEVER));
        let mut duties = step_duties_on(&stage, stage.store.clone(), policy, 2 * ROUND_US);
        duties.period_only = true;
        let storage = stage.storage;
        let mut filling: Filling<'_> = None;
        let (mut filled, mut removed, mut holds) = (0u8, 0u8, 0u64);
        let (mut asked, mut arriving) = (false, false);
        let (mut kept, mut behind) = ((0u64, 0u64), true);
        let (mut own_out, mut own_taken) = (false, false);
        let ended = Cell::new(false);
        let (served, _) = stage.serve_until(
            |_, _, stop| {
                if ended.get() {
                    stop.store(true, Ordering::Release);
                }
            },
            |owner, now| {
                let capture = duties.capture.as_ref().unwrap();
                let (before, at) = (capture.busy, staging(&capture.pass));
                let held = keeps == Keeps::Mutex && at == Some(Unit::Write(0)) && holds < HELD;
                if keeps == Keeps::Cell && at == Some(Unit::Write(0)) && duties.set_here() {
                    if !own_out {
                        // Another slot than the stage's, so the read-back compares no unit of the stage.
                        let other = u32::from(pass_slot(&duties) == Some(0));
                        let staged = owner.stage_unit_read(duties.here(), (other, 0));
                        staged.expect("the idle unit cells take the case's read-back");
                        own_out = true;
                    } else if !own_taken && kept.0 == REFUSED {
                        let capture = duties.capture.as_mut().unwrap();
                        let Pass::Writing { staged, .. } = &mut capture.pass else {
                            unreachable!("the pass holds its first unit write to stage")
                        };
                        let done = owner.take_unit_at(staged, 0);
                        assert!(
                            matches!(done, Some(UnitDone::Read { .. })),
                            "the case's read-back returned by the turn it frees the cell: {done:?}"
                        );
                        own_taken = true;
                    }
                }
                let exit = if held {
                    holds += 1;
                    let turn = storage.with_suffix(|_| duties.turn(owner, now));
                    turn.expect("the case holds the capture mutex")
                } else {
                    duties.turn(owner, now)
                };
                let idle = storage.with_suffix(|log| log.idle());
                let capture = duties.capture.as_mut().unwrap();
                let unit = staging(&capture.pass);
                let rose = capture.busy - before;
                match at.filter(|at| unit == Some(*at)) {
                    Some(Unit::Write(_)) => kept.0 += 1,
                    Some(Unit::Read(..)) => kept.1 += 1,
                    _ => assert_eq!(rose, 0, "a turn that kept no command to stage counts none"),
                }
                assert!(rose <= 1, "a turn counts once");
                behind &= rose == 0 || idle == Ok(false);
                arriving |= match keeps {
                    Keeps::Nothing | Keeps::Mutex | Keeps::Cell => filled == OBJECTS,
                    Keeps::Write => unit == Some(Unit::Write(0)),
                    Keeps::ReadBack => unit == Some(Unit::Written(0)),
                };
                let over = capture.published + capture.abandoned > 0;
                if duties.open != Open::Opened {
                } else if filled < OBJECTS {
                    let n = FIRST + filled;
                    let payload = content(n, n);
                    if let Some(published) = fill(owner, storage, &mut filling, (n, &payload)) {
                        published.expect("the FILL publishes");
                        filled += 1;
                    }
                } else if arriving && removed < OBJECTS {
                    let mut budget = WorkBudget::new(1 << 20);
                    let key = object_key(FIRST + removed);
                    let invalidated = owner.invalidate(&key, 4, &mut budget);
                    invalidated.expect("the INVALIDATE removes its object");
                    removed += 1;
                } else if !asked && idle == Ok(true) {
                    capture.policy.changed_bytes(u64::MAX);
                    asked = true;
                } else if asked && over && removed == OBJECTS {
                    ended.set(matches!(capture.pass, Pass::Idle));
                }
                tick_fills(storage, now + ROUND_US);
                exit
            },
        );
        assert_eq!(served.exit, Exit::Stopped);
        let capture = duties.capture.as_ref().unwrap();
        assert_eq!(capture.abandoned, 0, "the pass was kept, not ended");
        assert_eq!(holds, HELD * u64::from(keeps == Keeps::Mutex));
        assert_eq!(
            own_taken,
            keeps == Keeps::Cell,
            "the case freed the cell it held"
        );
        Waits {
            busy: capture.busy,
            kept,
            behind,
            published: published(&duties),
        }
    })
}

/// Records that arrive in every block window leave the unit cell to the pass's write and to its read-back: each
/// pass publishes with the count at zero. A write the pass keeps because the capture mutex is held counts none.
/// A write that the unit cells refuse because another command holds one counts once on each such turn, and the
/// pass publishes behind it: a duty that never raises the count passes every other arm, each of which reads zero.
#[test]
fn a_pass_counts_no_turn_beside_the_suffix_s_blocks_and_each_turn_a_held_unit_cell_refuses_it() {
    let write = pass_with(Keeps::Write);
    assert_eq!(
        (write.busy, write.published),
        (0, 1),
        "the unit cell refuses no write beside the suffix's blocks: {write:?}"
    );
    let read_back = pass_with(Keeps::ReadBack);
    assert_eq!(
        (read_back.busy, read_back.published),
        (0, 1),
        "the unit cell refuses no read-back beside the suffix's blocks: {read_back:?}"
    );
    // `behind` reads the suffix only on a turn the count rose, and in these two arms no turn can raise it.
    let got = pass_with(Keeps::Nothing);
    assert_eq!(
        (got.busy, got.kept, got.published),
        (0, (0, 0), 1),
        "a pass that gets its turn at once counts none"
    );
    let held = pass_with(Keeps::Mutex);
    assert_eq!(
        (held.busy, held.kept, held.published),
        (0, (HELD, 0), 1),
        "a write kept for the capture mutex is no refusal of the cell"
    );
    let cell = pass_with(Keeps::Cell);
    assert_eq!(
        (cell.busy, cell.kept, cell.published),
        (REFUSED, (REFUSED, 0), 1),
        "each turn on which a held unit cell refused the write counts once, and the pass publishes: {cell:?}"
    );
}

/// The turns of the stream ahead of the pass's start and behind its end.
const QUIET: u64 = 3;

struct Pending {
    before: u64,
    in_the_pass: u64,
    behind: u64,
}

fn pending_beside_a_pass() -> Pending {
    staged_over(warm_volume_certified(0), |mut stage| {
        let policy = Some(policy_every(NEVER));
        let mut duties = step_duties_on(&stage, stage.store.clone(), policy, 2 * ROUND_US);
        duties.period_only = true;
        let storage = stage.storage;
        let (mut stream, mut behind_turns, mut writing) = (0_u64, 0_u64, false);
        let mut read = Pending {
            before: 0,
            in_the_pass: 0,
            behind: 0,
        };
        let ended = Cell::new(false);
        let (served, _) = stage.serve_until(
            |_, _, stop| {
                if ended.get() {
                    stop.store(true, Ordering::Release);
                }
            },
            |owner, now| {
                let exit = duties.turn(owner, now);
                let opened = duties.open == Open::Opened;
                let capture = duties.capture.as_mut().unwrap();
                let idle = matches!(capture.pass, Pass::Idle);
                let over = capture.published + capture.abandoned > 0;
                writing |= staging(&capture.pass).is_some();
                if opened && (stream < QUIET || writing) {
                    let appended = storage.probe_append(now * 1_000);
                    assert!(
                        matches!(appended, Some(Ok(_))),
                        "record {stream}: {appended:?}"
                    );
                    stream += 1;
                    let backlog = storage.with_suffix(|log| log.backlog(|| None));
                    let pending = backlog.unwrap().expect("an open log").blocks;
                    if stream <= QUIET {
                        read.before = read.before.max(pending);
                    } else if !over || !idle {
                        read.in_the_pass = read.in_the_pass.max(pending);
                    } else {
                        behind_turns += 1;
                        read.behind = pending;
                    }
                    if stream == QUIET {
                        capture.policy.changed_bytes(u64::MAX);
                    }
                    ended.set(behind_turns == QUIET);
                }
                tick_fills(storage, now + ROUND_US);
                exit
            },
        );
        assert_eq!(served.exit, Exit::Stopped);
        let capture = duties.capture.as_ref().unwrap();
        assert_eq!(
            (capture.abandoned, published(&duties)),
            (0, 1),
            "the pass published"
        );
        read
    })
}

#[test]
fn the_suffix_s_pending_blocks_stand_at_two_through_a_pass_that_takes_its_turns_at_the_cell() {
    let Pending {
        before,
        in_the_pass,
        behind,
    } = pending_beside_a_pass();
    assert_eq!(
        before, 2,
        "a record a turn: the open block and the block in flight"
    );
    assert_eq!(
        in_the_pass, before,
        "a stage that the cell leaves to a unit command seals no further block by age: the open block takes \
         the turn's record behind the block that waits"
    );
    assert_eq!(
        behind, before,
        "behind the pass the stream goes on at a record a turn"
    );
}

/// Intervals in nanoseconds, in `(paced, fast)` order.
const INTERVALS: (u64, u64) = (40 * ROUND_US * 1_000, 1);

#[derive(Debug)]
struct Pressed {
    left_at_press: Option<u64>,
    turns: (u64, u64),
    least: u64,
    price: Option<(u64, u64)>,
    behind: Option<(u64, u64)>,
    /// What the share charges for a journal block: the least on a turn of the pass, and the last behind it.
    charges: (u64, u64),
    published: u64,
}

fn pressed_beside_a_stream(stream: bool) -> Pressed {
    staged_over(warm_volume_certified(0), |mut stage| {
        let config = crate::storage::CaptureConfig {
            n_max: 1 << 12,
            slot_bound: 1 << 12,
            byte_trigger: u64::MAX,
            time_ceiling_ns: NEVER,
            paced_unit_ns: INTERVALS.0,
            fast_unit_ns: INTERVALS.1,
            decision_ns: 1,
            max_removals_per_second: 1,
            q_cap: 1 << 12,
            extent_words: 1 << 12,
        };
        let mut unlimited = crate::storage::EngineBudget::unlimited();
        let policy = crate::storage::CapturePolicy::new(config, 0, &mut unlimited).unwrap();
        let mut duties = step_duties_on(&stage, stage.store.clone(), Some(policy), 2 * ROUND_US);
        duties.period_only = true;
        let storage = stage.storage;
        let (mut records, mut quiet) = (0_u64, 0_u64);
        let mut read = Pressed {
            left_at_press: None,
            turns: (0, 0),
            least: u64::MAX,
            price: None,
            behind: None,
            charges: (u64::MAX, 0),
            published: 0,
        };
        let ended = Cell::new(false);
        let (served, _) = stage.serve_until(
            |_, _, stop| {
                if ended.get() {
                    stop.store(true, Ordering::Release);
                }
            },
            |owner, now| {
                let capture = duties.capture.as_ref().unwrap();
                let before = capture.policy.unit_price();
                let held = staging(&capture.pass).is_some();
                let left = storage.with_suffix(|log| log.headroom()).unwrap();
                let left = left.map_or(u64::MAX, |(left, _)| left);
                let exit = duties.turn(owner, now);
                let opened = duties.open == Open::Opened;
                let capture = duties.capture.as_mut().unwrap();
                let price = capture.policy.unit_price();
                if held {
                    read.least = read.least.min(left);
                    read.charges.0 = read.charges.0.min(owner.journal_block_charge());
                    match price {
                        Some(_) => read.turns.1 += 1,
                        None => read.turns.0 += 1,
                    }
                }
                if before.is_none() && price.is_some() {
                    (read.left_at_press, read.price) = (Some(left), price);
                }
                let over = capture.published + capture.abandoned > 0;
                let writing = staging(&capture.pass).is_some();
                if opened && (records < QUIET || (stream && writing && left > 3)) {
                    let appended = storage.probe_append(now * 1_000);
                    assert!(
                        matches!(appended, Some(Ok(_))),
                        "record {records}: {appended:?}"
                    );
                    records += 1;
                    if records == QUIET {
                        capture.policy.changed_bytes(u64::MAX);
                    }
                } else if over && matches!(capture.pass, Pass::Idle) {
                    quiet += 1;
                    read.behind = capture.policy.unit_price();
                    read.charges.1 = owner.journal_block_charge();
                    ended.set(quiet == QUIET);
                }
                tick_fills(storage, now + ROUND_US);
                exit
            },
        );
        assert_eq!(served.exit, Exit::Stopped);
        let capture = duties.capture.as_ref().unwrap();
        assert_eq!(capture.abandoned, 0, "the pass was kept, not ended");
        read.published = published(&duties);
        read
    })
}

#[test]
fn a_pass_that_began_paced_goes_on_pressed_once_the_log_s_blocks_left_are_within_what_a_pass_lets_in()
 {
    let room = pressed_beside_a_stream(false);
    assert!(
        room.least > 5 && room.turns.0 >= 40 && room.turns.1 == 0,
        "control: the same pass beside a log with room is boosted on no turn: {room:?}"
    );
    assert_eq!((room.left_at_press, room.published), (None, 1), "{room:?}");
    assert_eq!(room.charges, (4_096, 4_096), "{room:?}");
    let pressed = pressed_beside_a_stream(true);
    assert!(
        pressed.left_at_press.is_some_and(|left| left <= 5) && pressed.turns.0 >= 40,
        "the pass began paced and is pressed at a unit write with at most the margin left: {pressed:?}"
    );
    assert_eq!(
        pressed.price,
        Some((INTERVALS.1, INTERVALS.0)),
        "{pressed:?}"
    );
    assert!(pressed.turns.1 >= 1, "{pressed:?}");
    assert_eq!(
        (pressed.behind, pressed.published),
        (None, 1),
        "{pressed:?}"
    );
    assert_eq!(
        pressed.charges,
        (1, 4_096),
        "a journal block is charged the pressed price while the pass stands pressed, and its bytes behind it: \
         {pressed:?}"
    );
}

/// Runs a tenure of two passes under a policy that spreads a pass, and returns the turns on which each had units
/// left. The first pass publishes the tenure's first checkpoint, and nothing waits for the second.
fn turns_of_two_spread_passes() -> [u64; 2] {
    staged_over(warm_volume_certified(0), |mut stage| {
        let policy = policy_every(NEVER).spreading(INTERVALS.0);
        let mut duties = step_duties_on(&stage, stage.store.clone(), Some(policy), 2 * ROUND_US);
        duties.period_only = true;
        let storage = stage.storage;
        let mut turns = [0_u64; 2];
        let ended = Cell::new(false);
        let (served, _) = stage.serve_until(
            |_, _, stop| {
                if ended.get() {
                    stop.store(true, Ordering::Release);
                }
            },
            |owner, now| {
                let exit = duties.turn(owner, now);
                let opened = duties.open == Open::Opened;
                let capture = duties.capture.as_mut().unwrap();
                assert_eq!(capture.abandoned, 0);
                let pass = capture.published as usize;
                if pass == 2 {
                    ended.set(true);
                } else if staging(&capture.pass).is_some() {
                    turns[pass] += 1;
                } else if opened && matches!(capture.pass, Pass::Idle) {
                    let appended = storage.probe_append(now * 1_000);
                    assert!(matches!(appended, Some(Ok(_))), "{appended:?}");
                    capture.policy.changed_bytes(u64::MAX);
                }
                tick_fills(storage, now + ROUND_US);
                exit
            },
        );
        assert_eq!(served.exit, Exit::Stopped);
        turns
    })
}

#[test]
fn a_pass_spreads_over_its_long_interval_unless_the_first_publication_waits_for_it() {
    let [first, second] = turns_of_two_spread_passes();
    assert!(first < 20, "the first publication: {first}");
    assert!(second >= 40, "nothing waits: {second}");
}

/// The time ceiling of the capture policy an owner's plan builds, on the turn clock.
const CEILING_US: u64 = 60_000_000;
/// What the turn clock advances on each turn of the span in which records arrive beside the pass that runs. Five
/// such turns take the age of the standing checkpoint past the number of `checkpoint-stale`.
const STARVED_US: u64 = 200_000_000;

/// What the checkpoint's age left of a tenure, read on the entries its owner built.
#[derive(Debug, PartialEq, Eq)]
struct Aged {
    /// How often the shipped row `checkpoint-stale` fired over the entries of the idle span, and over every entry
    /// from that span's start to the tenure's end.
    fired: (usize, usize),
    /// Whether every entry of the idle span read an age of at most one ceiling and one round.
    bounded: bool,
    /// The duty's count of turns on which the unit cells refused the pass, at the end of the first turn, behind the
    /// idle span, whose entry read an age above the row's number.
    busy: Option<u64>,
    published: u64,
}

/// Where a tenure of [`aged`] stands.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Span {
    /// The tenure opens and its first pass publishes the checkpoint that its record, and then its entry, names.
    Opening,
    /// The tenure changes nothing over this many more ceilings.
    Idle(u64),
    /// The tenure FILLs [`OBJECTS`] objects and asks a pass once their records are durable.
    Changing,
    /// The tenure INVALIDATEs one object a turn, [`STARVED_US`] apart on the turn clock, from the turn the pass
    /// holds its first unit write to stage.
    Starved,
    /// The records stopped; the pass publishes.
    Ending,
}

/// Runs a capturing tenure over the warm volume under the plan's time ceiling, on a turn clock the case passes in,
/// and reads the owner's entry at each turn's time ahead of that turn. The tenure's first pass publishes; then the
/// tenure changes nothing for longer than the number of the shipped row `checkpoint-stale`, one ceiling a turn.
/// With `starved` the tenure then FILLs [`OBJECTS`] objects, and from the turn the next pass holds its first unit
/// write it INVALIDATEs one of them a turn, [`STARVED_US`] apart. The unit cells refuse that pass on no turn: it
/// runs beside the records, and the clock alone takes the age of the checkpoint that the record still names past
/// the number before the pass publishes. The clock advances one
/// round on every other turn. The duties step at the period alone, as in [`pass_with`].
fn aged(starved: bool, quiet: bool) -> Aged {
    use crate::failover::report::alarm_tests::{catalog, fired_on_entries, row};
    let number = row(&catalog(), "checkpoint-stale")["condition"]["value"]
        .as_u64()
        .unwrap();
    staged_over(warm_volume_certified(0), |mut stage| {
        let policy = policy_every(CEILING_US * 1_000).deferring(u64::from(quiet));
        let mut duties = step_duties_on(&stage, stage.store.clone(), Some(policy), 2 * ROUND_US);
        duties.period_only = true;
        let storage = stage.storage;
        let mut filling: Filling<'_> = None;
        let (mut filled, mut removed, mut asked) = (0u8, 0u8, false);
        let (mut span, mut clock) = (Span::Opening, 0u64);
        let (mut idle, mut later) = (Vec::new(), Vec::new());
        let (mut bounded, mut busy) = (true, None);
        let ended = Cell::new(false);
        let (served, _) = stage.serve_until(
            |_, _, stop| {
                if ended.get() {
                    stop.store(true, Ordering::Release);
                }
            },
            |owner, now| {
                let resting = matches!(duties.capture.as_ref().unwrap().pass, Pass::Idle);
                clock += match span {
                    Span::Opening if resting && duties.open == Open::Opened => CEILING_US,
                    Span::Idle(_) => CEILING_US,
                    Span::Starved => STARVED_US,
                    _ => ROUND_US,
                };
                let entry = owner.report_entry(clock, &duties.observed());
                match (span, entry) {
                    (Span::Opening, _) | (_, None) => {}
                    (Span::Idle(_), Some(entry)) => {
                        bounded &= (entry.checkpoint_age_us)
                            .is_some_and(|age| age <= CEILING_US + ROUND_US);
                        idle.push(entry);
                    }
                    (_, Some(entry)) => later.push(entry),
                }
                let above = span != Span::Opening
                    && !matches!(span, Span::Idle(_))
                    && entry.is_some_and(|entry| entry.checkpoint_age_us > Some(number));
                let exit = duties.turn(owner, clock);
                let session = owner.tenure().get();
                let own = owner
                    .report_entry(clock, &duties.observed())
                    .and_then(|entry| entry.checkpoint)
                    .is_some_and(|named| named.session == session);
                let capture = duties.capture.as_mut().unwrap();
                if above && busy.is_none() {
                    busy = Some(capture.busy);
                }
                let unit = staging(&capture.pass);
                let resting = matches!(capture.pass, Pass::Idle);
                let durable = storage.with_suffix(|log| log.idle()) == Ok(true);
                if span == Span::Changing && unit == Some(Unit::Write(0)) {
                    span = Span::Starved;
                }
                match span {
                    Span::Opening if capture.published == 1 && resting && own => {
                        span = Span::Idle(number / CEILING_US + 2);
                        if quiet {
                            let mut budget = WorkBudget::new(1 << 20);
                            let invalidated = owner.invalidate(&object_key(4), 4, &mut budget);
                            invalidated.expect("the INVALIDATE removes object 4");
                        }
                    }
                    Span::Idle(0) if starved => span = Span::Changing,
                    Span::Idle(0) => ended.set(true),
                    Span::Idle(left) => span = Span::Idle(left - 1),
                    Span::Changing if filled < OBJECTS => {
                        let n = FIRST + filled;
                        let payload = content(n, n);
                        if let Some(published) = fill(owner, storage, &mut filling, (n, &payload)) {
                            published.expect("the FILL publishes");
                            filled += 1;
                        }
                    }
                    Span::Changing if !asked && durable => {
                        capture.policy.changed_bytes(u64::MAX);
                        asked = true;
                    }
                    Span::Starved if removed < OBJECTS => {
                        let mut budget = WorkBudget::new(1 << 20);
                        let key = object_key(FIRST + removed);
                        let invalidated = owner.invalidate(&key, 4, &mut budget);
                        invalidated.expect("the INVALIDATE removes its object");
                        removed += 1;
                    }
                    Span::Starved => span = Span::Ending,
                    Span::Ending if capture.published == 2 && resting => ended.set(true),
                    _ => {}
                }
                tick_fills(storage, now + ROUND_US);
                exit
            },
        );
        assert_eq!(served.exit, Exit::Stopped);
        let capture = duties.capture.as_ref().unwrap();
        assert_eq!(capture.abandoned, 0, "each pass was kept, not ended");
        let every: Vec<_> = idle.iter().chain(&later).copied().collect();
        Aged {
            fired: (
                fired_on_entries("checkpoint-stale", &idle),
                fired_on_entries("checkpoint-stale", &every),
            ),
            bounded,
            busy,
            published: published(&duties),
        }
    })
}

/// A tenure that published its checkpoint and then changes nothing has no pass to wait for: each due start finds
/// the checkpoint current and is deferred. Over more ceilings than the number of `checkpoint-stale` holds, no entry
/// of the tenure reads an age above one ceiling and one round, and the row fires on none of them. An age counted
/// from the tenure's first read of the record passes the number in that span and fires the row.
#[test]
fn an_idle_tenure_past_the_rows_number_fires_no_checkpoint_stale() {
    assert_eq!(
        aged(false, false),
        Aged {
            fired: (0, 0),
            bounded: true,
            busy: None,
            published: 1,
        }
    );
}

#[test]
fn a_tenure_one_block_above_its_checkpoint_under_a_policy_of_one_block_fires_no_checkpoint_stale() {
    assert_eq!(
        aged(false, true),
        Aged {
            fired: (0, 0),
            bounded: true,
            busy: None,
            published: 1,
        }
    );
}

/// Behind the same idle span the tenure changes, and its next pass runs beside records that arrive 200 s apart on
/// the turn clock, so the checkpoint that the record names stands longer than the row's number before that pass
/// publishes. The unit cells refuse the pass on no turn: the count reads 0 at the first entry above the number.
/// The row fires on no entry of the idle span and once behind it, and on no entry more of the tenure, whose pass
/// then publishes. So the firing of a tenure is kept for a tenure whose pass has not published inside the number:
/// an age counted from the first read fires in the idle span and never again, an entry with no age once the
/// checkpoint was found current never fires, and so does an age that every turn restarts.
#[test]
fn a_pass_starved_behind_idle_ceilings_fires_checkpoint_stale_once() {
    let aged = aged(true, false);
    assert_eq!(aged.fired, (0, 1), "{aged:?}");
    assert!(aged.bounded, "{aged:?}");
    assert_eq!(aged.busy, Some(0), "{aged:?}");
    assert_eq!(aged.published, 2, "{aged:?}");
}

/// The case reads each pass's first and last turn off the pass itself: the turn it leaves [`Pass::Idle`] and the turn
/// it returns there.
#[test]
fn the_tenure_counts_each_pass_it_begins_and_ends_and_times_the_last_one_by_the_turn_clock() {
    let policy = super::policy_paced(NEVER, (1 << 12, 1 << 12), 1 << 12, 9 * ROUND_US * 1_000);
    staged_over(warm_volume_certified(0), |mut stage| {
        let mut duties = step_duties_on(&stage, stage.store.clone(), Some(policy), 2 * ROUND_US);
        duties.period_only = true;
        let storage = stage.storage;
        let (mut from, mut spans) = (None, Vec::new());
        let ended = Cell::new(false);
        let (served, _) = stage.serve_until(
            |_, _, stop| {
                if ended.get() {
                    stop.store(true, Ordering::Release);
                }
            },
            |owner, now| {
                let counted = duties.passes();
                assert_eq!(
                    (counted.begun, counted.ended),
                    (begun(from, &spans), spans.len() as u64)
                );
                assert_eq!(counted.last_us, spans.last().copied().unwrap_or(0));
                let exit = duties.turn(owner, now);
                let capture = duties.capture.as_mut().unwrap();
                match (matches!(capture.pass, Pass::Idle), from) {
                    (false, None) => from = Some(now),
                    (true, Some(began)) => {
                        spans.push(now - began);
                        from = None;
                    }
                    _ => {}
                }
                if duties.open == Open::Opened && from.is_none() && spans.len() < 2 {
                    let appended = storage.probe_append(now * 1_000);
                    assert!(matches!(appended, Some(Ok(_))), "{appended:?}");
                    let capture = duties.capture.as_mut().unwrap();
                    capture.policy.changed_bytes(u64::MAX);
                }
                ended.set(spans.len() == 2);
                tick_fills(storage, now + ROUND_US);
                exit
            },
        );
        assert_eq!((served.exit, published(&duties)), (Exit::Stopped, 2));
        assert!(spans.iter().all(|&span| span >= 9 * ROUND_US), "{spans:?}");
    });
}

fn begun(from: Option<u64>, spans: &[u64]) -> u64 {
    spans.len() as u64 + u64::from(from.is_some())
}

/// The turns of a span of [`undecided`] that stand one round apart, behind its turns one ceiling apart. Together
/// they stand inside one view period of the span's last turn a ceiling apart.
const NEAR: u64 = 4;
const _: () = assert!(NEAR * ROUND_US < crate::host::duties::tests::TEST_VIEW_US);
/// The object a client of [`Keeping::Running`] uploads, above the warm volume's own and the tenure's.
const UPLOADED: u8 = 200;

/// What keeps the duty of a tenure of [`undecided`] from a start and from a deferral.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Keeping {
    /// The store fails each read of the shard record, so no view reads the tenure's record.
    Outage,
    /// The same outage over a tenure that owes a publication from the span's first turn: the case raises the
    /// capture's flag ahead of that turn (`Duties::owe_publication`), as the start's reading of the log ahead
    /// raises it, once the last view failed to read the record, so no pass starts for it.
    Owing,
    /// The same outage, in which a restart that the tenure accepted waits for a view of the record.
    Accepted,
    /// A requested restart that runs and holds its first stage while a published fill's first PUT RESULT waits
    /// behind blocked sends.
    Running,
    /// A roll that is due at the tenure's bound and starts anew on each turn, because the composition of its next
    /// start is refused. `start` ends such a turn at its reading of the log ahead (`publish_ahead`), ahead of its
    /// test for a planned exit, while the log stands within the exit reach of the tenure's cut.
    Bound,
}

/// What a span without a decision left of a tenure, read on the entries its owner built and on its duty.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Undecided {
    /// How often the shipped row `checkpoint-stale` fired over the entries from the span's first turn to the
    /// tenure's last.
    fired: usize,
    /// How often the shipped row `publication-stuck` fired over the same entries.
    stuck: usize,
    /// Whether each of those entries read an age at or under the row's number.
    under: bool,
    /// Whether each turn of the span began in the state its [`Keeping`] names, ended with the pass idle, and left
    /// the capture's `start_at` and `looked` and the policy's due reading as they stood ahead of it.
    kept: bool,
    /// The readings of the log that the duty made for the age over the span's turns one ceiling apart, and over
    /// its turns one round apart.
    looks: (u64, u64),
    /// Under [`Keeping::Outage`] with nothing changed: whether the turn that adopted the first view of the record
    /// behind the outage found the policy due and left it not due, which is that turn's deferral.
    deferred: Option<bool>,
}

/// Where a tenure of [`undecided`] stands.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Phase {
    /// The tenure opens and its first pass publishes the checkpoint that its record, and then its entry, names.
    Opening,
    /// The case set the span's cause, and the duty has not yet begun a turn in the state it brings.
    Entering,
    /// This many turns of the span are left: the last [`NEAR`] one round apart, the others one ceiling apart. A
    /// span of [`Keeping::Bound`] holds no turn a round apart: a refused roll starts anew one view period on.
    Held(u64),
    /// The outage ended, and no view has read the tenure's record yet.
    Leaving,
}

/// What a span of [`sampled`] left, without the readings of its turns.
fn undecided(keeping: Keeping, changed: bool) -> Undecided {
    sampled(keeping, changed).0
}

/// One turn of a span of [`sampled`], from the span's first turn to the tenure's last: the turn's time on the
/// case's clock, and the owner's entry read at that time ahead of the turn, `None` where the owner built none.
type Sample = (u64, Option<crate::failover::report::VolumeEntry>);

/// What the fixture itself held of a span of [`sampled`], read from its store, its duties and its clock.
#[derive(Debug, Clone, Copy, Default)]
struct Ground {
    /// The shard record of the fixture's store, read on the turn behind which the span's cause sets in: it names
    /// the checkpoint that the tenure's first pass published, and holds the tenure's generation and attempts.
    record: Option<crate::failover::records::ShardRecord>,
    /// The time on the case's clock of the observation that the owner counts the checkpoint's age from, ahead of
    /// the span: the turn whose entry first named a checkpoint of the tenure's own, or a later turn that deferred a
    /// start, which found that checkpoint current.
    named_at: Option<u64>,
    /// What the duties held at the span's first turn, ahead of the debt that [`Keeping::Owing`] raises: whether
    /// the capture's flag for a due publication stood, and the publication bit of the signal that the last suffix
    /// step stored, `None` where it stored none.
    ahead: Option<(bool, Option<bool>)>,
    /// The time on the case's clock of the turn on which [`Keeping::Owing`] raised the debt, behind that turn's
    /// reading.
    owed_at: Option<u64>,
}

/// Runs a capturing tenure over the warm volume under the plan's time ceiling, as [`aged`] does, on a store whose
/// reads of the shard record the case can fail. The tenure's first pass publishes. Then `keeping` holds the duty
/// from a start and from a deferral for longer than the number of the shipped row `checkpoint-stale`: over the
/// turns of [`aged`]'s idle span, one ceiling apart, and over [`NEAR`] turns more, one round apart. With `changed`
/// the tenure INVALIDATEs one object as the span's cause sets in, under a policy that defers over no block, so
/// its changes passed the policy's blocks. Behind an outage with nothing changed the reads recover and the tenure
/// runs on, one round a turn, through the turn that adopts the first view of its record. Under [`Keeping::Owing`]
/// the case raises the capture's flag for a due publication ahead of the span's first turn, behind its read of
/// that turn's entry. The case reads the
/// owner's entry at each turn's time ahead of that turn, as [`aged`] does. The duties run their deployed schedule:
/// their steps by need and the start's reading of the log ahead are live. It returns what the span left with each
/// turn's reading: the rows judge the entries of those readings in order, and a turn with no entry gives them
/// nothing. Beside them it returns what the fixture's store, duties and clock held ([`Ground`]), of which the
/// turn of the named observation is found through the owner's entry.
fn sampled(keeping: Keeping, changed: bool) -> (Undecided, Vec<Sample>, Ground) {
    use crate::failover::planned::{Deadline, Kind};
    use crate::failover::report::alarm_tests::{catalog, fired_on_entries, row};
    use crate::host::duties::roll_tests::mismatched;
    use crate::host::duties::transfer_tests::{deliver, key, sealed};
    use crate::net::SessionState;
    use crate::net::link::Faults;
    use crate::storage::CacheVersion;

    let number = row(&catalog(), "checkpoint-stale")["condition"]["value"]
        .as_u64()
        .unwrap();
    let (upload, prepared) = (Cell::new(None), Cell::new(false));
    staged_over(warm_volume_certified(0), |mut stage| {
        let store = Unanswered::over(&stage.store, Arm::Hold);
        let blind = Rc::clone(&store.blind);
        // An upload's fill can land behind the first pass's cut, one block above the checkpoint.
        let defer = u64::from(keeping == Keeping::Running);
        let policy = policy_every(CEILING_US * 1_000).deferring(defer);
        let cap = Deadline::new(1 << 50).unwrap();
        let duties = step_duties_on(&stage, store, Some(policy), 2 * ROUND_US);
        let mut duties = match keeping {
            Keeping::Outage | Keeping::Owing => duties,
            Keeping::Accepted | Keeping::Running => duties.requesting(key(), cap),
            Keeping::Bound => duties.rolling(cap, 0).composing(mismatched()),
        };
        duties.margin_only = false;
        let storage = stage.storage;
        let (mut phase, mut clock) = (Phase::Opening, 0u64);
        let near = NEAR * u64::from(keeping != Keeping::Bound);
        let mut samples: Vec<Sample> = Vec::new();
        let (held_store, mut ground) = (stage.store.clone(), Ground::default());
        let (mut kept, mut looks, mut deferred) = (true, (0u64, 0u64), None);
        let ended = Cell::new(false);
        let (served, _) = stage.serve_until(
            |rounds, turn, stop| {
                if ended.get() {
                    stop.store(true, Ordering::Release);
                }
                if keeping != Keeping::Running {
                    return;
                }
                // The client uploads an empty object, and sends toward it block once it holds the owner's READY, so
                // the first PUT RESULT of the published fill waits in the owner's reply ring.
                let mut client = rounds.client.borrow_mut();
                if upload.get().is_none() && client.state() == SessionState::Active {
                    let key = crate::storage::warm_sim::object_key(UPLOADED);
                    let put = client.put(key, CacheVersion(0), turn * ROUND_US, 30_000_000);
                    upload.set(put.ok());
                }
                if let Some(id) = upload.get()
                    && !prepared.get()
                    && client.prepare(id, 0, 0, 60_000).is_ok()
                {
                    prepared.set(true);
                    rounds.fault_toward_client(Faults {
                        would_block: 100,
                        ..Faults::default()
                    });
                }
            },
            |owner, now| {
                let state = |clock: u64| match keeping {
                    Keeping::Outage | Keeping::Owing => !duties.viewed_tenure,
                    Keeping::Accepted => duties.restart_accepted(),
                    Keeping::Running => duties.roll_active(),
                    Keeping::Bound => duties.roll_starting(owner, clock),
                };
                let entered = phase == Phase::Entering && state(clock);
                if entered {
                    phase = Phase::Held(number / CEILING_US + 2 + near);
                }
                let capture = duties.capture.as_ref().unwrap();
                let resting = matches!(capture.pass, Pass::Idle);
                clock += match phase {
                    Phase::Opening if resting && duties.open == Open::Opened => CEILING_US,
                    Phase::Held(left) if left > near => CEILING_US,
                    _ => ROUND_US,
                };
                let entry = owner.report_entry(clock, &duties.observed());
                if matches!(phase, Phase::Held(_) | Phase::Leaving) {
                    samples.push((clock, entry));
                }
                if entered {
                    let stored = duties.due.map(|due| due.publication);
                    ground.ahead = Some((capture.publish_due, stored));
                }
                let in_state = state(clock);
                let due = duties.capture_due(clock);
                let before = (capture.start_at, capture.looked, due);
                let looked = capture.looks;
                if entered && keeping == Keeping::Owing {
                    duties.owe_publication();
                    ground.owed_at = Some(clock);
                }
                let exit = duties.turn(owner, clock);
                let session = owner.tenure().get();
                let own = owner
                    .report_entry(clock, &duties.observed())
                    .and_then(|entry| entry.checkpoint)
                    .is_some_and(|named| named.session == session);
                let behind = duties.capture_due(clock);
                let capture = duties.capture.as_ref().unwrap();
                let resting = matches!(capture.pass, Pass::Idle);
                let read = capture.looks - looked;
                let queued = keeping != Keeping::Running || owner.put_results_queued();
                // Ahead of the span the owner counts the age from the view that first named the tenure's own
                // checkpoint, and again from each turn that deferred a start over it.
                let deferral = due == Some(true) && behind == Some(false);
                if matches!(phase, Phase::Opening | Phase::Entering)
                    && own
                    && (ground.named_at.is_none() || deferral)
                {
                    ground.named_at = Some(clock);
                }
                match phase {
                    Phase::Opening if capture.published == 1 && resting && own && queued => {
                        ground.record = Some(super::shard_record(&held_store));
                        match keeping {
                            Keeping::Outage | Keeping::Accepted | Keeping::Owing => blind.set(true),
                            Keeping::Running => {}
                            Keeping::Bound => duties.roll_due = true,
                        }
                        if matches!(keeping, Keeping::Accepted | Keeping::Running) {
                            let held = duties
                                .read
                                .as_ref()
                                .expect("an opened tenure holds its read");
                            let request = sealed(held.value(), Kind::Restart, 1);
                            deliver(&mut duties, &request);
                        }
                        if changed {
                            let mut budget = WorkBudget::new(1 << 20);
                            let invalidated = owner.invalidate(&object_key(4), 4, &mut budget);
                            invalidated.expect("the INVALIDATE removes object 4");
                        }
                        phase = Phase::Entering;
                    }
                    Phase::Held(left) => {
                        kept &= in_state
                            && resting
                            && before == (capture.start_at, capture.looked, behind);
                        match left > near {
                            true => looks.0 += read,
                            false => looks.1 += read,
                        }
                        let recovers = keeping == Keeping::Outage && !changed;
                        phase = match left {
                            1 => Phase::Leaving,
                            left => Phase::Held(left - 1),
                        };
                        if phase == Phase::Leaving {
                            blind.set(false);
                            ended.set(!recovers);
                        }
                    }
                    Phase::Leaving if duties.viewed_tenure && !ended.get() => {
                        deferred = deferred.or(Some(due == Some(true) && behind == Some(false)));
                        ended.set(true);
                    }
                    _ => {}
                }
                tick_fills(storage, now + ROUND_US);
                exit
            },
        );
        assert_eq!(served.exit, Exit::Stopped);
        let capture = duties.capture.as_ref().unwrap();
        assert_eq!(
            (capture.abandoned, capture.published),
            (0, 1),
            "the tenure's one pass published"
        );
        let entries: Vec<_> = samples.iter().filter_map(|&(_, entry)| entry).collect();
        let left = Undecided {
            fired: fired_on_entries("checkpoint-stale", &entries),
            stuck: fired_on_entries("publication-stuck", &entries),
            under: (entries.iter())
                .all(|entry| entry.checkpoint_age_us.is_some_and(|age| age <= number)),
            kept,
            looks,
            deferred,
        };
        (left, samples, ground)
    })
}

/// The turns of a span of [`undecided`] that stand one ceiling apart: the turns of [`aged`]'s idle span.
fn apart() -> u64 {
    use crate::failover::report::alarm_tests::{catalog, row};
    let number = row(&catalog(), "checkpoint-stale")["condition"]["value"]
        .as_u64()
        .unwrap();
    number / CEILING_US + 2
}

/// An unchanged tenure whose views fail to read its shard record for longer than the row's number keeps its age at
/// or under the number, and the row fires on none of its entries: each turn of the outage that the policy's
/// triggers alone make due finds the checkpoint current and restarts the owner's age, though the duty reaches no
/// deferral there. The duty reads the log for it once on each turn a ceiling apart and on none of the turns a
/// round apart, which stand inside one view period of its last reading. Each of those turns ends idle and leaves
/// the capture's `start_at` and `looked` and the policy as they stood, and the turn that adopts the first view of
/// the record behind the outage reaches its deferral, since the policy stayed due through the outage. A duty that
/// restarts the age at a deferral alone lets it count through the outage and fires the row. One that reads the log
/// on every such turn, or again one microsecond on, reads it on the turns a round apart. One that restarts the
/// ceiling with the age finds the policy not due on the turn of that first view.
#[test]
fn an_unchanged_tenure_whose_views_fail_past_the_rows_number_fires_no_checkpoint_stale() {
    assert_eq!(
        undecided(Keeping::Outage, false),
        Undecided {
            fired: 0,
            stuck: 0,
            under: true,
            kept: true,
            looks: (apart(), 0),
            deferred: Some(true),
        }
    );
}

/// The same where a requested restart holds every elective start for longer than the row's number: while the
/// tenure accepted it and it waits for a view through an outage, and while it runs and holds its first stage
/// beside a first PUT RESULT that waits. In each the age stays at or under the number, the row fires nothing, the
/// duty reads the log once on each turn a ceiling apart and on no turn a round apart, and each turn ends idle with
/// the capture's `start_at` and `looked` and the policy as they stood. A duty that returns idle ahead of the
/// reading where a restart is accepted or a planned exit runs lets the age count on there and fires the row in
/// that arm.
#[test]
fn an_unchanged_tenure_held_by_a_requested_restart_past_the_rows_number_fires_no_checkpoint_stale()
{
    let held = Undecided {
        fired: 0,
        stuck: 0,
        under: true,
        kept: true,
        looks: (apart(), 0),
        deferred: None,
    };
    let arms = [Keeping::Accepted, Keeping::Running];
    assert_eq!(
        arms.map(|keeping| (keeping, undecided(keeping, false))),
        arms.map(|keeping| (keeping, held))
    );
}

/// A roll that is due at the tenure's bound and cannot start gets no such restart: `start` ends each of its turns
/// at the reading of the log ahead, since the log stands within the exit reach of the tenure's cut, and reaches
/// neither its test for a planned exit nor the reading for the age. Each turn ends idle with the capture's
/// `start_at` and `looked` and the policy as they stood, the duty reads the log for the age on none of them, the
/// age counts on, and the row fires once. A duty that restarts the age on such a turn fires nothing here.
#[test]
fn an_unchanged_tenure_whose_due_roll_cannot_start_past_the_rows_number_fires_checkpoint_stale_once()
 {
    assert_eq!(
        undecided(Keeping::Bound, false),
        Undecided {
            fired: 1,
            stuck: 0,
            under: false,
            kept: true,
            looks: (0, 0),
            deferred: None,
        }
    );
}

/// A tenure that owes a publication over a current checkpoint while its views fail gets neither a deferral nor the
/// reading for the age: `start` makes both for a tenure that owes none, and a duty whose last view did not read
/// the record starts no pass for the publication it owes. Nothing changed behind the tenure's checkpoint, which
/// the turns of [`Keeping::Outage`] find current over the same span. Each turn ends idle with the capture's
/// `start_at` and `looked` and the policy as they stood, the duty reads the log for the age on none of them, the
/// age counts on, and `checkpoint-stale` fires once, on the first entry above the number. Each entry behind the
/// span's first reads the publication owed, so `publication-stuck` fires once as well, on the sixth of them. An
/// arm that restarts the age while a publication is owed reads the log once on each turn a ceiling apart, keeps
/// the age under the number and fires no `checkpoint-stale`.
///
/// The span's first entry is the baseline: the case reads it ahead of the debt, and it reads no publication owed.
/// Each turn behind it gives one entry, which reads the publication owed over the checkpoint that the baseline
/// names, at an age that grew by the turn time that passed since the entry before it. `publication-stuck` fires
/// nothing over the baseline and the owed entries short of its window and fires on the next one, and
/// `checkpoint-stale` fires nothing up to the last entry at or under the number and fires on the first above it.
/// A producer that reads the publication owed on six turns in the middle of the span alone, and not owed or not
/// known on every other turn, gives the same two counts and fails here at the first entry behind the baseline.
///
/// The case holds each entry to what the fixture holds, and keeps two comparisons between entries: each entry
/// names the baseline's checkpoint, and each age grew by the turn time that passed since the entry before it.
/// The checkpoint of each entry is
/// the one that the fixture's store named once the first pass had published, by its slot, session, capture number
/// and units, and the tenure of each entry is that record's generation and activated epoch; an entry that carries
/// another slot or capture number of the right session fails there. The baseline reads what the duties held ahead
/// of the debt: the capture's flag clear, and the bit that the last suffix step stored, or none. Each age is the
/// entry's turn time less the time, on the case's clock, of the observation the owner counts from, so an age that
/// stands a constant too high fails at the baseline.
/// The owed entries are those read behind the turn on which the case raised the
/// debt.
#[test]
fn a_tenure_that_owes_a_publication_while_its_views_fail_fires_checkpoint_stale_and_publication_stuck_once_each()
 {
    use crate::failover::report::alarm_tests::{catalog, fired_on_entries, row};

    let (left, samples, ground) = sampled(Keeping::Owing, false);
    assert_eq!(
        left,
        Undecided {
            fired: 1,
            stuck: 1,
            under: false,
            kept: true,
            looks: (0, 0),
            deferred: None,
        }
    );
    let entries: Vec<_> = samples
        .iter()
        .map(|&(at, entry)| (at, entry.expect("each turn of the span gives an entry")))
        .collect();
    assert!(
        entries.len() as u64 >= apart() + NEAR,
        "{} entries over the span's turns a ceiling apart and a round apart",
        entries.len()
    );
    let (_, baseline) = entries[0];
    assert_ne!(
        baseline.publication_due,
        Some(true),
        "the baseline, read ahead of the debt"
    );
    assert!(
        baseline.checkpoint.is_some(),
        "the baseline names the checkpoint that the tenure's first pass published"
    );
    let (flag, stored) = ground
        .ahead
        .expect("the span's first turn read the duties ahead of the debt");
    assert!(
        !flag && stored != Some(true),
        "the premise: ahead of the debt the capture's flag is clear and the last suffix step stored no owed \
         publication: {stored:?}"
    );
    assert_eq!(
        baseline.publication_due, stored,
        "the baseline reads what the last suffix step stored, known or not known"
    );
    let record = ground
        .record
        .expect("the fixture's store was read behind the first pass's Publish");
    let named = record
        .checkpoint
        .expect("the store's record names the checkpoint that the first pass published");
    let tenure = (record.generation.get(), record.attempts.saturating_mul(2));
    let named_at = ground
        .named_at
        .expect("a view named the tenure's own checkpoint ahead of the span");
    for &(at, entry) in &entries {
        assert_eq!(
            entry.checkpoint,
            Some(named),
            "the entry at {at} names the checkpoint of the fixture's store, whole"
        );
        assert_eq!(
            (entry.tenure).map(|(generation, epoch)| (generation.get(), epoch.get())),
            Some(tenure),
            "the entry at {at} carries the generation and the activated epoch of the store's record"
        );
        assert_eq!(
            entry.checkpoint_age_us,
            Some(at - named_at),
            "the age at {at} counts from the observation at {named_at} on the case's clock"
        );
    }
    for pair in entries.windows(2) {
        let [(earlier_at, earlier), (at, entry)] = [pair[0], pair[1]];
        assert_eq!(
            entry.publication_due,
            Some(true),
            "the entry at {at} reads the publication owed"
        );
        assert_eq!(
            entry.checkpoint, baseline.checkpoint,
            "the entry at {at} names the baseline's checkpoint"
        );
        let grew = (entry.checkpoint_age_us.zip(earlier.checkpoint_age_us))
            .and_then(|(age, before)| age.checked_sub(before));
        assert_eq!(
            grew,
            Some(at - earlier_at),
            "the age at {at} grew by the turn time that passed since {earlier_at}"
        );
    }
    let judged: Vec<_> = entries.iter().map(|&(_, entry)| entry).collect();
    let window = row(&catalog(), "publication-stuck")["window"]["reports"]
        .as_u64()
        .unwrap() as usize;
    let owed_at = ground
        .owed_at
        .expect("the case raised the debt on the span's first turn");
    assert_eq!(
        (entries.iter()).position(|&(at, _)| at > owed_at),
        Some(1),
        "the baseline is the one entry read at or ahead of the debt's turn, at {owed_at}"
    );
    assert_eq!(
        (entries.iter())
            .filter(|&&(at, _)| at > owed_at)
            .nth(window - 1)
            .map(|&(at, _)| at),
        Some(entries[window].0),
        "the entry that closes the window, counted from the debt's turn"
    );
    assert_eq!(
        (
            fired_on_entries("publication-stuck", &judged[..window]),
            fired_on_entries("publication-stuck", &judged[..=window]),
        ),
        (0, 1),
        "the baseline and {} owed entries fire nothing, and the owed entry behind them fires the row",
        window - 1
    );
    let number = row(&catalog(), "checkpoint-stale")["condition"]["value"]
        .as_u64()
        .unwrap();
    let above = (judged.iter())
        .position(|entry| entry.checkpoint_age_us.is_some_and(|age| age > number))
        .expect("an entry of the span reads an age above the number");
    assert_ne!(above, 0, "the baseline's age stands at or under the number");
    assert_eq!(
        (entries.iter()).position(|&(at, _)| at - named_at > number),
        Some(above),
        "the first entry above the number, by the turn times and the observation's time"
    );
    assert_eq!(
        (
            fired_on_entries("checkpoint-stale", &judged[..above]),
            fired_on_entries("checkpoint-stale", &judged[..=above]),
        ),
        (0, 1),
        "the entries at or under the number fire nothing, and the first above it fires the row"
    );
}

/// A tenure whose changes passed the policy's blocks while its views fail has a pass to make that cannot start:
/// no turn of the outage finds its checkpoint current, its age counts on, and the row fires once, on the first
/// entry above the number. An arm that restarts the age wherever a view fails keeps that age under the number and
/// fires nothing. The case raises no publication for this tenure: each measured turn of the span gives an entry,
/// as in the owing case, none of them reads a publication owed, and `publication-stuck` fires nothing over them.
/// A span that gave entries on fewer turns than that row's window, or one owner entry above the number alone,
/// fails here and showed nothing of that row.
#[test]
fn a_changed_tenure_whose_views_fail_past_the_rows_number_fires_checkpoint_stale_once() {
    use crate::failover::report::alarm_tests::{catalog, row};

    let (changed, samples, _) = sampled(Keeping::Outage, true);
    assert_eq!(
        (changed.fired, changed.stuck, changed.under, changed.kept),
        (1, 0, false, true),
        "{changed:?}"
    );
    let window = row(&catalog(), "publication-stuck")["window"]["reports"]
        .as_u64()
        .unwrap() as usize;
    assert!(
        samples.len() > window,
        "{} measured turns, more than the {window} reports of the row's window",
        samples.len()
    );
    for &(at, entry) in &samples {
        let entry = entry.expect("each measured turn of the span gives an entry");
        assert_ne!(
            entry.publication_due,
            Some(true),
            "the entry at {at} reads no publication owed"
        );
    }
}
