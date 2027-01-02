//! Takeover histories of a device write that is outstanding when its owner is killed, or that failed ahead of the
//! kill, judged by the history oracle and by what the successor's recovery read.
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
//! the device is quiet at the kill. `Landed` holds the picked write with the simulated device's `hold` and, behind
//! the owner's last round, moves its bytes with the device's direct `execute`, which posts no completion: the owner
//! dies with the write's terminal outstanding. `Lost` returns with the hold standing, so no byte moves. The killed
//! owner is never stepped behind D's fence, so the world's reservation script ends no command of it: the lost write
//! ends with the drop of the owner's volume and device.
//!
//! A fourth arm, `Failed`, runs beside `Completed` in tests of its own ([`failed_beside_its_sibling`]). Its property
//! is the one the obligation record
//! `a-takeover-reads-the-same-checkpoint-and-journal-behind-a-write-that-failed-ahead-of-the-owners-kill` states. It
//! holds the picked write as the held arms do and serves the held rounds, and then the device ends the write in an
//! I/O error that moves no byte. The owner takes that status, runs until its device is quiet, answers a client's GET
//! of object 1 and is then killed, with its volume open and live on a device that is not lost. The volume writes a
//! failed journal block once more with the same bytes, inside its retry budget, and the recovery reads the block
//! whole. A failed checkpoint unit ends its one command as failed, and the test's pass driver, which stages no failed
//! unit again, ends there. A failed payload unit fails its fill for good. The unit of either keeps its earlier bytes,
//! and the recovery reads what it reads behind `Completed`, save the fill.
//!
//! A pick says only where the hold falls ([`Pick`]): which write of the kind is the picked one, and how many rounds
//! the owner serves behind the open of its suffix and ahead of the kind's script. A root draws one pick for each
//! kind, and each of the two tables runs once each of the 40 picks a root can reach: 16 of the journal kind, the one
//! block of the fills or the second of two under 0 to 7 rounds, 16 of the checkpoint kind, the first or the second
//! unit of the stage under the same rounds, and 8 of the payload kind, whose fill is one write. The world takes no
//! root.
//!
//! The judgment. In a held arm, when the owner's last round has ended, the owner counts the picked write as not
//! ended: the journal block is not durable, the checkpoint unit's write has returned no result, and the fill is not
//! ready and the owner refuses its publication as incomplete. Every arm passes the world's judge, and its
//! successor's load is clean: it ends open with no failed and no unread unit, no suffix damage and nothing dropped
//! or unread in the suffix. Every arm shows a completed cut: the record names the capturing tenure's checkpoint, and
//! the successor serves objects 1 to 4, which no suffix record holds. Every hit returns its label's exact bytes, in
//! the control's history too, where a stray landing lies under an installed entry. `Landed` and `Lost` serve what
//! `Completed` serves, save the held operation whole or absent. A journal block that is lost ends the suffix's
//! unflushed tail: the fills recorded in it answer missing, though each was acknowledged at its publication, which
//! waits for no block. That is the bound `SuffixLimits::uncertified` states and the recovery catalog's row
//! `suffix-tail` applies, and no finding. A checkpoint unit of a stage that never published changes nothing the
//! successor serves. A payload unit of a fill that never became ready leaves its key missing. On the media the
//! picked unit holds, when the owner's `serve` call returns and at the history's end, the bytes the sibling's write
//! left or, in `Lost` and for a failed checkpoint or payload unit, the bytes it held before the owner attached.
//!
//! What the arms cannot tell. The staged checkpoint holds the entries of the named one on the same payload units, so
//! the served objects do not show which slot a load read; the checkpoint arms show that the record still names the
//! capturing tenure's checkpoint and that the load behind it is the sibling's. The held arms and `Failed` leave no
//! suffix block on the media in the checkpoint and payload histories: behind a write that did not end written, only
//! the journal history recovers over a suffix that holds records.

use std::ops::Range;

use super::*;
use crate::storage::DeviceRange;
use crate::storage::FillPublishError;
use crate::storage::UnitDone;
use crate::storage::checkpoint::{Checkpoint, PossiblyNamed, StagedCheckpoint};
use crate::storage::device::BlockWrite;
use crate::storage::device::sim::Captured;
use crate::storage::seeded::SplitMix64;
use crate::storage::warm_sim::{block_unit, layout, prefix};

/// The fills the owner publishes in the journal history: keys of no object of A's cut.
const FILLS: [u8; 3] = [5, 6, 7];
/// The payload history's fill: a key of no object of A's cut.
const FILL: u8 = 5;
/// The object of A's checkpoint whose payload unit takes the control's planted landing.
const VICTIM: u8 = 1;
/// The rounds the owner serves with the hold standing before its kill.
const HELD_ROUNDS: u64 = 8;
/// The most blocks the journal history's fills are sealed in; the last block is the picked one.
const BLOCKS: usize = 2;
/// The units the checkpoint history's stage holds; the picked write is the write of one of them.
const UNITS: usize = 2;
/// The status that ends the picked write in `Failed`: the simulated device's own I/O error, which moves no byte.
const FAILED: DeviceStatus = DeviceStatus::Kernel(-libc::EIO);
/// The bound below which a pick's rounds lie: a root draws its rounds under it, and each table states each count
/// under it.
const ROUNDS: u64 = 8;
/// The roots the seeded test pins, which the long-run worker case runs beside roots 1 to 16: each lies above 16,
/// since a root list holds no root twice. Under the first, which the tests of one kind run, the journal history's
/// picked block is the second of two, so a lost block leaves a served fill below it.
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

/// How the picked write stands at the owner's kill.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Arm {
    /// No hold: the write ends written and the device is quiet at the kill.
    Completed,
    /// The held write's bytes move behind the owner's last round and its completion is never posted.
    Landed,
    /// The hold stands at the kill and no byte moves.
    Lost,
    /// The held write ends in a device I/O error that moves no byte, and the owner takes that status ahead of its
    /// kill.
    Failed,
    /// The control's plant: the held write's bytes land on the payload unit of [`VICTIM`], an object of the named
    /// checkpoint, with no damage row; the write's own unit takes no byte.
    Strayed,
}

/// Where the hold falls: the draw that picks the write among its kind's writes, and the rounds the owner serves
/// behind the open of its suffix and ahead of its kind's script. A root draws one pick for each kind ([`Pick::of`]);
/// each table states each pick a root can reach, a write of 0 or 1 for what a root's draw comes to among two writes.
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
            rounds: draws.next_u64() % ROUNDS,
        }
    }

    /// The picked write among `count` writes of the kind.
    fn among(self, count: usize) -> usize {
        (self.write % count as u64) as usize
    }
}

/// `root`'s picks for the journal, the checkpoint and the payload kind, in that order.
fn picks(root: u64) -> [Pick; 3] {
    [Kind::Journal, Kind::Checkpoint, Kind::Payload].map(|kind| Pick::of(root, kind))
}

thread_local! {
    /// The histories [`run`] started on this thread: each table counts its own, and the test of the long-run roots
    /// holds that it starts none.
    static RUNS: Cell<u32> = const { Cell::new(0) };
}

/// What one arm's history showed.
struct Seen {
    /// The first device unit of the picked write, with its bytes before the owner attached, when the owner's `serve`
    /// call returned, ahead of the successor's takeover, and at the history's end.
    unit: u32,
    before: Vec<u8>,
    killed: Vec<u8>,
    after: Vec<u8>,
    /// The LSN of the picked journal block; `None` in the other kinds.
    lsn: Option<u64>,
    /// The owner's session.
    session: u64,
    /// The fixture's calls of `Serving::step` over the loop of rounds, ahead of its kind's script, by the count that
    /// each call raises. The count says nothing of what the owner did in a call. Each arm of a pick holds it to the
    /// pick's rounds.
    ahead: u64,
    /// Whether the store's record names the capturing tenure's checkpoint at the history's end.
    named: bool,
    /// The successor's load: its outcome, its report and every certified end it offers, each with its session.
    outcome: MetadataOutcome,
    report: crate::storage::RecoveryReport,
    ends: Vec<(u64, u64)>,
    /// The successor's tenure and its GETs.
    successor: Tenure,
    gets: Gets,
    /// The world's judgment of the whole history.
    judged: Result<Vec<Preserved>, Verdict>,
}

impl Seen {
    /// The objects the successor served, ascending.
    fn served(&self) -> Vec<u8> {
        let mut served: Vec<u8> = self.gets.hits.iter().map(|(n, _)| *n).collect();
        served.sort_unstable();
        served
    }
}

/// Runs one arm of `kind`'s history with the hold where `pick` puts it. In `Failed` the owner's last act ahead of
/// its kill is the GET of [`the_owner_behind_its_failed_write`].
fn run(kind: Kind, arm: Arm, pick: Pick) -> Seen {
    assert!(
        arm != Arm::Strayed || kind == Kind::Payload,
        "the control's plant runs on the payload history alone"
    );
    RUNS.set(RUNS.get() + 1);
    let mut world = World::new(4, false);
    let (taken, _) = world.takeover(c_host());
    let taken = taken.expect("premise: C's takeover");
    let session = taken.session().get();
    let owner = |world: &mut World, serving: &mut Serving<'_>, outcome: MetadataOutcome| {
        assert_eq!(outcome, MetadataOutcome::Open, "premise: C loads warm");
        assert_eq!(
            serving.storage.block_write(),
            Some(BlockWrite::Atomic),
            "premise: the volume writes its metadata blocks whole"
        );
        let opened = serving.open_suffix(&world.records);
        assert!(opened, "premise: C's suffix opens");
        let from = serving.turn;
        for _ in 0..pick.rounds {
            serving.step();
        }
        let ahead = serving.turn - from;
        let (unit, lsn) = match kind {
            Kind::Journal => journal(world, serving, arm, pick),
            Kind::Checkpoint => (checkpoint(world, serving, arm, pick), None),
            Kind::Payload => (payload(world, serving, arm), None),
        };
        if arm == Arm::Failed {
            the_owner_behind_its_failed_write(world, serving, (kind, pick), unit);
        }
        (unit, lsn, ahead)
    };
    let (unit, lsn, ahead) = serve(&mut world, taken, Source::Named, owner);
    let killed = world.unit(unit);

    // C's host is lost. The reconciler designates a fresh host, which takes the shard over and loads warm.
    world.designate_fresh();
    let (taken, _) = world.takeover(d_host());
    let taken = taken.expect("premise: D's takeover");
    let successor = tenure_of(taken.session().get());
    let loaded = |world: &mut World, serving: &mut Serving<'_>, outcome: MetadataOutcome| {
        let report = serving.owner.recovery_report();
        let ends = serving.raised();
        if outcome == MetadataOutcome::Open {
            serving.read_all(world);
        }
        (outcome, report, ends)
    };
    let (outcome, report, ends) = serve(&mut world, taken, Source::Named, loaded);
    let at = unit as usize * IO_UNIT;
    Seen {
        unit,
        before: world.image[at..at + IO_UNIT].to_vec(),
        killed,
        after: world.unit(unit),
        lsn,
        session,
        ahead,
        named: world.checkpoint_named() == Some(world.a.named),
        outcome,
        report,
        ends,
        successor,
        gets: gets(&world, successor),
        judged: world.judged(),
    }
}

/// The GETs a tenure answered, as the history recorded them: each hit with its bytes, the hits whose bytes are not
/// their label's, the misses, and the objects that ended any other way.
#[derive(Default)]
struct Gets {
    hits: Vec<(u8, Vec<u8>)>,
    inexact: Vec<u8>,
    missed: Vec<u8>,
    unserved: Vec<u8>,
}

/// The GETs `tenure` answered.
fn gets(world: &World, tenure: Tenure) -> Gets {
    let mut gets = Gets::default();
    for event in &world.events {
        let Event::Read {
            n,
            tenure: by,
            answer,
            ..
        } = event
        else {
            continue;
        };
        if *by != tenure {
            continue;
        }
        match answer {
            Answer::Hit(label, bytes) => {
                if *bytes != content(*n, *label) {
                    gets.inexact.push(*n);
                }
                gets.hits.push((*n, bytes.clone()));
            }
            Answer::Missing => gets.missed.push(*n),
            _ => gets.unserved.push(*n),
        }
    }
    gets
}

/// Steps the owner until a write whose first unit lies in `units` waits on its device, holds that write and serves
/// [`HELD_ROUNDS`] rounds with the hold standing. Its premise: the picked write is the one command the device holds
/// at the hold and behind those rounds. Returns the write's command and its first device unit.
fn hold_the_picked_write(serving: &mut Serving<'_>, units: Range<u32>) -> (CommandToken, u32) {
    let mut held = serving.hold_write(units.clone());
    for _ in 0..4 {
        if held.is_some() {
            break;
        }
        serving.step();
        held = serving.hold_write(units.clone());
    }
    let (token, unit) = held.expect("premise: the picked write is ready on the owner's device");
    assert_eq!(
        serving.control.outstanding(),
        1,
        "premise: the picked write alone is outstanding on the owner's device at the hold"
    );
    for _ in 0..HELD_ROUNDS {
        serving.step();
    }
    assert_eq!(
        serving.control.outstanding(),
        1,
        "premise: the held write alone is outstanding on the owner's device"
    );
    (token, unit)
}

/// The owner's last rounds in a held arm. It holds the picked write ([`hold_the_picked_write`]) and ends it as `arm`
/// states. Its premises: the picked write is the one command the device holds at the kill, and the owner dies with
/// that write's terminal outstanding, its bytes moved in `Landed` alone and its completion not posted. Returns the
/// write's first device unit.
fn hold_to_the_kill(world: &World, serving: &mut Serving<'_>, units: Range<u32>, arm: Arm) -> u32 {
    let (token, unit) = hold_the_picked_write(serving, units);
    match arm {
        Arm::Landed => serving.control.execute(token),
        Arm::Strayed => {
            let late = serving.control.submitted(token);
            let late = late.expect("premise: the held write carries its bytes");
            world.land(world.units(VICTIM).1, &late);
        }
        Arm::Lost => {}
        Arm::Failed => unreachable!("a failed write ends ahead of the kill"),
        Arm::Completed => unreachable!("the sibling holds no write"),
    }
    let commands = serving.control.held();
    let expected = (token, Operation::Write, arm == Arm::Landed, false);
    let at_the_kill = (commands.iter()).map(|command| {
        (
            command.token,
            command.operation,
            command.moved,
            command.posted,
        )
    });
    assert!(
        at_the_kill.eq([expected]),
        "premise: the owner dies with the picked write alone on its device, its completion not posted: \
         {commands:?} against {expected:?}"
    );
    unit
}

/// The end of `kind`'s picked write in `Failed`. It holds the write ([`hold_the_picked_write`]), scripts [`FAILED`]
/// on it, releases it and steps the owner once. Its premises: that round delivers the scripted status and leaves no
/// command under the write's token on the device, the owner counts one failed write more in the counter of the
/// write's class and none in the other, and no byte of the write's unit moves. Returns the write's first device
/// unit.
fn fail_ahead_of_the_kill(
    world: &World,
    serving: &mut Serving<'_>,
    kind: Kind,
    units: Range<u32>,
) -> u32 {
    let (token, unit) = hold_the_picked_write(serving, units);
    let counted = |serving: &Serving<'_>| {
        let report = serving.owner.volume_report();
        (report.writes_failed, report.metadata_failed)
    };
    let (bytes, (payload, metadata)) = (world.unit(unit), counted(serving));
    serving.control.fault(token, Fault::Status(FAILED));
    serving.control.release(token);
    serving.step();
    assert_eq!(
        serving.control.delivered_status(token),
        Some(FAILED),
        "premise: the device delivers the scripted status of the picked write ahead of the kill"
    );
    let commands = serving.control.held();
    assert!(
        commands.iter().all(|command| command.token != token),
        "premise: the device holds no command under the failed write's token: {commands:?}"
    );
    let expected = match kind {
        Kind::Journal | Kind::Checkpoint => (payload, metadata + 1),
        Kind::Payload => (payload + 1, metadata),
    };
    assert_eq!(
        counted(serving),
        expected,
        "premise: the owner counts the picked {kind:?} write as failed, a payload write apart from a metadata write"
    );
    assert!(
        world.unit(unit) == bytes,
        "premise: the failed write moves no byte of unit {unit}"
    );
    unit
}

/// The owner behind its failed write of `unit`, in its last rounds. Its premises: the owner answers a client's GET of
/// object 1, and behind it the owner's volume is open and live on a device that is not lost and is quiet, so the kill
/// ends an owner that the failed write left serving. From the failed write to the kill, the device accepted one more
/// write for a journal block, of the same unit and ended written, and none for a checkpoint or a payload unit.
fn the_owner_behind_its_failed_write(
    world: &mut World,
    serving: &mut Serving<'_>,
    (kind, pick): (Kind, Pick),
    unit: u32,
) {
    let answered = serving.read(world, 1, &[first(1)]);
    let stands = (
        serving.owner.volume_metadata_outcome(),
        serving.owner.readiness(),
        serving.owner.lost(),
    );
    assert_eq!(
        stands,
        (MetadataOutcome::Open, Readiness::Live, false),
        "premise: {kind:?} Failed under {pick:?}: at the kill the owner's volume is open and live on a device that \
         is not lost"
    );
    assert!(
        answered,
        "premise: {kind:?} Failed under {pick:?}: the owner answers a GET of object 1 behind the failed write"
    );
    assert_eq!(
        serving.control.outstanding(),
        0,
        "premise: {kind:?} Failed under {pick:?}: the owner's device is quiet at the kill"
    );
    let range = DeviceRange::new(u64::from(unit) * IO_UNIT as u64, IO_UNIT as u32);
    let range = range.expect("premise: the picked unit is a device range");
    let mut expected = vec![(range, None), (range, Some(FAILED))];
    if kind == Kind::Journal {
        let written = DeviceStatus::Kernel(IO_UNIT as i32);
        expected.extend([(range, None), (range, Some(written))]);
    }
    assert_eq!(
        writes_from_the_failed_one(serving),
        expected,
        "premise: {kind:?} Failed under {pick:?}: the owner writes a failed journal block once more, and a failed \
         checkpoint or payload unit never again"
    );
}

/// The owner's writes from the first that ended in [`FAILED`] on, in the order its device captured them: each write
/// the device accepted, as its range with `None`, and each status it delivered for one, with that write's range.
fn writes_from_the_failed_one(serving: &Serving<'_>) -> Vec<(DeviceRange, Option<DeviceStatus>)> {
    let capture = serving.control.capture();
    assert!(
        !capture.overflow,
        "premise: the capture holds every device event"
    );
    let failed = capture.events.iter().find_map(|event| match *event {
        Captured::Delivered { token, status } if status == FAILED => Some(token),
        _ => None,
    });
    let failed = failed.expect("premise: the device delivered the failed status");
    let events = (capture.events.iter()).skip_while(
        |event| !matches!(event, Captured::Submitted { token, .. } if *token == failed),
    );
    let (mut writes, mut trace) = (Vec::new(), Vec::new());
    for event in events {
        match *event {
            Captured::Submitted {
                token,
                operation: Operation::Write,
                device,
                ..
            } => {
                writes.push((token, device));
                trace.push((device, None));
            }
            Captured::Submitted { .. } => {}
            Captured::Delivered { token, status } => {
                let write = writes.iter().find(|(of, _)| *of == token);
                trace.extend(write.map(|(_, device)| (*device, Some(status))));
            }
        }
    }
    trace
}

/// The owner publishes [`FILLS`], each acknowledged at its publication, and a capture pass seals their records in
/// one block or in two, as `pick` draws: the first fill alone in a block the owner writes, or none. The last block
/// is the picked write, which a tick stages behind the pass. In a held arm the block is not durable when the owner's
/// last round ends. In `Failed` the owner writes the block again and runs until it is durable. The fills whose block
/// reached the media join the retained set; a fill of a lost block has no captured row. Returns the picked block's
/// device unit and LSN.
fn journal(
    world: &mut World,
    serving: &mut Serving<'_>,
    arm: Arm,
    pick: Pick,
) -> (u32, Option<u64>) {
    let below = pick.among(BLOCKS);
    for (at, n) in FILLS.into_iter().enumerate() {
        assert!(
            serving.fill(world, n),
            "premise: the owner publishes fill {n}"
        );
        if at < below {
            serving.capture_pass();
            serving.run_until_quiet();
        }
    }
    let lsn = durable(serving);
    let unit = block_unit(lsn);
    serving.capture_pass();
    if arm == Arm::Failed {
        let failed = fail_ahead_of_the_kill(world, serving, Kind::Journal, journal_units());
        assert_eq!(failed, unit, "premise: the failed write is block {lsn}'s");
    }
    if matches!(arm, Arm::Completed | Arm::Failed) {
        serving.run_until_quiet();
        assert_eq!(durable(serving), lsn + 1, "premise: the block is durable");
    } else {
        let held = hold_to_the_kill(world, serving, journal_units(), arm);
        assert_eq!(held, unit, "premise: the held write is block {lsn}'s");
        let stands = durable(serving);
        assert_eq!(
            stands, lsn,
            "{arm:?} under {pick:?}: the block of a held journal write is never durable: the log is durable to {stands} and has to be to {lsn}"
        );
    }
    let landed = if arm == Arm::Lost { below } else { FILLS.len() };
    for n in &FILLS[..landed] {
        assert!(
            world.join_fill(serving, *n),
            "premise: fill {n} is resident at the kill"
        );
    }
    (unit, Some(lsn))
}

/// The durable prefix of `serving`'s suffix: every block below it is written.
pub(super) fn durable(serving: &Serving<'_>) -> u64 {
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
/// The picked write is the write of the unit `pick` draws; a held arm ends at it, with no result of that write for
/// the owner to take, and the sibling ends with every unit read back equal. `Failed` takes the result
/// `UnitDone::Failed`, behind which the duties' pass would stage the unit again inside its retries, and then serves
/// until the device is quiet: a write of the unit that a wrong owner issued in those rounds would land ahead of the
/// kill, where the reading of the unit's bytes shows it. Every arm ends ahead of the Publish. Returns the picked
/// unit's device unit.
fn checkpoint(world: &mut World, serving: &mut Serving<'_>, arm: Arm, pick: Pick) -> u32 {
    let storage = serving.storage;
    let tenure = serving.tenure;
    let session = crate::net::ownership::session_of(tenure.g as u32, tenure.a as u32);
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
    let budget = EngineBudget::unlimited();
    let seal = (Crc32c::detect(), BlockWrite::Atomic);
    let mut staged = StagedCheckpoint::new(seal, &mut possible, (checkpoint, &entries), &budget)
        .expect("premise: the pass stages its checkpoint in a free slot");
    let units = staged.units().len() as u32;
    assert_eq!(
        units as usize, UNITS,
        "premise: the stage holds the {UNITS} units a pick's write chooses among"
    );
    let picked = pick.among(UNITS) as u32;
    let unit = (layout().prefix_unit(staged.slot(), picked))
        .expect("premise: the picked unit lies in the reserved slot") as u32;
    for at in 0..units {
        let written = storage.submit_capture_unit(counter, || {
            (serving.owner).stage_unit_write(&possible, &mut staged, at)
        });
        assert_eq!(written, Ok(Ok(())), "premise: unit {at}'s write is staged");
        if at == picked && arm == Arm::Failed {
            let failed = fail_ahead_of_the_kill(world, serving, Kind::Checkpoint, slot_units());
            assert_eq!(failed, unit, "premise: the failed write is unit {at}'s");
            let ended = serving.owner.take_unit_for(&mut staged);
            let expected = UnitDone::Failed {
                slot: staged.slot(),
                unit: at,
                count: 1,
            };
            assert_eq!(
                ended,
                Some(expected),
                "premise: the owner takes unit {at}'s write as failed"
            );
            serving.run_until_quiet();
            return unit;
        }
        if at == picked && arm != Arm::Completed {
            let held = hold_to_the_kill(world, serving, slot_units(), arm);
            assert_eq!(held, unit, "premise: the held write is unit {at}'s");
            let ended = serving.owner.take_unit_for(&mut staged);
            assert!(
                ended.is_none(),
                "{arm:?} under {pick:?}: the unit of a held checkpoint write never ends: {ended:?}"
            );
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
    assert_eq!(
        serving.control.outstanding(),
        0,
        "premise: the sibling's device is quiet at the kill"
    );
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
/// then waits on the device, and holds that write: the fill is never ready, the owner refuses its publication as
/// incomplete and its index stays as it was, so the fill is never published or acknowledged, and the successor is
/// asked for a key no tenure published. `Failed` ends that write in its failed status: the fill has failed, the owner
/// refuses it the same way, and a capture pass and a run until the device is quiet follow, as in the sibling: a
/// record that a wrong owner queued for the refused fill would reach a suffix block there, and one more write of the
/// unit the media, ahead of the kill, where the comparison with the sibling and the reading of the unit's bytes show
/// them. Returns the fill's payload unit.
fn payload(world: &mut World, serving: &mut Serving<'_>, arm: Arm) -> u32 {
    if arm == Arm::Completed {
        let published = serving.fill(world, FILL);
        assert!(published, "premise: the owner publishes the fill");
        serving.capture_pass();
        serving.run_until_quiet();
        let joined = world.join_fill(serving, FILL);
        assert!(joined, "premise: the fill is resident at the kill");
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
    let units = prefix() as u32..u32::MAX;
    let unit = if arm == Arm::Failed {
        let unit = fail_ahead_of_the_kill(world, serving, Kind::Payload, units);
        let progress = serving.owner.fill_progress(&fill);
        assert!(
            progress.failed,
            "premise: the fill of the failed write has failed: {progress:?}"
        );
        unit
    } else {
        hold_to_the_kill(world, serving, units, arm)
    };
    let ready = serving.owner.fill_progress(&fill).is_ready();
    assert!(
        !ready,
        "{arm:?}: the fill of a payload write that did not end written is never ready"
    );
    let bindings = |serving: &Serving<'_>| {
        let mut bindings = Vec::new();
        let read = serving.storage.bindings_into(&mut bindings);
        read.expect("premise: the owner's index is live");
        bindings
    };
    let before = bindings(serving);
    let mut budget = WorkBudget::new(1024);
    let refused = (serving.owner.publish_fill(fill, u64::MAX, 2, &mut budget)).err();
    assert_eq!(
        refused,
        Some(FillPublishError::Incomplete),
        "{arm:?}: the fill of a payload write that did not end written is never published"
    );
    assert_eq!(
        bindings(serving),
        before,
        "{arm:?}: the refused publication leaves the owner's index as it was"
    );
    if arm == Arm::Failed {
        serving.capture_pass();
        serving.run_until_quiet();
    } else {
        assert_eq!(
            serving.control.held().len(),
            1,
            "premise: the refused publication leaves the picked write alone on the owner's device"
        );
    }
    world.objects.push(Object {
        n: FILL,
        units: None,
        later: None,
    });
    unit
}

/// Runs `kind`'s three arms under `pick`. Its premises are the fixture's: every arm picked the same unit and served
/// the pick's rounds ahead of its kind's script, and the lost write moved no byte of the unit. It then asserts that the
/// sibling's write and the late landing each changed that unit, that at the kill the unit holds in `Landed` the bytes
/// the sibling's write left, and what every arm but the control's shares ([`judge_the_recovery`]).
fn arms(kind: Kind, pick: Pick) -> [Seen; 3] {
    let arms = [Arm::Completed, Arm::Landed, Arm::Lost];
    let seen = arms.map(|arm| run(kind, arm, pick));
    let [completed, landed, lost] = &seen;
    let unit = completed.unit;
    assert_eq!(
        (landed.unit, lost.unit),
        (unit, unit),
        "premise: {kind:?} under {pick:?}: every arm picks the same unit"
    );
    assert_eq!(
        [completed.ahead, landed.ahead, lost.ahead],
        [pick.rounds; 3],
        "premise: {kind:?} under {pick:?}: every arm serves the pick's rounds ahead of its kind's script"
    );
    assert!(
        lost.killed == lost.before,
        "premise: {kind:?} under {pick:?}: the lost write moves no byte of unit {unit}"
    );
    assert!(
        completed.killed != completed.before,
        "{kind:?} under {pick:?}: the sibling's write, which ended written, changes the bytes of unit {unit}"
    );
    assert!(
        landed.killed != landed.before,
        "{kind:?} under {pick:?}: the held write's late landing changes the bytes of unit {unit}"
    );
    assert!(
        landed.killed == completed.killed,
        "{kind:?} under {pick:?}: at the kill unit {unit} holds in Landed the bytes the sibling's write left"
    );
    for (arm, seen) in arms.iter().zip(&seen) {
        judge_the_recovery(&format!("{kind:?} {arm:?} under {pick:?}"), seen);
    }
    seen
}

/// The judgments every arm but the control's shares in every kind, for the arm `name` that ended as `seen`: a clean
/// load, a completed cut, exact bytes at every hit, the world's judge with every object the successor served, and no
/// other, counted as a retained entry served, and a successor that leaves the picked unit as the kill left it.
fn judge_the_recovery(name: &str, seen: &Seen) {
    let warm = seen.report.warm;
    assert_eq!(
        seen.outcome,
        MetadataOutcome::Open,
        "{name}: the successor's load ends open: {warm:?}"
    );
    let losses = [
        u64::from(warm.failed_units),
        u64::from(warm.unread_units),
        u64::from(warm.suffix_damage),
        warm.suffix_dropped,
        warm.suffix_unread,
    ];
    assert_eq!(losses, [0; 5], "{name}: the load is clean: {warm:?}");
    assert!(
        seen.named,
        "{name}: the record names the capturing tenure's checkpoint"
    );
    let survivors = (1..=4).all(|n| seen.gets.hits.iter().any(|(of, _)| *of == n));
    assert!(
        survivors,
        "{name}: the successor serves the objects of the named checkpoint: {:?}",
        seen.served()
    );
    assert!(
        seen.gets.inexact.is_empty() && seen.gets.unserved.is_empty(),
        "{name}: every hit returns its label's exact bytes and every GET hits or misses: {:?} {:?}",
        seen.gets.inexact,
        seen.gets.unserved
    );
    let kept = seen.gets.hits.len() as u32;
    let accounted = seen.judged.as_ref().is_ok_and(|accounts| {
        accounts.last().is_some_and(|account| {
            (account.tenure, account.members, account.served) == (seen.successor, kept, kept)
                && account.excused.is_empty()
        })
    });
    assert!(
        accounted,
        "{name}: the world's judge passes, and the successor's retained set is the {kept} objects it served: {:?}",
        seen.judged
    );
    assert!(
        seen.after == seen.killed,
        "{name}: the successor's tenure leaves unit {} as the kill left it",
        seen.unit
    );
}

/// Runs `kind`'s `Completed` and `Failed` under `pick` and compares what their successors' recoveries read. Its
/// premises: both arms pick one unit behind the pick's rounds, the sibling's write changes that unit, and at the kill
/// the unit holds in `Failed` the bytes the sibling's write left, for the journal block that the owner wrote again,
/// and otherwise the bytes it held before the owner attached. It then asserts what every arm shares
/// ([`judge_the_recovery`]) and what the recovery of `Failed` read: every fill and the end past the picked block for
/// the journal kind, and for the other kinds the named checkpoint alone with no certified end. Last, it compares the
/// load's `WarmReport`, the certified ends, the hits with their bytes and the misses with the sibling's. They are
/// equal, save the fill of the payload kind: its key answers missing, the load installs one entry fewer, and the
/// suffix holds no block to certify, where the sibling's load offers the one end past the block of the fill's record.
/// The load behind the failed fill also issues one suffix read more a second time in this fixture: a load reads again
/// the suffix reads at and behind its tail's hole, and the sibling's first read opens the block of the fill's record
/// below that hole.
/// Returns the picked unit and the rounds the owner served ahead of its kind's script.
fn failed_beside_its_sibling(kind: Kind, pick: Pick) -> (u32, u64) {
    let [completed, failed] = [Arm::Completed, Arm::Failed].map(|arm| run(kind, arm, pick));
    let picked = (completed.unit, pick.rounds);
    assert_eq!(
        [&completed, &failed].map(|seen| (seen.unit, seen.ahead)),
        [picked; 2],
        "premise: {kind:?} under {pick:?}: both arms pick the same unit behind the pick's rounds"
    );
    assert!(
        completed.killed != completed.before,
        "premise: {kind:?} under {pick:?}: the sibling's write changes the bytes of the picked unit"
    );
    let (left, of, last) = match kind {
        Kind::Journal => (&completed.killed, "the bytes the sibling's write left", 7),
        Kind::Checkpoint | Kind::Payload => (&failed.before, "the bytes it held before", 4),
    };
    assert!(
        failed.killed == *left,
        "premise: {kind:?} Failed under {pick:?}: at the kill unit {} holds {of}",
        failed.unit
    );
    judge_the_recovery(&format!("{kind:?} Completed under {pick:?}"), &completed);
    judge_the_recovery(&format!("{kind:?} Failed under {pick:?}"), &failed);
    let end = failed.lsn.map(|block| (failed.session, block + 1));
    assert_eq!(
        (failed.served(), failed.report.warm.installed),
        ((1..=last).collect(), u64::from(last)),
        "{kind:?} Failed under {pick:?}: the objects served and the entries installed"
    );
    assert_eq!(
        failed.ends.as_slice(),
        end.as_slice(),
        "{kind:?} Failed under {pick:?}: the certified ends offered"
    );
    let read = |seen: Seen| {
        let Gets { hits, missed, .. } = seen.gets;
        (seen.report.warm, seen.ends, hits, missed)
    };
    let (mut warm, mut ends, mut hits, mut missed) = read(completed);
    if kind == Kind::Payload {
        warm.installed -= 1;
        // The sibling's first read opens the block of the fill's record, so its load does not read that block again;
        // behind the failed fill the same block is the tail's hole, which the load reads a second time.
        warm.second_reads += 1;
        // A's cut is 0 and no tenure ahead of the owner recorded a suffix, so the owner's first block is LSN 0.
        assert_eq!(
            ends.pop(),
            Some((failed.session, 1)),
            "{kind:?} Completed under {pick:?}: the sibling's load offers the end past the fill's block"
        );
        hits.retain(|(n, _)| *n != FILL);
        missed.push(FILL);
    }
    assert_eq!(
        read(failed),
        (warm, ends, hits, missed),
        "{kind:?} Failed under {pick:?}: the recovery reads what the sibling's does, save a failed fill"
    );
    picked
}

/// The journal history under `pick`. `Completed` and `Landed`: every fill is served and the load offers one
/// certified end, the end past the picked block for the owner's session. `Lost`: the block ends the suffix's
/// unflushed tail, the fills recorded in it answer missing, the fill below it is served, and the load offers the
/// block's LSN for the owner's session as its one certified end where a block below it is durable and no end
/// otherwise.
fn journal_arms(pick: Pick) -> String {
    let [completed, landed, lost] = arms(Kind::Journal, pick);
    let below = pick.among(BLOCKS);
    let block = completed.lsn.expect("the journal history names its block");
    for (arm, whole) in [("Completed", &completed), ("Landed", &landed)] {
        assert_eq!(
            (
                whole.served(),
                &whole.gets.missed,
                whole.report.warm.installed
            ),
            ((1..=7).collect(), &Vec::new(), 7),
            "{arm} under {pick:?}: every fill is served"
        );
        assert_eq!(
            whole.ends,
            [(whole.session, block + 1)],
            "{arm} under {pick:?}: the one certified end offered is the end past block {block}"
        );
    }
    let kept = 4 + below as u8;
    assert_eq!(
        (lost.served(), &lost.gets.missed, lost.report.warm.installed),
        (
            (1..=kept).collect(),
            &FILLS[below..].to_vec(),
            u64::from(kept)
        ),
        "Lost under {pick:?}: the fills of block {block} answer missing and every other object is served"
    );
    let offered = (below > 0).then_some((lost.session, block));
    assert_eq!(
        (lost.report.warm.suffix_tails, lost.ends.as_slice()),
        (1, offered.as_slice()),
        "Lost under {pick:?}: block {block} ends the suffix's unflushed tail and no end above it is offered"
    );
    let blocks = below + 1;
    format!(
        "journal block {blocks} of {blocks} rounds {}",
        completed.ahead
    )
}

/// The checkpoint history under `pick`. Every arm ends ahead of the Publish, so each successor installs and serves
/// what the sibling's does, byte for byte, and nothing answers missing. Only units of the reserved slot differ
/// across the arms: the picked unit and, where the pick is not the stage's last unit, the units behind it, which
/// the sibling alone writes. The history samples the picked unit alone.
fn checkpoint_arms(pick: Pick) -> String {
    let [completed, landed, lost] = arms(Kind::Checkpoint, pick);
    assert_eq!(
        (completed.served(), completed.report.warm.installed),
        (vec![1, 2, 3, 4], 4),
        "Completed under {pick:?}: the successor serves the named checkpoint"
    );
    for (arm, held) in [("Landed", &landed), ("Lost", &lost)] {
        assert!(
            held.gets.hits == completed.gets.hits && held.gets.missed.is_empty(),
            "{arm} under {pick:?}: the successor serves the bytes the sibling's serves"
        );
        assert_eq!(
            held.report.warm.installed, completed.report.warm.installed,
            "{arm} under {pick:?}: the installed count is the sibling's"
        );
    }
    format!(
        "checkpoint unit {} rounds {}",
        completed.unit, completed.ahead
    )
}

/// The payload history under `pick`. `Completed`: the successor serves the fill. `Landed` and `Lost`: the fill's
/// key answers missing, the installed count is the sibling's less one and every other object is served.
fn payload_arms(pick: Pick) -> String {
    let [completed, landed, lost] = arms(Kind::Payload, pick);
    assert_eq!(
        (completed.served(), completed.report.warm.installed),
        (vec![1, 2, 3, 4, FILL], 5),
        "Completed under {pick:?}: the successor serves the fill"
    );
    for (arm, held) in [("Landed", &landed), ("Lost", &lost)] {
        assert_eq!(
            (held.served(), &held.gets.missed, held.report.warm.installed),
            (vec![1, 2, 3, 4], &vec![FILL], 4),
            "{arm} under {pick:?}: the unpublished fill answers missing and nothing else does"
        );
    }
    format!("payload unit {} rounds {}", completed.unit, completed.ahead)
}

/// The control under `pick`: the payload history's `Landed` arm with the late write's bytes planted on the payload
/// unit of [`VICTIM`], an object of the named checkpoint, and no damage row. The successor's load opens over the
/// intact checkpoint and installs the object's entry, its GET of the object answers missing with no byte, and the
/// history ends in the oracle's rule for a retained entry outside every damage set that was never served. Each
/// judgment here is of what the successor did behind the plant, and a hit whose bytes are not its label's fails
/// first: the stray landing is the one place of these histories where bytes of another record lie under an
/// installed entry. The control's premises are those of the payload history's run, and that its owner served the
/// pick's rounds ahead of its kind's script. Returns the rule the history's violation names.
fn control(pick: Pick) -> &'static str {
    let seen = run(Kind::Payload, Arm::Strayed, pick);
    assert_eq!(
        seen.ahead, pick.rounds,
        "premise: the control under {pick:?}: the owner serves the pick's rounds ahead of its kind's script"
    );
    assert!(
        seen.gets.inexact.is_empty(),
        "the control under {pick:?}: every hit returns its label's exact bytes: {:?}",
        seen.gets.inexact
    );
    assert_eq!(
        (
            seen.outcome,
            seen.served(),
            &seen.gets.missed,
            &seen.gets.unserved
        ),
        (
            MetadataOutcome::Open,
            vec![2, 3, 4],
            &vec![VICTIM, FILL],
            &Vec::new()
        ),
        "the control under {pick:?}: the successor's load ends open over the named checkpoint, and its GETs of \
         object {VICTIM} and of the fill miss while every other object is served"
    );
    assert_eq!(
        seen.report.warm.installed, 4,
        "the control under {pick:?}: the successor installs every entry of the named checkpoint"
    );
    violated(seen.judged).1
}

/// One root's line: the three histories' arms and the control under `root`, with each kind's pick.
fn line(root: u64) -> String {
    let [journal, checkpoint, payload] = picks(root);
    let picked = [
        journal_arms(journal),
        checkpoint_arms(checkpoint),
        payload_arms(payload),
    ];
    assert_eq!(
        control(payload),
        crate::oracle::NEVER_SERVED,
        "the control under root {root} ends in the retention rule"
    );
    format!(
        "held-write: root {root}: {}: Completed, Landed and Lost passed and the control failed by its rule",
        picked.join(", ")
    )
}

/// Runs the three histories' arms and the control under each of `roots`, one or more distinct roots, on a thread
/// that serves no tenure. Returns one line for each root: the picked writes, with every arm passed and the control
/// ended in its rule.
///
/// # Errors
///
/// A refused root list; a call on a thread whose write guard is armed, as a serving tenure's is, or holds a record
/// that its caller has not taken; or, where a root's run panicked, one line for each root whose run did, in the order
/// of `roots`: the root, its ending, and the panic's location and text. The worker prints these lines as the case's
/// failure, and a reader takes each of them for a failed root, so the line of a root that passed is none of them: the
/// lines of all roots, as `Ok` returns them, go to the standard output ahead of that.
/// The ending is `failed` with the write guard's record where the record taken from the thread
/// behind the panic is not clean; otherwise `unsuccessful` where `premise:`, the prefix of each premise this module
/// states, stands anywhere in the panic's report, its location and its text, and `failed` for any other panic. A
/// refusal runs no root and leaves the thread's guard, its flag and its record, as the caller had it. Every root of
/// an admitted list runs, whatever the roots before it did.
fn on_roots(roots: &[u64]) -> Result<Vec<String>, String> {
    each_root(roots, line)
}

/// The long-run worker case's roots, in the order it runs them: the pinned roots and then roots 1 to 16.
fn long_run_roots() -> Vec<u64> {
    PINNED.into_iter().chain(1..=16).collect()
}

/// The long-run worker case's closing line, which counts its roots.
fn closing_line() -> String {
    format!(
        "held-write: {} pinned roots and roots 1 to 16, {} roots, each as declared",
        PINNED.len(),
        long_run_roots().len()
    )
}

/// The long-run worker case's run: [`on_roots`] under the pinned roots and under roots 1 to 16, with a closing line
/// that counts the roots.
///
/// # Errors
///
/// As [`on_roots`].
#[allow(
    dead_code,
    reason = "its one caller, the simulation worker's case `held_write_takeovers_pass_on_the_pinned_roots_and_roots_1_to_16`, builds in the `sim_worker` target alone"
)]
pub(crate) fn pinned_and_discovery_roots() -> Result<Vec<String>, String> {
    let mut lines = on_roots(&long_run_roots())?;
    lines.push(closing_line());
    Ok(lines)
}

/// [`on_roots`] with `line` as one root's run.
fn each_root(roots: &[u64], line: impl Fn(u64) -> String) -> Result<Vec<String>, String> {
    let mut distinct = BTreeSet::new();
    if roots.is_empty() || !roots.iter().all(|root| distinct.insert(*root)) {
        return Err(format!(
            "the held-write histories need one or more distinct roots: {roots:?}"
        ));
    }
    // Each root's tenures move the thread's whole guard record into their own world. A call inside a serving tenure
    // would take that tenure's record with them, and a record that the caller left untaken would be judged in the
    // first root's world. Both reads leave the flag and the record as they are.
    if write_guard::armed() {
        return Err(
            "the held-write histories run on a thread that serves no tenure: its write guard is armed"
                .to_string(),
        );
    }
    let untaken = write_guard::seen();
    if untaken != Guarded::default() {
        return Err(format!(
            "the held-write histories run on a thread whose write guard holds no record: the caller has not taken \
             {untaken:?}"
        ));
    }
    let (mut lines, mut failed) = (Vec::new(), Vec::new());
    for &root in roots {
        match crate::sim::unwind::caught(|| line(root)) {
            Ok(line) => lines.push(line),
            Err(panic) => {
                // A tenure that panics inside its `serve` call leaves its record on the thread, and at the unwind
                // its `serve` restores the flag the tenure found, so the `arm` below finds the flag clear. The
                // thread was unarmed with an empty record at entry, and a tenure that ends moves its record into
                // its world, so the record is this root's.
                write_guard::arm(false);
                let record = write_guard::take();
                // A record that is not clean is a failed judgment whatever the panic's text: no world took it to
                // judge it. Behind a clean record, a premise that did not form ends its root unsuccessful, and any
                // other panic is a failed judgment.
                let ending = if !record.clean() {
                    format!("failed: the write guard's record is not clean: {record:?}")
                } else if panic.contains("premise:") {
                    "unsuccessful".to_string()
                } else {
                    "failed".to_string()
                };
                let line = format!("held-write: root {root}: {ending}: {panic}");
                failed.push(line.clone());
                lines.push(line);
            }
        }
    }
    if failed.is_empty() {
        return Ok(lines);
    }
    println!("{}", lines.join("\n"));
    Err(failed.join("\n"))
}

/// A journal block held at the owner's kill, under the first pinned root: read whole where it landed, and the end of
/// the suffix's unflushed tail where it was lost.
#[test]
fn a_journal_block_held_at_the_owners_kill_is_read_whole_or_ends_the_unflushed_tail() {
    journal_arms(Pick::of(PINNED[0], Kind::Journal));
}

/// A checkpoint unit held at the owner's kill, under the first pinned root: the record names the earlier checkpoint
/// and every arm's successor installs and serves the same.
#[test]
fn a_checkpoint_unit_held_at_the_owners_kill_leaves_the_named_checkpoint_and_its_load() {
    checkpoint_arms(Pick::of(PINNED[0], Kind::Checkpoint));
}

/// A payload unit held at the owner's kill, under the first pinned root: its fill's key answers missing and every
/// other object is served.
#[test]
fn a_payload_unit_held_at_the_owners_kill_leaves_its_fill_missing_and_every_other_object_served() {
    payload_arms(Pick::of(PINNED[0], Kind::Payload));
}

/// The control: a late write that lands on the payload unit of an object of the named checkpoint fails the history's
/// retention rule.
#[test]
fn control_a_late_write_landed_on_a_unit_of_the_named_checkpoint_fails_retention() {
    let unserved = "a retained entry outside every damage set was never served after host loss";
    assert_eq!(control(Pick::of(PINNED[0], Kind::Payload)), unserved);
}

/// The table: each of the 40 picks a root can reach runs once. A root's draw comes to the first or the second of two
/// writes, the one block of the journal kind's fills or the second of two and the first or the second unit of the
/// stage, under 0 to 7 rounds; the payload kind's fill is one write, so its rounds alone vary. The table's ranges are
/// the bounds that reduce a root's draws, [`BLOCKS`], [`UNITS`] and [`ROUNDS`], so a bound that changes fails the
/// count. Each pick's three arms pass their kind's judgment, and on each payload pick the control ends in its rule:
/// 40 picks by three arms and 8 controls, 128 histories, which the test counts as they start. The judgments' texts
/// name 40 distinct picks, 16 of the journal kind, 16 of the checkpoint kind and 8 of the payload kind: two writes
/// that came to one block or one unit would print one text. A text states the fixture's calls of `Serving::step` over
/// the loop of rounds, ahead of its kind's script: each arm of a pick and its control made the pick's.
#[test]
fn each_pick_a_root_can_reach_passes_its_arms_and_the_control_fails_on_each_payload_pick() {
    let before = RUNS.get();
    let mut texts = BTreeSet::new();
    for rounds in 0..ROUNDS {
        for write in 0..BLOCKS as u64 {
            texts.insert(journal_arms(Pick { write, rounds }));
        }
        for write in 0..UNITS as u64 {
            texts.insert(checkpoint_arms(Pick { write, rounds }));
        }
        let pick = Pick { write: 0, rounds };
        texts.insert(payload_arms(pick));
        assert_eq!(
            control(pick),
            crate::oracle::NEVER_SERVED,
            "the control under {pick:?} ends in the retention rule"
        );
    }
    let of = |kind: &str| texts.iter().filter(|text| text.starts_with(kind)).count();
    assert_eq!(
        (
            texts.len(),
            of("journal"),
            of("checkpoint"),
            of("payload"),
            RUNS.get() - before
        ),
        (40, 16, 16, 8, 128),
        "the distinct picks, those of each kind, and the histories run: {texts:?}"
    );
}

/// Every pinned root's line: the three histories pass and the control fails by its rule. The roots pin both
/// placements of the journal block and both units of the staged checkpoint.
#[test]
fn the_held_write_histories_pass_and_their_control_fails_on_the_pinned_roots() {
    let lines = on_roots(&PINNED).unwrap_or_else(|failed| panic!("{failed}"));
    let tail = "Completed, Landed and Lost passed and the control failed by its rule";
    let picked = [
        "root 17: journal block 2 of 2 rounds 1, checkpoint unit 12 rounds 3, payload unit 44 rounds 2",
        "root 20: journal block 1 of 1 rounds 5, checkpoint unit 13 rounds 4, payload unit 44 rounds 2",
        "root 21: journal block 2 of 2 rounds 7, checkpoint unit 13 rounds 1, payload unit 44 rounds 7",
    ];
    assert_eq!(
        lines,
        picked.map(|picked| format!("held-write: {picked}: {tail}"))
    );
}

/// A journal block whose write failed ahead of the owner's kill, under the first pinned root: the owner writes it
/// again, and the recovery reads it whole.
#[test]
fn a_journal_block_failed_ahead_of_the_owners_kill_is_written_again_and_read_whole() {
    failed_beside_its_sibling(Kind::Journal, Pick::of(PINNED[0], Kind::Journal));
}

/// A checkpoint unit whose write failed ahead of the owner's kill, under the first pinned root: the record names
/// the earlier checkpoint and the recovery reads what it reads behind the sibling.
#[test]
fn a_checkpoint_unit_failed_ahead_of_the_owners_kill_leaves_the_named_checkpoint_and_its_load() {
    failed_beside_its_sibling(Kind::Checkpoint, Pick::of(PINNED[0], Kind::Checkpoint));
}

/// A payload unit whose write failed ahead of the owner's kill, under the first pinned root: its fill's key answers
/// missing and every other object is served.
#[test]
fn a_payload_unit_failed_ahead_of_the_owners_kill_leaves_its_fill_missing_and_every_other_object_served()
 {
    failed_beside_its_sibling(Kind::Payload, Pick::of(PINNED[0], Kind::Payload));
}

/// The table of the failed writes: each of the 40 picks a root can reach runs `Completed` and `Failed` once, 80
/// histories, which the test counts as they start. The picks that the runs report are distinct within their kind: 16
/// of the journal kind, 16 of the checkpoint kind and 8 of the payload kind, whose fill is one write.
#[test]
fn each_pick_a_root_can_reach_is_recovered_behind_its_failed_write_as_behind_its_sibling() {
    let before = RUNS.get();
    let kinds = [
        (Kind::Journal, BLOCKS),
        (Kind::Checkpoint, UNITS),
        (Kind::Payload, 1),
    ];
    let picked = kinds.map(|(kind, writes)| {
        let mut picked = BTreeSet::new();
        for write in 0..writes as u64 {
            for rounds in 0..ROUNDS {
                picked.insert(failed_beside_its_sibling(kind, Pick { write, rounds }));
            }
        }
        picked.len()
    });
    assert_eq!(
        (picked, RUNS.get() - before),
        ([16, 16, 8], 80),
        "the distinct picks of each kind and the histories run"
    );
}

/// C takes the shard over, serves, publishes a fill whose payload write the armed guard checks, and panics with
/// `text` inside its `serve` call: at the unwind `serve` restores the flag the tenure found, and the tenure's
/// record stays on the thread. With `overlap` the
/// warm bootstrap's hold skips the restore of the cut's extents into the allocator, the allocator control's plant:
/// the fill places over a restored payload unit and the record holds that W1 conflict.
fn a_tenure_panics_behind_its_fill(overlap: bool, text: &str) {
    use crate::storage::warm_sim::HOLD_SKIPS_RESTORE;
    let mut world = World::new(4, false);
    let (taken, _) = world.takeover(c_host());
    let taken = taken.expect("C's takeover");
    HOLD_SKIPS_RESTORE.with(|plant| plant.set(overlap));
    serve(&mut world, taken, Source::Named, |world, serving, _| {
        HOLD_SKIPS_RESTORE.with(|plant| plant.set(false));
        let opened = serving.open_suffix(&world.records);
        assert!(opened, "C's suffix opens");
        let published = serving.fill(world, FILL);
        assert!(published, "the owner publishes the fill");
        panic!("{text}");
    });
}

/// A root whose run panics is reported with the panic's text between the lines of the roots that passed, in the
/// order of a root list that is not ascending, and the roots behind it still run: the write guard that a tenure
/// panicking inside its `serve` call armed is cleared (the tenure's `serve` restores the flag the tenure found, and
/// `each_root` takes the record of the fill's write the tenure checked). Behind
/// a clean record the root reads unsuccessful where a premise did not form and failed otherwise. A tenure whose
/// guard recorded an overlap reads failed with that record, though its panic names a premise. The clearing runs at
/// the unwind and not ahead of the next root: behind a list whose last root panics, the thread is disarmed and the
/// tenure's record stands in that root's line and not on the thread.
#[test]
fn a_root_whose_run_panics_is_reported_as_its_failure_and_the_roots_behind_it_still_run() {
    let ran = Cell::new(0);
    let planted = |root: u64| {
        ran.set(ran.get() + 1);
        assert!(!write_guard::armed(), "the guard is clear at root {root}");
        assert_eq!(
            write_guard::take(),
            Guarded::default(),
            "the guard's record is empty at root {root}"
        );
        match root {
            2 => a_tenure_panics_behind_its_fill(false, "planted"),
            3 => a_tenure_panics_behind_its_fill(false, "premise: planted"),
            5 => a_tenure_panics_behind_its_fill(true, "premise: planted"),
            _ => {}
        }
        format!("root {root}")
    };
    let failed = each_root(&[4, 2, 5, 1, 3], planted);
    let failed = failed.expect_err("the planted panics fail the list");
    let lines: Vec<&str> = failed.lines().collect();
    let reported =
        |line: &str, head: &str, tail: &str| line.starts_with(head) && line.ends_with(tail);
    let unclean = "failed: the write guard's record is not clean: ";
    assert!(
        lines.len() == 3
            && reported(lines[0], "held-write: root 2: failed: ", ": planted")
            && !lines[0].contains(unclean)
            && reported(
                lines[1],
                &format!("held-write: root 5: {unclean}"),
                ": premise: planted"
            )
            && lines[1].contains(write_guard::W1)
            && reported(
                lines[2],
                "held-write: root 3: unsuccessful: ",
                ": premise: planted"
            ),
        "{failed}"
    );
    assert_eq!((ran.get(), write_guard::armed()), (5, false));
    assert_eq!(
        write_guard::take(),
        Guarded::default(),
        "the guard's record is empty behind the list"
    );
    // No root follows the last one to find the guard clear: the unwind itself disarms the thread and takes the
    // tenure's record into the root's line.
    let failed = each_root(&[1, 5], planted);
    let failed = failed.expect_err("the last root's panic fails the list");
    let lines: Vec<&str> = failed.lines().collect();
    assert!(
        lines.len() == 1
            && reported(
                lines[0],
                &format!("held-write: root 5: {unclean}"),
                ": premise: planted"
            )
            && lines[0].contains(write_guard::W1),
        "{failed}"
    );
    assert_eq!(
        (ran.get(), write_guard::armed()),
        (7, false),
        "the unwind of the last root disarms the thread"
    );
    assert_eq!(
        write_guard::seen(),
        Guarded::default(),
        "the last root's record stands in its line and not on the thread"
    );
}

/// A call on a thread whose guard is armed, with an empty record, is refused, and so is an empty or a repeated root
/// list: each refusal runs no root, and the armed thread stays armed with its record empty.
#[test]
fn a_call_on_an_armed_thread_or_with_a_refused_root_list_runs_no_root() {
    let ran = Cell::new(false);
    let marked = |root: u64| {
        ran.set(true);
        format!("root {root}")
    };
    write_guard::arm(true);
    let refused = each_root(&[1], marked);
    assert!(
        write_guard::arm(false),
        "the refusal leaves the caller's guard armed"
    );
    assert!(
        refused.is_err_and(|refusal| refusal.ends_with("its write guard is armed")) && !ran.get(),
        "a call on an armed thread is refused and runs no root"
    );
    assert_eq!(
        write_guard::take(),
        Guarded::default(),
        "the refusal leaves the caller's record empty"
    );
    let lists: [&[u64]; 2] = [&[], &[4, 4]];
    for roots in lists {
        let refused = each_root(roots, marked);
        assert!(
            refused.is_err_and(|refusal| refusal.contains("one or more distinct roots"))
                && !ran.get(),
            "the root list {roots:?} is refused and runs no root"
        );
    }
    let ran_on = each_root(&[1], marked);
    assert_eq!(
        (ran_on, ran.get()),
        (Ok(vec!["root 1".to_string()]), true),
        "a disarmed thread with an empty record runs its root"
    );
}

/// A disarmed thread whose guard holds a record that its caller has not taken is refused, and the refusal runs no
/// root and leaves the record for the caller's `take`: a root's first tenure would move the record into its own
/// world, which would judge the caller's conflict as the root's. The record is a real one, left by a tenure that
/// panicked inside its `serve` call: first the W1 conflict of a fill placed over a restored payload unit, then the
/// clean record of a fill that overlapped nothing, which counts its checked writes.
#[test]
fn a_caller_whose_guard_record_is_not_taken_is_refused_and_keeps_its_record() {
    for overlap in [true, false] {
        let panicked =
            crate::sim::unwind::caught(|| a_tenure_panics_behind_its_fill(overlap, "planted"));
        assert!(panicked.is_err(), "the tenure panics inside its serve call");
        assert!(
            !write_guard::armed(),
            "the panicking tenure's serve call restores the unarmed flag it found"
        );
        let left = write_guard::seen();
        let conflict = left.first.map(|conflict| conflict.rule);
        assert_eq!(
            (conflict, left.clean(), left.checked > 0),
            (overlap.then_some(write_guard::W1), !overlap, true),
            "the tenure's record holds the fill's checked writes, and W1 where the fill overlapped: {left:?}"
        );
        let ran = Cell::new(false);
        let refused = each_root(&[1], |root| {
            ran.set(true);
            format!("root {root}")
        });
        assert!(
            refused.is_err_and(|refusal| refusal.contains("the caller has not taken")),
            "a call on a thread whose guard holds an untaken record is refused: {left:?}"
        );
        assert!(!ran.get(), "the refused call runs no root");
        assert!(
            !write_guard::armed(),
            "the refusal leaves the caller's guard disarmed"
        );
        assert_eq!(
            write_guard::take(),
            left,
            "the record is intact at the caller's take"
        );
    }
}

/// The long-run worker case's roots, its closing line and each root's picks, held with no history run: the test
/// starts none, by the count of the histories started on its thread. The roots are the pinned roots 17, 20 and 21 and
/// then roots 1 to 16, 19 in that order, and the closing line counts them. The case's row in the test inventory holds
/// one member a root: the root's line between its `held-write: ` and the colon behind its picks. Every word of a
/// member follows from its root and the root's picks save two device units, which a run alone reads. The test holds
/// the number of neither: it takes the stage's first unit as the lowest checkpoint unit the members name, so a
/// member's checkpoint unit must be the one its root's checkpoint write comes to, and the fill's unit as the one the
/// first member names, which every member must then name. The pinned-roots case holds both numbers for its three
/// roots, and the long-run lane for all nineteen.
#[test]
fn the_long_run_roots_and_their_picks_match_the_inventory_row_and_the_closing_line_counts_them() {
    let before = RUNS.get();
    let roots = long_run_roots();
    let listed: Vec<u64> = [17, 20, 21].into_iter().chain(1..=16).collect();
    assert_eq!(roots, listed);
    assert_eq!(
        closing_line(),
        "held-write: 3 pinned roots and roots 1 to 16, 19 roots, each as declared"
    );
    let members = super::fleet::tests::inventory_members("long-run", "held-write-takeovers");
    // The device unit `member` names behind `kind`, or 0 where it names none.
    let unit = |member: &str, kind: &str| -> u32 {
        let named = member.split_once(&format!("{kind} unit "));
        let named = named.and_then(|(_, behind)| behind.split(' ').next()?.parse().ok());
        named.unwrap_or_default()
    };
    let stage = members.iter().map(|member| unit(member, "checkpoint"));
    let stage = stage.min().unwrap_or_default();
    let fill = members.first().map_or(0, |member| unit(member, "payload"));
    let picked: Vec<String> = (roots.iter())
        .map(|root| {
            let [journal, checkpoint, payload] = picks(*root);
            let blocks = journal.among(BLOCKS) + 1;
            format!(
                "root {root}: journal block {blocks} of {blocks} rounds {}, checkpoint unit {} rounds {}, payload \
                 unit {fill} rounds {}",
                journal.rounds,
                stage + checkpoint.among(UNITS) as u32,
                checkpoint.rounds,
                payload.rounds
            )
        })
        .collect();
    assert_eq!(picked, members, "the members of the inventory's row");
    assert_eq!(RUNS.get(), before, "the test starts no history");
}

mod late_landing;
