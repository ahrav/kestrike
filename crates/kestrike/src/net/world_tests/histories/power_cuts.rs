//! The three `pc1` histories with a cut run a tenure over a sealed
//! metadata area, cut power to the simulated disk while a named write
//! waits, then reopen the media warm. `pc1-no-cut` reopens the media under
//! continuous power. `pc2-cache-hidden`, the control, hides the device's
//! cache, cuts after the owner closes and reads the load through a probe
//! over a copy of the media. `pc3-cache-reported` attaches a volume over
//! facts that report a cache and checks the attach's refusal.
//!
//! The power-cut obligation, record
//! `a-power-cut-loses-only-writes-no-flush-covered`, permits loss only for
//! writes outside flush coverage. The oracle's rules "a retained entry
//! outside every damage set was lost on host loss" and "a hit of a version
//! an acknowledged invalidation covered" judge each reopen.
//!
//! [`PROFILE`] states each history's record, point and end. Each power cut
//! uses the handle that received the history's writes.
//!
//! Where its cut tears a root block, `pc1-root` carries that slot across the
//! relaunch and judges what the successor's own volume holds for it: the
//! torn-root rule holds when the successor's bootstrap took one verdict for
//! the slot, `root-invalid`, behind a read of the slot's block that returned
//! its bytes. When the cut leaves the old or new root intact, the relaunch
//! step's preload, its [`ONE_RECORD`] premise, and the script's later steps
//! determine the ending. The pinned
//! roots of the family's tests each tear the slot, which those tests assert
//! beside the ending.

use std::cell::{Cell, RefCell};
use std::rc::Rc;

use crate::failover::records::{Layout, NamedCheckpoint, Record, ShardRecord, delta_blocks};
use crate::failover::retire::Target;
use crate::oracle::{KeyId, Outcome as Answer, Recorder, Script, Tenure, Verdict, check};
use crate::storage::checkpoint::{WriteRefused, publish};
use crate::storage::device::identify_fixture::{Fields, HDD_CD02, facts_sized};
use crate::storage::device::sim::{
    CacheSetting, Capture, Captured, Delivery, HeldCommand, Report, SimControl,
};
use crate::storage::device::{
    AttachFacts, BlockWrite, CommandToken, DeriveRefusal, DeviceRange, Disk, Operation,
    ProfileRefusal,
};
use crate::storage::page_coverage::{Coverage, Fencing};
use crate::storage::store::Key as StoreKey;
use crate::storage::store::sim::{Arm, Shared};
use crate::storage::store::{Outcome as Committed, Store, Write};
use crate::storage::store_tests::{client, shard, stored};
use crate::storage::volume_fixture::{RootProbe, RootRefusal, forwarded_root, probed_root};
use crate::storage::warm_sim::warm_device;
use crate::storage::{
    AttachError, IO_UNIT, LoadRefusal, MetadataOutcome, RecoveryReport, Session, Slot, Storage,
};

use super::warm_loads::{
    Advanced, BODY, CUT, KEPT, KEY_2, KEY_3, LOADED_OPEN, LOOKED_UP, LOST, OWNER_CLOSED,
    PAGES_FENCED, PASS_PUBLISHED, PASS_STARTED, PROBED, RELAUNCHED, SUFFIX_LANDED, SUFFIX_OPENED,
    advance, arm_warm, bumped, close_first, fence_pages, fill_2, fill_3, invalidate_at,
    judged as judged_restart, look_ready, look_up, mark_landed, open_tenure_suffix, pass_ready,
    publish_2, publish_3, publish_pass, relaunch_warm, relaunchable, resident_unit, start_pass,
    suffix_landed, warm_state,
};
use super::*;

pub(super) const SEALED: &str = "the volume's metadata area is sealed";
const INVALIDATED: &str = "an INVALIDATE of key 1 acknowledged";
pub(super) const SECOND_STARTED: &str = "a second capture pass started";
pub(super) const OTHER_SLOT: &str = "the second pass staged outside the named slot";
const FIRST_NAMED: &str = "the record still names the first checkpoint";
const WHOLE_LOAD: &str = "the load of the first checkpoint left no unit failed or unread";
const CAPTURED: &str = "the device capture held every event";
const COVERED: &str = "the successor's coverage excludes key 1";
pub(super) const NAMED: &str = "the cut caught the named write before it executed";
const SECOND_IN_FLIGHT: &str = "the second pass was in flight at the cut";
const UNPUBLISHED: &str = "the publish refused the stage the cut caught";
const ATTACHED: &str = "the attach between the incarnations began";
const BUMPED: &str = "the bump before the attach activated a session";
const SUFFIX_BLOCK: &str = "the caught write lies at the suffix's first block";
const CARRIES_3: &str = "the caught write carries key 3's record";
pub(super) const ONLY_WAITING: &str = "the cut changed only writes that waited";
pub(super) const DROPPED: &str = "the cut left no command on the device";
pub(super) const HONEST: &str = "the cut was tagged honest";
const LYING: &str = "the cut was tagged lying";
const SINCE_ARM: &str = "the hidden cut changed only writes since the arm";
const ACKED_CHANGED: &str = "the cut changed a sector of an acknowledged write";
const HIDDEN: &str = "the device hides its cache";
const IMAGE_OLD: &str = "the named block read its old image";
const IMAGE_NEW: &str = "the named block read its new image";
const IMAGE_TORN: &str = "the named block read its row";
const ROOT_INVALID: &str = "the successor's gate read the torn root slot root-invalid";
const ONE_VERDICT: &str = "the successor took one torn-slot verdict";
const TORN_RETURNED: &str = "the torn root slot's read returned bytes";
const ROOTS_READ: &str = "both root slots read a root ahead of the cut";
const TAIL: &str = "the torn block ended the suffix before key 3";
const KEY_1_UNSERVED: &str = "the invalidated key 1 was not served";
const UNCUT_LOADED: &str = "the probe before the cut loaded";
const PRELOADED: &str = "the load ahead of the relaunch ended Open";
const ONE_RECORD: &str = "both loads took one record under one session";
const PROBE_REFUSED: &str = "the probe's load was refused";
const REFUSED: &str = "the attach refused VolatileWriteCache";
const NO_COMMAND: &str = "the refused attach made no driver call";

const REOPEN: crate::oracle::Hypothesis = crate::oracle::Hypothesis("power-cut-reopen");

const TORN_ROOT: &str = "a torn sealed root slot read other than root-invalid";
const TORN_NAMED: &str = "a checkpoint with a torn unit was named";
const TORN_BLOCK: &str = "a torn delta block did not end its suffix's tail";
const CACHE_ATTACHED: &str =
    "an attach over facts that report a cache was not refused VolatileWriteCache";
const CACHE_COMMAND: &str = "an attach refused for a reported cache called the device's driver";

/// A cut step waits at most `CUT_WAITS` visits for its named write.
const CUT_WAITS: u32 = 256;

const HIDDEN_JOURNAL: usize = 16 << 20;

#[derive(Clone, Copy, PartialEq, Eq)]
struct Block {
    session: u64,
    lsn: u64,
    byte: u64,
}

#[derive(Clone, Copy, PartialEq)]
struct Named {
    record: ShardRecord,
    session: u64,
}

#[derive(Default)]
pub(super) struct Cuts {
    waits: u32,
    first: Option<NamedCheckpoint>,
    armed: u64,
    uncut: Option<Named>,
    block: Option<Block>,
    /// The root slot whose block the cut tore; the relaunch step judges what the successor's volume holds for it.
    torn: Option<Slot>,
}

thread_local! {
    /// Whether the last cut left whole old and whole new sectors of its named block.
    static MIXED: Cell<bool> = const { Cell::new(false) };
    static IMAGE: Cell<Option<&'static str>> = const { Cell::new(None) };
    /// What the last relaunch's torn-root judgment made of the successor's volume.
    static TORN_JUDGED: Cell<Option<TornRoot>> = const { Cell::new(None) };
    /// The one verdict the last preload copy's bootstrap took for the root slot the cut tore.
    static COPIED: Cell<Option<RootProbe>> = const { Cell::new(None) };
}

fn cuts<'w>(world: &'w mut Mixed<'_, '_, '_>) -> &'w mut Cuts {
    world.history.cuts.get_or_insert_with(Box::default)
}

pub(super) fn arm_sealed(world: &mut Mixed<'_, '_, '_>, now: u64) -> u64 {
    MIXED.set(false);
    IMAGE.set(None);
    TORN_JUDGED.set(None);
    COPIED.set(None);
    world.history.cuts = Some(Box::default());
    let sealed = world.storage().block_write() == Some(BlockWrite::Sealed);
    if premised(world, sealed, SEALED) == 0 {
        return 0;
    }
    arm_warm(world, now)
}

fn hide_cache(world: &mut Mixed<'_, '_, '_>, _: u64) -> u64 {
    world.scene.control.set_cache(CacheSetting {
        delivery: Delivery::Hidden,
        journal_bytes: HIDDEN_JOURNAL,
        cost: 0,
    });
    cuts(world).armed = world.scene.control.capture().accepted;
    mark(world, HIDDEN)
}

fn invalidate_1(world: &mut Mixed<'_, '_, '_>, now: u64) -> u64 {
    let acked = invalidate_at(world, now, (1, 0));
    premised(world, acked, INVALIDATED)
}

pub(super) fn halt(world: &mut Mixed<'_, '_, '_>, _: u64) -> u64 {
    world.scene.control.set_halted(true);
    1
}

fn stored_record(world: &mut Mixed<'_, '_, '_>) -> ShardRecord {
    stored(&warm_state(world).records).1
}

pub(super) fn start_second(world: &mut Mixed<'_, '_, '_>, now: u64) -> u64 {
    cuts(world).first = stored_record(world).checkpoint;
    match start_pass(world, now) {
        0 => 0,
        _ => mark(world, SECOND_STARTED),
    }
}

type Seen = (Vec<HeldCommand>, Capture);

pub(super) fn seen(control: &SimControl) -> Seen {
    (control.held(), control.capture())
}

fn writes(capture: &Capture) -> impl DoubleEndedIterator<Item = (CommandToken, DeviceRange)> {
    capture.events.iter().filter_map(|event| match *event {
        Captured::Submitted {
            token,
            operation: Operation::Write,
            device,
            ..
        } => Some((token, device)),
        _ => None,
    })
}

fn waits(command: &HeldCommand) -> bool {
    command.operation == Operation::Write && !command.moved && !command.posted
}

fn waiting_write((held, capture): &Seen, start: u64) -> Option<CommandToken> {
    let waiting =
        |token: CommandToken| (held.iter()).any(|command| command.token == token && waits(command));
    let mut placed = writes(capture).rev().filter(|(_, device)| {
        device.start() == start && device.end() - device.start() == IO_UNIT as u64
    });
    placed.find_map(|(token, _)| waiting(token).then_some(token))
}

pub(super) fn delta_unit(layout: &Layout, lsn: u64) -> Option<u64> {
    let blocks = delta_blocks(layout);
    Some(layout.units - blocks + lsn.checked_rem(blocks)?)
}

pub(super) fn waiting_metadata(seen: &Seen, layout: &Layout) -> Option<(CommandToken, u64)> {
    let delta = delta_unit(layout, 0)? * IO_UNIT as u64..layout.units * IO_UNIT as u64;
    let mut region = writes(&seen.1).filter(|(_, device)| delta.contains(&device.start()));
    region.find_map(|(token, device)| {
        let start = device.start();
        (waiting_write(seen, start) == Some(token)).then_some((token, start))
    })
}

struct Caught {
    only: bool,
    dropped: bool,
    report: Report,
    span: std::ops::Range<usize>,
    old: Vec<u8>,
    new: Vec<u8>,
    after: Vec<u8>,
}

fn waiting_spans((held, capture): &Seen) -> Vec<(usize, usize)> {
    let span = |of: CommandToken| {
        let (_, device) = writes(capture).rev().find(|&(token, _)| token == of)?;
        let (start, end) = (device.start(), device.end());
        Some((usize::try_from(start).ok()?, usize::try_from(end).ok()?))
    };
    (held.iter().filter(|command| waits(command)))
        .filter_map(|command| span(command.token))
        .collect()
}

/// `changed` returns the byte offset of each 512-byte sector that differs between `before` and `after`, or `None`
/// when their lengths differ.
fn changed<'a>(
    before: &'a [u8],
    after: &'a [u8],
) -> Option<impl Iterator<Item = usize> + Clone + 'a> {
    let sectors = before.chunks(512).zip(after.chunks(512)).enumerate();
    let differing = sectors.filter(|(_, (old, new))| old != new);
    (before.len() == after.len()).then(|| differing.map(|(sector, _)| sector * 512))
}

fn cut_waiting(
    (control, seen): (&SimControl, &Seen),
    (token, start): (CommandToken, u64),
    seed: u64,
) -> Option<Caught> {
    let new = control
        .submitted(token)
        .filter(|new| new.len() == IO_UNIT)?;
    let from = usize::try_from(start).ok()?;
    let span = from..from.checked_add(new.len())?;
    let waiting = waiting_spans(seen);
    let media = control.shared_media();
    let before = media.borrow().clone();
    let old = before.get(span.clone())?.to_vec();
    let report = control.cut(seed).report;
    let media = media.borrow();
    let waited = |at: usize| waiting.iter().any(|&(from, to)| from <= at && at < to);
    let after = media.get(span.clone())?.to_vec();
    Some(Caught {
        only: changed(&before, &media).is_some_and(|mut sectors| sectors.all(waited)),
        dropped: control.outstanding() == 0,
        report,
        span,
        old,
        new,
        after,
    })
}

fn image(cut: &Caught) -> &'static str {
    if cut.after == cut.new {
        return IMAGE_NEW;
    }
    if cut.after == cut.old {
        return IMAGE_OLD;
    }
    let sectors = cut.after.chunks(512).zip(cut.old.chunks(512));
    let mut sectors = sectors.zip(cut.new.chunks(512));
    MIXED.set(sectors.all(|((after, old), new)| after == old || after == new));
    IMAGE_TORN
}

/// Whether the block that the thread's last cut named reads neither its old nor its new image whole.
pub(in super::super) fn cut_was_torn() -> bool {
    IMAGE.get() == Some(IMAGE_TORN)
}

fn record_cut(world: &mut Mixed<'_, '_, '_>, cut: Option<&Caught>) -> u64 {
    let Some(cut) = cut else {
        return premised(world, false, NAMED);
    };
    mark(world, NAMED);
    if premised(world, cut.only, ONLY_WAITING) == 0 || premised(world, cut.dropped, DROPPED) == 0 {
        return 0;
    }
    let read = image(cut);
    IMAGE.set(Some(read));
    mark(world, read);
    let tag = match cut.report {
        Report::Honest => HONEST,
        Report::Lying => LYING,
    };
    mark(world, tag)
}

fn abandon_pass(world: &mut Mixed<'_, '_, '_>) {
    let warm = warm_state(world);
    let staged = warm.pass.take().and_then(|mut pass| pass.staged.take());
    if let Some(stage) = staged {
        stage.abandon(&mut warm.possible);
    }
}

fn waited(world: &mut Mixed<'_, '_, '_>) -> u64 {
    let state = cuts(world);
    state.waits = state.waits.saturating_add(1);
    if state.waits < CUT_WAITS {
        return STAY;
    }
    premised(world, false, NAMED)
}

pub(super) fn cut_unit(world: &mut Mixed<'_, '_, '_>, now: u64) -> u64 {
    cut_unit_stage(world, now, Offer::Staged)
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Offer {
    Staged,
    StagedThenUnnamed,
    Forged,
    ForgedLostReply,
    ForgedAnsweredUnverified,
    ForgedLostWrite,
    ForgedOverOldUnit,
}

fn cut_unit_stage(world: &mut Mixed<'_, '_, '_>, now: u64, offer: Offer) -> u64 {
    let control = world.scene.control.clone();
    let seen = seen(&control);
    if seen.1.overflow {
        return premised(world, false, CAPTURED);
    }
    let first = cuts(world).first;
    let named = first.map(|first| first.slot);
    let warm = warm_state(world);
    let staged = warm.pass.as_ref().and_then(|pass| pass.staged.as_ref());
    let slot = staged.map(|stage| stage.slot());
    let start = slot.and_then(|slot| warm.layout.prefix_unit(slot, 0));
    let start = start.map(|unit| unit * IO_UNIT as u64);
    let waiting = start.and_then(|start| Some((waiting_write(&seen, start)?, start)));
    let Some(named_write) = waiting else {
        return match advance(world, now) {
            Advanced::Waiting => waited(world),
            _ => premised(world, false, SECOND_IN_FLIGHT),
        };
    };
    if premised(world, named.is_some() && slot != named, OTHER_SLOT) == 0 {
        return 0;
    }
    let mut cut = cut_waiting((&control, &seen), named_write, world.profile.root);
    if offer == Offer::ForgedOverOldUnit
        && let Some(cut) = cut.as_mut()
    {
        control.shared_media().borrow_mut()[cut.span.clone()].copy_from_slice(&cut.old);
        cut.after.clone_from(&cut.old);
    }
    let recorded = record_cut(world, cut.as_ref());
    if recorded == 0 || !world.history.marks.contains(&IMAGE_TORN) {
        abandon_pass(world);
        return recorded;
    }
    let answer = cut.map_or(Offered::Unmade, |cut| offered(world, offer, &cut.after));
    abandon_pass(world);
    if offer == Offer::StagedThenUnnamed {
        unname(world);
    }
    let stored = stored_record(world).checkpoint;
    if answer == Offered::Accepted || stored.is_some_and(|_| stored != first) {
        return fail(world, Obligation::Restart, rule!(TORN_NAMED));
    }
    if stored.is_none() {
        return premised(world, false, FIRST_NAMED);
    }
    let refused = answer == Offered::Refused(WriteRefused::Unverified);
    premised(world, refused, UNPUBLISHED)
}

fn unname(world: &mut Mixed<'_, '_, '_>) {
    let mut store = warm_state(world).records.clone();
    let (expect, record) = stored(&store);
    let unnamed = ShardRecord {
        checkpoint: None,
        cut: 0,
        ..record
    };
    let value = unnamed.encode();
    let written = store.write(&StoreKey::Shard(shard()), &Write::Exact { expect, value });
    assert!(
        matches!(written, Committed::Committed(_)),
        "the store commits the record that names no checkpoint: {written:?}"
    );
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Offered {
    Unmade,
    Accepted,
    Refused(WriteRefused),
}

fn offered(world: &mut Mixed<'_, '_, '_>, offer: Offer, landed: &[u8]) -> Offered {
    offer_stage(world, offer, landed).unwrap_or(Offered::Unmade)
}

fn offer_stage(world: &mut Mixed<'_, '_, '_>, offer: Offer, landed: &[u8]) -> Option<Offered> {
    let storage = world.storage();
    let session = world.scene.owner.tenure().get();
    let warm = warm_state(world);
    let stage = warm.pass.as_mut()?.staged.as_mut()?;
    let slot = stage.slot();
    for unit in 0..stage.named().units {
        let mut read = stage.units().get(unit as usize)?.clone();
        if unit == 0 && matches!(offer, Offer::Staged | Offer::StagedThenUnnamed) {
            read.get_mut(..landed.len())
                .filter(|bytes| bytes.len() == IO_UNIT)?
                .copy_from_slice(landed);
        }
        stage.read_back((slot, unit), &read);
    }
    let mut host = client(&warm.records);
    let read = host.read::<ShardRecord>(StoreKey::Shard(shard())).ok()?;
    let proof = storage.cut_intact((shard(), session), stage.named().capture);
    let named = (Target::of(read.value()), read.value().checkpoint);
    let proven = (&proof.ok()?, storage.capture_epoch());
    match offer {
        Offer::ForgedLostReply => warm.records.schedule(Arm::Timeout { commit: true }),
        Offer::ForgedLostWrite => warm.records.schedule(Arm::LostWrite),
        _ => {}
    }
    let answer = publish(&mut host, &mut warm.possible, &read, named, proven, stage);
    Some(match (offer, answer) {
        (Offer::ForgedAnsweredUnverified, _) => Offered::Refused(WriteRefused::Unverified),
        (_, Ok(_)) => Offered::Accepted,
        (_, Err(refusal)) => Offered::Refused(refusal),
    })
}

fn cut_block(world: &mut Mixed<'_, '_, '_>, now: u64) -> u64 {
    let control = world.scene.control.clone();
    let seen = seen(&control);
    if seen.1.overflow {
        return premised(world, false, CAPTURED);
    }
    let layout = warm_state(world).layout;
    let Some((token, start)) = waiting_metadata(&seen, &layout) else {
        world.owner_due = now;
        return waited(world);
    };
    let first = suffix_first(world);
    cuts(world).block = first;
    if premised(
        world,
        first.is_some_and(|block| block.byte == start),
        SUFFIX_BLOCK,
    ) == 0
    {
        return 0;
    }
    let unit = control.submitted(token);
    let carries = unit.is_some_and(|unit| unit.windows(32).any(|bytes| bytes == key(3)));
    if premised(world, carries, CARRIES_3) == 0 {
        return 0;
    }
    let cut = cut_waiting((&control, &seen), (token, start), world.profile.root);
    record_cut(world, cut.as_ref())
}

fn suffix_first(world: &mut Mixed<'_, '_, '_>) -> Option<Block> {
    let session = world.scene.owner.tenure().get();
    let record = stored_record(world);
    let suffixes = record.ancestry.as_slice();
    let own = suffixes.last().filter(|suffix| suffix.session == session)?;
    let unit = delta_unit(&warm_state(world).layout, own.start)?;
    Some(Block {
        session,
        lsn: own.start,
        byte: unit * IO_UNIT as u64,
    })
}

fn publish_3_halted(world: &mut Mixed<'_, '_, '_>, now: u64) -> u64 {
    world.scene.control.set_halted(true);
    publish_3(world, now)
}

fn between(
    media: &crate::storage::device::sim::Media,
    session: crate::storage::Session,
    seed: u64,
) -> Result<(Slot, Caught), &'static str> {
    use crate::storage::owner_fixture::arena;
    let storage = super::super::Geometry::SealedWarm.storage();
    let buffers = arena(8);
    let authority = crate::storage::ServingAuthority::fixture_under(session);
    let attached =
        crate::storage::volume_fixture::attach_under(&storage, &buffers, media, authority);
    let (mut volume, control) = attached.map_err(|_| ATTACHED)?;
    let mut out = Vec::with_capacity(16);
    for _ in 0..1024 {
        let seen = seen(&control);
        if seen.1.overflow {
            return Err(CAPTURED);
        }
        let waiting = |slot: Slot| {
            let at = slot.block() * IO_UNIT as u64;
            Some((slot, waiting_write(&seen, at)?, at))
        };
        if let Some((slot, token, start)) = [Slot::A, Slot::B].into_iter().find_map(waiting) {
            let cut = cut_waiting((&control, &seen), (token, start), seed).ok_or(NAMED)?;
            drop(volume);
            return Ok((slot, cut));
        }
        if volume.metadata_outcome() != MetadataOutcome::Bootstrapping {
            break;
        }
        control.tick(64);
        let _ = volume.poll_storage(0, &mut out);
        out.clear();
    }
    Err(NAMED)
}

fn cut_root(world: &mut Mixed<'_, '_, '_>, _: u64) -> u64 {
    let Some((_, session)) = bumped(world) else {
        return premised(world, false, BUMPED);
    };
    let media = world.scene.control.shared_media();
    let rooted = [Slot::A, Slot::B].map(|slot| probed_root(&media, slot)) == [RootProbe::Root; 2];
    if premised(world, rooted, ROOTS_READ) == 0 {
        return 0;
    }
    let (slot, cut) = match between(&media, session, world.profile.root) {
        Ok(caught) => caught,
        Err(premise) => return premised(world, false, premise),
    };
    let recorded = record_cut(world, Some(&cut));
    if recorded != 0 && world.history.marks.contains(&IMAGE_TORN) {
        cuts(world).torn = Some(slot);
    }
    recorded
}

/// What the torn-root rule makes of what the successor's volume holds for the torn slot.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum TornRoot {
    Held,
    Broken,
    /// The named premise remains unformed, so the run yields no torn-root verdict.
    Unformed(&'static str),
}

/// What a volume holds of its bootstrap's root gate for one slot: the one verdict the bootstrap took for the slot
/// (`forwarded_root` of the volume fixture), and whether a probe read of the slot's own block returned its bytes
/// ahead of that verdict (`Volume::root_returned`).
type Gated = (Option<RootProbe>, bool);

/// Two premises come ahead of the rule. The successor's bootstrap took exactly one verdict for the torn slot, and
/// the slot's own read returned its bytes: a verdict behind a read that failed or was refused shows nothing of the
/// torn bytes. Behind both, the rule holds for `root-invalid` and breaks for every other verdict, an unread slot
/// included, which is a returned read that the successor took as unread.
fn torn_root((forwarded, returned): Gated) -> TornRoot {
    match (forwarded, returned) {
        (None, _) => TornRoot::Unformed(ONE_VERDICT),
        (Some(_), false) => TornRoot::Unformed(TORN_RETURNED),
        (Some(RootProbe::Refused(RootRefusal::Invalid)), true) => TornRoot::Held,
        (Some(_), true) => TornRoot::Broken,
    }
}

/// [`torn_root`] judges `see`'s projection of what the successor's own volume holds for `torn`, the root slot the
/// cut tore.
fn judge_torn_root(world: &mut Mixed<'_, '_, '_>, torn: Slot, see: fn(Gated) -> Gated) -> u64 {
    let owner = &world.scene.owner;
    let seen = see((owner.forwarded_root(torn), owner.root_returned(torn)));
    let judged = torn_root(seen);
    TORN_JUDGED.set(Some(judged));
    match judged {
        TornRoot::Held => mark(world, ROOT_INVALID),
        TornRoot::Broken => fail(world, Obligation::Restart, rule!(TORN_ROOT)),
        TornRoot::Unformed(premise) => premised(world, false, premise),
    }
}

fn acknowledged(capture: &Capture, armed: u64) -> [Vec<(u64, u64)>; 2] {
    use crate::storage::device::Classification;
    let mut submitted = Vec::new();
    let mut accepted = Vec::new();
    let mut acked = Vec::new();
    for &event in &capture.events {
        match event {
            Captured::Submitted {
                token,
                operation: Operation::Write,
                device,
                ordinal,
                ..
            } if ordinal >= armed => {
                submitted.push((token, device));
                accepted.push((device.start(), device.end()));
            }
            Captured::Delivered { token, status } => {
                let Some(at) = submitted.iter().rposition(|&(of, _)| of == token) else {
                    continue;
                };
                let (_, device) = submitted.swap_remove(at);
                if status.classify(device.byte_len()) == Classification::Success {
                    acked.push((device.start(), device.end()));
                }
            }
            _ => {}
        }
    }
    [accepted, acked]
}

fn cut_hidden(world: &mut Mixed<'_, '_, '_>, _: u64) -> u64 {
    let control = world.scene.control.clone();
    let capture = control.capture();
    if capture.overflow {
        return premised(world, false, CAPTURED);
    }
    let [accepted, acked] = acknowledged(&capture, cuts(world).armed);
    let media = control.shared_media();
    let before = media.borrow().clone();
    let cut = control.cut(world.profile.root);
    let media = media.borrow();
    let lying = cut.report == Report::Lying;
    let within = |spans: &[(u64, u64)], sector: usize| {
        let sector = sector as u64;
        (spans.iter()).any(|&(start, end)| start <= sector && sector < end)
    };
    let changed = changed(&before, &media);
    let since = (changed.clone())
        .is_some_and(|mut sectors| sectors.all(|sector| within(&accepted, sector)));
    let acked = changed.is_some_and(|mut sectors| sectors.any(|sector| within(&acked, sector)));
    drop(media);
    if premised(world, lying, LYING) == 0 || premised(world, since, SINCE_ARM) == 0 {
        return 0;
    }
    premised(world, acked, ACKED_CHANGED)
}

struct Twin {
    named: Named,
    session: Session,
    fencing: Fencing,
}

fn twin(world: &mut Mixed<'_, '_, '_>) -> Option<Twin> {
    let records = warm_state(world).records.0.borrow().clone();
    let store = Shared(Rc::new(RefCell::new(records)));
    let mut host = client(&store);
    let read = host.read::<ShardRecord>(StoreKey::Shard(shard())).ok()?;
    let bumped = host.bump(&read).ok()?;
    let record = *bumped.committed().value();
    let session = Session::activate(bumped).ok()?;
    let fencing = super::covered_successors::fenced_pages(&store, &session)?;
    let named = Named {
        record,
        session: session.get(),
    };
    Some(Twin {
        named,
        session,
        fencing,
    })
}

fn excluded(fencing: Option<&Fencing>) -> bool {
    let coverage = fencing.and_then(Fencing::coverage);
    coverage.is_some_and(|coverage| coverage.excludes(&key(1), crate::storage::CacheVersion(0)))
}

fn resident_keys(storage: &Storage<TestPlatform>, keys: &[u8]) -> Vec<u8> {
    let held = |&&n: &&u8| resident_unit(storage, n).is_some();
    keys.iter().filter(held).copied().collect()
}

struct Loaded {
    outcome: MetadataOutcome,
    damage: u32,
    resident: Vec<u8>,
    /// The one verdict the copy's bootstrap took for the root slot the cut tore.
    torn: Option<RootProbe>,
}

const COPY_PAIR: (u64, u64) = (0x706f_7765_725f_6375, 0x745f_636f_7079_5f6c);

fn loaded_copy(
    world: &Mixed<'_, '_, '_>,
    named: (&ShardRecord, Layout, Session),
    coverage: Option<&Coverage>,
) -> Option<Loaded> {
    use crate::storage::owner_fixture::{arena, storage_warm_as};
    let media = world.scene.control.shared_media().borrow().clone();
    let media = Rc::new(RefCell::new(media));
    let (shape, chunk_len) = super::super::Geometry::Warm.shape();
    let mut storage = storage_warm_as(shape, chunk_len);
    let (k0, k1) = COPY_PAIR;
    storage.install_hasher(crate::index::KeyHasher::with_key_pair(k0, k1));
    let buffers = arena(8);
    let device = warm_device(&storage, &buffers, &media, named, None, coverage)?;
    let outcome = device.volume.metadata_outcome();
    let resident = match outcome {
        MetadataOutcome::Open => resident_keys(&storage, &[1, 2, 3]),
        _ => Vec::new(),
    };
    let torn = world.history.cuts.as_ref().and_then(|cuts| cuts.torn);
    Some(Loaded {
        outcome,
        damage: device.volume.recovery_report().warm.suffix_damage,
        resident,
        torn: torn.and_then(|slot| forwarded_root(&device.volume, slot)),
    })
}

fn probe_uncut(world: &mut Mixed<'_, '_, '_>, _: u64) -> u64 {
    probe_uncut_of(world, |record| record)
}

fn probe_uncut_of(world: &mut Mixed<'_, '_, '_>, alter: fn(ShardRecord) -> ShardRecord) -> u64 {
    let layout = warm_state(world).layout;
    let Some(twin) = twin(world) else {
        return premised(world, false, UNCUT_LOADED);
    };
    let Twin { named, session, .. } = twin;
    cuts(world).uncut = Some(named);
    let coverage = twin.fencing.coverage();
    let loaded = loaded_copy(world, (&alter(named.record), layout, session), coverage);
    probe_uncut_settled(
        world,
        loaded.map(|loaded| (loaded.outcome, loaded.resident)),
    )
}

fn probe_uncut_settled(
    world: &mut Mixed<'_, '_, '_>,
    loaded: Option<(MetadataOutcome, Vec<u8>)>,
) -> u64 {
    let kept = loaded == Some((MetadataOutcome::Open, vec![2, 3]));
    premised(world, kept, UNCUT_LOADED)
}

fn probe_hidden(world: &mut Mixed<'_, '_, '_>, _: u64) -> u64 {
    let Some((record, session)) = bumped(world) else {
        return premised(world, false, PROBED);
    };
    let behind = Named {
        record,
        session: session.get(),
    };
    let same = cuts(world).uncut == Some(behind);
    if premised(world, same, ONE_RECORD) == 0 {
        return 0;
    }
    let warm = warm_state(world);
    let layout = warm.layout;
    let store = warm.records.clone();
    let fencing = super::covered_successors::fenced_pages(&store, &session);
    if premised(world, excluded(fencing.as_ref()), COVERED) == 0 {
        return 0;
    }
    let coverage = fencing.as_ref().and_then(Fencing::coverage);
    let loaded = loaded_copy(world, (&record, layout, session), coverage);
    probe_settled(world, loaded.map(|loaded| loaded.outcome))
}

fn probe_settled(world: &mut Mixed<'_, '_, '_>, outcome: Option<MetadataOutcome>) -> u64 {
    let refused = MetadataOutcome::Unloadable(LoadRefusal::StaleWrite);
    if outcome.is_none() {
        return premised(world, false, PROBED);
    }
    if premised(world, outcome == Some(refused), PROBE_REFUSED) == 0 {
        return 0;
    }
    warm_state(world).probed = Some(Vec::new());
    mark(world, PROBED)
}

fn preload(
    world: &mut Mixed<'_, '_, '_>,
    alter: fn(ShardRecord) -> ShardRecord,
    covered: bool,
) -> Result<Named, u64> {
    let layout = warm_state(world).layout;
    let Some(twin) = twin(world) else {
        return Err(premised(world, false, PRELOADED));
    };
    let Twin { named, session, .. } = twin;
    let marks = &world.history.marks;
    let torn = marks.contains(&IMAGE_TORN) && marks.contains(&KEY_3);
    let coverage = twin.fencing.coverage().filter(|_| covered);
    let loaded = loaded_copy(world, (&alter(named.record), layout, session), coverage);
    COPIED.set(loaded.as_ref().and_then(|loaded| loaded.torn));
    match loaded.map(|loaded| (loaded.outcome, loaded.damage)) {
        Some((MetadataOutcome::Open, _)) => {
            mark(world, PRELOADED);
            Ok(named)
        }
        Some((_, damage)) if torn && damage > 0 => {
            Err(fail(world, Obligation::Restart, rule!(TORN_BLOCK)))
        }
        _ => Err(premised(world, false, PRELOADED)),
    }
}

fn relaunch_reported(world: &mut Mixed<'_, '_, '_>, now: u64) -> u64 {
    relaunch_seen(world, now, |seen| seen)
}

/// Where the cut tore a root slot, the relaunch ends with [`judge_torn_root`] under `see`.
fn relaunch_seen(world: &mut Mixed<'_, '_, '_>, now: u64, see: fn(Gated) -> Gated) -> u64 {
    let named = match preload(world, |record| record, true) {
        Ok(named) => named,
        Err(ended) => return ended,
    };
    if relaunch_warm(world, now) == 0 {
        return 0;
    }
    let warm = warm_state(world);
    let relaunched = warm.read.as_ref().map(|read| Named {
        record: *read.value(),
        session: warm.successor,
    });
    let recorded = premised(world, relaunched == Some(named), ONE_RECORD);
    match cuts(world).torn {
        Some(torn) if recorded != 0 => judge_torn_root(world, torn, see),
        _ => recorded,
    }
}

fn attach_reported(world: &mut Mixed<'_, '_, '_>, _: u64) -> u64 {
    attach_over(world, (HDD_CD02, BlockWrite::Sealed), Behind::Idle)
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Behind {
    Idle,
    Serviced,
}

fn attach_over(world: &mut Mixed<'_, '_, '_>, facts: (Fields, BlockWrite), behind: Behind) -> u64 {
    use crate::storage::owner_fixture::arena;
    use crate::storage::portable::scripted::ScriptedClock;
    use crate::storage::volume_fixture::{DEPTH, TICK, config_for};
    let (fields, block_write) = facts;
    let config = crate::storage::device::sim::SimConfig {
        max_transfer: fields.limits.command,
        ..config_for(7)
    };
    let facts = AttachFacts {
        block_write,
        ..facts_sized(fields, config.capacity / 512)
    };
    let media = crate::storage::device::sim::media(config.capacity);
    let (disk, control) = crate::storage::device::sim::sim_attached(config, media, facts);
    let storage = super::super::Geometry::SealedWarm.storage();
    let buffers = arena(8);
    let calls = control.driver_calls();
    let mut attached = crate::storage::Volume::attach(
        &storage,
        &buffers,
        disk,
        ScriptedClock::trusted(),
        crate::storage::ServingAuthority::fixture(),
        DEPTH,
        TICK,
        &mut crate::storage::EngineBudget::new(1 << 25),
    );
    let refused = matches!(
        attached,
        Err((
            AttachError::Profile(DeriveRefusal::Ineligible(
                ProfileRefusal::VolatileWriteCache
            )),
            _
        ))
    );
    let admitted = attached.is_ok();
    if behind == Behind::Serviced
        && let Err((_, disk)) = &mut attached
    {
        disk.service();
    }
    let sent = control.driver_calls() - calls;
    drop(attached);
    if admitted {
        return fail(world, Obligation::Restart, rule!(CACHE_ATTACHED));
    }
    if premised(world, refused, REFUSED) == 0 {
        return 0;
    }
    if sent != 0 {
        return fail(world, Obligation::Restart, rule!(CACHE_COMMAND));
    }
    mark(world, NO_COMMAND)
}

struct Reopen {
    probed: bool,
    served: Vec<u8>,
    resident: Vec<u8>,
}

fn reopened(world: &Mixed<'_, '_, '_>) -> Reopen {
    let warm = world.history.warm.as_ref().expect("the warm-load state");
    if let Some(resident) = warm.probed.clone() {
        return Reopen {
            probed: true,
            served: Vec::new(),
            resident,
        };
    }
    let keys: Vec<u8> = warm.published.iter().map(|row| row.0).collect();
    Reopen {
        probed: false,
        served: warm.served.clone(),
        resident: resident_keys(world.storage(), &keys),
    }
}

type Violated = Option<Option<(Obligation, &'static str)>>;

fn judge_keys(world: &Mixed<'_, '_, '_>, reopen: &Reopen, landed: bool) -> (bool, Violated) {
    let warm = world.history.warm.as_ref().expect("the warm-load state");
    let tenure = Tenure {
        g: warm.successor >> 32,
        a: warm.successor & 0xFFFF_FFFF,
    };
    let mut kept = false;
    for &(n, label, unit) in &warm.published {
        let (served, resident) = (reopen.served.contains(&n), reopen.resident.contains(&n));
        let mut rows = Script::new();
        rows.publish_sized(KeyId(n), label, 0, BODY);
        if n == 1 {
            rows.invalidate(KeyId(n), Answer::Acknowledged);
        }
        if n == 2 || (n == 3 && landed) {
            rows.captured(REOPEN, (KeyId(n), label), CUT, (0, unit as u32));
        }
        rows.activate(REOPEN, Some(tenure), Some(CUT));
        rows.in_tenure(Some(tenure));
        if resident && (n == 1 || served) {
            rows.restore(KeyId(n), label, CUT);
        }
        if served {
            let op = rows.lookup(KeyId(n), Answer::Hit, Some(label));
            let bytes = Recorder::content(KeyId(n), label, 0, BODY);
            rows.deliver_sized(op, KeyId(n), label, (0, BODY), Answer::Complete, bytes);
        } else if !reopen.probed {
            rows.lookup(KeyId(n), Answer::Missing, None);
        }
        let verdict = check(&rows.finish());
        match verdict {
            Verdict::Pass(_) => kept |= verdict.satisfies(&[Obligation::Restart]),
            Verdict::Violation(_) | Verdict::Inconclusive(_) => {
                return (kept, Some(verdict.violated()));
            }
        }
    }
    (kept, None)
}

#[derive(Clone, Copy)]
struct Tail {
    served: bool,
    resident: bool,
    tails: u32,
    damage: u32,
    certified_past: bool,
}

fn tail_ended(tail: Tail) -> bool {
    !tail.served && !tail.resident && (tail.tails, tail.damage) == (1, 0) && !tail.certified_past
}

/// Whether one of `ends`, each a `(session, certified end)` a load offered, lies past `block`: an end under the
/// block's session above the block's LSN, an end under any other session, or any end while `block` is `None`.
fn certified_past(block: Option<Block>, ends: &[(u64, u64)]) -> bool {
    let past = |&(session, end): &(u64, u64)| {
        block.is_none_or(|block| session != block.session || end > block.lsn)
    };
    ends.iter().any(past)
}

fn tail_of(world: &mut Mixed<'_, '_, '_>, reopen: &Reopen) -> Tail {
    let block = world.history.cuts.as_ref().and_then(|cuts| cuts.block);
    let report = world.scene.owner.recovery_report().warm;
    let ends = (world.scene.owner.certified()).expect("the reopened owner's attach committed");
    Tail {
        served: reopen.served.contains(&3),
        resident: reopen.resident.contains(&3),
        tails: report.suffix_tails,
        damage: report.suffix_damage,
        certified_past: certified_past(block, ends.as_slice()),
    }
}

/// A whole load decodes and reads every unit of its named slot: its report counts zero failed units and zero unread
/// units and holds `first_damage: None`.
fn whole_load(loaded: &RecoveryReport) -> bool {
    let warm = loaded.warm;
    (warm.failed_units, warm.unread_units, warm.first_damage) == (0, 0, None)
}

fn judge_cut(world: &mut Mixed<'_, '_, '_>, _: u64) -> u64 {
    judge_cut_loaded(world, |report| report)
}

/// When the history records a first checkpoint, [`whole_load`] checks `read`'s projection of the successor's
/// recovery report.
fn judge_cut_loaded(
    world: &mut Mixed<'_, '_, '_>,
    read: fn(RecoveryReport) -> RecoveryReport,
) -> u64 {
    let marks = &world.history.marks;
    let landed = marks.contains(&SUFFIX_LANDED) || marks.contains(&IMAGE_NEW);
    let torn = marks.contains(&IMAGE_TORN) && marks.contains(&KEY_3);
    let first = world.history.cuts.as_ref().and_then(|cuts| cuts.first);
    let reopen = reopened(world);
    let (kept, ended) = judge_keys(world, &reopen, landed);
    if !reopen.probed && !reopen.served.contains(&1) {
        mark(world, KEY_1_UNSERVED);
    }
    if matches!(ended, Some(Some(_))) {
        return judged_restart(world, ended);
    }
    if torn && !tail_ended(tail_of(world, &reopen)) {
        return fail(world, Obligation::Restart, rule!(TORN_BLOCK));
    }
    if first.is_some() {
        let named = stored_record(world).checkpoint == first;
        if premised(world, named, FIRST_NAMED) == 0 {
            return 0;
        }
        let loaded = read(world.scene.owner.recovery_report());
        if premised(world, whole_load(&loaded), WHOLE_LOAD) == 0 {
            return 0;
        }
    }
    let covered = reopen.probed || {
        let fencing = world.scene.owner.coverage_mut();
        excluded(fencing.map(|fencing| &*fencing))
    };
    if !reopen.probed && premised(world, covered, COVERED) == 0 {
        return 0;
    }
    if torn {
        mark(world, TAIL);
    }
    judged_restart(world, ended.or((!kept).then_some(None)))
}

const ARM: Step = step("arm", always, arm_sealed);

const FENCE: Step = step("fence-pages", always, fence_pages);

const CAPTURED_2: [Step; 4] = [
    step("fill-2", always, fill_2),
    step("publish-2", fill_written, publish_2),
    step("start-pass", always, start_pass),
    step("publish-pass", pass_ready, publish_pass),
];

const TENURE: [Step; 6] = joined(
    [FENCE, step("invalidate-1", always, invalidate_1)],
    CAPTURED_2,
);

const RECORD: [Step; 7] = joined([ARM], TENURE);

const KEY_1_HELD: [Step; 6] = joined([ARM, FENCE], CAPTURED_2);

const LANDED_3: [Step; 5] = [
    step("open-suffix", always, open_tenure_suffix),
    step("fill-3", always, fill_3),
    step("publish-3", fill_written, publish_3),
    step("suffix-landed", suffix_landed, mark_landed),
    step("close-owner", always, close_first),
];

const REOPENED: [Step; 4] = [
    step("relaunch", relaunchable, relaunch_reported),
    step("look-up", look_ready, look_up),
    step("judge-cut", always, judge_cut),
    JUDGE,
];

const PC1_ROOT: [Step; 13] = joined(
    RECORD,
    joined::<2, 4, 6>(
        [
            step("close-owner", always, close_first),
            step("cut-root", relaunchable, cut_root),
        ],
        REOPENED,
    ),
);

const PC1_UNIT: [Step; 15] = joined(
    RECORD,
    joined::<4, 4, 8>(
        [
            step("halt", always, halt),
            step("start-pass-2", always, start_second),
            step("cut-unit", pass_ready, cut_unit),
            step("close-owner", always, close_first),
        ],
        REOPENED,
    ),
);

const PC1_BLOCK: [Step; 16] = joined(
    KEY_1_HELD,
    joined::<6, 4, 10>(
        [
            step("open-suffix", always, open_tenure_suffix),
            step("fill-3", always, fill_3),
            step("publish-3", fill_written, publish_3_halted),
            step("invalidate-1", always, invalidate_1),
            step("cut-block", always, cut_block),
            step("close-owner", always, close_first),
        ],
        REOPENED,
    ),
);

const PC1_NO_CUT: [Step; 16] = replaced(
    replaced(
        PC1_BLOCK,
        "publish-3",
        step("publish-3", fill_written, publish_3),
    ),
    "cut-block",
    step("suffix-landed", suffix_landed, mark_landed),
);

const PC2_HIDDEN: [Step; 18] = joined(
    joined::<2, 6, 8>(
        [ARM, step("hide-cache", device_drained, hide_cache)],
        TENURE,
    ),
    joined::<5, 5, 10>(
        LANDED_3,
        [
            step("probe-uncut", relaunchable, probe_uncut),
            step("cut-hidden", relaunchable, cut_hidden),
            step("probe", relaunchable, probe_hidden),
            step("judge-cut", always, judge_cut),
            JUDGE,
        ],
    ),
);

const PC3_REPORTED: [Step; 2] = [step("attach-reported", always, attach_reported), JUDGE];

const PC1_ROOT_WITNESSES: &[&str] = &[
    SEALED,
    PAGES_FENCED,
    INVALIDATED,
    KEY_2,
    PASS_STARTED,
    PASS_PUBLISHED,
    OWNER_CLOSED,
    ROOTS_READ,
    NAMED,
    ONLY_WAITING,
    DROPPED,
    HONEST,
    PRELOADED,
    ONE_RECORD,
    RELAUNCHED,
    LOADED_OPEN,
    LOOKED_UP,
    KEY_1_UNSERVED,
    COVERED,
    KEPT,
];

const PC1_UNIT_WITNESSES: &[&str] = &[
    SEALED,
    PAGES_FENCED,
    INVALIDATED,
    KEY_2,
    PASS_STARTED,
    PASS_PUBLISHED,
    SECOND_STARTED,
    OTHER_SLOT,
    NAMED,
    ONLY_WAITING,
    DROPPED,
    HONEST,
    OWNER_CLOSED,
    PRELOADED,
    ONE_RECORD,
    RELAUNCHED,
    LOADED_OPEN,
    FIRST_NAMED,
    WHOLE_LOAD,
    LOOKED_UP,
    KEY_1_UNSERVED,
    COVERED,
    KEPT,
];

const PC1_BLOCK_WITNESSES: &[&str] = &[
    SEALED,
    PAGES_FENCED,
    INVALIDATED,
    KEY_2,
    PASS_STARTED,
    PASS_PUBLISHED,
    SUFFIX_OPENED,
    KEY_3,
    SUFFIX_BLOCK,
    CARRIES_3,
    NAMED,
    ONLY_WAITING,
    DROPPED,
    HONEST,
    OWNER_CLOSED,
    PRELOADED,
    ONE_RECORD,
    RELAUNCHED,
    LOADED_OPEN,
    LOOKED_UP,
    KEY_1_UNSERVED,
    COVERED,
    KEPT,
];

const PC1_NO_CUT_WITNESSES: &[&str] = &[
    SEALED,
    PAGES_FENCED,
    INVALIDATED,
    KEY_2,
    PASS_STARTED,
    PASS_PUBLISHED,
    SUFFIX_OPENED,
    KEY_3,
    SUFFIX_LANDED,
    OWNER_CLOSED,
    PRELOADED,
    ONE_RECORD,
    RELAUNCHED,
    LOADED_OPEN,
    LOOKED_UP,
    KEY_1_UNSERVED,
    COVERED,
    KEPT,
];

const PC2_WITNESSES: &[&str] = &[
    SEALED,
    HIDDEN,
    PAGES_FENCED,
    INVALIDATED,
    KEY_2,
    PASS_STARTED,
    PASS_PUBLISHED,
    SUFFIX_OPENED,
    KEY_3,
    SUFFIX_LANDED,
    OWNER_CLOSED,
    UNCUT_LOADED,
    LYING,
    SINCE_ARM,
    ACKED_CHANGED,
    ONE_RECORD,
    COVERED,
    PROBE_REFUSED,
    PROBED,
    KEPT,
];

const PC2_PREMISE: &[&str] = &[
    SEALED,
    HIDDEN,
    INVALIDATED,
    KEY_2,
    PASS_PUBLISHED,
    KEY_3,
    SUFFIX_LANDED,
    UNCUT_LOADED,
    LYING,
    SINCE_ARM,
    ACKED_CHANGED,
    ONE_RECORD,
    COVERED,
    PROBE_REFUSED,
    PROBED,
];

const PC3_WITNESSES: &[&str] = &[REFUSED, NO_COMMAND];

const JUDGED: &[Obligation] = &[Obligation::Restart];

pub(super) const CHECKS: [(&str, Obligation); 1] = [(REFUSED, Obligation::Restart)];

pub(super) const fn sealed(
    name: &'static str,
    script: &'static [Step],
    witnesses: &'static [&'static str],
    expect: Expect,
) -> History {
    History {
        geometry: super::super::Geometry::SealedWarm,
        ..relaunching(history(name, script, witnesses, JUDGED, expect), 1)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct Row {
    pub(super) name: &'static str,
    /// Each mark must appear in `history.premise` when `history.expect` matches `Expect::Violation(..)`, and in `history.witnesses` otherwise.
    pub(super) marks: &'static [&'static str],
    pub(super) point: Option<&'static str>,
    pub(super) end: Expect,
}

const LOST_ENTRY: Expect = Expect::Violation(Obligation::Restart, LOST);

pub(super) const PROFILE: [Row; 6] = [
    Row {
        name: "pc1-root",
        marks: &[SEALED, INVALIDATED, KEY_2, PASS_PUBLISHED, HONEST],
        point: Some("cut-root"),
        end: Expect::Pass,
    },
    Row {
        name: "pc1-unit",
        marks: &[
            SEALED,
            INVALIDATED,
            KEY_2,
            PASS_PUBLISHED,
            HONEST,
            SECOND_STARTED,
        ],
        point: Some("cut-unit"),
        end: Expect::Pass,
    },
    Row {
        name: "pc1-block",
        marks: &[
            SEALED,
            INVALIDATED,
            KEY_2,
            PASS_PUBLISHED,
            HONEST,
            SUFFIX_OPENED,
            KEY_3,
        ],
        point: Some("cut-block"),
        end: Expect::Pass,
    },
    Row {
        name: "pc1-no-cut",
        marks: &[
            SEALED,
            INVALIDATED,
            KEY_2,
            PASS_PUBLISHED,
            SUFFIX_OPENED,
            KEY_3,
            SUFFIX_LANDED,
        ],
        point: None,
        end: Expect::Pass,
    },
    Row {
        name: "pc2-cache-hidden",
        marks: &[
            SEALED,
            HIDDEN,
            INVALIDATED,
            KEY_2,
            PASS_PUBLISHED,
            KEY_3,
            SUFFIX_LANDED,
            LYING,
            PROBE_REFUSED,
        ],
        point: Some("cut-hidden"),
        end: LOST_ENTRY,
    },
    Row {
        name: "pc3-cache-reported",
        marks: &[REFUSED, NO_COMMAND],
        point: Some("attach-reported"),
        end: Expect::Pass,
    },
];

pub(super) const POWER_CUTS: [History; 6] = [
    sealed("pc1-root", &PC1_ROOT, PC1_ROOT_WITNESSES, Expect::Pass),
    sealed("pc1-unit", &PC1_UNIT, PC1_UNIT_WITNESSES, Expect::Pass),
    sealed("pc1-block", &PC1_BLOCK, PC1_BLOCK_WITNESSES, Expect::Pass),
    sealed(
        "pc1-no-cut",
        &PC1_NO_CUT,
        PC1_NO_CUT_WITNESSES,
        Expect::Pass,
    ),
    control(
        sealed("pc2-cache-hidden", &PC2_HIDDEN, PC2_WITNESSES, LOST_ENTRY),
        PC2_PREMISE,
    ),
    relaunching(
        sealed(
            "pc3-cache-reported",
            &PC3_REPORTED,
            PC3_WITNESSES,
            Expect::Pass,
        ),
        0,
    ),
];

fn differs(history: &History, row: &Row) -> Option<String> {
    let held = match history.expect {
        Expect::Violation(..) => history.premise,
        _ => history.witnesses,
    };
    if let Some(mark) = row.marks.iter().find(|mark| !held.contains(mark)) {
        return Some(format!(
            "{} witnesses no mark {mark:?} of its record",
            history.name
        ));
    }
    let cutting = |step: &&Step| step.name.starts_with("cut-") || step.name == "attach-reported";
    let points: Vec<_> = history
        .script
        .iter()
        .filter(cutting)
        .map(|step| step.name)
        .collect();
    let expected: Vec<_> = row.point.into_iter().collect();
    if history.name != row.name {
        return Some(format!(
            "{} stands in the row of {}",
            history.name, row.name
        ));
    }
    if history.expect != row.end {
        return Some(format!(
            "{} ends {:?}, its row {:?}",
            row.name, history.expect, row.end
        ));
    }
    if history.geometry != super::super::Geometry::SealedWarm {
        return Some(format!("{} runs under {:?}", row.name, history.geometry));
    }
    if points != expected {
        return Some(format!(
            "{} cuts at {points:?}, its row at {expected:?}",
            row.name
        ));
    }
    None
}

#[cfg(test)]
mod tests {
    use crate::failover::records::{Ancestry, ShardRecord};
    use crate::oracle::Obligation;
    use crate::storage::checkpoint::{PossiblyNamed, UnitDamage};
    use crate::storage::volume_fixture::BootstrapPlant;

    use super::super::super::relaunch::SUCCESSOR_PLANT;
    use super::super::super::{Geometry, LIMITS, mixed_run, sites_for};
    use super::super::tests::{ends_as_declared_at, first_failure};
    use super::super::{
        Expect, Failure, History, Mixed, Step, every, joined, named, replaced, step,
    };
    use super::{
        ACKED_CHANGED, Behind, Block, BlockWrite, CAPTURED, COPIED, COVERED, FIRST_NAMED, Fields,
        Gated, HDD_CD02, HIDDEN, IMAGE, IMAGE_TORN, KEY_1_HELD, LOADED_OPEN, LYING, MIXED,
        MetadataOutcome, ONE_VERDICT, OTHER_SLOT, Offer, PC1_BLOCK, PC1_NO_CUT, PC1_ROOT, PC1_UNIT,
        PC2_HIDDEN, PC3_REPORTED, POWER_CUTS, PROBE_REFUSED, PROBED, PROFILE, RELAUNCHED, REOPENED,
        RootProbe, RootRefusal, TORN_JUDGED, TORN_RETURNED, Tail, TornRoot, WHOLE_LOAD,
        attach_over, bumped, certified_past, close_first, cut_block, cut_hidden, cut_unit_stage,
        differs, hide_cache, invalidate_1, judge_cut_loaded, open_tenure_suffix, pass_ready,
        preload, premised, probe_settled, probe_uncut_of, probe_uncut_settled, probed_root,
        publish_3_halted, relaunch_seen, relaunchable, shard, start_second, tail_ended, torn_root,
        warm_state,
    };

    /// In `pc1-root`, a cut at root 84 leaves the sealed root slot with both whole old sectors and whole new sectors.
    const ROOTS: [u64; 18] = [
        1,
        2,
        3,
        5,
        8,
        13,
        21,
        34,
        84,
        140,
        144,
        233,
        377,
        462,
        610,
        3775,
        7173,
        4_302_617_955_180_736_441,
    ];

    const CONTROL_ROOTS: [u64; 3] = [1, 2, 4_302_617_955_180_736_441];

    fn listed(name: &str) -> &'static History {
        POWER_CUTS
            .iter()
            .find(|history| history.name == name)
            .expect(name)
    }

    #[test]
    fn the_registered_histories_follow_the_power_cut_profile() {
        assert_eq!(POWER_CUTS.len(), PROFILE.len());
        for row in &PROFILE {
            let registered: Vec<_> = every().filter(|history| history.name == row.name).collect();
            assert_eq!(registered.len(), 1, "{} is registered once", row.name);
            assert_eq!(differs(registered[0], row), None);
        }
        for history in &POWER_CUTS {
            let rows = PROFILE.iter().filter(|row| row.name == history.name);
            assert_eq!(rows.count(), 1, "{} has one row", history.name);
        }
    }

    #[test]
    fn a_history_that_differs_from_its_row_fails_the_profile_check() {
        let passing = History {
            expect: Expect::Pass,
            ..POWER_CUTS[4]
        };
        let uncut = History {
            script: &PC1_NO_CUT,
            ..POWER_CUTS[0]
        };
        let unsealed = History {
            geometry: Geometry::Warm,
            ..POWER_CUTS[1]
        };
        let unwitnessed = History {
            witnesses: &[],
            premise: &[],
            ..POWER_CUTS[2]
        };
        let renamed = History {
            name: "pc1-other",
            ..POWER_CUTS[0]
        };
        let unpremised = History {
            premise: &[HIDDEN, LYING, ACKED_CHANGED, COVERED, PROBED],
            ..POWER_CUTS[4]
        };
        let altered = [
            (passing, &PROFILE[4], "ends"),
            (unpremised, &PROFILE[4], "witnesses no mark"),
            (uncut, &PROFILE[0], "cuts at"),
            (unsealed, &PROFILE[1], "runs under"),
            (renamed, &PROFILE[0], "stands in the row of"),
            (
                History { ..POWER_CUTS[2] },
                &PROFILE[3],
                "witnesses no mark",
            ),
            (unwitnessed, &PROFILE[2], "witnesses no mark"),
        ];
        for (history, row, reason) in &altered {
            let differed = differs(history, row);
            assert!(
                differed.as_ref().is_some_and(|why| why.contains(reason)),
                "{} against {}: {differed:?}",
                history.name,
                row.name
            );
        }
    }

    #[test]
    fn every_cut_history_ends_as_declared_under_its_pinned_roots() {
        for name in ["pc1-root", "pc1-unit", "pc1-block"] {
            let mut neither = 0;
            for root in ROOTS {
                ends_as_declared_at(listed(name), root);
                assert_eq!(IMAGE.get(), Some(IMAGE_TORN), "{name} at {root}");
                let held = (name == "pc1-root").then_some(TornRoot::Held);
                assert_eq!(TORN_JUDGED.get(), held, "{name} at {root}");
                neither += usize::from(!MIXED.get());
            }
            assert!(
                neither > 0,
                "{name}: a pinned root leaves a sector of neither write"
            );
        }
    }

    #[test]
    fn the_hiding_control_fails_through_the_lost_entry_rule_under_its_pinned_roots() {
        let control = listed("pc2-cache-hidden");
        assert!(!control.premise.is_empty());
        let lost = rule!("a retained entry outside every damage set was lost on host loss");
        for root in CONTROL_ROOTS {
            let failed = first_failure(control.name, root);
            assert_eq!(
                failed,
                Some(Failure::Violation(Obligation::Restart, lost)),
                "pc2-cache-hidden at {root}"
            );
            ends_as_declared_at(control, root);
        }
    }

    fn ended_under(script: &'static [Step], name: &str, root: u64) -> Option<Failure> {
        let (profile, mut plan, goal) = named(name, root).expect("the registered history");
        plan.script = script;
        let chooser = profile.recorder(&sites_for(&plan));
        mixed_run(chooser, &profile, plan, goal, LIMITS, &mut ()).1
    }

    fn ends(scripts: &[&'static [Step]], name: &str, end: &Failure) {
        for root in CONTROL_ROOTS {
            for &script in scripts {
                let ended = ended_under(script, name, root);
                assert_eq!(ended.as_ref(), Some(end), "{name} at {root}");
            }
        }
    }

    fn hide_then_cut(world: &mut Mixed<'_, '_, '_>, now: u64) -> u64 {
        hide_cache(world, now);
        cut_hidden(world, now)
    }

    const SPARED: [Step; 18] = replaced(
        replaced(
            PC2_HIDDEN,
            "hide-cache",
            step(
                "hide-cache",
                super::super::always,
                super::super::removed_step,
            ),
        ),
        "cut-hidden",
        step("cut-hidden", relaunchable, hide_then_cut),
    );

    #[test]
    fn a_hidden_cut_that_changes_no_acknowledged_sector_ends_unsuccessful() {
        let end = Failure::Unsuccessful(ACKED_CHANGED);
        ends(&[&SPARED], "pc2-cache-hidden", &end);
    }

    fn probe_opened_empty(world: &mut Mixed<'_, '_, '_>, _: u64) -> u64 {
        probe_settled(world, Some(MetadataOutcome::Open))
    }

    const OPENED_EMPTY: [Step; 18] = replaced(
        PC2_HIDDEN,
        "probe",
        step("probe", relaunchable, probe_opened_empty),
    );

    #[test]
    fn a_probe_that_opens_with_no_resident_key_ends_unsuccessful() {
        let end = Failure::Unsuccessful(PROBE_REFUSED);
        ends(&[&OPENED_EMPTY], "pc2-cache-hidden", &end);
    }

    fn overflow_then_publish(world: &mut Mixed<'_, '_, '_>, now: u64) -> u64 {
        world.scene.control.set_capture_bound(0);
        publish_3_halted(world, now)
    }

    const OVERFLOWED: [Step; 16] = replaced(
        PC1_BLOCK,
        "publish-3",
        step(
            "publish-3",
            super::super::fill_written,
            overflow_then_publish,
        ),
    );

    fn overflow_then_halt(world: &mut Mixed<'_, '_, '_>, _: u64) -> u64 {
        world.scene.control.set_capture_bound(0);
        world.scene.control.set_halted(true);
        1
    }

    fn overflow_then_hide(world: &mut Mixed<'_, '_, '_>, now: u64) -> u64 {
        world.scene.control.set_capture_bound(0);
        hide_cache(world, now)
    }

    const OVERFLOWED_UNIT: [Step; 15] = replaced(
        PC1_UNIT,
        "halt",
        step("halt", super::super::always, overflow_then_halt),
    );

    const OVERFLOWED_HIDDEN: [Step; 18] = replaced(
        PC2_HIDDEN,
        "hide-cache",
        step(
            "hide-cache",
            super::super::device_drained,
            overflow_then_hide,
        ),
    );

    #[test]
    fn a_cut_over_an_overflowed_capture_ends_unsuccessful_under_its_capture() {
        let end = Failure::Unsuccessful(CAPTURED);
        ends(&[&OVERFLOWED], "pc1-block", &end);
        ends(&[&OVERFLOWED_UNIT], "pc1-unit", &end);
        ends(&[&OVERFLOWED_HIDDEN], "pc2-cache-hidden", &end);
    }

    fn unreplayed(record: ShardRecord) -> ShardRecord {
        ShardRecord {
            ancestry: Ancestry::default(),
            ..record
        }
    }

    fn certified_to_its_end(record: ShardRecord) -> ShardRecord {
        let mut suffixes = record.ancestry.as_slice().to_vec();
        if let Some(own) = suffixes.last_mut() {
            own.certified = own.end;
        }
        ShardRecord {
            ancestry: Ancestry::new(&suffixes).unwrap_or_default(),
            ..record
        }
    }

    fn relaunch_altered(
        world: &mut Mixed<'_, '_, '_>,
        now: u64,
        alter: fn(ShardRecord) -> ShardRecord,
        [covered, installed]: [bool; 2],
    ) -> u64 {
        if let Err(ended) = preload(world, alter, covered) {
            return ended;
        }
        let layout = warm_state(world).layout;
        let store = warm_state(world).records.clone();
        let bumped = bumped(world);
        let fenced = bumped.and_then(|(record, session)| {
            let fencing = super::super::covered_successors::fenced_pages(&store, &session)?;
            Some((record, session, fencing))
        });
        let Some((record, session, fencing)) = fenced else {
            return premised(world, false, RELAUNCHED);
        };
        let coverage = fencing.coverage().filter(|_| covered);
        let loaded = world.relaunch_warm(now, (&alter(record), layout, session), coverage);
        if premised(world, loaded == MetadataOutcome::Open, LOADED_OPEN) == 0 {
            return 0;
        }
        let installed = !installed || world.scene.owner.install_coverage(fencing).is_ok();
        premised(world, installed, RELAUNCHED)
    }

    fn relaunch_uncovered(world: &mut Mixed<'_, '_, '_>, now: u64) -> u64 {
        relaunch_altered(world, now, |record| record, [false, true])
    }

    fn relaunch_unfenced(world: &mut Mixed<'_, '_, '_>, now: u64) -> u64 {
        relaunch_altered(world, now, |record| record, [false, false])
    }

    fn relaunch_unreplayed(world: &mut Mixed<'_, '_, '_>, now: u64) -> u64 {
        relaunch_altered(world, now, unreplayed, [true, true])
    }

    fn relaunch_unreplayed_uninstalled(world: &mut Mixed<'_, '_, '_>, now: u64) -> u64 {
        relaunch_altered(world, now, unreplayed, [true, false])
    }

    fn relaunch_damaged(world: &mut Mixed<'_, '_, '_>, now: u64) -> u64 {
        relaunch_altered(world, now, certified_to_its_end, [true, true])
    }

    const DAMAGED: [Step; 16] = replaced(
        PC1_BLOCK,
        "relaunch",
        step("relaunch", relaunchable, relaunch_damaged),
    );

    const UNCOVERED: [Step; 16] = replaced(
        PC1_BLOCK,
        "relaunch",
        step("relaunch", relaunchable, relaunch_uncovered),
    );

    const UNFENCED: [Step; 16] = replaced(
        PC1_BLOCK,
        "relaunch",
        step("relaunch", relaunchable, relaunch_unfenced),
    );

    const UNREPLAYED: [Step; 16] = replaced(
        PC1_BLOCK,
        "relaunch",
        step("relaunch", relaunchable, relaunch_unreplayed),
    );

    const UNREPLAYED_UNINSTALLED: [Step; 16] = replaced(
        PC1_BLOCK,
        "relaunch",
        step("relaunch", relaunchable, relaunch_unreplayed_uninstalled),
    );

    #[test]
    fn a_reopen_that_restores_the_invalidated_key_fails_through_the_covered_restore_rule() {
        let covered = rule!("a recorded restore of a covered version");
        let end = Failure::Violation(Obligation::History, covered);
        ends(&[&UNCOVERED, &UNFENCED], "pc1-block", &end);
    }

    #[test]
    fn a_reopen_that_replays_no_suffix_fails_through_the_torn_block_rule() {
        let rule = rule!("a torn delta block did not end its suffix's tail");
        let end = Failure::Violation(Obligation::Restart, rule);
        let scripts: [&'static [Step]; 3] = [&UNREPLAYED, &UNREPLAYED_UNINSTALLED, &DAMAGED];
        ends(&scripts, "pc1-block", &end);
    }

    #[test]
    fn each_clause_of_the_tail_check_fails_alone() {
        let ended = Tail {
            served: false,
            resident: false,
            tails: 1,
            damage: 0,
            certified_past: false,
        };
        assert!(tail_ended(ended));
        let broken = [
            Tail {
                served: true,
                ..ended
            },
            Tail {
                resident: true,
                ..ended
            },
            Tail { tails: 0, ..ended },
            Tail { tails: 2, ..ended },
            Tail { damage: 1, ..ended },
            Tail {
                certified_past: true,
                ..ended
            },
        ];
        for (clause, tail) in broken.into_iter().enumerate() {
            assert!(!tail_ended(tail), "clause {clause}");
        }
    }

    #[test]
    fn a_certified_end_under_another_session_lies_past_the_torn_block() {
        let block = Some(Block {
            session: 7,
            lsn: 4,
            byte: 0,
        });
        assert!(!certified_past(block, &[]));
        assert!(!certified_past(block, &[(7, 4)]), "an end at the block");
        assert!(certified_past(block, &[(7, 5)]), "an end above the block");
        assert!(certified_past(block, &[(8, 0)]), "another session's end");
        assert!(certified_past(block, &[(7, 4), (8, 4)]));
        assert!(certified_past(None, &[(7, 0)]));
        assert!(!certified_past(None, &[]));
    }

    fn judge_cut_failed_unit(world: &mut Mixed<'_, '_, '_>, _: u64) -> u64 {
        judge_cut_loaded(world, |mut report| {
            report.warm.failed_units = 1;
            report
        })
    }

    fn judge_cut_unread_unit(world: &mut Mixed<'_, '_, '_>, _: u64) -> u64 {
        judge_cut_loaded(world, |mut report| {
            report.warm.unread_units = 1;
            report
        })
    }

    fn judge_cut_first_damage(world: &mut Mixed<'_, '_, '_>, _: u64) -> u64 {
        judge_cut_loaded(world, |mut report| {
            report.warm.first_damage = Some(UnitDamage::Chunk { unit: 1 });
            report
        })
    }

    const FAILED_UNIT: [Step; 15] = replaced(
        PC1_UNIT,
        "judge-cut",
        step("judge-cut", super::super::always, judge_cut_failed_unit),
    );

    const UNREAD_UNIT: [Step; 15] = replaced(
        PC1_UNIT,
        "judge-cut",
        step("judge-cut", super::super::always, judge_cut_unread_unit),
    );

    const FIRST_DAMAGE: [Step; 15] = replaced(
        PC1_UNIT,
        "judge-cut",
        step("judge-cut", super::super::always, judge_cut_first_damage),
    );

    #[test]
    fn a_partial_load_of_the_first_checkpoint_ends_unsuccessful() {
        let end = Failure::Unsuccessful(WHOLE_LOAD);
        let scripts: [&'static [Step]; 3] = [&FAILED_UNIT, &UNREAD_UNIT, &FIRST_DAMAGE];
        ends(&scripts, "pc1-unit", &end);
    }

    fn cut_unit_then_unnamed(world: &mut Mixed<'_, '_, '_>, now: u64) -> u64 {
        cut_unit_stage(world, now, Offer::StagedThenUnnamed)
    }

    const UNNAMED_BEHIND: [Step; 15] = replaced(
        PC1_UNIT,
        "cut-unit",
        step("cut-unit", pass_ready, cut_unit_then_unnamed),
    );

    #[test]
    fn a_record_that_names_no_checkpoint_behind_the_offer_ends_unsuccessful() {
        let end = Failure::Unsuccessful(FIRST_NAMED);
        ends(&[&UNNAMED_BEHIND], "pc1-unit", &end);
    }

    #[test]
    fn each_geometry_keeps_its_recorded_code() {
        let codes = [
            (Geometry::Fixture, 0),
            (Geometry::Scaled, 1),
            (Geometry::Cramped, 2),
            (Geometry::Warm, 3),
            (Geometry::Sequenced, 4),
            (Geometry::WideUnit, 5),
            (Geometry::OneReadCommand, 6),
            (Geometry::ThreeFills, 7),
            (Geometry::SealedWarm, 8),
        ];
        for (geometry, code) in codes {
            assert_eq!(geometry as u8, code, "{geometry:?}");
        }
    }

    const TORN_BYTES: &str = "the torn slot bytes decode root-invalid";

    /// Clears the successor plant that a relaunch which ended ahead of its successor's attach left armed.
    struct Disarm;

    impl Drop for Disarm {
        fn drop(&mut self) {
            SUCCESSOR_PLANT.set(None);
        }
    }

    /// A control's relaunch step. The history first decodes the torn slot's block on the media itself, through no
    /// volume: where the cut carried no slot, or that decode is other than `root-invalid`, the run ends unsuccessful
    /// under `TORN_BYTES` with no plant armed. The step then relaunches with `plant` armed for the successor's attach
    /// alone, so the preload and probe copies forward the slot as they decode it, and judges the successor's volume
    /// under `see`.
    fn relaunch_gated(
        world: &mut Mixed<'_, '_, '_>,
        now: u64,
        plant: Option<BootstrapPlant>,
        see: fn(Gated) -> Gated,
    ) -> u64 {
        let torn = world.history.cuts.as_ref().and_then(|cuts| cuts.torn);
        let media = world.scene.control.shared_media();
        let invalid = RootProbe::Refused(RootRefusal::Invalid);
        let intact = torn.is_some_and(|slot| probed_root(&media, slot) == invalid);
        if premised(world, intact, TORN_BYTES) == 0 {
            return 0;
        }
        let _disarm = Disarm;
        SUCCESSOR_PLANT.set(plant);
        relaunch_seen(world, now, see)
    }

    fn relaunch_unread(world: &mut Mixed<'_, '_, '_>, now: u64) -> u64 {
        relaunch_gated(world, now, Some(BootstrapPlant::InvalidAsUnread), |seen| {
            seen
        })
    }

    fn relaunch_other_layout(world: &mut Mixed<'_, '_, '_>, now: u64) -> u64 {
        let plant = BootstrapPlant::InvalidAsOtherLayout;
        relaunch_gated(world, now, Some(plant), |seen| seen)
    }

    fn relaunch_read_as_root(world: &mut Mixed<'_, '_, '_>, now: u64) -> u64 {
        relaunch_gated(world, now, None, |(_, returned)| {
            (Some(RootProbe::Root), returned)
        })
    }

    fn relaunch_no_verdict(world: &mut Mixed<'_, '_, '_>, now: u64) -> u64 {
        relaunch_gated(world, now, None, |(_, returned)| (None, returned))
    }

    fn relaunch_unread_unreturned(world: &mut Mixed<'_, '_, '_>, now: u64) -> u64 {
        let plant = BootstrapPlant::InvalidAsUnread;
        relaunch_gated(world, now, Some(plant), |(forwarded, _)| (forwarded, false))
    }

    fn relaunch_invalid_unreturned(world: &mut Mixed<'_, '_, '_>, now: u64) -> u64 {
        relaunch_gated(world, now, None, |(forwarded, _)| (forwarded, false))
    }

    const fn relaunched_by(run: fn(&mut Mixed<'_, '_, '_>, u64) -> u64) -> [Step; 13] {
        replaced(PC1_ROOT, "relaunch", step("relaunch", relaunchable, run))
    }

    const FORWARDED_UNREAD: [Step; 13] = relaunched_by(relaunch_unread);
    const FORWARDED_OTHER_LAYOUT: [Step; 13] = relaunched_by(relaunch_other_layout);
    const READ_AS_ROOT: [Step; 13] = relaunched_by(relaunch_read_as_root);
    const NO_VERDICT: [Step; 13] = relaunched_by(relaunch_no_verdict);
    const UNREAD_UNRETURNED: [Step; 13] = relaunched_by(relaunch_unread_unreturned);
    const INVALID_UNRETURNED: [Step; 13] = relaunched_by(relaunch_invalid_unreturned);

    /// Each run of `script` in `pc1-root`'s place ends in `end` with `judged` as the torn-root judgment of the
    /// successor's volume, and its preload copy, which no control plants, took `root-invalid` for the torn slot.
    fn torn_root_ends(script: &'static [Step], judged: TornRoot, end: &Failure) {
        let invalid = RootProbe::Refused(RootRefusal::Invalid);
        for root in CONTROL_ROOTS {
            let ended = ended_under(script, "pc1-root", root);
            assert_eq!(ended.as_ref(), Some(end), "pc1-root at {root}");
            assert_eq!(TORN_JUDGED.get(), Some(judged), "pc1-root at {root}");
            assert_eq!(COPIED.get(), Some(invalid), "pc1-root at {root}: the copy");
        }
    }

    fn broken(rule: crate::oracle::RuleText) -> Failure {
        Failure::Violation(Obligation::Restart, rule)
    }

    /// The history's own decode of the torn block and the preload copy both read `root-invalid`; the successor, under
    /// `InvalidAsUnread` for its attach alone, takes the slot's returned read as unread.
    #[test]
    fn a_torn_root_slot_the_successor_forwards_as_unread_fails_through_the_torn_root_rule() {
        let rule = rule!("a torn sealed root slot read other than root-invalid");
        torn_root_ends(&FORWARDED_UNREAD, TornRoot::Broken, &broken(rule));
    }

    /// As the unread control, with the successor under `InvalidAsOtherLayout`.
    #[test]
    fn a_torn_root_slot_the_successor_forwards_under_another_refusal_fails_through_the_torn_root_rule()
     {
        let rule = rule!("a torn sealed root slot read other than root-invalid");
        torn_root_ends(&FORWARDED_OTHER_LAYOUT, TornRoot::Broken, &broken(rule));
    }

    /// The judge sees a root as the successor's one verdict for the torn slot, behind the slot's returned read.
    #[test]
    fn a_torn_root_slot_the_successor_reads_as_a_root_fails_through_the_torn_root_rule() {
        let rule = rule!("a torn sealed root slot read other than root-invalid");
        torn_root_ends(&READ_AS_ROOT, TornRoot::Broken, &broken(rule));
    }

    /// The judge ends a relaunch unsuccessful under its premise where it sees no single verdict for the torn slot,
    /// and where it sees a verdict behind no returned read of the slot: the planted unread verdict that breaks the
    /// rule behind a returned read, and the `root-invalid` verdict that holds it there.
    #[test]
    fn a_torn_root_slot_with_no_single_verdict_or_no_returned_read_ends_unsuccessful() {
        let unformed = |premise| (TornRoot::Unformed(premise), Failure::Unsuccessful(premise));
        let (judged, end) = unformed(ONE_VERDICT);
        torn_root_ends(&NO_VERDICT, judged, &end);
        let (judged, end) = unformed(TORN_RETURNED);
        torn_root_ends(&UNREAD_UNRETURNED, judged, &end);
        torn_root_ends(&INVALID_UNRETURNED, judged, &end);
    }

    #[test]
    fn the_torn_root_rule_holds_for_a_root_invalid_verdict_behind_a_returned_read_alone() {
        let refused = |refusal| Some(RootProbe::Refused(refusal));
        let verdicts = [
            Some(RootProbe::Root),
            Some(RootProbe::Unread),
            refused(RootRefusal::Invalid),
            refused(RootRefusal::ForeignLayout),
            refused(RootRefusal::Unsupported { version: 1 }),
            refused(RootRefusal::Foreign { version: 1 }),
        ];
        for forwarded in verdicts {
            let held = forwarded == refused(RootRefusal::Invalid);
            let returned = if held {
                TornRoot::Held
            } else {
                TornRoot::Broken
            };
            assert_eq!(torn_root((forwarded, true)), returned, "{forwarded:?}");
            assert_eq!(
                torn_root((forwarded, false)),
                TornRoot::Unformed(TORN_RETURNED),
                "{forwarded:?}"
            );
        }
        for returned in [true, false] {
            assert_eq!(torn_root((None, returned)), TornRoot::Unformed(ONE_VERDICT));
        }
    }

    fn cut_unit_forged(world: &mut Mixed<'_, '_, '_>, now: u64) -> u64 {
        cut_unit_stage(world, now, Offer::Forged)
    }

    fn cut_unit_lost_reply(world: &mut Mixed<'_, '_, '_>, now: u64) -> u64 {
        cut_unit_stage(world, now, Offer::ForgedLostReply)
    }

    fn cut_unit_answered_unverified(world: &mut Mixed<'_, '_, '_>, now: u64) -> u64 {
        cut_unit_stage(world, now, Offer::ForgedAnsweredUnverified)
    }

    const FORGED: [Step; 15] = replaced(
        PC1_UNIT,
        "cut-unit",
        step("cut-unit", pass_ready, cut_unit_forged),
    );

    const LOST_REPLY: [Step; 15] = replaced(
        PC1_UNIT,
        "cut-unit",
        step("cut-unit", pass_ready, cut_unit_lost_reply),
    );

    const ANSWERED_UNVERIFIED: [Step; 15] = replaced(
        PC1_UNIT,
        "cut-unit",
        step("cut-unit", pass_ready, cut_unit_answered_unverified),
    );

    #[test]
    fn a_published_stage_with_a_torn_unit_fails_through_the_torn_checkpoint_rule() {
        let rule = rule!("a checkpoint with a torn unit was named");
        let end = Failure::Violation(Obligation::Restart, rule);
        let scripts: [&'static [Step]; 3] = [&FORGED, &LOST_REPLY, &ANSWERED_UNVERIFIED];
        ends(&scripts, "pc1-unit", &end);
    }

    fn cut_unit_lost_write(world: &mut Mixed<'_, '_, '_>, now: u64) -> u64 {
        cut_unit_stage(world, now, Offer::ForgedLostWrite)
    }

    const LOST_WRITE: [Step; 15] = replaced(
        PC1_UNIT,
        "cut-unit",
        step("cut-unit", pass_ready, cut_unit_lost_write),
    );

    #[test]
    fn an_accepted_stage_with_a_torn_unit_fails_the_rule_where_the_store_keeps_its_record() {
        let rule = rule!("a checkpoint with a torn unit was named");
        let end = Failure::Violation(Obligation::Restart, rule);
        ends(&[&LOST_WRITE], "pc1-unit", &end);
    }

    fn attach_unreported(world: &mut Mixed<'_, '_, '_>, _: u64) -> u64 {
        let fields = Fields { vwc: 0, ..HDD_CD02 };
        attach_over(world, (fields, BlockWrite::Sealed), Behind::Idle)
    }

    fn attach_unreported_atomic(world: &mut Mixed<'_, '_, '_>, _: u64) -> u64 {
        let fields = Fields { vwc: 0, ..HDD_CD02 };
        attach_over(world, (fields, BlockWrite::Atomic), Behind::Idle)
    }

    fn attach_serviced(world: &mut Mixed<'_, '_, '_>, _: u64) -> u64 {
        attach_over(world, (HDD_CD02, BlockWrite::Sealed), Behind::Serviced)
    }

    const OTHER_REFUSAL: [Step; 2] = replaced(
        PC3_REPORTED,
        "attach-reported",
        step(
            "attach-reported",
            super::super::always,
            attach_unreported_atomic,
        ),
    );

    #[test]
    fn an_attach_refused_for_another_cause_ends_unsuccessful() {
        let premise = "the attach refused VolatileWriteCache";
        ends(
            &[&OTHER_REFUSAL],
            "pc3-cache-reported",
            &Failure::Unsuccessful(premise),
        );
    }

    fn cut_unit_forged_over_old(world: &mut Mixed<'_, '_, '_>, now: u64) -> u64 {
        cut_unit_stage(world, now, Offer::ForgedOverOldUnit)
    }

    const FORGED_OVER_OLD: [Step; 15] = replaced(
        PC1_UNIT,
        "cut-unit",
        step("cut-unit", pass_ready, cut_unit_forged_over_old),
    );

    #[test]
    fn a_forged_stage_behind_a_whole_old_unit_is_not_offered() {
        let rule = rule!("a checkpoint with a torn unit was named");
        for root in CONTROL_ROOTS {
            let ended = ended_under(&FORGED_OVER_OLD, "pc1-unit", root);
            assert_ne!(
                ended,
                Some(Failure::Violation(Obligation::Restart, rule)),
                "at {root}"
            );
        }
    }

    fn probe_uncut_opened_empty(world: &mut Mixed<'_, '_, '_>, _: u64) -> u64 {
        probe_uncut_settled(world, Some((MetadataOutcome::Open, Vec::new())))
    }

    const UNCUT_OPENED_EMPTY: [Step; 18] = replaced(
        PC2_HIDDEN,
        "probe-uncut",
        step("probe-uncut", relaunchable, probe_uncut_opened_empty),
    );

    #[test]
    fn a_probe_before_the_cut_that_opens_with_no_resident_key_ends_unsuccessful() {
        let premise = "the probe before the cut loaded";
        ends(
            &[&UNCUT_OPENED_EMPTY],
            "pc2-cache-hidden",
            &Failure::Unsuccessful(premise),
        );
    }

    const UNREPORTED: [Step; 2] = replaced(
        PC3_REPORTED,
        "attach-reported",
        step("attach-reported", super::super::always, attach_unreported),
    );

    const SERVICED: [Step; 2] = replaced(
        PC3_REPORTED,
        "attach-reported",
        step("attach-reported", super::super::always, attach_serviced),
    );

    #[test]
    fn an_attach_that_is_not_refused_fails_through_the_reported_cache_rule() {
        let rule =
            rule!("an attach over facts that report a cache was not refused VolatileWriteCache");
        let end = Failure::Violation(Obligation::Restart, rule);
        ends(&[&UNREPORTED], "pc3-cache-reported", &end);
    }

    #[test]
    fn a_refused_attach_that_calls_the_driver_fails_through_the_device_command_rule() {
        let rule = rule!("an attach refused for a reported cache called the device's driver");
        let end = Failure::Violation(Obligation::Restart, rule);
        ends(&[&SERVICED], "pc3-cache-reported", &end);
    }

    fn start_second_unnamed(world: &mut Mixed<'_, '_, '_>, now: u64) -> u64 {
        let session = world.scene.owner.tenure().get();
        let warm = warm_state(world);
        warm.possible = PossiblyNamed::new((shard(), session), warm.layout, None);
        start_second(world, now)
    }

    const UNNAMED: [Step; 15] = replaced(
        PC1_UNIT,
        "start-pass-2",
        step("start-pass-2", super::super::always, start_second_unnamed),
    );

    #[test]
    fn a_second_pass_staged_in_the_named_slot_ends_unsuccessful_before_the_cut() {
        let end = Failure::Unsuccessful(OTHER_SLOT);
        ends(&[&UNNAMED], "pc1-unit", &end);
    }

    fn halt_then_invalidate(world: &mut Mixed<'_, '_, '_>, now: u64) -> u64 {
        world.scene.control.set_halted(true);
        invalidate_1(world, now)
    }

    const REMOVE_FIRST: [Step; 14] = joined(
        KEY_1_HELD,
        joined::<4, 4, 8>(
            [
                step("open-suffix", super::super::always, open_tenure_suffix),
                step("invalidate-1", super::super::always, halt_then_invalidate),
                step("cut-block", super::super::always, cut_block),
                step("close-owner", super::super::always, close_first),
            ],
            REOPENED,
        ),
    );

    #[test]
    fn a_first_block_that_holds_the_removal_alone_ends_unsuccessful_at_the_cut() {
        let premise = "the caught write carries key 3's record";
        ends(
            &[&REMOVE_FIRST],
            "pc1-block",
            &Failure::Unsuccessful(premise),
        );
    }

    fn probe_uncut_unreplayed(world: &mut Mixed<'_, '_, '_>, _: u64) -> u64 {
        probe_uncut_of(world, unreplayed)
    }

    const UNCUT_UNREPLAYED: [Step; 18] = replaced(
        PC2_HIDDEN,
        "probe-uncut",
        step("probe-uncut", relaunchable, probe_uncut_unreplayed),
    );

    #[test]
    fn a_probe_before_the_cut_that_finds_key_3_absent_ends_unsuccessful() {
        let premise = "the probe before the cut loaded";
        ends(
            &[&UNCUT_UNREPLAYED],
            "pc2-cache-hidden",
            &Failure::Unsuccessful(premise),
        );
    }

    const DAMAGED_UNCUT: [Step; 16] = replaced(
        PC1_NO_CUT,
        "relaunch",
        step("relaunch", relaunchable, relaunch_damaged),
    );

    #[test]
    fn a_refused_load_where_no_block_tore_ends_unsuccessful_ahead_of_the_relaunch() {
        let premise = "the load ahead of the relaunch ended Open";
        ends(
            &[&DAMAGED_UNCUT],
            "pc1-no-cut",
            &Failure::Unsuccessful(premise),
        );
    }

    const UNSTARTED: [Step; 15] = replaced(
        PC1_UNIT,
        "start-pass-2",
        step(
            "start-pass-2",
            super::super::always,
            super::super::removed_step,
        ),
    );

    #[test]
    fn a_cut_with_no_second_pass_in_flight_ends_unsuccessful() {
        let premise = "the second pass was in flight at the cut";
        ends(&[&UNSTARTED], "pc1-unit", &Failure::Unsuccessful(premise));
    }

    #[test]
    fn the_sibling_and_the_reported_cache_end_as_declared() {
        for name in ["pc1-no-cut", "pc3-cache-reported"] {
            for root in CONTROL_ROOTS {
                ends_as_declared_at(listed(name), root);
            }
        }
    }

    #[test]
    fn a_pinned_root_tears_a_sealed_root_into_whole_old_and_whole_new_sectors() {
        ends_as_declared_at(listed("pc1-root"), 84);
        assert!(
            MIXED.get(),
            "root 84 leaves whole old and whole new sectors"
        );
        assert_eq!(IMAGE.get(), Some(IMAGE_TORN));
    }
}
