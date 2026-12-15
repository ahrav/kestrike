//! Takeover histories of a device write that is outstanding when its owner is killed, judged by the history oracle
//! and by what the successor's recovery read.
//!
//! The property is the one the obligation record
//! `a-takeover-reads-the-same-checkpoint-and-journal-behind-a-write-held-at-the-owners-kill` states: a device write
//! of a tenure's own that completes late or is lost with its owner leaves unchanged what a recovery reads, the
//! checkpoint the store names and the journal above its cut, save the held operation, which the recovery reads whole
//! or not at all.
//!
//! The history. Tenure A leaves objects 1 to 4 in its checkpoint and is lost. C takes the shard over, loads warm,
//! opens its suffix and serves: C is the owner. One of its device writes is the picked write: a journal block, a
//! checkpoint unit or a payload unit ([`Kind`]). The kill is the end of C's `serve` call, where the owner and its
//! volume drop with no close and no quiesce. The reconciler then designates a fresh host D, whose takeover is the
//! fence, so a write lands ahead of the fence when its bytes move before C's `serve` call returns. D loads warm and
//! reads every object. No tenure of the history runs a Publish: the capturing tenure wrote the named checkpoint by
//! its own unit commands and the world wrote the record that names it.
//!
//! Each kind runs three arms ([`Arm`]). `Completed`, the sibling, holds nothing: the picked write ends written and
//! the device is quiet at the kill. `Landed` holds the picked write with the simulated device's `hold` and, as the
//! owner's last act, moves its bytes with the device's direct `execute`, which posts no completion: the owner dies
//! with the write's terminal outstanding. `Lost` returns with the hold standing, so no byte moves. The killed owner
//! is never stepped behind D's fence, so the world's reservation script ends no command of it: the lost write ends
//! with the drop of the owner's volume and device.
//!
//! A root picks only where the hold falls ([`Pick`]): which write of the kind is the picked one, and how many rounds
//! the owner serves ahead of it. The world takes no root.
//!
//! The judgment. Every arm passes the world's judge, and its successor's load is clean: it ends open with no failed
//! and no unread unit, no suffix damage and nothing dropped or unread in the suffix. Every arm shows a completed
//! cut: the record names the capturing tenure's checkpoint, and the successor serves objects 1 to 4, which no suffix
//! record holds. Every hit returns its label's exact bytes. `Landed` and `Lost` serve what `Completed` serves, save
//! the held operation whole or absent. A journal block that is lost ends the suffix's unflushed tail: the fills
//! recorded in it answer missing, though each was acknowledged at its publication, which waits for no block. That is
//! the bound `SuffixLimits::uncertified` states and the recovery catalog's row `suffix-tail` applies, and no finding.
//! A checkpoint unit of a stage that never published changes nothing the successor serves. A payload unit of a fill
//! that never became ready leaves its key missing. On the media the picked unit holds the bytes the sibling's write
//! left, or, in `Lost`, the bytes it held when the owner activated.

use std::ops::Range;
use std::panic::{AssertUnwindSafe, catch_unwind};

use super::hold_order::{capture_pass, join, quiesce};
use super::*;
use crate::storage::UnitDone;
use crate::storage::checkpoint::{Checkpoint, PossiblyNamed, StagedCheckpoint};
use crate::storage::seeded::SplitMix64;
use crate::storage::warm_sim::{PREFIX, block_unit, layout};

/// The fills the owner publishes in the journal history: keys of no object of A's cut.
const FILLS: [u8; 3] = [5, 6, 7];
/// The payload history's fill: a key of no object of A's cut.
const FILL: u8 = 5;
/// The object of A's checkpoint whose payload unit takes the control's planted landing.
const VICTIM: u8 = 1;
/// The rounds the owner serves with the hold standing before its kill.
const HELD_ROUNDS: u64 = 8;
/// The roots the seeded test pins. Under the first, which the tests of one kind run, the journal history's picked
/// block is the second of two, so a lost block leaves a served fill below it.
const PINNED: [u64; 3] = [17, 20, 21];

/// The kind of the picked write.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Kind {
    /// A block of the owner's suffix, in the layout's delta region.
    Journal,
    /// A unit of a checkpoint the owner stages in a free slot and never publishes.
    Checkpoint,
    /// The one payload unit of a fill of a new key.
    Payload,
}

/// How the picked write ends at the owner's kill.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Arm {
    /// No hold: the write ends written and the device is quiet at the kill.
    Completed,
    /// The held write's bytes move as the owner's last act and its completion is never posted.
    Landed,
    /// The hold stands at the kill and no byte moves.
    Lost,
    /// The control's plant: the held write's bytes land on the payload unit of [`VICTIM`], a unit of the named
    /// checkpoint, with no damage row; the write's own unit takes no byte.
    Strayed,
}

/// Where a root puts the hold: the draw that picks the write among its kind's writes, and the rounds the owner
/// serves ahead of the picked write's operation.
#[derive(Clone, Copy, Debug)]
struct Pick {
    write: u64,
    rounds: u64,
}

impl Pick {
    /// `root`'s pick for `kind`: each kind reads its own two draws of the root's stream.
    fn of(root: u64, kind: Kind) -> Self {
        let mut draws = SplitMix64::new(root);
        for _ in 0..2 * kind as u32 {
            draws.next_u64();
        }
        Self {
            write: draws.next_u64(),
            rounds: draws.next_u64() % 8,
        }
    }

    /// The picked write among `count` writes of the kind.
    fn among(self, count: usize) -> usize {
        (self.write % count as u64) as usize
    }
}

/// What one arm's history showed.
struct Seen {
    /// The first device unit of the picked write, with its bytes when the owner activated and at the history's end.
    unit: u32,
    before: Vec<u8>,
    after: Vec<u8>,
    /// The LSN of the picked journal block; zero in the other kinds.
    lsn: u64,
    /// The owner's session.
    session: u64,
    /// Whether the store's record names the capturing tenure's checkpoint at the history's end.
    named: bool,
    /// The successor's load: its outcome, its report and the certified ends it offers.
    outcome: MetadataOutcome,
    report: crate::storage::RecoveryReport,
    ends: Vec<(u64, u64)>,
    /// The successor's GETs: each hit with its bytes, the hits whose bytes are not their label's, the misses, and
    /// the objects that ended any other way.
    hits: Vec<(u8, Vec<u8>)>,
    inexact: Vec<u8>,
    missed: Vec<u8>,
    unserved: Vec<u8>,
    /// The world's judgment of the whole history.
    judged: Result<Vec<Preserved>, Verdict>,
}

impl Seen {
    /// The objects the successor served, ascending.
    fn served(&self) -> Vec<u8> {
        let mut served: Vec<u8> = self.hits.iter().map(|(n, _)| *n).collect();
        served.sort_unstable();
        served
    }

    /// The certified end the successor's load offers for the owner's session.
    fn end(&self) -> Option<u64> {
        let own = self
            .ends
            .iter()
            .find(|(session, _)| *session == self.session);
        own.map(|(_, end)| *end)
    }
}

/// Runs one arm of `kind`'s history with the hold where `pick` puts it.
fn run(kind: Kind, arm: Arm, pick: Pick) -> Seen {
    let mut world = World::new(4, false);
    let found = world.a.media.borrow().clone();
    let (taken, _) = world.takeover(c_host());
    let taken = taken.expect("premise: C's takeover");
    let owner = |world: &mut World, serving: &mut Serving<'_>, outcome: MetadataOutcome| {
        assert_eq!(outcome, MetadataOutcome::Open, "premise: C loads warm");
        let opened = serving.open_suffix(&world.records);
        assert!(opened, "premise: C's suffix opens");
        for _ in 0..pick.rounds {
            serving.step();
        }
        let (unit, lsn) = match kind {
            Kind::Journal => journal(world, serving, arm, pick),
            Kind::Checkpoint => (checkpoint(world, serving, arm, pick), 0),
            Kind::Payload => (payload(world, serving, arm), 0),
        };
        (unit, lsn, session_of(serving))
    };
    let (unit, lsn, session) = serve(&mut world, taken, Source::Named, owner);

    // C's host is lost. The reconciler designates a fresh host, which takes the shard over and loads warm.
    world.designate_fresh();
    let (taken, _) = world.takeover(d_host());
    let taken = taken.expect("premise: D's takeover");
    let successor = tenure_of(taken.session().get());
    let loaded = |world: &mut World, serving: &mut Serving<'_>, outcome: MetadataOutcome| {
        let report = serving.owner.recovery_report();
        let ends = serving.owner.certified().unwrap_or_default();
        if outcome == MetadataOutcome::Open {
            serving.read_all(world);
        }
        (outcome, report, ends)
    };
    let (outcome, report, ends) = serve(&mut world, taken, Source::Named, loaded);
    let (mut hits, mut inexact) = (Vec::new(), Vec::new());
    let (mut missed, mut unserved) = (Vec::new(), Vec::new());
    for event in &world.events {
        match event {
            Event::Read {
                n, tenure, answer, ..
            } if *tenure == successor => match answer {
                Answer::Hit(label, bytes) => {
                    if *bytes != content(*n, *label) {
                        inexact.push(*n);
                    }
                    hits.push((*n, bytes.clone()));
                }
                Answer::Missing => missed.push(*n),
                _ => unserved.push(*n),
            },
            _ => {}
        }
    }
    let at = unit as usize * IO_UNIT;
    Seen {
        unit,
        before: found[at..at + IO_UNIT].to_vec(),
        after: world.unit(unit),
        lsn,
        session,
        named: world.checkpoint_named() == Some(world.a.named),
        outcome,
        report,
        ends,
        hits,
        inexact,
        missed,
        unserved,
        judged: world.judged(),
    }
}

/// The session of `serving`'s tenure.
fn session_of(serving: &Serving<'_>) -> u64 {
    serving.tenure.g << 32 | serving.tenure.a
}

/// The owner's last act in a held arm. It steps until a write whose first unit lies in `units` waits on its device,
/// holds that write, serves [`HELD_ROUNDS`] rounds with the hold standing and ends the write as `arm` states.
/// Returns the write's first device unit.
fn hold(world: &World, serving: &mut Serving<'_>, units: Range<u32>, arm: Arm) -> u32 {
    let mut held = serving.hold_write(units.clone());
    for _ in 0..4 {
        if held.is_some() {
            break;
        }
        serving.step();
        held = serving.hold_write(units.clone());
    }
    let (token, unit) = held.expect("premise: the picked write is ready on the owner's device");
    for _ in 0..HELD_ROUNDS {
        serving.step();
    }
    assert_eq!(
        serving.control.pending(),
        1,
        "premise: the held write alone waits on the owner's device"
    );
    match arm {
        Arm::Landed => serving.control.execute(token),
        Arm::Strayed => {
            let late = serving.control.submitted(token);
            let late = late.expect("premise: the held write carries its bytes");
            world.land(world.units(VICTIM).1, &late);
        }
        Arm::Lost => {}
        Arm::Completed => unreachable!("the sibling holds no write"),
    }
    unit
}

/// The owner publishes [`FILLS`], each acknowledged at its publication, and a capture pass seals their records in
/// one block or in two, as `pick` draws: the first fill alone in a block the owner writes, or none. The last block
/// is the picked write, which a tick stages behind the pass. The fills whose block reached the media join the
/// retained set; a fill of a lost block has no captured row. Returns the picked block's device unit and LSN.
fn journal(world: &mut World, serving: &mut Serving<'_>, arm: Arm, pick: Pick) -> (u32, u64) {
    let below = pick.among(2);
    for (at, n) in FILLS.into_iter().enumerate() {
        assert!(
            serving.fill(world, n),
            "premise: the owner publishes fill {n}"
        );
        if at < below {
            capture_pass(serving);
            quiesce(serving);
        }
    }
    let lsn = durable(serving);
    let unit = block_unit(lsn);
    capture_pass(serving);
    if arm == Arm::Completed {
        quiesce(serving);
        assert_eq!(durable(serving), lsn + 1, "premise: the block is durable");
    } else {
        let held = hold(world, serving, journal_units(), arm);
        assert_eq!(held, unit, "premise: the held write is block {lsn}'s");
        assert_eq!(durable(serving), lsn, "premise: the block is not durable");
    }
    let landed = if arm == Arm::Lost { below } else { FILLS.len() };
    for n in &FILLS[..landed] {
        join(world, serving, *n);
    }
    (unit, lsn)
}

/// The durable prefix of `serving`'s suffix: every block below it is written.
fn durable(serving: &Serving<'_>) -> u64 {
    let durable = serving.storage.with_suffix(|log| log.durable());
    durable.expect("premise: the capture mutex is free")
}

/// The device units of the layout's delta region, which hold the suffix blocks.
fn journal_units() -> Range<u32> {
    block_unit(0)..layout().units as u32
}

/// The device units of the layout's checkpoint slots.
fn slot_units() -> Range<u32> {
    let first = crate::failover::records::FIRST_SLOT_UNIT as u32;
    first..first + layout().slots * layout().slot_units
}

/// The pass driver. The owner starts a capture pass, walks its membership and stages the cut as a checkpoint in a
/// free slot, then writes and reads back the stage's units one command at a time, as the serving duties' pass does.
/// The picked write is the write of the unit `pick` draws; a held arm ends at it, and the sibling ends with every
/// unit read back equal. Every arm ends ahead of the Publish. Returns the picked unit's device unit.
fn checkpoint(world: &mut World, serving: &mut Serving<'_>, arm: Arm, pick: Pick) -> u32 {
    let (storage, session) = (serving.storage, session_of(serving));
    let named = restart_tests::shard_now(&world.records).checkpoint;
    let mut possible = PossiblyNamed::new((serving.shard, session), layout(), named);
    let counter = (storage.start_capture(layout().entries as usize, true, 1024))
        .expect("premise: the owner starts a capture pass");
    let mut entries = Vec::new();
    while (storage.capture_visit(counter, 64, |entry| entries.push(entry.clone())))
        .expect("premise: a capture batch")
        > 0
    {}
    entries.extend((storage.capture_saved(counter)).expect("premise: the pass's side list"));
    let checkpoint = Checkpoint {
        shard: serving.shard,
        session,
        capture: counter,
    };
    let write = crate::storage::device::BlockWrite::Atomic;
    assert_eq!(
        storage.block_write(),
        Some(write),
        "premise: the attached volume writes its metadata blocks whole"
    );
    let budget = EngineBudget::unlimited();
    let seal = (Crc32c::detect(), write);
    let mut staged = StagedCheckpoint::new(seal, &mut possible, (checkpoint, &entries), &budget)
        .expect("premise: the pass stages its checkpoint in a free slot");
    let units = staged.units().len() as u32;
    let picked = pick.among(units as usize) as u32;
    let unit = (layout().prefix_unit(staged.slot(), picked))
        .expect("premise: the picked unit lies in the reserved slot") as u32;
    for at in 0..units {
        let written = storage.submit_capture_unit(counter, || {
            (serving.owner).stage_unit_write(&possible, &mut staged, at)
        });
        assert_eq!(written, Ok(Ok(())), "premise: unit {at}'s write is staged");
        if at == picked && arm != Arm::Completed {
            let held = hold(world, serving, slot_units(), arm);
            assert_eq!(held, unit, "premise: the held write is unit {at}'s");
            return unit;
        }
        let done = unit_done(serving, &mut staged);
        assert!(
            matches!(done, UnitDone::Written { .. }),
            "premise: unit {at} is written: {done:?}"
        );
        let read = (serving.owner).stage_unit_read(&possible, (staged.slot(), at));
        assert_eq!(read, Ok(()), "premise: unit {at}'s read-back is staged");
        let done = unit_done(serving, &mut staged);
        assert!(
            matches!(done, UnitDone::Read { .. }) && staged.unit_verified(at),
            "premise: unit {at} reads back equal: {done:?}"
        );
    }
    serving.idle_device();
    unit
}

/// Serves rounds until the owner's one unit command ends; returns its result.
fn unit_done(serving: &mut Serving<'_>, staged: &mut StagedCheckpoint) -> UnitDone {
    for _ in 0..64 {
        serving.step();
        if let Some(done) = serving.owner.take_unit_for(staged) {
            return done;
        }
    }
    panic!("premise: the unit command ends within its rounds");
}

/// The owner takes a fill of [`FILL`]. The sibling publishes it, seals its record and runs until the block is
/// durable, and the fill joins the retained set. A held arm hands the owner the fill's bytes, whose one unit write
/// then waits on the device, and holds that write: the fill is never ready, published or acknowledged, and the
/// successor is asked for a key no tenure published. Returns the fill's payload unit.
fn payload<'w>(world: &mut World, serving: &mut Serving<'w>, arm: Arm) -> u32 {
    if arm == Arm::Completed {
        let published = serving.fill(world, FILL);
        assert!(published, "premise: the owner publishes the fill");
        capture_pass(serving);
        quiesce(serving);
        join(world, serving, FILL);
        return world.units(FILL).1;
    }
    let (key, sizes) = (object_key(FILL), (METADATA as usize, BODY as usize));
    let reserved = crate::storage::owner_fixture::reserve_at(
        serving.storage,
        &key,
        CacheVersion(0),
        sizes.0,
        sizes.1,
    );
    let mut fill = reserved.expect("premise: the owner reserves the fill");
    let bytes = content(FILL, first(FILL));
    let mut budget = WorkBudget::with_io(0, usize::MAX, usize::MAX);
    let taken = serving.owner.receive_fill(&mut fill, &bytes, &mut budget);
    let taken = taken.ok();
    assert_eq!(
        taken,
        Some(bytes.len()),
        "premise: the owner takes the fill"
    );
    let unit = hold(world, serving, PREFIX as u32..u32::MAX, arm);
    let ready = serving.owner.fill_progress(&fill).is_ready();
    assert!(!ready, "premise: the fill is never ready");
    world.objects.push(Object {
        n: FILL,
        units: None,
        later: None,
    });
    unit
}

/// Runs `kind`'s three arms under `root`'s pick and asserts what the arms of every kind share: a clean load, a
/// completed cut, exact bytes at every hit, the world's judge, and the picked unit's bytes on the media.
fn arms(kind: Kind, root: u64) -> [Seen; 3] {
    let pick = Pick::of(root, kind);
    let seen = [Arm::Completed, Arm::Landed, Arm::Lost].map(|arm| {
        let name = format!("{kind:?} {arm:?} under root {root}");
        let seen = run(kind, arm, pick);
        let warm = seen.report.warm;
        assert_eq!(
            seen.outcome,
            MetadataOutcome::Open,
            "{name}: the successor's load ends open: {warm:?}"
        );
        let lost = [
            u64::from(warm.failed_units),
            u64::from(warm.unread_units),
            u64::from(warm.suffix_damage),
            warm.suffix_dropped,
            warm.suffix_unread,
        ];
        assert_eq!(lost, [0; 5], "{name}: the load is clean: {warm:?}");
        assert!(
            seen.named,
            "{name}: the record names the capturing tenure's checkpoint"
        );
        let survivors = (1..=4).all(|n| seen.hits.iter().any(|(of, _)| *of == n));
        assert!(
            survivors,
            "{name}: the successor serves the objects of the named checkpoint: {:?}",
            seen.served()
        );
        assert!(
            seen.inexact.is_empty() && seen.unserved.is_empty(),
            "{name}: every hit returns its label's exact bytes and every GET hits or misses: {:?} {:?}",
            seen.inexact,
            seen.unserved
        );
        assert!(
            seen.judged.is_ok(),
            "{name}: the world's judge passes: {:?}",
            seen.judged
        );
        seen
    });
    let [completed, landed, lost] = &seen;
    assert_eq!(
        (landed.unit, lost.unit),
        (completed.unit, completed.unit),
        "{kind:?} under root {root}: every arm picks the same unit"
    );
    assert!(
        completed.after != completed.before && landed.after == completed.after,
        "{kind:?} under root {root}: the late write leaves the bytes the sibling's write left on unit {}",
        completed.unit
    );
    assert!(
        lost.after == lost.before,
        "{kind:?} under root {root}: the lost write moves no byte of unit {}",
        lost.unit
    );
    seen
}

/// The journal history under `root`. `Completed` and `Landed`: every fill is served and the load offers a
/// certified end past the picked block for the owner's session. `Lost`: the block ends the suffix's unflushed tail,
/// the fills recorded in it answer missing, the fill below it is served, and the load offers the block's LSN as the
/// certified end where a block below it is durable and no end otherwise.
fn journal_arms(root: u64) -> String {
    let [completed, landed, lost] = arms(Kind::Journal, root);
    let below = Pick::of(root, Kind::Journal).among(2);
    let block = completed.lsn;
    for (arm, whole) in [("Completed", &completed), ("Landed", &landed)] {
        assert_eq!(
            (whole.served(), &whole.missed, whole.report.warm.installed),
            ((1..=7).collect(), &Vec::new(), 7),
            "{arm} under root {root}: every fill is served"
        );
        assert_eq!(
            whole.end(),
            Some(block + 1),
            "{arm} under root {root}: a certified end past block {block} is offered"
        );
    }
    let kept = 4 + below as u8;
    assert_eq!(
        (lost.served(), &lost.missed, lost.report.warm.installed),
        (
            (1..=kept).collect(),
            &FILLS[below..].to_vec(),
            u64::from(kept)
        ),
        "Lost under root {root}: the fills of block {block} answer missing and every other object is served"
    );
    assert_eq!(
        (lost.report.warm.suffix_tails, lost.end()),
        (1, (below > 0).then_some(block)),
        "Lost under root {root}: block {block} ends the suffix's unflushed tail"
    );
    format!("journal block {} of {}", below + 1, below + 1)
}

/// The checkpoint history under `root`. Every arm ends ahead of the Publish, so each successor installs and serves
/// what the sibling's does, byte for byte, and nothing answers missing; only the reserved slot's unit differs.
fn checkpoint_arms(root: u64) -> String {
    let [completed, landed, lost] = arms(Kind::Checkpoint, root);
    assert_eq!(
        (completed.served(), completed.report.warm.installed),
        (vec![1, 2, 3, 4], 4),
        "Completed under root {root}: the successor serves the named checkpoint"
    );
    for (arm, held) in [("Landed", &landed), ("Lost", &lost)] {
        assert!(
            held.hits == completed.hits && held.missed.is_empty(),
            "{arm} under root {root}: the successor serves the bytes the sibling's serves"
        );
        assert_eq!(
            held.report.warm.installed, completed.report.warm.installed,
            "{arm} under root {root}: the installed count is the sibling's"
        );
    }
    format!("checkpoint unit {}", completed.unit)
}

/// The payload history under `root`. `Completed`: the successor serves the fill. `Landed` and `Lost`: the fill's
/// key answers missing, the installed count is the sibling's less one and every other object is served.
fn payload_arms(root: u64) -> String {
    let [completed, landed, lost] = arms(Kind::Payload, root);
    assert_eq!(
        (completed.served(), completed.report.warm.installed),
        (vec![1, 2, 3, 4, FILL], 5),
        "Completed under root {root}: the successor serves the fill"
    );
    for (arm, held) in [("Landed", &landed), ("Lost", &lost)] {
        assert_eq!(
            (held.served(), &held.missed, held.report.warm.installed),
            (vec![1, 2, 3, 4], &vec![FILL], 4),
            "{arm} under root {root}: the unpublished fill answers missing and nothing else does"
        );
    }
    format!("payload unit {}", completed.unit)
}

/// The control under `root`: the payload history's `Landed` arm with the late write's bytes planted on the payload
/// unit of [`VICTIM`], an object of the named checkpoint, and no damage row. The successor's load opens over the
/// intact checkpoint and installs the object's entry, its GET of the object answers missing with no byte, and the
/// history ends in the oracle's rule for a retained entry outside every damage set that was never served. Returns
/// the rule the history's violation names.
fn control(root: u64) -> &'static str {
    let seen = run(Kind::Payload, Arm::Strayed, Pick::of(root, Kind::Payload));
    assert_eq!(
        (seen.outcome, seen.served(), &seen.missed, &seen.unserved),
        (
            MetadataOutcome::Open,
            vec![2, 3, 4],
            &vec![VICTIM, FILL],
            &Vec::new()
        ),
        "premise: the successor loads the named checkpoint and its GETs of object {VICTIM} and of the fill miss"
    );
    assert_eq!(
        seen.report.warm.installed, 4,
        "premise: the successor installs every entry of the named checkpoint"
    );
    violated(seen.judged).1
}

/// Runs the three histories' arms and the control under each of `roots`. Returns one line for each root: `Ok` with
/// the picked writes when every arm passed its judgment and the control ended in its rule, and `Err` with the
/// message of the first assertion that failed, a caught panic.
pub(crate) fn on_roots(roots: &[u64]) -> Vec<Result<String, String>> {
    let line = |root: u64| {
        let picked = [
            journal_arms(root),
            checkpoint_arms(root),
            payload_arms(root),
        ];
        assert_eq!(
            control(root),
            crate::oracle::NEVER_SERVED,
            "the control under root {root} ends in the retention rule"
        );
        format!(
            "held-write: root {root}: {}: Completed, Landed and Lost passed and the control failed by its rule",
            picked.join(", ")
        )
    };
    let failed = |root: u64, panic: Box<dyn std::any::Any + Send>| {
        // A tenure that panicked inside its `serve` call left the write guard armed with its record.
        write_guard::arm(false);
        let _ = write_guard::take();
        let message = (panic.downcast_ref::<String>().map(String::as_str))
            .or_else(|| panic.downcast_ref::<&str>().copied())
            .unwrap_or("a panic that carries no message");
        format!("held-write: root {root}: failed: {message}")
    };
    let run = |&root: &u64| {
        catch_unwind(AssertUnwindSafe(|| line(root))).map_err(|panic| failed(root, panic))
    };
    roots.iter().map(run).collect()
}

/// Test 1, the journal block, under the first pinned root.
#[test]
fn a_journal_block_held_at_the_owners_kill_is_read_whole_or_ends_the_unflushed_tail() {
    journal_arms(PINNED[0]);
}

/// Test 2, the checkpoint unit, under the first pinned root.
#[test]
fn a_checkpoint_unit_held_at_the_owners_kill_leaves_the_named_checkpoint_and_its_load() {
    checkpoint_arms(PINNED[0]);
}

/// Test 3, the payload unit, under the first pinned root.
#[test]
fn a_payload_unit_held_at_the_owners_kill_leaves_its_fill_missing_and_every_other_object_served() {
    payload_arms(PINNED[0]);
}

/// The control: a late write that lands on a unit of the named checkpoint fails the history's retention rule.
#[test]
fn control_a_late_write_landed_on_a_unit_of_the_named_checkpoint_fails_retention() {
    let unserved = "a retained entry outside every damage set was never served after host loss";
    assert_eq!(control(PINNED[0]), unserved);
}

/// Every pinned root's line: the three histories pass and the control fails by its rule. The roots pin both
/// placements of the journal block and both units of the staged checkpoint.
#[test]
fn the_held_write_histories_pass_and_their_control_fails_on_the_pinned_roots() {
    let lines = on_roots(&PINNED).into_iter();
    let lines: Vec<String> = lines
        .map(|line| line.unwrap_or_else(|failed| panic!("{failed}")))
        .collect();
    let tail =
        "payload unit 44: Completed, Landed and Lost passed and the control failed by its rule";
    let pinned = [
        format!("held-write: root 17: journal block 2 of 2, checkpoint unit 12, {tail}"),
        format!("held-write: root 20: journal block 1 of 1, checkpoint unit 13, {tail}"),
        format!("held-write: root 21: journal block 2 of 2, checkpoint unit 13, {tail}"),
    ];
    assert_eq!(lines, pinned);
}
