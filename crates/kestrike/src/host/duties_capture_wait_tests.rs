//! A capture pass whose unit command the journal cell refuses `Busy` counts each such turn.

use std::cell::Cell;
use std::sync::atomic::Ordering;

use super::{
    Open, Pass, Unit, content, object_key, policy_every, published, staged_over,
    warm_volume_certified,
};
use crate::host::Exit;
use crate::host::duties::step_tests::{NEVER, fill, step_duties_on, tick_fills};
use crate::host::duties::tests::Filling;
use crate::host::serve::loop_tests::ROUND_US;
use crate::storage::WorkBudget;

/// The objects each tenure FILLs and then INVALIDATEs, one a turn. Their records fit the warm volume's suffix, which
/// holds 21 blocks ahead of its first Publish.
const OBJECTS: u8 = 6;
/// The first object's number, above the warm volume's own.
const FIRST: u8 = 11;
/// The turns of the pass's first unit write over which [`Keeps::Mutex`] holds the capture mutex.
const HELD: u64 = 3;

/// What keeps the unit command of a tenure's pass.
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
}

/// What a tenure's pass left of its wait for the journal cell.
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
/// that kept a command to stage.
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
                    Keeps::Nothing | Keeps::Mutex => filled == OBJECTS,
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
        Waits {
            busy: capture.busy,
            kept,
            behind,
            published: published(&duties),
        }
    })
}

/// Records that arrive in every block window keep a sealed block of the suffix ahead of the pass's unit command,
/// which the journal cell then refuses `Busy`. The same records from the turn that write is outstanding keep its
/// read-back. Either pass publishes once the records stop. The same records ahead of the pass leave it the cell at
/// once: it publishes with the count at zero. A write the pass keeps because the capture mutex is held, with the
/// cell free, counts none.
#[test]
fn a_pass_behind_the_suffix_s_blocks_counts_its_waiting_turns_and_one_that_gets_its_turn_counts_none()
 {
    let write = pass_with(Keeps::Write);
    assert!(
        (1..=2).contains(&write.kept.0)
            && write.kept.1 <= 2
            && write.busy == write.kept.0 + write.kept.1,
        "the cell is refused behind one block and then left for the command: {write:?}"
    );
    assert!(write.behind && write.published == 1, "{write:?}");
    let read_back = pass_with(Keeps::ReadBack);
    assert!(
        read_back.kept.1 >= 1 && read_back.busy == read_back.kept.0 + read_back.kept.1,
        "the count reads the turns the read-back was kept: {read_back:?}"
    );
    assert!(
        read_back.behind && read_back.published == 1,
        "{read_back:?}"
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
}

/// The time ceiling of the capture policy an owner's plan builds, on the turn clock.
const CEILING_US: u64 = 60_000_000;
/// What the turn clock advances on each turn of the span in which records arrive and keep the pass's first unit
/// write.
const STARVED_US: u64 = 200_000_000;

/// What the checkpoint's age left of a tenure, read on the entries its owner built.
#[derive(Debug, PartialEq, Eq)]
struct Aged {
    /// How often the shipped row `checkpoint-stale` fired over the entries of the idle span, and over every entry
    /// from that span's start to the tenure's end.
    fired: (usize, usize),
    /// Whether every entry of the idle span read an age of at most one ceiling and one round.
    bounded: bool,
    /// The duty's count of refused turns at the end of the first turn, behind the idle span, whose entry read an
    /// age above the row's number.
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
    /// The tenure INVALIDATEs one object a turn, from the turn the pass holds its first unit write to stage.
    Starved,
    /// The records stopped; the pass publishes.
    Ending,
}

/// Runs a capturing tenure over the warm volume under the plan's time ceiling, on a turn clock the case passes in,
/// and reads the owner's entry at each turn's time ahead of that turn. The tenure's first pass publishes; then the
/// tenure changes nothing for longer than the number of the shipped row `checkpoint-stale`, one ceiling a turn.
/// With `starved` the tenure then FILLs [`OBJECTS`] objects, and from the turn the next pass holds its first unit
/// write it INVALIDATEs one of them a turn, [`STARVED_US`] apart, so the pass waits for the journal cell behind
/// the suffix's blocks for longer than the number; the pass publishes once the records stop. The clock advances one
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

/// Behind the same idle span the tenure changes, and its next pass waits for the journal cell behind the suffix's
/// blocks for longer than the row's number. The row fires on no entry of the idle span and once behind it, on an
/// entry of a turn by which the cell had refused the pass, and on no entry more of the tenure, whose pass then
/// publishes. So the firing of a tenure is kept for the pass that waits: an age counted from the first read fires in
/// the idle span and never again, an entry with no age once the checkpoint was found current never fires, and so
/// does an age that every turn restarts.
#[test]
fn a_pass_starved_behind_idle_ceilings_fires_checkpoint_stale_once() {
    let aged = aged(true, false);
    assert_eq!(aged.fired, (0, 1), "{aged:?}");
    assert!(aged.bounded, "{aged:?}");
    assert!(aged.busy.is_some_and(|busy| busy > 0), "{aged:?}");
    assert_eq!(aged.published, 2, "{aged:?}");
}

/// The interval of [`paced_storage`]'s recovery I/O share, in microseconds.
const SHARE_US: u64 = 100_000;

/// The warm volume's storage under a recovery I/O share that holds every charge and drains over [`SHARE_US`].
fn paced_storage() -> crate::storage::Storage<crate::storage::test_platform::TestPlatform> {
    let io = crate::storage::HostShare {
        bytes: 1 << 30,
        interval: SHARE_US,
        owners: 1,
    };
    crate::storage::warm_sim::storage_shared(1, io)
}

/// What a tenure's second pass left of its unit writes.
#[derive(Debug)]
struct Apart {
    /// The units of the pass's stage.
    units: u64,
    /// Whether the policy was boosted on a turn of the pass's unit writes.
    pressed: bool,
    /// The turn times at which the pass's first and second unit writes were staged.
    staged_at: (Option<u64>, Option<u64>),
    published: u64,
}

/// Runs a capturing tenure over the warm volume under [`paced_storage`]. Its first pass publishes the checkpoint
/// its record then names. One record more enters the log, and the tenure's second pass starts on the byte trigger
/// once that record is durable, over a log whose head stands. With `waited_on` the tenure's roll is due from the
/// second pass's start. `lets` is what the pass reads as the blocks a pass lets in and the margin. The duties step
/// at the period alone, as in [`pass_with`], so no projection replaces `lets`.
fn second_pass(waited_on: bool, lets: u64) -> Apart {
    use crate::host::recover_tests::own_holds;
    use crate::host::serve::loop_tests::staged_over_on;
    staged_over_on(
        warm_volume_certified(0),
        own_holds(),
        paced_storage,
        |mut stage| {
            let policy = Some(policy_every(NEVER));
            let mut duties = step_duties_on(&stage, stage.store.clone(), policy, 2 * ROUND_US);
            duties.period_only = true;
            let storage = stage.storage;
            let (mut records, mut asked) = (0_u64, 0_u64);
            let mut read = Apart {
                units: 0,
                pressed: false,
                staged_at: (None, None),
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
                    let exit = duties.turn(owner, now);
                    let opened = duties.open == Open::Opened;
                    let named = duties.own_cut(owner).is_some();
                    let idle = storage.with_suffix(|log| log.idle()) == Ok(true);
                    let capture = duties.capture.as_mut().unwrap();
                    let passes = capture.published + capture.abandoned;
                    let resting = matches!(capture.pass, Pass::Idle);
                    if let Pass::Writing { staged, unit, .. } = &capture.pass
                        && passes == 1
                    {
                        read.units = staged.units().len() as u64;
                        read.pressed |= capture.policy.unit_price().is_some();
                        match unit {
                            Unit::Written(0) => read.staged_at.0 = read.staged_at.0.or(Some(now)),
                            Unit::Written(1) => read.staged_at.1 = read.staged_at.1.or(Some(now)),
                            _ => {}
                        }
                    }
                    if opened && records < QUIET {
                        let appended = storage.probe_append(now * 1_000);
                        assert!(matches!(appended, Some(Ok(_))), "{appended:?}");
                        records += 1;
                    } else if opened && resting && idle && asked == passes && passes < 2 {
                        if passes == 1 && records == QUIET {
                            if !named {
                                return exit;
                            }
                            let appended = storage.probe_append(now * 1_000);
                            assert!(matches!(appended, Some(Ok(_))), "{appended:?}");
                            records += 1;
                            return exit;
                        }
                        capture.policy.changed_bytes(u64::MAX);
                        asked += 1;
                        if passes == 1 {
                            capture.lets = lets;
                        }
                        if passes == 1 && waited_on {
                            duties.roll_due = true;
                        }
                    } else if passes == 2 && resting {
                        ended.set(true);
                    }
                    tick_fills(storage, now + ROUND_US);
                    exit
                },
            );
            assert_eq!(served.exit, Exit::Stopped);
            let capture = duties.capture.as_ref().unwrap();
            assert_eq!(capture.abandoned, 0, "each pass was kept");
            read.published = published(&duties);
            read
        },
    )
}

/// A tenure's second pass over a log whose head stands spreads its unit commands over five intervals of its share:
/// two units make four unit commands, the first write and its read-back are half of them, and the second write
/// is staged half of 500,000 us behind the first. With the tenure's roll due the same pass stages its second
/// write as soon as the first unit read back equal.
#[test]
fn a_second_pass_over_a_standing_head_spreads_its_unit_writes_and_a_due_roll_gets_them_at_once() {
    let spread = second_pass(false, 0);
    let (Some(first), Some(second)) = spread.staged_at else {
        panic!("the second pass staged two unit writes: {spread:?}");
    };
    assert_eq!(
        (spread.units, spread.published, spread.pressed),
        (2, 2, false),
        "{spread:?}"
    );
    let apart = 5 * SHARE_US / spread.units;
    assert!(
        (apart - 20 * ROUND_US..=apart + 20 * ROUND_US).contains(&(second - first)),
        "the second write follows the first by half of five intervals: {spread:?}"
    );
    let waited_on = second_pass(true, 0);
    let (Some(first), Some(second)) = waited_on.staged_at else {
        panic!("the second pass staged two unit writes: {waited_on:?}");
    };
    assert_eq!(
        (waited_on.units, waited_on.published, waited_on.pressed),
        (2, 2, false),
        "{waited_on:?}"
    );
    assert!(
        second - first <= 20 * ROUND_US,
        "a pass that a due roll waits on runs at the policy's interval: {waited_on:?}"
    );
}

/// A pass whose blocks left are within what a pass lets in was pressed at its first unit write before the spread.
/// A second pass that a due roll waits on is pressed so still. The same pass with nobody waiting stays at the
/// policy's price over its standing head and spreads its two unit writes half of five intervals apart.
#[test]
fn a_pass_a_due_roll_waits_on_is_pressed_within_what_a_pass_lets_in_and_another_is_spread() {
    let waited_on = second_pass(true, u64::MAX);
    assert_eq!(
        (waited_on.units, waited_on.published, waited_on.pressed),
        (2, 2, true),
        "{waited_on:?}"
    );
    let spread = second_pass(false, u64::MAX);
    let (Some(first), Some(second)) = spread.staged_at else {
        panic!("the second pass staged two unit writes: {spread:?}");
    };
    assert_eq!(
        (spread.units, spread.published, spread.pressed),
        (2, 2, false),
        "{spread:?}"
    );
    let apart = 5 * SHARE_US / spread.units;
    assert!(
        (apart - 20 * ROUND_US..=apart + 20 * ROUND_US).contains(&(second - first)),
        "{spread:?}"
    );
}
