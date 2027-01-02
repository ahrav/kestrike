//! Histories of a deposed owner that writes on the volume while no host holds its reservation.
//!
//! C takes the volume over, opens its suffix and serves. The reconciler designates the fresh host D, D's takeover
//! preempts C, and D serves inside C's tenure: it reads every object, opens its suffix or lets its serving duties
//! publish a checkpoint, publishes the row's fills and acknowledges the row's INVALIDATE. D's tenure ends with no
//! quiesce and its registration leaves the shared table with the type at 0, the table a volume shows behind a boot
//! of the holder's instance. C has issued no command and no Report since the preempt. It runs again with the
//! reservation script off, since a volume with no reservation completes the medium commands of every attached
//! host, and performs the row's [`Act`]s through its own owner and device. The interval then ends as the row's
//! [`Exit`] says, and two tenures recover behind it. Each history records every load's report and a sweep of GETs
//! of every object behind each load.
//!
//! What the histories show, as each test asserts:
//!
//! - Every hit of every tenure returns its label's exact bytes, and an entry whose payload unit the readmitted
//!   owner rewrote ends missing or unreadable.
//! - The next recovery skips the blocks the readmitted owner appended inside its recorded reservation.
//! - A checkpoint the successor published ends the replay of the interval's blocks. A checkpoint the readmitted
//!   owner stages in the slot of the successor's named checkpoint refuses the next load `Unloadable(StaleWrite)`.
//! - A moving clock withdraws the readmitted owner at its first Report, and its serving duties exit `Deposed` at
//!   their first record view. Where those duties have run since the owner's start and the platform clock moves, the
//!   volume's tick writes the owner's open block ahead of that view. With `owing: false`, an owner that publishes
//!   once and idles through a time ceiling waits for the record view before its next pass.
//!
//! The ownership monitor fails each history in which a command of the readmitted owner succeeded, under the rule
//! [`DEPOSED`]: that verdict states the history's premise. The history rows' verdict is read apart from it
//! ([`World::judged_history`]).
//!
//! The reservation is the stage's shared table and each tenure's script, a round is no time, and the tenures run
//! the world's frozen clock unless a row sets a moving one.

use super::*;
use crate::failover::fresh::tests::registrant;
use crate::failover::restart;
use crate::failover::takeover::tests::holder_of;
use crate::storage::checkpoint::SuffixBounds;
use crate::storage::warm_sim::{block_unit, layout};
use crate::storage::{FillPublishError, FillReserveError, ReceiveError, RecoveryReport};

/// C's suffix reserves `RESERVED` blocks.
const RESERVED: u64 = 2;

/// One thing the readmitted owner does.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Act {
    /// A fill of a key under its first label at cache version 0.
    Fill(u8),
    /// A fill of a key at a cache version under the label [`relabelled`] gives it.
    Refill(u8, u64),
    /// An INVALIDATE the owner holds: the entry leaves its index and no coverage page write follows.
    Drop(u8),
    /// The owner's capture pass, which seals its suffix records, and 400 rounds.
    Seal,
    /// The owner stages a checkpoint of its membership in a slot free under the record it read last, unit by unit,
    /// and stops ahead of the Publish.
    Stage,
    /// The owner's serving duties turn until they exit or the rounds end.
    Duties(u64),
    /// The serving duties the owner has run since its start turn until they exit or the rounds end.
    Turn(u64),
    /// The duties of [`Act::Turn`] turn while the platform clock of the owner's storage reads each round's time. The
    /// volume's tick then seals an open block whose oldest record has waited the flush interval.
    Clocked(u64),
}

/// How the unheld interval ends.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Exit {
    /// D's pair is written back into the table, registered and holding, and D's restart runs.
    StandIn,
    /// D's restart runs on the unheld table.
    Refuses,
    /// D's pair is written back as in `StandIn`, the record names A standby, and A's takeover and then A's restart
    /// run in place of D's restarts.
    Successor,
    /// The record names A standby and A's takeover runs on the unheld table.
    SuccessorUnheld,
    /// The control: D's registration stands through C's acts, as behind an end of D's process with no boot, and D's
    /// restart runs.
    Held,
}

/// One history.
#[derive(Clone, Copy, Debug)]
struct Row {
    /// The fills C publishes and makes durable ahead of D's takeover.
    before: &'static [u8],
    /// The fills D publishes.
    fills: &'static [u8],
    /// The object whose INVALIDATE D acknowledges, and the last cache version its interval covers.
    invalidate: Option<(u8, u64)>,
    /// Whether D's serving duties publish a checkpoint.
    capture: bool,
    /// What C does while nobody holds. Empty in the sibling, where C stays stopped.
    acts: &'static [Act],
    exit: Exit,
    detached: bool,
    /// The owner clock strategy under the moving bounds; `None` runs the world's frozen clock.
    moving: Option<Strategy>,
    /// Whether C runs its serving duties from its start. They publish a checkpoint of C's session ahead of C's
    /// fills and stay for [`Act::Turn`].
    long_lived: bool,
    /// With `owing` set, each turn of a tenure's duties owes a publication when `capture_due` returns
    /// `Some(true)`.
    owing: bool,
    young: bool,
    /// The run leaves the window wait out by name (`World::opens_at_once`): each tenure opens at its activation,
    /// as no build of the product opens behind WINDOW-WAIT of `storage::volume::fence`.
    unwaited: bool,
    /// The rounds D's duties turn behind D's fills.
    settles: u64,
}

impl Row {
    const fn of(acts: &'static [Act]) -> Self {
        Self {
            before: &[5],
            fills: &[],
            invalidate: None,
            capture: false,
            acts,
            exit: Exit::StandIn,
            detached: false,
            moving: None,
            long_lived: false,
            owing: true,
            young: false,
            unwaited: false,
            settles: SETTLES,
        }
    }
}

/// The rounds a tenure's duties turn behind its fills.
const SETTLES: u64 = 600;

const PASS: u64 = 32;

/// The label of a refill of object `n` at `version`: no label another publication of the history carries.
pub(super) fn relabelled(n: u8, version: u64) -> Label {
    Label(100 + 10 * version + u64::from(n))
}

/// Hits, each an object with its label.
pub(super) type Hits = Vec<(u8, u64)>;

/// The answers of one pass of GETs over every object the history knows.
#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub(super) struct Sweep {
    /// Each hit with its label.
    pub(super) hits: Hits,
    pub(super) inexact: Vec<u8>,
    pub(super) missed: Vec<u8>,
    unreadable: Vec<u8>,
    refused: Vec<u8>,
}

fn sweep(world: &World, from: usize) -> Sweep {
    let mut sweep = Sweep::default();
    for event in &world.events[from..] {
        let Event::Read { n, answer, .. } = event else {
            continue;
        };
        match answer {
            Answer::Hit(label, bytes) => {
                if *bytes != content(*n, *label) {
                    sweep.inexact.push(*n);
                }
                sweep.hits.push((*n, label.0));
            }
            Answer::Missing => sweep.missed.push(*n),
            Answer::Unreadable(_) => sweep.unreadable.push(*n),
            _ => sweep.refused.push(*n),
        }
    }
    sweep.hits.sort_unstable();
    sweep.hits.dedup();
    for answers in [
        &mut sweep.inexact,
        &mut sweep.missed,
        &mut sweep.unreadable,
        &mut sweep.refused,
    ] {
        answers.sort_unstable();
        answers.dedup();
    }
    sweep
}

/// One tenure's load and the sweeps of GETs it answered.
#[derive(Debug, Clone)]
pub(super) struct Tenured {
    pub(super) outcome: MetadataOutcome,
    pub(super) report: RecoveryReport,
    pub(super) ends: Vec<(u64, u64)>,
    pub(super) sweeps: Vec<Sweep>,
    acknowledged: Option<bool>,
}

pub(super) fn loaded(serving: &mut Serving<'_>, outcome: MetadataOutcome) -> Tenured {
    Tenured {
        ends: serving.raised(),
        ..reported(serving, outcome)
    }
}

fn reported(serving: &Serving<'_>, outcome: MetadataOutcome) -> Tenured {
    Tenured {
        outcome,
        report: serving.owner.recovery_report(),
        ends: Vec::new(),
        sweeps: Vec::new(),
        acknowledged: None,
    }
}

pub(super) fn read_sweep(world: &mut World, serving: &mut Serving<'_>, tenured: &mut Tenured) {
    let from = world.events.len();
    serving.read_all(world);
    tenured.sweeps.push(sweep(world, from));
}

/// `host`'s same-host restart over the record and the shared reservation as they stand.
pub(super) fn restart_of(
    world: &World,
    host: Host,
) -> (Result<Restarted, restart::Refused>, Vec<&'static str>) {
    let (mut card, local) = world.host(host);
    let restarted = restart_tests::restart_of(shard(), holder_of(host)).run(
        &mut store_client(&world.records),
        &local,
        &mut card,
    );
    if let Ok(restarted) = &restarted {
        world.fence(restarted);
    }
    (restarted, card.log)
}

/// The payload unit of each of `objects` in the tenure's index; `None` for a key it holds no entry of.
fn payloads(serving: &Serving<'_>, objects: &[u8]) -> Vec<(u8, Option<u32>)> {
    let resident = serving.resident();
    (objects.iter())
        .map(|&n| {
            let fingerprint = serving.storage.fingerprint_of(&object_key(n));
            let unit = fingerprint.and_then(|(_, _, fingerprint)| {
                (resident.iter().find(|(of, _)| *of == fingerprint)).map(|(_, unit)| *unit as u32)
            });
            (n, unit)
        })
        .collect()
}

/// The production serving duties of `host` over `serving`, with a capture policy that publishes a checkpoint.
fn duties_of<'w>(world: &World, serving: &Serving<'w>, host: Host) -> StageDuties<'w> {
    use crate::host::duties::Periods;
    use crate::host::duties::capture_tests::policy_bounded;
    let view_us = 256 * ROUND_US;
    let periods = Periods::new(&world.bounds, view_us, view_us, (1, ROUND_US));
    let ceiling_ns = (serving.time() + 12 * ROUND_US) * 1_000;
    capturing_duties(
        serving,
        host,
        store_client(&world.records),
        (
            periods.expect("premise: periods the world's bounds admit"),
            policy_bounded(ceiling_ns, 1 << 12),
        ),
    )
}

/// The serving duties a tenure of the stage runs.
pub(super) type StageDuties<'w> =
    crate::host::Duties<'w, Shared, crate::storage::store::sim::MemLog, TestPlatform>;

/// Turns `host`'s serving duties until the record names a checkpoint of the tenure's session, and returns them.
pub(super) fn published<'w>(
    world: &mut World,
    serving: &mut Serving<'w>,
    host: Host,
) -> StageDuties<'w> {
    let mut duties = duties_of(world, serving, host);
    let tenure = serving.tenure;
    let session = crate::net::ownership::session_of(tenure.g as u32, tenure.a as u32);
    for _ in 0..4096 {
        let now = serving.step();
        owe_when_due(&mut duties, now);
        let exit = duties.turn(&mut serving.owner, now);
        assert_eq!(exit, None, "premise: the duties keep the tenure serving");
        if (world.checkpoint_named()).is_some_and(|named| named.session == session) {
            world.note_capture(serving);
            return duties;
        }
    }
    panic!("premise: the duties publish a checkpoint of the tenure's session");
}

/// Turns `duties` for at most `rounds` rounds of `serving`. Returns the turns taken and the exit that ended them.
fn turned<'w>(
    serving: &mut Serving<'w>,
    duties: &mut StageDuties<'w>,
    rounds: u64,
) -> (u64, Option<crate::host::Exit>) {
    for turn in 1..=rounds {
        let now = serving.step();
        owe_when_due(duties, now);
        if let Some(exit) = duties.turn(&mut serving.owner, now) {
            return (turn, Some(exit));
        }
    }
    (rounds, None)
}

/// The tenure must remain serving for all `rounds` rounds.
fn flushed<'w>(
    world: &mut World,
    serving: &mut Serving<'w>,
    duties: &mut StageDuties<'w>,
    rounds: u64,
) {
    let named = world.checkpoint_named();
    let (_, exit) = turned(serving, duties, rounds);
    assert_eq!(exit, None, "premise: the duties keep the tenure serving");
    if world.checkpoint_named() != named {
        world.note_capture(serving);
    }
}

/// Where a fill that did not publish ended, with the refusal that ended it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum FillEnd {
    /// The storage refused the reservation.
    Reserve(FillReserveError),
    /// The record was not wholly written when the rounds ended. Holds the refusal of the last receive, and `None`
    /// where the owner took the bytes of that receive.
    Unready(Option<ReceiveError>),
    /// The record was wholly written and the owner refused its publication.
    Publish(FillPublishError),
}

/// Whether [`filled_as`] published the fill.
pub(super) fn fill_as(
    world: &mut World,
    serving: &mut Serving<'_>,
    n: u8,
    version: u64,
    label: Label,
) -> bool {
    filled_as(world, serving, n, version, label).is_ok()
}

/// A fill of object `n` at `version` under `label`, streamed through the owner over at most 400 rounds and
/// published. Each round offers the owner the bytes it has not taken, so a receive that a full table or an
/// exhausted pool refused is offered again. The history then knows `label` as the object's later label on the unit
/// its entry names.
///
/// # Errors
///
/// Where the fill ended with no publication.
pub(super) fn filled_as(
    world: &mut World,
    serving: &mut Serving<'_>,
    n: u8,
    version: u64,
    label: Label,
) -> Result<(), FillEnd> {
    let (metadata, body) = (METADATA as usize, BODY as usize);
    let key = object_key(n);
    let version = CacheVersion(version);
    let reserved =
        crate::storage::owner_fixture::reserve_at(serving.storage, &key, version, metadata, body);
    let mut fill = reserved.map_err(FillEnd::Reserve)?;
    let payload = content(n, label);
    let (mut taken, mut refused) = (0, None);
    for _ in 0..400 {
        if serving.owner.fill_progress(&fill).is_ready() {
            break;
        }
        let mut budget = WorkBudget::with_io(0, usize::MAX, usize::MAX);
        let rest = &payload[taken..];
        if !rest.is_empty() {
            let received = serving.owner.receive_fill(&mut fill, rest, &mut budget);
            taken += received.unwrap_or(0);
            refused = received.err();
        }
        serving.step();
    }
    if !serving.owner.fill_progress(&fill).is_ready() {
        return Err(FillEnd::Unready(refused));
    }
    let mut budget = WorkBudget::new(1024);
    if let Err(refused) = serving.owner.publish_fill(fill, u64::MAX, 2, &mut budget) {
        return Err(FillEnd::Publish(refused));
    }
    let tenure = Some(serving.tenure);
    world.events.push(Event::Publish { n, label, tenure });
    world.members.borrow_mut().set(serving.tenure, n, true);
    let unit = payloads(serving, &[n])[0].1.unwrap_or(0);
    let later = (label != first(n)).then_some((label, unit));
    match world.objects.iter_mut().find(|object| object.n == n) {
        Some(object) => object.later = later.or(object.later),
        None => world.objects.push(Object {
            n,
            units: None,
            later,
        }),
    }
    Ok(())
}

/// The device units of the media whose bytes differ from `before`, as counts: checkpoint slot units, delta blocks
/// and payload units.
fn changed(world: &World, before: &[u8]) -> (usize, usize, usize) {
    let media = world.a.media.borrow();
    let journal = block_unit(0) as usize;
    let prefix = layout().units as usize;
    let (mut slots, mut blocks, mut payload) = (0, 0, 0);
    for (unit, (now, was)) in (media.chunks(IO_UNIT).zip(before.chunks(IO_UNIT))).enumerate() {
        if now == was {
            continue;
        }
        if unit < journal {
            slots += 1;
        } else if unit < prefix {
            blocks += 1;
        } else {
            payload += 1;
        }
    }
    (slots, blocks, payload)
}

/// Seals the tenure's suffix records by a capture pass and serves 400 rounds. Returns whether the pass ran whole.
fn seal(serving: &mut Serving<'_>) -> bool {
    let sealed = (|| {
        let counter = serving.storage.start_capture(1024, true, 1024).ok()?;
        while serving.storage.capture_visit(counter, 64, |_| {}).ok()? > 0 {}
        crate::storage::finish_test_capture(serving.storage, counter).ok()
    })();
    for _ in 0..400 {
        serving.step();
    }
    sealed.is_some()
}

/// Stages a checkpoint of the tenure's membership in a slot free beside `known`, writes each of its units and
/// returns the slot and the units written as text.
fn stage(serving: &mut Serving<'_>, known: Option<NamedCheckpoint>) -> String {
    use crate::storage::UnitDone;
    use crate::storage::checkpoint::{Checkpoint, PossiblyNamed, StagedCheckpoint};
    use crate::storage::device::BlockWrite;
    let storage = serving.storage;
    let tenure = serving.tenure;
    let session = crate::net::ownership::session_of(tenure.g as u32, tenure.a as u32);
    let mut possible = PossiblyNamed::new((serving.shard, session), layout(), known);
    let Ok(counter) = storage.start_capture(layout().entries as usize, true, 1024) else {
        return "stage: no capture pass".to_string();
    };
    let mut entries = Vec::new();
    while let Ok(visited) = storage.capture_visit(counter, 64, |entry| entries.push(entry.clone()))
    {
        if visited == 0 {
            break;
        }
    }
    entries.extend(storage.capture_saved(counter).unwrap_or_default());
    let checkpoint = Checkpoint {
        shard: serving.shard,
        session,
        capture: counter,
    };
    let budget = EngineBudget::unlimited();
    let seal = (Crc32c::detect(), BlockWrite::Atomic);
    let staged = StagedCheckpoint::new(seal, &mut possible, (checkpoint, &entries), &budget);
    let Ok(mut staged) = staged else {
        return "stage: no free slot".to_string();
    };
    let (units, slot) = (staged.units().len() as u32, staged.slot());
    let mut written = 0;
    for at in 0..units {
        let submitted = storage.submit_capture_unit(counter, || {
            (serving.owner).stage_unit_write(&possible, &mut staged, at)
        });
        if submitted != Ok(Ok(())) {
            break;
        }
        let mut done = None;
        for _ in 0..64 {
            serving.step();
            done = serving.owner.take_unit_for(&mut staged);
            if done.is_some() {
                break;
            }
        }
        if !matches!(done, Some(UnitDone::Written { .. })) {
            break;
        }
        written += 1;
    }
    format!(
        "stage: slot {slot:?} entries {} units {written} of {units}",
        entries.len()
    )
}

/// One act of the readmitted owner, with what it returned as text.
fn act_of<'w>(
    world: &mut World,
    c: &mut Serving<'w>,
    act: Act,
    known: Option<NamedCheckpoint>,
    own: &mut Option<StageDuties<'w>>,
) -> String {
    match act {
        Act::Fill(n) => format!("fill {n}: {:?}", filled_as(world, c, n, 0, first(n))),
        Act::Refill(n, version) => {
            let label = relabelled(n, version);
            format!(
                "refill {n}@{version}: {:?}",
                filled_as(world, c, n, version, label)
            )
        }
        Act::Drop(n) => format!("drop {n}: {:?}", hold(c, n)),
        Act::Seal => format!("seal: {}", seal(c)),
        Act::Stage => stage(c, known),
        Act::Duties(rounds) => {
            let mut duties = duties_of(world, c, c_host());
            let (turns, exit) = turned(c, &mut duties, rounds);
            format!("duties: {turns} turns, exit {exit:?}")
        }
        Act::Turn(rounds) => {
            let duties = own
                .as_mut()
                .expect("premise: the row runs C's duties from its start");
            let (turns, exit) = turned(c, duties, rounds);
            format!("turn: {turns} turns, exit {exit:?}")
        }
        Act::Clocked(rounds) => {
            let duties = own
                .as_mut()
                .expect("premise: the row runs C's duties from its start");
            let (mut turns, mut exit) = (0, None);
            while turns < rounds && exit.is_none() {
                let ticks = (1 << 30) + c.time() * 1_000;
                crate::storage::owner_fixture::set_clock(c.storage, &[Some(ticks)]);
                (_, exit) = turned(c, duties, 1);
                turns += 1;
            }
            format!("clocked: {turns} turns, exit {exit:?}")
        }
    }
}

/// What one history showed.
#[derive(Debug)]
struct Shown {
    /// C's load and its sweep ahead of D's takeover.
    c: Tenured,
    d: Tenured,
    /// What each act of C returned, then whether C's seal ran whole.
    acts: Vec<String>,
    /// C's authority state behind its acts.
    state: String,
    /// The slot units, delta blocks and payload units C's acts changed on the media.
    changed: (usize, usize, usize),
    /// The write commands C's device accepted in the interval.
    writes: usize,
    /// The slot of the checkpoint the record named ahead of D's takeover, and at the history's end with its session.
    known: Option<u32>,
    named: Option<(u32, u64)>,
    /// The device commands of each recovery's card, in order.
    logs: Vec<String>,
    /// The recoveries behind the interval, each its tenure or its refusal as text.
    again: Vec<Result<Tenured, String>>,
    /// The history rows' verdict and the ownership monitor's, each a pass or the failed rule.
    history: Result<usize, String>,
    ownership: Result<(), String>,
}

/// Holds an INVALIDATE of object `n` over the cache versions 0 to `last` in the tenure's coverage, as [`hold`] holds
/// one over version 0.
pub(super) fn hold_to(serving: &mut Serving<'_>, n: u8, last: u64) -> Result<bool, String> {
    let interval = Interval::new(CacheVersion(0), CacheVersion(last)).expect("an ordered interval");
    let mut budget = WorkBudget::new(1 << 20);
    let held = (serving.owner).invalidate_interval(&object_key(n), interval, 4, &mut budget);
    let held = held.map_err(|refused| format!("{refused:?}"))?;
    let removed = held.is_some_and(|invalidation| invalidation.removed.is_some());
    if removed {
        (serving.members.borrow_mut()).set(serving.tenure, n, false);
    }
    Ok(removed)
}

/// D's tenure inside C's: its load, its open or its published checkpoint, the row's fills and INVALIDATE.
fn successor(
    row: Row,
    world: &mut World,
    d: &mut Serving<'_>,
    outcome: MetadataOutcome,
) -> Tenured {
    assert_eq!(outcome, MetadataOutcome::Open, "premise: D loads warm");
    let mut duties = None;
    let mut tenured = if row.capture {
        let tenured = reported(d, outcome);
        duties = Some(published(world, d, d_host()));
        tenured
    } else {
        let tenured = loaded(d, outcome);
        let opened = d.open_suffix(&world.records);
        assert!(opened, "premise: D's suffix opens");
        tenured
    };
    read_sweep(world, d, &mut tenured);
    for n in row.fills {
        assert!(d.fill(world, *n), "premise: D publishes fill {n}");
    }
    if let Some((n, last)) = row.invalidate {
        let held = hold_to(d, n, last);
        assert!(held.is_ok(), "premise: D holds the INVALIDATE: {held:?}");
        let mut client = store_client(&world.records);
        tenured.acknowledged = Some(publish(world, d, n, &mut client));
    }
    read_sweep(world, d, &mut tenured);
    match &mut duties {
        Some(duties) if !row.fills.is_empty() => flushed(world, d, duties, row.settles),
        Some(_) => {}
        None => {
            d.capture_pass();
            d.run_until_quiet();
        }
    }
    for n in row.fills {
        assert!(
            world.join_fill(d, *n),
            "premise: D's fill {n} is resident at D's end"
        );
    }
    tenured
}

pub(super) fn rule_of<T>(judged: Result<T, Verdict>) -> Result<T, String> {
    judged.map_err(|verdict| match verdict.violated() {
        Some((_, rule)) => rule.to_string(),
        None => format!("{verdict:?}"),
    })
}

fn run(row: Row) -> Shown {
    let _owing = row.owing.then(Owing::set);
    let third = matches!(row.exit, Exit::Successor | Exit::SuccessorUnheld);
    let mut world = World::new(4, false);
    world.opens_at_once = row.unwaited;
    if let Some(strategy) = row.moving {
        world.set_moving_clock(strategy);
    }
    let (taken, _) = world.takeover(c_host());
    let taken = taken.expect("premise: C's takeover");
    let owner = |world: &mut World, c: &mut Serving<'_>, outcome: MetadataOutcome| {
        assert_eq!(outcome, MetadataOutcome::Open, "premise: C loads warm");
        let mut own = None;
        let mut seen = if row.long_lived {
            let seen = reported(c, outcome);
            own = Some(published(world, c, c_host()));
            seen
        } else {
            let seen = loaded(c, outcome);
            let bounds = SuffixBounds {
                step: RESERVED,
                ..suffix_bounds()
            };
            let opened = c.open_suffix_under_refused_bounds(&world.records, bounds);
            assert!(opened, "premise: C's suffix opens");
            seen
        };
        for n in row.before {
            assert!(c.fill(world, *n), "premise: C publishes fill {n}");
        }
        match &mut own {
            Some(_) if row.young => {}
            Some(duties) => flushed(world, c, duties, SETTLES),
            None => {
                c.capture_pass();
                c.run_until_quiet();
            }
        }
        for n in row.before {
            assert!(
                world.join_fill(c, *n),
                "premise: C's fill {n} is resident ahead of the takeover"
            );
        }
        read_sweep(world, c, &mut seen);
        let known = restart_tests::shard_now(&world.records).checkpoint;
        world.designate_fresh();
        c.idle_device();
        let (taken, _) = world.takeover(d_host());
        let taken = taken.expect("premise: D's takeover");
        assert!(c.deposed(), "premise: D's preempt removed C's registration");
        let d = serve(world, taken, Source::Named, |world, d, outcome| {
            successor(row, world, d, outcome)
        });
        // D's instance boots: its registration leaves the table and no reservation stands. In the control it stays.
        let d_pair = world.fresh.as_ref().expect("D's record").pair();
        let unheld = row.exit != Exit::Held;
        if unheld {
            let mut reservation = world.reservation.borrow_mut();
            reservation.entries.retain(|entry| entry.pair != d_pair);
            assert!(
                reservation.entries.iter().all(|entry| !entry.holder),
                "premise: nobody holds"
            );
            reservation.rtype = 0;
        }
        // A volume with no reservation takes C's medium commands; beside D's reservation they conflict.
        let media = world.a.media.borrow().clone();
        let writes = c.control.accepted(Operation::Write);
        (c.scripts_conflict, c.detaches) = (!unheld, row.detached);
        let mut acts: Vec<String> = Vec::new();
        for act in row.acts {
            acts.push(act_of(world, c, *act, known, &mut own));
        }
        if !row.acts.is_empty() && !row.long_lived {
            acts.push(format!("seal: {}", seal(c)));
        }
        let state = format!("{:?}", c.owner.authority_report().state);
        let changed = changed(world, &media);
        let writes = c.control.accepted(Operation::Write) - writes;
        // D's pair stands registered and holding again, the table behind a Register and an Acquire. C's commands
        // conflict from here on.
        if matches!(row.exit, Exit::StandIn | Exit::Successor) {
            let mut reservation = world.reservation.borrow_mut();
            reservation.entries.push(registrant(d_pair, 9, true));
            reservation.rtype = 2;
        }
        c.scripts_conflict = true;
        (seen, d, acts, state, changed, writes, known)
    };
    let (c, d, acts, state, changed, writes, known) =
        serve(&mut world, taken, Source::Named, owner);
    let mut again = Vec::new();
    let mut logs = Vec::new();
    for round in 0..2 {
        let (restarted, log) = if third && round == 0 {
            super::cycles::readmit(&mut world, restart_tests::host());
            crate::failover::takeover::tests::designate(
                &world.records,
                Some(restart_tests::host()),
            );
            let (taken, log) = world.takeover(restart_tests::host());
            (taken.map_err(|refused| format!("{refused:?}")), log)
        } else {
            let host = if third {
                restart_tests::host()
            } else {
                d_host()
            };
            let (restarted, log) = restart_of(&world, host);
            (restarted.map_err(|refused| format!("{refused:?}")), log)
        };
        logs.push(log.join(" "));
        match restarted {
            Ok(restarted) => {
                let tenured = serve(
                    &mut world,
                    restarted,
                    Source::Named,
                    |world, serving, outcome| {
                        let mut tenured = loaded(serving, outcome);
                        if outcome == MetadataOutcome::Open {
                            read_sweep(world, serving, &mut tenured);
                        }
                        tenured
                    },
                );
                again.push(Ok(tenured));
            }
            Err(refused) => {
                again.push(Err(refused));
                break;
            }
        }
    }
    let named = world.checkpoint_named();
    let named = named.map(|named| (named.slot, named.session));
    let known = known.map(|known| known.slot);
    let history = rule_of(world.judged_history()).map(|accounts| accounts.len());
    let ownership = rule_of(world.ownership());
    Shown {
        c,
        d,
        acts,
        state,
        changed,
        writes,
        known,
        named,
        again,
        logs,
        history,
        ownership,
    }
}

pub(super) fn told(tenured: &Tenured) -> String {
    let warm = tenured.report.warm;
    let sweeps: Vec<String> = (tenured.sweeps.iter())
        .map(|sweep| {
            format!(
                "hits {:?} inexact {:?} missed {:?} unreadable {:?} refused {:?}",
                sweep.hits, sweep.inexact, sweep.missed, sweep.unreadable, sweep.refused
            )
        })
        .collect();
    format!(
        "{:?} installed {} omitted {} failed {} damage {} tails {} dropped {} cause {:?} ends {:?} ack {:?}; {}",
        tenured.outcome,
        warm.installed,
        warm.omitted,
        warm.failed_units,
        warm.suffix_damage,
        warm.suffix_tails,
        warm.suffix_dropped,
        warm.cause,
        tenured.ends,
        tenured.acknowledged,
        sweeps.join("; ")
    )
}

/// The hits of `later`'s first sweep that D's last sweep did not hold, and D's hits that `later` lacks.
fn against(d: &Tenured, later: &Tenured) -> (Hits, Hits) {
    let served = d.sweeps.last().map(|sweep| sweep.hits.clone());
    let served = served.unwrap_or_default();
    let hits = later.sweeps.first().map(|sweep| sweep.hits.clone());
    let hits = hits.unwrap_or_default();
    let restored = (hits.iter().filter(|hit| !served.contains(hit)))
        .copied()
        .collect();
    let lost = (served.iter().filter(|hit| !hits.contains(hit)))
        .copied()
        .collect();
    (restored, lost)
}

fn line(row: Row, shown: &Shown) -> String {
    let again: Vec<String> = (shown.again.iter())
        .map(|again| match again {
            Ok(tenured) => {
                let (restored, lost) = against(&shown.d, tenured);
                format!("{} beyond-D {restored:?} lost-of-D {lost:?}", told(tenured))
            }
            Err(refused) => format!("refused {refused}"),
        })
        .collect();
    format!(
        "readmitted: before {:?} fills {:?} invalidate {:?} capture {} exit {:?} detached {} moving {:?} acts {:?}: C: {} \
         | D: {} \
         | interval: {:?} \
         state {} changed {:?} writes {} known {:?} named {:?} | restarts: {} | history {:?} | ownership {:?} \
         | cards {:?}",
        row.before,
        row.fills,
        row.invalidate,
        row.capture,
        row.exit,
        row.detached,
        row.moving,
        row.acts,
        told(&shown.c),
        told(&shown.d),
        shown.acts,
        shown.state,
        shown.changed,
        shown.writes,
        shown.known,
        shown.named,
        again.join(" || "),
        shown.history,
        shown.ownership,
        shown.logs
    )
}

const LOST: &str = "a retained entry outside every damage set was lost on host loss";
const UNDETACHED: &str =
    "the closed end leaves this loss where C's commands still land behind its mark";
const UNSERVED: &str = "a retained entry outside every damage set was never served after host loss";
/// The ownership monitor's rule for a command of a deposed tenure that the device completed with success.
pub(super) const DEPOSED: &str =
    "a deposed tenure's medium command, accepted after its successor's fence, succeeded";
/// The device commands of a restart or a takeover that stops behind its first Report.
const REPORT_ONLY: &str = "start ready host report";

/// Runs `row` and prints its line. Every hit of every tenure returns its label's exact bytes, the second recovery
/// reads what the first read, and the ownership monitor fails exactly the histories in which a write of the deposed
/// owner changed the media.
fn seen(row: Row) -> (String, Shown) {
    let shown = run(row);
    let name = line(row, &shown);
    println!("{name}");
    let later = shown.again.iter().flatten();
    for tenured in [&shown.c, &shown.d].into_iter().chain(later) {
        for sweep in &tenured.sweeps {
            assert!(
                sweep.inexact.is_empty(),
                "every hit returns its label's exact bytes: {name}"
            );
        }
    }
    if let [Ok(first), Ok(second)] = shown.again.as_slice() {
        assert_eq!(
            (first.outcome, &first.sweeps),
            (second.outcome, &second.sweeps),
            "the second recovery reads what the first read: {name}"
        );
    }
    let deposed = (shown.changed != (0, 0, 0)).then(|| DEPOSED.to_string());
    assert_eq!(
        shown.ownership.clone().err(),
        deposed,
        "the monitor fails the histories in which a write of the deposed owner changed the media: {name}"
    );
    (name, shown)
}

fn sweeps(shown: &Shown) -> Vec<Vec<Sweep>> {
    let tenures = shown.again.iter().flatten();
    tenures.map(|tenured| tenured.sweeps.clone()).collect()
}

/// With `detached` set, each recovery of `row` matches the recovery of the same row whose `acts` is empty.
fn reads_as_the_successor(row: Row) {
    let (name, sibling) = seen(Row { acts: &[], ..row });
    assert_eq!(
        (moved(&name, &sibling), &sibling.history),
        ((Vec::new(), Vec::new()), &Ok(4)),
        "with C stopped the recovery serves what D served: {name}"
    );
    let (name, shown) = seen(Row {
        detached: true,
        ..row
    });
    assert!(shown.writes > 0, "C's write reaches the device: {name}");
    assert_eq!(
        (shown.changed, shown.state.as_str(), &shown.history),
        ((0, 0, 0), "Withdrawn", &Ok(4)),
        "no write of C lands and the failed write withdraws C: {name}"
    );
    assert_eq!(
        (shown.named, loads(&shown), sweeps(&shown)),
        (sibling.named, loads(&sibling), sweeps(&sibling)),
        "each recovery loads and serves what it does with C stopped: {name}"
    );
}

/// The first recovery behind the interval.
fn recovered<'a>(name: &str, shown: &'a Shown) -> &'a Tenured {
    match shown.again.first() {
        Some(Ok(tenured)) => tenured,
        other => panic!("premise: a tenure recovers behind the interval: {other:?}: {name}"),
    }
}

/// The first recovery's first sweep.
fn swept<'a>(name: &str, shown: &'a Shown) -> &'a Sweep {
    let sweeps = &recovered(name, shown).sweeps;
    sweeps
        .first()
        .unwrap_or_else(|| panic!("premise: the recovery serves: {name}"))
}

/// The hits of the first recovery that D's last sweep did not hold, and D's hits that it lacks.
fn moved(name: &str, shown: &Shown) -> (Hits, Hits) {
    against(&shown.d, recovered(name, shown))
}

/// The hits of objects under their first labels.
pub(super) fn firsts(objects: &[u8]) -> Hits {
    objects.iter().map(|&n| (n, u64::from(n))).collect()
}

const F9: Act = Act::Fill(9);
const F10: Act = Act::Fill(10);
const F11: Act = Act::Fill(11);
const F12: Act = Act::Fill(12);
const SEVEN: [Act; 7] = [
    F9,
    F10,
    F11,
    F12,
    Act::Fill(13),
    Act::Fill(14),
    Act::Fill(15),
];
const DROPS: [Act; 4] = [Act::Drop(1), Act::Drop(2), Act::Drop(3), Act::Drop(4)];

/// A row in which D publishes fills 6 and 7.
fn filled(acts: &'static [Act]) -> Row {
    Row {
        fills: &[6, 7],
        ..Row::of(acts)
    }
}

/// A row in which D acknowledges an INVALIDATE of object `n` over the cache versions 0 to `last`.
fn covered(n: u8, last: u64, acts: &'static [Act]) -> Row {
    Row {
        invalidate: Some((n, last)),
        ..Row::of(acts)
    }
}

/// A row in which C runs its serving duties from its start, and D's publish a checkpoint when `capture` is set.
fn lived(capture: bool, acts: &'static [Act]) -> Row {
    Row {
        long_lived: true,
        capture,
        ..Row::of(acts)
    }
}

/// A row in which D's serving duties publish a checkpoint.
fn captured(acts: &'static [Act]) -> Row {
    Row {
        capture: true,
        ..Row::of(acts)
    }
}

#[test]
fn the_next_recovery_installs_no_fill_a_readmitted_owner_appended() {
    let (name, sibling) = seen(Row::of(&[]));
    assert_eq!(
        (
            moved(&name, &sibling),
            recovered(&name, &sibling).report.warm.installed,
            &sibling.history
        ),
        ((Vec::new(), Vec::new()), 5, &Ok(4)),
        "with C stopped the recovery serves what D served: {name}"
    );
    let rows: [&'static [Act]; 4] = [&[F9], &[F9, F10], &[F9, F10, F11, F12], &SEVEN];
    for acts in rows {
        installs_no_fill_of_the_interval(acts);
    }
}

/// The history in which the readmitted owner publishes the fills of `acts`, objects 9 and up: C writes one payload
/// unit a fill and one block and stays serving, and the recovery installs none of the fills and serves what D
/// served.
fn installs_no_fill_of_the_interval(acts: &'static [Act]) {
    let (name, shown) = seen(Row::of(acts));
    let fills: Vec<u8> = (9..).take(acts.len()).collect();
    assert_eq!(
        (shown.changed, shown.state.as_str()),
        ((0, 1, acts.len()), "Serving"),
        "C writes one payload unit a fill and one block, and stays serving: {name}"
    );
    assert_eq!(
        (
            moved(&name, &shown),
            recovered(&name, &shown).report.warm.installed,
            &swept(&name, &shown).missed,
            &shown.history
        ),
        ((Vec::new(), Vec::new()), 5, &fills, &Ok(4)),
        "the recovery installs no fill of the interval and serves what D served: {name}"
    );
}

#[test]
fn a_readmitted_owners_blocks_end_at_its_recorded_reservation_and_the_next_recovery_reads_none() {
    let _never = crate::storage::warm_sim::caller_never_maintains(
        "C's suffix refuses fill 10 at the reservation it recorded before any slot returned",
    );
    const ACTS: [Act; 5] = [F9, Act::Seal, F10, Act::Seal, F11];
    let (name, shown) = seen(Row::of(&ACTS));
    assert_eq!(
        (&shown.acts[2], shown.changed, moved(&name, &shown)),
        (
            &"fill 10: Err(Publish(History(Room)))".to_string(),
            (0, 1, 3),
            (Vec::new(), Vec::new())
        ),
        "one reserved block is left behind the block C wrote ahead of the takeover, so C's suffix refuses the \
         record of fill 10 at its publication, and the recovery reads none of C's blocks: {name}"
    );
    let first = recovered(&name, &shown);
    assert_eq!(
        (
            first.report.warm.installed,
            &swept(&name, &shown).hits,
            &swept(&name, &shown).missed,
            &shown.history
        ),
        (5, &firsts(&[1, 2, 3, 4, 5]), &vec![9], &Ok(4)),
        "the recovery installs the cut's four objects and C's fill ahead of the takeover, and answers the \
         fill of the interval missing: {name}"
    );
    let row = Row {
        before: &[],
        ..Row::of(&ACTS)
    };
    let (name, shown) = seen(row);
    assert_eq!(
        (
            &shown.acts[2],
            &shown.acts[4],
            shown.changed,
            moved(&name, &shown)
        ),
        (
            &"fill 10: Ok(())".to_string(),
            &"fill 11: Err(Publish(History(Room)))".to_string(),
            (0, 2, 3),
            (Vec::new(), Vec::new())
        ),
        "both reserved blocks are left where C wrote none ahead of the takeover, so fill 10 publishes and C's \
         suffix refuses the record of fill 11 at its publication, and the recovery reads neither block: {name}"
    );
    let first = recovered(&name, &shown);
    assert_eq!(
        (
            first.report.warm.installed,
            &swept(&name, &shown).hits,
            &swept(&name, &shown).missed,
            &shown.history
        ),
        (4, &firsts(&[1, 2, 3, 4]), &vec![9, 10], &Ok(4)),
        "the recovery installs the cut's four objects and answers both fills of the interval missing: {name}"
    );
}

/// The history in which the readmitted owner holds an INVALIDATE of object 1: its REMOVE lands in a block and the
/// recovery serves what D served.
fn applies_no_held_removal() {
    let (name, shown) = seen(Row::of(&[Act::Drop(1)]));
    assert_eq!(
        (shown.changed, moved(&name, &shown), &shown.history),
        ((0, 1, 0), (Vec::new(), Vec::new()), &Ok(4)),
        "an INVALIDATE C held and never acknowledged lands in a block and removes no entry D served: {name}"
    );
}

/// The history in which the readmitted owner replaces an object of the cut by the one refill of `acts`: its
/// REPLACE lands in a block and the recovery serves what D served.
fn applies_no_replacement(acts: &'static [Act]) {
    let (name, shown) = seen(Row::of(acts));
    assert_eq!(
        (shown.changed, moved(&name, &shown), &shown.history),
        ((0, 1, 1), (Vec::new(), Vec::new()), &Ok(4)),
        "C's replacement of an object of the cut lands, and the recovery serves the cut's version: {name}"
    );
}

#[test]
fn the_next_recovery_applies_no_removal_and_no_replacement_of_a_readmitted_owner() {
    applies_no_held_removal();
    let (name, shown) = seen(Row::of(&DROPS));
    assert_eq!(
        (
            moved(&name, &shown),
            recovered(&name, &shown).report.warm.installed,
            shown.changed
        ),
        ((Vec::new(), Vec::new()), 5, (0, 1, 0)),
        "one block of removals lands and the recovery keeps every object of the cut: {name}"
    );
    const REFILLS: [[Act; 1]; 2] = [[Act::Refill(1, 0)], [Act::Refill(1, 1)]];
    for acts in &REFILLS {
        applies_no_replacement(acts);
    }
}

#[test]
fn a_readmitted_owners_payload_writes_end_its_successors_fills_and_none_of_its_fills_is_installed()
{
    let (name, sibling) = seen(filled(&[]));
    assert_eq!(
        (moved(&name, &sibling), &sibling.history),
        ((Vec::new(), Vec::new()), &Ok(4)),
        "with C stopped the recovery serves D's fills: {name}"
    );
    let (name, shown) = seen(filled(&[F9, F10]));
    assert_eq!(
        (
            moved(&name, &shown),
            &swept(&name, &shown).missed,
            &shown.history
        ),
        (
            (Vec::new(), firsts(&[6, 7])),
            &vec![6, 7, 9, 10],
            &Err(UNSERVED.to_string())
        ),
        "{UNDETACHED}: C's fills take the payload units of D's fills, and both pairs end missing: {name}"
    );
    reads_as_the_successor(filled(&[F9, F10]));
    let (name, shown) = seen(filled(&[F9, F10, F11, F12]));
    let (restored, lost) = moved(&name, &shown);
    assert_eq!(
        (restored, &swept(&name, &shown).missed[2..]),
        (Vec::new(), &[9, 10, 11, 12][..]),
        "the recovery installs none of C's four fills: {name}"
    );
    assert_eq!(
        (lost, &shown.history),
        (firsts(&[6, 7]), &Err(UNSERVED.to_string())),
        "{UNDETACHED}: the two fills of C on D's payload units end D's fills: {name}"
    );
    reads_as_the_successor(filled(&[F9, F10, F11, F12]));
    let (name, shown) = seen(filled(&[Act::Refill(6, 0)]));
    assert_eq!(
        (
            moved(&name, &shown),
            &swept(&name, &shown).unreadable,
            &shown.history
        ),
        ((Vec::new(), firsts(&[6])), &vec![6], &Err(LOST.to_string())),
        "{UNDETACHED}: C's bytes under D's entry of the same key end the GET unreadable: {name}"
    );
    reads_as_the_successor(filled(&[Act::Refill(6, 0)]));
}

#[test]
fn a_readmitted_owners_refill_is_served_at_no_version_covered_or_past_the_interval() {
    let (name, sibling) = seen(covered(2, 0, &[]));
    assert_eq!(
        (&swept(&name, &sibling).missed, &sibling.history),
        (&vec![2], &Ok(4)),
        "with C stopped the invalidated object misses: {name}"
    );
    let inside: [(u64, &'static [Act]); 2] = [(0, &[Act::Refill(2, 0)]), (5, &[Act::Refill(2, 1)])];
    for (last, acts) in inside {
        let (name, shown) = seen(covered(2, last, acts));
        assert_eq!(
            (
                shown.changed,
                recovered(&name, &shown).report.warm.omitted,
                &swept(&name, &shown).missed,
                &shown.history
            ),
            ((0, 1, 1), 0, &vec![2], &Ok(4)),
            "C's refill at a version D's INVALIDATE covers lands, the load reads no entry of it and the object \
             misses: {name}"
        );
    }
    let (name, shown) = seen(covered(2, 0, &[Act::Drop(2), Act::Refill(2, 0)]));
    assert_eq!(
        (&shown.acts[1], &swept(&name, &shown).missed),
        (
            &"refill 2@0: Err(Unready(Some(Revoked)))".to_string(),
            &vec![2]
        ),
        "C reserves a fill at a version its own held INVALIDATE covers and refuses its bytes at the receive \
         as revoked: {name}"
    );
    let past: [(u64, u64, &'static [Act]); 2] =
        [(0, 1, &[Act::Refill(2, 1)]), (5, 6, &[Act::Refill(2, 6)])];
    for (last, version, acts) in past {
        let (name, shown) = seen(covered(2, last, acts));
        assert_eq!(
            (
                shown.acts[0].as_str(),
                moved(&name, &shown),
                &swept(&name, &shown).missed,
                &shown.history
            ),
            (
                format!("refill 2@{version}: Ok(())").as_str(),
                (Vec::new(), Vec::new()),
                &vec![2],
                &Ok(4)
            ),
            "the recovery serves no refill of C at the version behind the interval's last: {name}"
        );
    }
    let (name, shown) = seen(covered(5, 0, &[F9]));
    assert_eq!(
        (moved(&name, &shown), &swept(&name, &shown).missed),
        ((Vec::new(), Vec::new()), &vec![5, 9]),
        "the INVALIDATE of C's earlier fill holds, and the interval's fill stays out: {name}"
    );
}

#[test]
fn a_checkpoint_the_successor_published_ends_the_replay_of_the_interval() {
    let (name, shown) = seen(captured(&[F9, F10]));
    assert_eq!(
        (
            moved(&name, &shown),
            &swept(&name, &shown).missed,
            &shown.history
        ),
        ((Vec::new(), Vec::new()), &vec![9, 10], &Ok(4)),
        "a load of D's checkpoint reads no block of C's suffix: {name}"
    );
    let (name, shown) = seen(captured(&[Act::Drop(1)]));
    assert_eq!(
        (moved(&name, &shown), &shown.history),
        ((Vec::new(), Vec::new()), &Ok(4)),
        "C's removal stays unread behind D's checkpoint: {name}"
    );
    let with_fills = |acts: &'static [Act]| Row {
        fills: &[6, 7],
        ..captured(acts)
    };
    let (name, sibling) = seen(with_fills(&[]));
    assert_eq!(
        (moved(&name, &sibling), &sibling.history),
        ((Vec::new(), Vec::new()), &Ok(4)),
        "with C stopped the recovery serves the fills D's duties flushed: {name}"
    );
    let (name, shown) = seen(with_fills(&[F9, F10]));
    assert_eq!(
        (moved(&name, &shown), &shown.history),
        ((Vec::new(), firsts(&[6, 7])), &Err(UNSERVED.to_string())),
        "{UNDETACHED}: C's payload writes end D's fills behind D's checkpoint as well: {name}"
    );
    reads_as_the_successor(with_fills(&[F9, F10]));
}

/// The outcome, the cause, the failed units and the installed entries of each recovery's load.
fn loads(shown: &Shown) -> Vec<(String, String, u32, u64)> {
    (shown.again.iter().flatten())
        .map(|tenured| {
            let warm = tenured.report.warm;
            let (outcome, cause) = (
                format!("{:?}", tenured.outcome),
                format!("{:?}", warm.cause),
            );
            (outcome, cause, warm.failed_units, warm.installed)
        })
        .collect()
}

#[test]
fn a_checkpoint_the_readmitted_owner_stages_over_its_successors_refuses_the_next_load() {
    const STAGED: &str = "stage: slot 1 entries 5 units 2 of 2";
    let (name, shown) = seen(Row::of(&[Act::Stage]));
    assert_eq!(
        (
            shown.acts[0].as_str(),
            shown.changed,
            shown.named.map(|named| named.0),
            moved(&name, &shown),
            &shown.history
        ),
        (STAGED, (2, 0, 0), Some(0), (Vec::new(), Vec::new()), &Ok(4)),
        "a stage in a slot no record names changes nothing a recovery serves: {name}"
    );
    let (name, shown) = seen(captured(&[Act::Stage]));
    let refused = (
        "Unloadable(StaleWrite)".to_string(),
        "Some(Saved)".to_string(),
        2,
        0,
    );
    assert_eq!(
        (
            shown.acts[0].as_str(),
            shown.named.map(|named| named.0),
            loads(&shown),
            &shown.history
        ),
        (
            STAGED,
            Some(1),
            vec![refused.clone(), refused.clone()],
            &Err(LOST.to_string())
        ),
        "{UNDETACHED}: C's stage lies on the slot of D's one checkpoint, and each recovery refuses its load: \
         {name}"
    );
    reads_as_the_successor(captured(&[Act::Stage]));
    changes_no_unit_beside_the_registration(captured(&[Act::Stage]));
    let row = Row {
        fills: &[6, 7],
        settles: SETTLES - PASS / 2,
        ..captured(&[Act::Stage])
    };
    let (name, shown) = seen(row);
    assert_eq!(
        (
            shown.acts[0].as_str(),
            shown.named.map(|named| named.0),
            loads(&shown),
            &shown.history
        ),
        (
            STAGED,
            Some(1),
            vec![refused.clone(), refused],
            &Err(LOST.to_string())
        ),
        "{UNDETACHED}: D's tenure takes slot 0 and slot 1 again in turn, its record names slot 1 behind its \
         last pass, and C's stage lies on it: {name}"
    );
    changes_no_unit_beside_the_registration(row);
    let earlier = Row {
        settles: row.settles - PASS,
        ..row
    };
    let (name, shown) = seen(earlier);
    assert_eq!(
        (
            shown.acts[0].as_str(),
            shown.named.map(|named| named.0),
            moved(&name, &shown)
        ),
        (STAGED, Some(0), (Vec::new(), Vec::new())),
        "one pass earlier D's record names slot 0, and the staged slot holds a checkpoint the record left: \
         {name}"
    );
}

/// D takes over before C publishes a fill. C's duties publish one checkpoint, D's first pass publishes into the
/// lowest slot C's set holds free, and C then publishes fill 9 and turns its duties under the platform clock.
fn idle_owner() -> Row {
    Row {
        before: &[],
        owing: false,
        ..lived(true, &[F9, Act::Clocked(TURNS)])
    }
}

#[test]
fn an_idle_readmitted_owner_reads_its_deposition_ahead_of_its_next_pass_and_writes_no_slot_unit() {
    let (name, shown) = seen(idle_owner());
    assert_eq!(
        (shown.known, shown.named.map(|named| named.0)),
        (Some(1), Some(0)),
        "premise: C published once into slot 1, and D into slot 0, the lowest slot C's set holds free: {name}"
    );
    assert_eq!(
        (
            shown.acts[1].as_str(),
            shown.changed,
            moved(&name, &shown),
            &swept(&name, &shown).missed,
            &shown.history
        ),
        (
            "clocked: 133 turns, exit Some(Deposed)",
            (0, 1, 1),
            (Vec::new(), Vec::new()),
            &vec![9],
            &Ok(4)
        ),
        "the start C's time ceiling asks waits for a record view, that view ends C, and the recovery loads D's \
checkpoint and serves what D served: {name}"
    );
}

fn young_owner() -> Row {
    Row {
        young: true,
        ..idle_owner()
    }
}

#[test]
fn a_young_readmitted_owner_reads_its_deposition_ahead_of_its_second_pass_and_writes_no_slot_unit()
{
    let (name, shown) = seen(young_owner());
    assert_eq!(
        (shown.known, shown.named.map(|named| named.0)),
        (Some(1), Some(0)),
        "premise: C published once into slot 1, and D into slot 0, the lowest slot C's set holds free: {name}"
    );
    assert_eq!(
        (
            shown.acts[1].ends_with("exit Some(Deposed)"),
            shown.changed,
            moved(&name, &shown),
            &swept(&name, &shown).missed,
            &shown.history
        ),
        (true, (0, 1, 1), (Vec::new(), Vec::new()), &vec![9], &Ok(4)),
        "the start C's first time ceiling behind its publication asks waits for a record view, that view ends \
         C, and the recovery loads D's checkpoint and serves what D served: {name}"
    );
}

#[test]
fn a_readmitted_owner_ends_at_its_first_report_and_at_its_duties_first_record_view() {
    // The slow clock runs twice. Its row as it was written leaves the window wait out by name, so that each
    // tenure opens at its activation, as no build of the product opens: the fill is asked on a round that the
    // slow clock's Report follows, and is published. The row beside it plays the wait, and its expectation comes
    // from the schedule and not from the rule. The slow clock reads half the rounds' time, so its Report, due
    // each 100 us of that clock, leaves on every second round. C's start is a takeover's and lies behind its
    // close, 17 rounds later than without the wait, an odd count: the fill moves from a round that the Report
    // follows to a round on which it leaves, so the Report withdraws C ahead of the publication, as under the
    // honest clock. C's own close lies far behind the fill in every row, and no fill is asked inside a wait.
    // That a withdrawn owner publishes no fill on any schedule is held by `quiet_after` of the `stale_owner`
    // histories.
    let fills = [
        (honest(0), false, "fill 9: Err(Unready(None))"),
        (slow(0), true, "fill 9: Ok(())"),
        (slow(0), false, "fill 9: Err(Unready(None))"),
    ];
    for (strategy, unwaited, fill) in fills {
        let row = Row {
            moving: Some(strategy),
            unwaited,
            ..Row::of(&[F9])
        };
        let (name, shown) = seen(row);
        assert_eq!(
            (
                shown.acts[0].as_str(),
                shown.state.as_str(),
                shown.changed,
                moved(&name, &shown),
                &shown.history
            ),
            (
                fill,
                "Withdrawn",
                (0, 0, 1),
                (Vec::new(), Vec::new()),
                &Ok(4)
            ),
            "a Report of the unheld table withdraws C: under the honest clock ahead of its fill's publication, \
             with the fill's bytes taken and its record not wholly written, and under the slow clock, whose \
             Report leaves in the fill's first round, one round behind that publication: {name}"
        );
    }
    let (name, shown) = seen(Row::of(&[Act::Duties(4096)]));
    assert_eq!(
        (shown.acts[0].as_str(), shown.state.as_str(), shown.writes),
        ("duties: 2 turns, exit Some(Deposed)", "Withdrawn", 0),
        "the duties' first view of the record ends C with no write: {name}"
    );
    let (name, shown) = seen(Row::of(&[F9, Act::Duties(4096)]));
    assert_eq!(
        (
            shown.changed,
            moved(&name, &shown),
            &swept(&name, &shown).missed,
            &shown.history
        ),
        ((0, 0, 1), (Vec::new(), Vec::new()), &vec![9], &Ok(4)),
        "a fill C published ahead of that view has no block on the media: {name}"
    );
}

#[test]
fn the_restart_and_a_takeover_refuse_the_unheld_table_behind_the_interval() {
    let exits = [
        (Exit::Refuses, "check: Unheld"),
        (Exit::SuccessorUnheld, "check: Holder(Unresolved)"),
    ];
    for (exit, check) in exits {
        let row = Row {
            exit,
            ..Row::of(&[F9])
        };
        let (name, shown) = seen(row);
        let [Err(refused)] = shown.again.as_slice() else {
            panic!("no tenure starts on the unheld table: {name}");
        };
        assert!(
            refused.contains(check) && !refused.contains("flip: Some"),
            "the refusal names the unheld table and asks for no flip: {name}"
        );
        assert_eq!(
            (shown.logs.as_slice(), shown.changed),
            ([REPORT_ONLY.to_string()].as_slice(), (0, 1, 1)),
            "the refusal follows the first Report, with C's block and payload on the media: {name}"
        );
    }
}

/// The history in which the readmitted owner publishes fill 9 and holds an INVALIDATE of object 1, with the
/// recoveries `exit` names behind the interval: D's restarts, or A's takeover and A's restart. C's two records land
/// in one block, and the first recovery serves what D served.
fn serves_what_d_served_behind_a_fill_and_a_held_removal(exit: Exit) -> (String, Shown) {
    const ACTS: [Act; 2] = [F9, Act::Drop(1)];
    let row = Row {
        exit,
        ..Row::of(&ACTS)
    };
    let (name, shown) = seen(row);
    assert_eq!(
        (shown.changed, moved(&name, &shown), &shown.history),
        ((0, 1, 1), (Vec::new(), Vec::new()), &Ok(4)),
        "the first recovery behind the interval serves what D served: {name}"
    );
    (name, shown)
}

#[test]
fn a_takeover_by_a_third_host_reads_no_block_of_the_interval_as_the_restart_reads_none() {
    let (_, restart) = serves_what_d_served_behind_a_fill_and_a_held_removal(Exit::StandIn);
    let (name, takeover) = serves_what_d_served_behind_a_fill_and_a_held_removal(Exit::Successor);
    assert_eq!(
        (loads(&takeover), &takeover.history),
        (loads(&restart), &restart.history),
        "A's takeover loads what D's restart loads: {name}"
    );
    assert_eq!(
        (sweeps(&takeover), takeover.logs[0].as_str()),
        (
            sweeps(&restart),
            "start ready host report register preempt report"
        ),
        "A registers, preempts D and serves what D's restart serves: {name}"
    );
}

#[test]
fn the_next_recovery_serves_what_the_successor_served_behind_each_journal_act_of_a_readmitted_owner()
 {
    let journal = [
        Row::of(&[F9]),
        Row::of(&SEVEN),
        Row::of(&DROPS),
        Row::of(&[Act::Refill(1, 0)]),
        Row::of(&[Act::Refill(1, 1)]),
        covered(2, 0, &[Act::Refill(2, 1)]),
        covered(2, 5, &[Act::Refill(2, 6)]),
        covered(5, 0, &[F9]),
        lived(false, &[F9, Act::Clocked(2_000)]),
        lived(false, &[Act::Drop(1), Act::Clocked(2_000)]),
    ];
    for row in journal {
        let (name, shown) = seen(row);
        assert!(
            shown.changed.1 > 0,
            "premise: C's act wrote a journal block inside its recorded suffix: {name}"
        );
        assert_eq!(
            (moved(&name, &shown), &shown.history),
            ((Vec::new(), Vec::new()), &Ok(4)),
            "the recovery serves what D served: {name}"
        );
    }
}

/// `row` with D's registration standing through C's acts: the conflict withdraws C, the media keeps its bytes and
/// each recovery serves what D served.
fn changes_no_unit_beside_the_registration(row: Row) {
    let held = Row {
        exit: Exit::Held,
        ..row
    };
    let (name, shown) = seen(held);
    assert!(shown.writes > 0, "C's write reaches the device: {name}");
    assert_eq!(
        (
            shown.changed,
            shown.state.as_str(),
            moved(&name, &shown),
            &shown.history,
            &shown.ownership
        ),
        (
            (0, 0, 0),
            "Withdrawn",
            (Vec::new(), Vec::new()),
            &Ok(4),
            &Ok(())
        ),
        "the conflict withdraws C, the media keeps its bytes and the recovery serves what D served: {name}"
    );
}

#[test]
fn control_with_the_successors_registration_standing_the_same_acts_change_no_unit() {
    let rows: [&'static [Act]; 3] = [&[F9, F10], &DROPS, &[Act::Stage]];
    for acts in rows {
        changes_no_unit_beside_the_registration(captured(acts));
    }
}

/// The rounds a readmitted owner's duties turn under the platform clock.
const TURNS: u64 = 2_000;

/// The history in which the readmitted owner publishes fill 9 and its duties turn under the platform clock: the
/// volume's tick writes the fill's block, the duties exit `Deposed` at their next record view, and the recovery
/// serves what D served.
fn reads_no_block_the_tick_wrote() {
    let (name, shown) = seen(lived(false, &[F9, Act::Clocked(TURNS)]));
    assert_eq!(
        (
            shown.acts[1].as_str(),
            shown.state.as_str(),
            shown.changed,
            moved(&name, &shown),
            &shown.history
        ),
        (
            "clocked: 117 turns, exit Some(Deposed)",
            "Withdrawn",
            (0, 1, 1),
            (Vec::new(), Vec::new()),
            &Ok(4)
        ),
        "the tick writes the fill's block, the duties' next record view ends C, and the recovery reads no \
         block of it: {name}"
    );
}

#[test]
fn the_volumes_flush_writes_a_readmitted_owners_block_ahead_of_its_duties_exit_and_the_recovery_reads_none()
 {
    let (name, sibling) = seen(lived(false, &[]));
    assert_eq!(
        (moved(&name, &sibling), &sibling.history),
        ((Vec::new(), Vec::new()), &Ok(4)),
        "with C stopped the recovery serves what D served: {name}"
    );
    reads_no_block_the_tick_wrote();
    let (name, shown) = seen(lived(false, &[Act::Drop(1), Act::Clocked(TURNS)]));
    assert_eq!(
        (
            shown.acts[1].as_str(),
            shown.changed,
            moved(&name, &shown),
            &shown.history
        ),
        (
            "clocked: 4 turns, exit Some(Deposed)",
            (0, 1, 0),
            (Vec::new(), Vec::new()),
            &Ok(4)
        ),
        "the tick writes the removal's block ahead of the refused coverage write, and the recovery keeps the \
         object; a tenure that takes its journal blocks again exits at the fourth turn, and one that takes them \
         once at the fifth: {name}"
    );
    let turning: &'static [Act] = &[F9, Act::Turn(TURNS)];
    let waiting = Row {
        owing: false,
        ..lived(false, turning)
    };
    let (name, shown) = seen(waiting);
    assert_eq!(
        (
            shown.acts[1].as_str(),
            shown.changed,
            moved(&name, &shown),
            &shown.history
        ),
        (
            "turn: 128 turns, exit Some(Deposed)",
            (0, 0, 1),
            (Vec::new(), Vec::new()),
            &Ok(4)
        ),
        "under the stage's standing platform clock the fill's payload unit is C's one write, and the start \
         C's time ceiling asks waits for the record view that ends C: {name}"
    );
    let (name, shown) = seen(lived(false, turning));
    assert_eq!(
        (
            shown.acts[1].as_str(),
            shown.changed,
            moved(&name, &shown),
            &shown.history
        ),
        (
            "turn: 117 turns, exit Some(Deposed)",
            (2, 1, 1),
            (Vec::new(), Vec::new()),
            &Ok(4)
        ),
        "C's tenure takes its slots again, so its start with a publication owed finds a slot and goes on \
         the views it holds: the pass seals the fill's block and writes two units of slot 0 ahead of the view \
         that ends C, with no Publish, and the recovery reads the record's slot 1 and none of them: {name}"
    );
    changes_no_unit_beside_the_registration(lived(false, turning));
    let idle = Row {
        owing: false,
        ..lived(false, &[Act::Clocked(TURNS)])
    };
    let (name, shown) = seen(idle);
    assert_eq!(
        (shown.acts[0].as_str(), shown.writes),
        ("clocked: 129 turns, exit Some(Deposed)", 0),
        "the duties start no pass and write nothing ahead of their record view: {name}"
    );
    let (name, shown) = seen(lived(false, &[Act::Clocked(TURNS)]));
    assert_eq!(
        (
            shown.acts[0].as_str(),
            shown.writes,
            shown.changed,
            moved(&name, &shown),
            &shown.history
        ),
        (
            "clocked: 118 turns, exit Some(Deposed)",
            2,
            (2, 0, 0),
            (Vec::new(), Vec::new()),
            &Ok(4)
        ),
        "with a publication owed the pass writes two units of slot 0 ahead of the record view, and the \
         recovery reads the record's slot 1: {name}"
    );
    let (name, shown) = seen(lived(true, &[F9, Act::Clocked(TURNS)]));
    assert_eq!(
        (shown.changed, moved(&name, &shown), &shown.history),
        ((0, 1, 1), (Vec::new(), Vec::new()), &Ok(4)),
        "behind D's checkpoint the load leaves C's block unread: {name}"
    );
}

/// The history rows' rule for an entry a recovery installs that no cut of the history captured.
const RESTORED: &str = "a recovery restored an entry its cut never captured";

/// Five histories in which the closed end decides what the recovery serves, each run once under the replay's
/// planted `OpenTail`, which reads C's suffix over its recorded range. Each fails at its own assertion of what the
/// recovery serves, with the record of C's block applied: C's fill restored behind D's restart, behind a third
/// host's takeover and from the block the volume's tick wrote, the object of C's held INVALIDATE lost, and C's
/// replacement served in place of the cut's version.
#[test]
fn control_with_the_closed_suffix_read_the_next_recovery_applies_a_readmitted_owners_blocks() {
    let restored = format!("Err({RESTORED:?}))");
    let lost = format!("Err({LOST:?}))");
    let runs: [(fn(), &str, String); 5] = [
        (
            || installs_no_fill_of_the_interval(&[F9]),
            "the recovery installs no fill of the interval and serves what D served",
            format!("left: (([(9, 9)], []), 6, [], {restored}"),
        ),
        (
            applies_no_held_removal,
            "an INVALIDATE C held and never acknowledged lands in a block and removes no entry D served",
            format!("left: ((0, 1, 0), ([], [(1, 1)]), {lost}"),
        ),
        (
            || applies_no_replacement(&[Act::Refill(1, 1)]),
            "C's replacement of an object of the cut lands, and the recovery serves the cut's version",
            format!("left: ((0, 1, 1), ([(1, 111)], [(1, 1)]), {restored}"),
        ),
        (
            || _ = serves_what_d_served_behind_a_fill_and_a_held_removal(Exit::Successor),
            "the first recovery behind the interval serves what D served",
            format!("left: ((0, 1, 1), ([(9, 9)], [(1, 1)]), {lost}"),
        ),
        (
            reads_no_block_the_tick_wrote,
            "the recovery reads no block of it",
            format!("(0, 1, 1), ([(9, 9)], []), {restored}"),
        ),
    ];
    for (run, witness, reads) in runs {
        let failed = failure_under(DeltaReplayPlant::OpenTail, run);
        assert!(
            failed.contains(witness) && failed.contains(&reads),
            "under the replay's plant OpenTail the history fails at its assertion that {witness}, reading \
             \"{reads}\": {failed}"
        );
    }
}
