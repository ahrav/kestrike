//! Histories of a held device write whose bytes land after the successor's fence.
//!
//! Owner C dies with one write outstanding, as in the parent's `Lost` arm. The test copies the bytes of that write
//! onto its device unit after the fresh host D took the shard over. END-foreign is the premise that D's preempt
//! ends such a write. A post-fence landing violates that premise. A history records the load and GETs of D and
//! of D's same-host restart.

use super::*;
use crate::failover::restart;
use crate::failover::takeover::tests::holder_of;
use crate::storage::RecoveryReport;

/// The landing time relative to D's takeover and D's warm load.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Point {
    /// The write stays lost, as in the parent's `Lost` arm.
    Never,
    /// The landing follows D's takeover and precedes D's attach.
    Ahead,
    /// The landing follows D's warm load and D's first sweep.
    Behind,
}

/// Each `Row` specifies one test history.
#[derive(Clone, Copy, Debug)]
struct Row {
    kind: Kind,
    point: Point,
    /// When true, D's suffix open certifies the ends that D's load offers, as the serving duties' open does.
    /// When false, the open passes an empty list of ends, as `Serving::open_suffix` does.
    certify: bool,
    /// `Some(n)` selects object `n` for INVALIDATE before the landing; `Tenured::acknowledged` records the
    /// outcome.
    invalidate: Option<u8>,
    fills: &'static [u8],
    capture: bool,
}

/// The answers of one pass of GETs over every object the history knows.
#[derive(Debug, Default, Clone, PartialEq, Eq)]
struct Sweep {
    hits: Vec<u8>,
    inexact: Vec<u8>,
    missed: Vec<u8>,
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
                sweep.hits.push(*n);
            }
            Answer::Missing => sweep.missed.push(*n),
            Answer::Unreadable(_) => sweep.unreadable.push(*n),
            _ => sweep.refused.push(*n),
        }
    }
    for answers in [
        &mut sweep.hits,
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

#[derive(Debug, Clone)]
struct Tenured {
    outcome: MetadataOutcome,
    report: RecoveryReport,
    ends: Vec<(u64, u64)>,
    sweeps: Vec<Sweep>,
    /// `Some(true)` when the owner acknowledged the row's INVALIDATE.
    acknowledged: Option<bool>,
}

#[derive(Debug)]
struct Shown {
    unit: u32,
    lsn: Option<u64>,
    /// True when the landing changed the bytes of the picked unit.
    changed: bool,
    /// C's session.
    session: u64,
    lost: Vec<(u8, Option<u32>)>,
    filled: Vec<(u8, Option<u32>)>,
    named: Option<NamedCheckpoint>,
    d: Tenured,
    /// The tenure of D's same-host restart, or that restart's refusal as text.
    again: Result<Tenured, String>,
    judged: Result<usize, String>,
}

impl Row {
    fn of(kind: Kind, point: Point) -> Self {
        Self {
            kind,
            point,
            certify: true,
            invalidate: None,
            fills: &[],
            capture: false,
        }
    }
}

fn land(world: &World, unit: u32, late: &[u8]) -> bool {
    let mut changed = false;
    for (at, bytes) in late.chunks(IO_UNIT).enumerate() {
        let unit = unit + at as u32;
        changed |= world.unit(unit) != bytes;
        world.land(unit, bytes);
    }
    changed
}

fn open_certifying(serving: &Serving<'_>, records: &Shared, ends: &[(u64, u64)]) -> bool {
    use crate::storage::checkpoint::{PossiblyNamed, WriteRefused, open_suffix};
    let mut host = store_client(records);
    let key = crate::storage::store::Key::Shard(serving.shard);
    let read = (host.read::<ShardRecord>(key)).expect("premise: the shard record reads");
    let record = *read.value();
    let session =
        crate::net::ownership::session_of(record.generation.get() as u32, record.attempts * 2);
    let mut possible = PossiblyNamed::new((serving.shard, session), layout(), record.checkpoint);
    let own = crate::failover::retire::Target::of(&record);
    let opened = open_suffix(
        &mut host,
        &mut possible,
        (read, own),
        (serving.storage, ends),
        suffix_bounds(),
    );
    match opened {
        Ok((_, opened)) => opened,
        Err(WriteRefused::Chain) => false,
        Err(refused) => panic!("premise: the suffix reservation: {refused:?}"),
    }
}

fn restart_of(world: &World, host: Host) -> Result<Restarted, restart::Refused> {
    let (mut card, local) = world.host(host);
    let restarted = restart_tests::restart_of(shard(), holder_of(host)).run(
        &mut store_client(&world.records),
        &local,
        &mut card,
    );
    if let Ok(restarted) = &restarted {
        world.fence(restarted);
    }
    restarted
}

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

fn published(world: &mut World, serving: &mut Serving<'_>) {
    use crate::host::duties::Periods;
    use crate::host::duties::capture_tests::policy_bounded;
    let view_us = 256 * ROUND_US;
    let periods = Periods::new(&world.bounds, view_us, view_us, (1, ROUND_US));
    let ceiling_ns = (serving.time() + 12 * ROUND_US) * 1_000;
    let mut duties = capturing_duties(
        serving,
        d_host(),
        store_client(&world.records),
        (
            periods.expect("premise: periods the world's bounds admit"),
            policy_bounded(ceiling_ns, 1 << 12),
        ),
    );
    let tenure = serving.tenure;
    let session = crate::net::ownership::session_of(tenure.g as u32, tenure.a as u32);
    for _ in 0..4096 {
        let now = serving.step();
        let exit = duties.turn(&mut serving.owner, now);
        assert_eq!(exit, None, "premise: D's duties keep the tenure serving");
        if (world.checkpoint_named()).is_some_and(|named| named.session == session) {
            world.note_capture(serving);
            return;
        }
    }
    panic!("premise: D's duties publish a checkpoint of D's session");
}

fn loaded(serving: &mut Serving<'_>, outcome: MetadataOutcome) -> Tenured {
    Tenured {
        outcome,
        report: serving.owner.recovery_report(),
        ends: serving.owner.certified().unwrap_or_default(),
        sweeps: Vec::new(),
        acknowledged: None,
    }
}

fn read_sweep(world: &mut World, serving: &mut Serving<'_>, tenured: &mut Tenured) {
    let from = world.events.len();
    serving.read_all(world);
    tenured.sweeps.push(sweep(world, from));
}

fn run(row: Row, pick: Pick) -> Shown {
    let kind = row.kind;
    let mut world = World::new(4, false);
    let (taken, _) = world.takeover(c_host());
    let taken = taken.expect("premise: C's takeover");
    let session = taken.session().get();
    let owner = |world: &mut World, serving: &mut Serving<'_>, outcome: MetadataOutcome| {
        assert_eq!(outcome, MetadataOutcome::Open, "premise: C loads warm");
        let opened = serving.open_suffix(&world.records);
        assert!(opened, "premise: C's suffix opens");
        for _ in 0..pick.rounds {
            serving.step();
        }
        let (unit, lsn) = match kind {
            Kind::Journal => journal(world, serving, Arm::Lost, pick),
            Kind::Checkpoint => (checkpoint(world, serving, Arm::Lost, pick), None),
            Kind::Payload => (payload(world, serving, Arm::Lost), None),
        };
        let held = serving.control.held();
        let [command] = held.as_slice() else {
            panic!("premise: C dies with one held write");
        };
        let late = serving.control.submitted(command.token);
        let late = late.expect("premise: the held write carries its bytes");
        let lost = payloads(serving, &[5, 6, 7]);
        (unit, lsn, late, lost)
    };
    let (unit, lsn, late, lost) = serve(&mut world, taken, Source::Named, owner);
    assert_eq!(
        late.len() % IO_UNIT,
        0,
        "premise: the held write covers whole units"
    );

    world.designate_fresh();
    let (taken, _) = world.takeover(d_host());
    let taken = taken.expect("premise: D's takeover");
    let ahead = row.point == Point::Ahead && land(&world, unit, &late);
    let successor = |world: &mut World, serving: &mut Serving<'_>, outcome: MetadataOutcome| {
        let mut tenured = loaded(serving, outcome);
        if outcome != MetadataOutcome::Open {
            return (tenured, false, Vec::new());
        }
        if row.capture {
            published(world, serving);
        } else {
            let opened = if row.certify {
                open_certifying(serving, &world.records, &tenured.ends)
            } else {
                serving.open_suffix(&world.records)
            };
            assert!(opened, "premise: D's suffix opens");
        }
        read_sweep(world, serving, &mut tenured);
        for n in row.fills {
            let published = serving.fill(world, *n);
            assert!(published, "premise: D publishes fill {n}");
        }
        let filled = payloads(serving, row.fills);
        if let Some(n) = row.invalidate {
            let held = hold(serving, n);
            assert!(held.is_ok(), "premise: D holds the INVALIDATE: {held:?}");
            let mut client = store_client(&world.records);
            tenured.acknowledged = Some(publish(world, serving, n, &mut client));
        }
        let behind = row.point == Point::Behind && land(world, unit, &late);
        read_sweep(world, serving, &mut tenured);
        if !row.capture {
            serving.capture_pass();
        }
        serving.run_until_quiet();
        for n in row.fills {
            let joined = world.join_fill(serving, *n);
            assert!(joined, "premise: D's fill {n} is resident at D's end");
        }
        (tenured, behind, filled)
    };
    let (d, behind, filled) = serve(&mut world, taken, Source::Named, successor);

    let again = match restart_of(&world, d_host()) {
        Ok(restarted) => {
            let restarted_tenure =
                |world: &mut World, serving: &mut Serving<'_>, outcome: MetadataOutcome| {
                    let mut tenured = loaded(serving, outcome);
                    if outcome == MetadataOutcome::Open {
                        read_sweep(world, serving, &mut tenured);
                    }
                    tenured
                };
            Ok(serve(
                &mut world,
                restarted,
                Source::Named,
                restarted_tenure,
            ))
        }
        Err(refused) => Err(format!("{refused:?}")),
    };
    let named = world.checkpoint_named();
    let judged = match world.judged() {
        Ok(accounts) => Ok(accounts.len()),
        Err(verdict) => Err(match verdict.violated() {
            Some((_, rule)) => rule.to_string(),
            None => format!("{verdict:?}"),
        }),
    };
    Shown {
        unit,
        lsn,
        changed: ahead || behind,
        session,
        lost,
        filled,
        named,
        d,
        again,
        judged,
    }
}

fn told(tenured: &Tenured) -> String {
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

fn line(root: u64, row: Row, shown: &Shown) -> String {
    let again = match &shown.again {
        Ok(tenured) => told(tenured),
        Err(refused) => format!("refused {refused}"),
    };
    format!(
        "late-landing: root {root}: {:?} {:?} certify {} invalidate {:?} fills {:?} capture {}: unit {} lsn {:?} \
         changed {} lost {:?} filled {:?} named {:?} | D: {} | restart: {} | judged {:?}",
        row.kind,
        row.point,
        row.certify,
        row.invalidate,
        row.fills,
        row.capture,
        shown.unit,
        shown.lsn,
        shown.changed,
        shown.lost,
        shown.filled,
        shown
            .named
            .map(|named| (named.slot, named.session, named.units)),
        told(&shown.d),
        again,
        shown.judged
    )
}

const RESTORED: &str = "a recovery restored an entry its cut never captured";
const LOST: &str = "a retained entry outside every damage set was lost on host loss";

fn lost_fills(root: u64) -> &'static [u8] {
    &FILLS[Pick::of(root, Kind::Journal).among(BLOCKS)..]
}

fn kept(root: u64) -> Vec<u8> {
    let below = Pick::of(root, Kind::Journal).among(BLOCKS);
    (1..=4).chain(FILLS[..below].iter().copied()).collect()
}

fn sorted(objects: impl IntoIterator<Item = u8>) -> Vec<u8> {
    let mut objects: Vec<u8> = objects.into_iter().collect();
    objects.sort_unstable();
    objects.dedup();
    objects
}

fn seen(root: u64, row: Row) -> (String, Shown) {
    let shown = run(row, Pick::of(root, row.kind));
    let name = line(root, row, &shown);
    println!("{name}");
    assert_eq!(
        shown.changed,
        row.point != Point::Never,
        "premise: a landing changes the picked unit's bytes: {name}"
    );
    let restart = shown.again.iter().flat_map(|again| &again.sweeps);
    for sweep in shown.d.sweeps.iter().chain(restart) {
        assert!(
            sweep.inexact.is_empty(),
            "every hit returns its label's exact bytes: {name}"
        );
    }
    (name, shown)
}

fn restarted(name: &str, shown: &Shown) -> Tenured {
    match &shown.again {
        Ok(again) => again.clone(),
        Err(refused) => panic!("premise: D's restart reaches its tenure: {refused}: {name}"),
    }
}

#[test]
fn a_journal_block_landed_after_the_successors_load_is_replayed_by_the_next_recovery() {
    for root in PINNED {
        let (lost, kept) = (lost_fills(root).to_vec(), kept(root));
        let (name, never) = seen(root, Row::of(Kind::Journal, Point::Never));
        let again = restarted(&name, &never);
        assert_eq!(
            (
                &again.sweeps[0].hits,
                &again.sweeps[0].missed,
                &never.judged
            ),
            (&kept, &lost, &Ok(3)),
            "a block that never lands stays missing at D's restart: {name}"
        );
        for certify in [true, false] {
            let row = Row {
                certify,
                ..Row::of(Kind::Journal, Point::Behind)
            };
            let (name, behind) = seen(root, row);
            assert_eq!(
                (&behind.d.sweeps[0], &behind.d.sweeps[1]),
                (&never.d.sweeps[0], &never.d.sweeps[1]),
                "D answers the block's fills missing before and after the landing: {name}"
            );
            let again = restarted(&name, &behind);
            assert_eq!(
                (
                    again.outcome,
                    again.sweeps[0].hits.clone(),
                    again.sweeps[0].missed.clone(),
                    again.report.warm.installed
                ),
                (MetadataOutcome::Open, (1..=7).collect(), Vec::new(), 7),
                "D's restart replays the landed block and serves its fills: {name}"
            );
            assert_eq!(
                behind.judged,
                Err(RESTORED.to_string()),
                "the history ends in the rule for an entry outside the cut: {name}"
            );
        }
    }
}

#[test]
fn a_journal_block_landed_before_the_successors_load_is_read_whole_by_that_load() {
    for root in PINNED {
        let (name, ahead) = seen(root, Row::of(Kind::Journal, Point::Ahead));
        let again = restarted(&name, &ahead);
        for tenured in [&ahead.d, &again] {
            assert_eq!(
                (
                    tenured.sweeps[0].hits.clone(),
                    tenured.report.warm.installed
                ),
                ((1..=7).collect(), 7),
                "D's load and its restart's load replay the landed block: {name}"
            );
        }
        assert_eq!(ahead.judged, Err(RESTORED.to_string()), "{name}");
    }
}

#[test]
fn an_invalidate_the_successor_acknowledged_omits_the_landed_blocks_fill_at_the_next_recovery() {
    for root in PINNED {
        let row = Row {
            invalidate: Some(7),
            ..Row::of(Kind::Journal, Point::Behind)
        };
        let (name, shown) = seen(root, row);
        assert_eq!(
            shown.d.acknowledged,
            Some(true),
            "premise: D acknowledges the INVALIDATE: {name}"
        );
        let again = restarted(&name, &shown);
        assert_eq!(
            (
                again.report.warm.omitted,
                again.sweeps[0].missed.clone(),
                again.sweeps[0].hits.clone()
            ),
            (1, vec![7], (1..=6).collect()),
            "D's restart omits the covered fill and serves the block's other fills: {name}"
        );
    }
}

#[test]
fn a_landed_blocks_fill_whose_payload_unit_the_successor_reused_stays_missing() {
    for root in PINNED {
        for fills in [&[8u8][..], &[8, 9, 10]] {
            let row = Row {
                fills,
                ..Row::of(Kind::Journal, Point::Behind)
            };
            let (name, shown) = seen(root, row);
            let again = restarted(&name, &shown);
            let reused = |n: &u8| {
                let unit = (shown.lost.iter().find(|(of, _)| of == n)).and_then(|(_, unit)| *unit);
                unit.is_some() && shown.filled.iter().any(|(_, at)| *at == unit)
            };
            let lost = lost_fills(root);
            let missing: Vec<u8> = lost.iter().copied().filter(reused).collect();
            let replayed = lost.iter().copied().filter(|n| !reused(n));
            let served = sorted(
                kept(root)
                    .into_iter()
                    .chain(fills.iter().copied())
                    .chain(replayed),
            );
            assert_eq!(
                (&again.sweeps[0].hits, &again.sweeps[0].missed),
                (&served, &missing),
                "D's restart serves D's fills and misses each landed fill whose unit D reused: {name}"
            );
            let judged = if missing.len() == lost.len() {
                Ok(3)
            } else {
                Err(RESTORED.to_string())
            };
            assert_eq!(shown.judged, judged, "{name}");
        }
    }
}

#[test]
fn a_checkpoint_unit_landed_on_the_successors_published_slot_fails_at_the_next_load() {
    for root in PINNED {
        for point in [Point::Never, Point::Ahead] {
            let row = Row {
                capture: true,
                ..Row::of(Kind::Checkpoint, point)
            };
            let (name, shown) = seen(root, row);
            let again = restarted(&name, &shown);
            assert_eq!(
                (
                    again.outcome,
                    again.report.warm.failed_units,
                    again.sweeps[0].hits.clone(),
                    shown.judged
                ),
                (MetadataOutcome::Open, 0, vec![1, 2, 3, 4], Ok(3)),
                "D's restart loads the checkpoint D published: {name}"
            );
        }
        let row = Row {
            capture: true,
            ..Row::of(Kind::Checkpoint, Point::Behind)
        };
        let (name, shown) = seen(root, row);
        let named = shown.named.expect("premise: the record names a checkpoint");
        let first = layout().prefix_unit(named.slot, 0);
        let first = first.expect("premise: the named slot lies in the layout") as u32;
        assert!(
            named.session != shown.session && (first..first + named.units).contains(&shown.unit),
            "premise: the landing hits a unit of the checkpoint D published: {name}"
        );
        assert_eq!(
            (&shown.d.sweeps[1], shown.d.sweeps[1].hits.clone()),
            (&shown.d.sweeps[0], vec![1, 2, 3, 4]),
            "D serves every object before and after the landing: {name}"
        );
        let again = restarted(&name, &shown);
        assert_eq!(
            again.report.warm.failed_units, 1,
            "the landed unit fails: {name}"
        );
        if shown.unit == first {
            assert_eq!(
                (again.outcome, again.sweeps[0].hits.clone(), shown.judged),
                (MetadataOutcome::Open, vec![1, 2, 3, 4], Ok(3)),
                "the load opens over the data unit and serves every object: {name}"
            );
        } else {
            assert_eq!(
                (
                    again.outcome,
                    format!("{:?}", again.report.warm.cause),
                    again.sweeps.len(),
                    shown.judged
                ),
                (
                    MetadataOutcome::Unloadable(LoadRefusal::StaleWrite),
                    "Some(Saved)".to_string(),
                    0,
                    Err(LOST.to_string())
                ),
                "the load refuses the slot and serves nothing: {name}"
            );
        }
    }
}

#[test]
fn a_payload_unit_landed_on_the_successors_fill_ends_that_fill_with_no_byte_served() {
    for root in PINNED {
        for (fill, missed) in [(8u8, true), (FILL, false)] {
            let fills: &'static [u8] = if fill == 8 { &[8] } else { &[FILL] };
            let (name, never) = seen(
                root,
                Row {
                    fills,
                    ..Row::of(Kind::Payload, Point::Never)
                },
            );
            assert!(
                never.d.sweeps[1].hits.contains(&fill) && never.judged == Ok(3),
                "D serves its fill where the write never lands: {name}"
            );
            let (name, shown) = seen(
                root,
                Row {
                    fills,
                    ..Row::of(Kind::Payload, Point::Behind)
                },
            );
            assert_eq!(
                shown.filled,
                [(fill, Some(shown.unit))],
                "premise: D's fill takes the picked unit: {name}"
            );
            let again = restarted(&name, &shown);
            for sweep in [&shown.d.sweeps[1], &again.sweeps[0]] {
                let ended = if missed {
                    &sweep.missed
                } else {
                    &sweep.unreadable
                };
                assert!(
                    sweep.hits == [1, 2, 3, 4] && ended.contains(&fill),
                    "D and its restart serve the checkpoint's objects and no byte of the fill: {name}"
                );
            }
            assert_eq!(
                shown.judged,
                Err(crate::oracle::NEVER_SERVED.to_string()),
                "{name}"
            );
        }
    }
}

#[test]
fn a_landing_on_a_unit_no_tenure_names_changes_no_load_and_no_answer() {
    for root in PINNED {
        for kind in [Kind::Checkpoint, Kind::Payload] {
            let (_, never) = seen(root, Row::of(kind, Point::Never));
            let never_again = restarted("the sibling", &never);
            for point in [Point::Ahead, Point::Behind] {
                let (name, shown) = seen(root, Row::of(kind, point));
                let again = restarted(&name, &shown);
                assert_eq!(
                    (
                        &shown.d.sweeps,
                        &again.sweeps,
                        again.outcome,
                        again.report.warm.installed,
                        again.report.warm.failed_units,
                        &shown.judged
                    ),
                    (
                        &never.d.sweeps,
                        &never_again.sweeps,
                        never_again.outcome,
                        never_again.report.warm.installed,
                        0,
                        &Ok(3)
                    ),
                    "the loads and the answers are the sibling's: {name}"
                );
            }
        }
    }
}

struct ClosedTail;

impl ClosedTail {
    fn set() -> Self {
        crate::storage::DELTA_REPLAY_CLOSED_TAIL.with(|closed| closed.set(true));
        Self
    }
}

impl Drop for ClosedTail {
    fn drop(&mut self) {
        crate::storage::DELTA_REPLAY_CLOSED_TAIL.with(|closed| closed.set(false));
    }
}

#[test]
fn a_checkpoint_the_successor_published_ends_the_replay_of_the_landed_block() {
    for root in PINNED {
        let row = Row {
            capture: true,
            ..Row::of(Kind::Journal, Point::Behind)
        };
        let (name, shown) = seen(root, row);
        assert!(
            shown
                .named
                .is_some_and(|named| named.session != shown.session),
            "premise: the record names a checkpoint D published: {name}"
        );
        let again = restarted(&name, &shown);
        assert_eq!(
            (
                &again.sweeps[0].hits,
                &again.sweeps[0].missed,
                &shown.judged
            ),
            (&kept(root), &lost_fills(root).to_vec(), &Ok(3)),
            "D's restart loads D's checkpoint and leaves the landed block unread: {name}"
        );
    }
}

#[test]
fn a_replay_closed_at_the_certified_end_leaves_the_landed_block_unread() {
    let _closed = ClosedTail::set();
    for root in PINNED {
        let fills: &'static [u8] = &[8];
        for row in [
            Row::of(Kind::Journal, Point::Behind),
            Row {
                invalidate: Some(7),
                ..Row::of(Kind::Journal, Point::Behind)
            },
            Row {
                fills,
                ..Row::of(Kind::Journal, Point::Behind)
            },
        ] {
            let (name, shown) = seen(root, row);
            let again = restarted(&name, &shown);
            let served = sorted(kept(root).into_iter().chain(row.fills.iter().copied()));
            assert_eq!(
                (
                    &again.sweeps[0].hits,
                    &again.sweeps[0].missed,
                    again.report.warm.omitted,
                    &shown.judged
                ),
                (&served, &lost_fills(root).to_vec(), 0, &Ok(3)),
                "D's restart serves what D served and the history passes: {name}"
            );
        }
    }
}

#[test]
fn a_replay_closed_at_an_end_the_successor_left_uncertified_loses_the_blocks_its_load_read() {
    let _closed = ClosedTail::set();
    for root in PINNED {
        let row = Row {
            certify: false,
            ..Row::of(Kind::Journal, Point::Behind)
        };
        let (name, shown) = seen(root, row);
        assert_eq!(
            shown.d.sweeps[1].hits,
            kept(root),
            "premise: D serves the fills of C's durable blocks: {name}"
        );
        let again = restarted(&name, &shown);
        let judged = if kept(root).len() > 4 {
            Err(LOST.to_string())
        } else {
            Ok(3)
        };
        assert_eq!(
            (&again.sweeps[0].hits, &shown.judged),
            (&vec![1, 2, 3, 4], &judged),
            "D's restart reads C's suffix to the end C certified, its start: {name}"
        );
    }
}
