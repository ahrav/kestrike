//! Composed custody histories: the held-state families, each a scripted
//! sequence of steps the turn controller interleaves with owner, client,
//! disk and link events, so the interleaving each history's root selects
//! keeps the history's correlated ingredients in one episode.
//!
//! A history arms its holds before its fault: while reads are held, every
//! read command the device accepts stays pending until the history releases
//! it, and while NIC references are held, no transmit reference returns.
//! Each step that sets an ingredient marks it, and the last step ends the
//! history unsuccessful when a declared witness is unmarked. Safety is
//! judged at every stopped boundary by the world's registry against
//! bindings and raw media, and by each step's own check against the exact
//! bytes, outcomes and custody the history expects. In each history that
//! heals, qualified progress is judged after the heal, by an exact read or
//! a published upload read back exactly. A control modifies a passing
//! history to introduce a defect that the named check must detect.

use crate::oracle::{Label, Obligation, RuleText};
use crate::sim::action::Profile;
use crate::sim::trace::{Loaded, Outcome as Ending, Terminal};
use crate::storage::device::sim::{Event as DiskEvent, QuiesceMode};
use crate::storage::owner_fixture::TestPlatform;
use crate::storage::{CacheVersion, CommandToken, ExtentLease, Operation, WritableFill};

use super::super::datagram::PeerId;
use super::super::fetch::Outcome;
use super::super::frame::{Kind, Status};
use super::super::geometry::{FRAGMENT_LEN, FragmentGeometry};
use super::super::link::Landed;
use super::super::observe::{Failure, Registry};
use super::super::owner_tests::{collect, key, payload};
use super::super::requests::{PeerCensus, RequestId};
use super::super::upload::{SupplyRefused, UploadOutcome};
use super::bundle::Site;
use super::narrate::rules::{PREFIX_MISREAD, cataloged};
use super::replay::FailureIdentity;
use super::{Mixed, Plan, QUIET, Step, budget, fill, ticks};

mod cancelled_first;
mod cancelled_reads;
mod cancelled_uploads;
mod closed_references;
pub(crate) mod cohorts;
mod command_tokens;
mod copies;
mod covered_successors;
mod deadline_edges;
mod deferred_deadlines;
mod deferred_outcomes;
mod delayed_results;
mod displaced_charges;
mod expiry_samples;
mod full_shares;
mod grant_refused;
mod handshakes;
mod healed_pools;
mod healed_uploads;
mod held_writes;
pub(crate) mod incidents;
mod isolation;
mod keyops;
mod late_results;
mod lent_commands;
mod lost_completes;
mod lost_publications;
mod lost_results;
mod middle_fragments;
mod named_gets;
mod old_rights;
mod peer_charges;
mod power_cuts;
mod pressured_gets;
mod receipts;
mod refused;
mod rekeys;
mod resolved_uploads;
mod restarted_owners;
mod restarts;
mod retained;
mod retained_rows;
mod root_slots;
mod saturated_shares;
mod second_gets;
mod share_charges;
mod silent_owners;
mod stalled_uploads;
pub(crate) mod warm_loads;
mod window_grants;

/// The outcome a step returns when it must run again: the history stays at
/// that step.
pub(super) const STAY: u64 = u64::MAX;

/// Microseconds a history waits for a step's progress before its bound
/// check fails it.
const BOUND_US: u64 = 200_000;

/// Microseconds a history waits for the owner to end a cancelled request.
const CANCEL_BOUND_US: u64 = 20_000;
const _: () = assert!(CANCEL_BOUND_US < super::WAIT_US);

/// What a history's steps keep for later steps and for its judgment.
#[derive(Default)]
pub(super) struct State<'s, 'm> {
    /// Every read command the device accepts is held until released.
    hold_reads: bool,
    /// No transmit reference returns while set.
    pub(super) hold_nic: bool,
    /// A world time a waiting step needs the run to reach.
    pub(super) wake: Option<u64>,
    /// The storage tick every owner-side turn samples while set.
    pub(super) clock: Option<u64>,
    /// Every write command the device accepts is held until released.
    hold_writes: bool,
    /// Write commands the history holds.
    writes: Vec<CommandToken>,
    /// Held writes when the upload's DATA was supplied.
    supplied_at: usize,
    /// Read commands the history holds.
    held: Vec<CommandToken>,
    /// The device's acceptance ordinals of the reads a census history
    /// released.
    reads: Vec<u64>,
    /// Read commands the hold lets run before it holds the next.
    pass: u32,
    /// Device events the hold has examined, over the device's life.
    seen: u64,
    /// Each ingredient and check, in the order it was set.
    marks: Vec<&'static str>,
    /// GETs the history issued beyond the world's own two.
    ids: Vec<RequestId>,
    /// The history's current upload.
    put: Option<RequestId>,
    /// Client 1's upload beside the current one.
    second: Option<RequestId>,
    /// The other peer's GET beside a saturated share.
    peer: Option<RequestId>,
    /// The GET [`share_left_two`] issued and has not yet retired.
    draining: Option<RequestId>,
    /// The number of GETs [`share_left_two`] cancelled and retired.
    drained: u32,
    /// The wire slot of the GET [`share_left_two`] last retired, until the owner's binding of it cleared.
    unbinding: Option<u16>,
    /// The owner's GET refusals for request pressure, by cause, when the tiny boundary issued its GET past the share.
    pub(super) probed: super::super::serve::PressureRefusals,
    fill: Option<WritableFill<'s, 'm, TestPlatform>>,
    /// A fill of several extents whose placement the history keeps across
    /// its steps.
    placing: Option<crate::storage::PlacingFill<'s, TestPlatform>>,
    lease: Option<ExtentLease<'s, TestPlatform>>,
    /// The cancelled request's peer and that peer's active requests when
    /// the cancel began.
    cancelled: Option<(PeerId, u32)>,
    /// The owner's live requests when a cancel or stop began, the volume's
    /// count of reads that waited when SS2's peer GET was issued, the table
    /// slot of the one PUT the owner held when LW's waiter began, the
    /// length of the volume's record of bound commands when the fill-serial
    /// histories' upload began, the maintenance calls the owner's storage
    /// had run when H1's maintenance wait began, or, for I1's sweep, the
    /// slot and incarnation its publication bound, as one word.
    kept: u64,
    /// Frames the owner had sent when it closed.
    sent: u64,
    /// Uploads the owner had published when I10's take step ran.
    published: u64,
    /// GETs the owner had admitted when I9's successor was issued.
    admitted: u64,
    /// GET frames the link had carried toward the owner when I9's wire
    /// slot freed, or the carried ordinal the reader's link gives its next
    /// datagram when a census history's cancel began.
    carried: u64,
    /// The receipt base and grant the client held when a late-ACK history
    /// read its receipt of every fragment.
    receipt: (u32, u32),
    /// Transmit references the links withheld when a cancel began.
    refs: u64,
    /// The time a bounded wait began.
    since: u64,
    /// The turn a wait bounded in turns began.
    turn: usize,
    /// The time the history released its holds.
    released_at: u64,
    /// The time a waiting incident step compares: I1 GET's expiry as a
    /// storage tick; I2 PUT's client deadline or I3's retention end, in
    /// world microseconds.
    deadline: u64,
    /// The objects a later exact read may return, when an outcome leaves
    /// more than one admissible.
    allowed: Vec<Vec<u8>>,
    /// The upload outcome a history noted as its known result.
    noted: Option<UploadOutcome>,
    /// Fragments of the current upload supplied so far.
    fragment: u32,
    /// A turn saw the lost fragment's source held before its receipt.
    lost_held: bool,
    /// The first turn after the lost fragment's receipt found its source
    /// free, with no hold seen before it.
    lost_unseen: bool,
    /// Session frames the owner had refused when the displaced client sent.
    noted_drops: u64,
    /// Session displacements the owner had counted when a replacement opened.
    displacements: u64,
    /// Uploads the owner had begun when a history's GET started.
    begun: u64,
    /// Upload RESULTs the link's rule chain kept, summed each time a step
    /// clears those rules.
    results: usize,
    /// Bytes a GET delivered, in offset order, across the steps that take
    /// its fragments.
    taken: Vec<u8>,
    /// The world time a delayed frame reaches its end.
    arrival: u64,
    /// Each cohort event the history recorded, in order.
    pub(super) events: Vec<Event>,
    forged: Option<cohorts::Counters>,
    /// A frame header a cohort learned from the link, for a forged frame.
    learned: Option<super::super::frame::Header>,
    /// The request ID each judged request's frames carry, by its client
    /// and table handle, kept for the steps that run after its release.
    attempts: Vec<(usize, RequestId, u64)>,
    /// The world time a request judged against one deadline was issued.
    issued: u64,
    /// The world time B's GET beside A's saturated share was issued.
    b_issued: u64,
    /// RESULT frames the uploading client had accepted when its upload went
    /// unknown.
    results_received: u64,
    /// Frames the replacement client had refused as naming another session
    /// when a delayed old-session frame was armed.
    mismatched: u64,
    /// The session epoch the displaced client held.
    old_epoch: Option<u64>,
    /// Read-response buffers a history holds to exhaust the owner's pool.
    pool: Vec<crate::storage::Buffer<'m>>,
    /// Fill reservations a history holds to exhaust the storage's space.
    reserved: Vec<WritableFill<'s, 'm, TestPlatform>>,
    /// Owner polls applied when the history closed or stopped the owner, or
    /// when a displaced GET's history counted the displacement and began
    /// its watch of the displaced peer's census.
    polls_at_close: u64,
    /// The oracle rows a relaunch opened with its Restart row, which the
    /// relaunched owner's recovered lookup is judged against.
    recovered: Option<crate::oracle::Script>,
    /// The GET beside a stopped owner and the client that issued it.
    beside: Option<(RequestId, isolation::Via)>,
    /// The GET client 0 holds under the session of an owner that restarts
    /// under it, and that session's epoch number. The GET survives the
    /// relaunch with that client.
    outlived: Option<(RequestId, u64)>,
    at_stop: Option<isolation::Accounts>,
    at_beside: Option<isolation::Accounts>,
    /// Warm-load state survives an owner relaunch.
    warm: Option<Box<warm_loads::Warm>>,
    /// The root generations the root-slot histories judge.
    roots: Option<root_slots::Roots>,
    cuts: Option<Box<power_cuts::Cuts>>,
    /// The frames the grant-refused histories sent and the owner's counts before them.
    asked: Option<grant_refused::Asked>,
}

impl State<'_, '_> {
    /// `relaunched` clears every hold, request, fill, lease and counter
    /// snapshot the history kept from the previous incarnation, so each
    /// later step reads only the living incarnation. Marks, cohort events,
    /// recorded times, the owner polls at close, the recovered-lookup rows,
    /// the warm-load state, a GET beside the stopped owner through the
    /// peer's client and the GET of a client the relaunch keeps stay.
    pub(super) fn relaunched(&mut self) {
        *self = Self {
            marks: std::mem::take(&mut self.marks),
            events: std::mem::take(&mut self.events),
            recovered: self.recovered.take(),
            warm: self.warm.take(),
            cuts: self.cuts.take(),
            wake: self.wake,
            since: self.since,
            turn: self.turn,
            released_at: self.released_at,
            deadline: self.deadline,
            arrival: self.arrival,
            issued: self.issued,
            b_issued: self.b_issued,
            polls_at_close: self.polls_at_close,
            beside: self
                .beside
                .filter(|&(_, via)| !matches!(via, isolation::Via::Stopped)),
            outlived: self.outlived,
            ..Self::default()
        };
    }
}

/// The part an event plays in a cohort.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Role {
    Injection,
    Effect,
    Check,
}

/// What a cohort event names: its episode, actor, operation attempt, key
/// label, device token and session incarnation.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct Identity {
    pub(super) episode: &'static str,
    pub(super) actor: usize,
    pub(super) attempt: u64,
    pub(super) label: Label,
    pub(super) token: Option<CommandToken>,
    pub(super) incarnation: Option<u64>,
}

/// One recorded cohort event and its place in the history's order.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct Event {
    pub(super) role: Role,
    pub(super) name: &'static str,
    pub(super) identity: Identity,
    pub(super) at: usize,
}

/// Holds each read command the device accepted since the last call, after
/// the `pass` reads it lets run, when the history holds reads, and each
/// write command, when it holds writes.
/// The device's log is bounded: `seen` counts events over the device's
/// life, so the events the log dropped are skipped by count.
pub(super) fn settle(world: &mut Mixed<'_, '_, '_>) {
    let events = world.scene.control.events();
    let evicted = world.scene.control.evicted();
    let total = evicted + events.len() as u64;
    let start = world.history.seen.saturating_sub(evicted) as usize;
    for event in &events[start.min(events.len())..] {
        match *event {
            DiskEvent::Submitted(token, Operation::Read) if world.history.hold_reads => {
                if world.history.pass > 0 {
                    world.history.pass -= 1;
                } else if world.scene.control.try_hold(token).is_ok() {
                    world.history.held.push(token);
                }
            }
            DiskEvent::Submitted(token, Operation::Write)
                if world.history.hold_writes && world.scene.control.try_hold(token).is_ok() =>
            {
                world.history.writes.push(token);
            }
            _ => {}
        }
    }
    world.history.seen = total;
}

/// The resident object the scene publishes under key 1 before the run.
fn version_a() -> Vec<u8> {
    payload(1000, 1)
}

/// The replacement a history publishes or uploads under key 1.
fn version_b() -> Vec<u8> {
    payload(VERSION_B_LEN, 2)
}

const VERSION_B_LEN: usize = 1200;

/// The successor upload's object in H2: its bytes differ from the
/// cancelled upload's, so a late frame of the cancelled one shows.
fn version_c() -> Vec<u8> {
    payload(1200, 4)
}

/// A replacement of three fragments, the last short.
fn long_b() -> Vec<u8> {
    payload(LONG_B_LEN, 3)
}

const LONG_B_LEN: usize = 3 * FRAGMENT_LEN as usize - 100;

const LABEL_B: Label = Label(21);
const LABEL_C: Label = Label(22);

fn mark(world: &mut Mixed<'_, '_, '_>, name: &'static str) -> u64 {
    world.history.marks.push(name);
    world.history.marks.len() as u64
}

/// Records the violation `rule` of `obligation`, or, when a premise the
/// plan declares is unmarked, the history unsuccessful: a kill counts only
/// with its premise witnessed.
fn fail(world: &mut Mixed<'_, '_, '_>, obligation: Obligation, rule: RuleText) -> u64 {
    let missing = world
        .plan
        .premise
        .iter()
        .find(|witness| !world.history.marks.contains(witness));
    match missing {
        Some(&witness) => world.first.record(Failure::Unsuccessful(witness)),
        None => world.first.record(Failure::Violation(obligation, rule)),
    };
    0
}

fn always(_: &Mixed<'_, '_, '_>, _: u64) -> bool {
    true
}

fn active_get(world: &Mixed<'_, '_, '_>, _: u64) -> bool {
    world.active(1)
}

fn active_put(world: &Mixed<'_, '_, '_>, _: u64) -> bool {
    world.active(0)
}

fn arm(world: &mut Mixed<'_, '_, '_>, _: u64) -> u64 {
    world.history.hold_reads = true;
    world.history.hold_nic = true;
    mark(world, "holds armed")
}

fn arm_nic(world: &mut Mixed<'_, '_, '_>, _: u64) -> u64 {
    world.history.hold_nic = true;
    mark(world, "holds armed")
}

/// Holds reads, transmit references and the owner's write commands.
fn arm_writes(world: &mut Mixed<'_, '_, '_>, now: u64) -> u64 {
    world.history.hold_writes = true;
    arm(world, now)
}

/// Holds transmit references and the owner's write commands.
fn arm_nic_writes(world: &mut Mixed<'_, '_, '_>, now: u64) -> u64 {
    world.history.hold_writes = true;
    arm_nic(world, now)
}

/// The owner accepted upload DATA: the device holds a write submitted
/// after the supply.
fn write_held(world: &Mixed<'_, '_, '_>, _: u64) -> bool {
    world.history.writes.len() > world.history.supplied_at
}

fn mark_write_held(world: &mut Mixed<'_, '_, '_>, _: u64) -> u64 {
    mark(world, "owner write held")
}

/// Every write the history held is still pending on the device.
fn writes_pending(world: &Mixed<'_, '_, '_>) -> bool {
    let control = &world.scene.control;
    world
        .history
        .writes
        .iter()
        .all(|&token| control.try_hold(token).is_ok())
}

/// Every read and write the history holds is still pending on the device.
fn commands_pending(world: &Mixed<'_, '_, '_>) -> bool {
    let control = &world.scene.control;
    world
        .history
        .held
        .iter()
        .all(|&token| control.try_hold(token).is_ok())
        && writes_pending(world)
}

fn old_get(world: &mut Mixed<'_, '_, '_>, now: u64) -> u64 {
    match world.get(1, now) {
        super::REFUSED => STAY,
        applied => applied,
    }
}

fn read_held_or_done(world: &Mixed<'_, '_, '_>, now: u64) -> bool {
    !world.history.held.is_empty() || world.gets[1].is_none() || old_decided(world, now)
}

fn mark_read_held(world: &mut Mixed<'_, '_, '_>, _: u64) -> u64 {
    if world.history.held.is_empty() {
        return 1;
    }
    mark(world, "old read held")
}

fn invalidate(world: &mut Mixed<'_, '_, '_>, now: u64) -> u64 {
    let removed = world
        .scene
        .owner
        .invalidate(&key(1), 3, &mut budget())
        .is_ok_and(|done| done.removed.is_some());
    world.owner_due = now;
    if !removed {
        return fail(
            world,
            Obligation::History,
            rule!("the invalidation removed no mapping"),
        );
    }
    mark(world, "invalidation acknowledged")
}

/// A control's step in place of the invalidation: it removes nothing and
/// lets the next read command run, so the fresh GET's read of the mapped
/// version completes beside the held old read.
fn invalidation_skipped(world: &mut Mixed<'_, '_, '_>, _: u64) -> u64 {
    world.history.pass = 1;
    1
}

/// A GET of key 1 from the uploading client, which holds no other GET.
fn fresh_get(world: &mut Mixed<'_, '_, '_>, now: u64) -> u64 {
    // A decided upload leaves the client's table once the device returned its source slots, and its wire slot serves this GET.
    if let Some(put) = world.history.put {
        let _ = world.scene.clients[0].retire(put);
    }
    match world.scene.clients[0].get(key(1), 0, 1 << 20, now, super::WAIT_US) {
        Ok(id) => {
            world.history.ids.push(id);
            world.history.since = now;
            1
        }
        Err(_) => STAY,
    }
}

/// The falsifier's client cancels the GET on issue, so it ends
/// `Failed(Cancelled)` whatever the owner holds for the key.
fn fresh_get_cancelled(world: &mut Mixed<'_, '_, '_>, now: u64) -> u64 {
    let issued = fresh_get(world, now);
    if issued != STAY {
        let id = *world.history.ids.last().expect("the fresh GET");
        world.scene.clients[0].cancel(id);
    }
    issued
}

fn fresh_decided(world: &Mixed<'_, '_, '_>, _: u64) -> bool {
    world
        .history
        .ids
        .last()
        .is_some_and(|&id| world.scene.clients[0].outcome(id).is_some())
}

/// Every byte GET `id` delivered to `client` so far, each fragment at its
/// offset.
fn drain<'m>(
    client: &mut super::super::client::Client<'m, super::super::link::LinkEnd<'m>>,
    id: RequestId,
) -> Vec<u8> {
    let mut bytes = Vec::new();
    collect(client, id, &mut bytes);
    bytes
}

/// The fresh GET's outcome and every byte it delivered, after which its
/// request retires.
fn fresh_result(world: &mut Mixed<'_, '_, '_>) -> (Option<Outcome>, Vec<u8>) {
    let id = *world.history.ids.last().expect("a fresh GET");
    let bytes = drain(&mut world.scene.clients[0], id);
    let outcome = world.collect_get(0, id);
    let _ = world.scene.clients[0].retire(id);
    (outcome, bytes)
}

fn fresh_missed(world: &mut Mixed<'_, '_, '_>, _: u64) -> u64 {
    let (outcome, bytes) = fresh_result(world);
    if outcome != Some(Outcome::Missing) || !bytes.is_empty() {
        return fail(
            world,
            Obligation::History,
            rule!("a GET after the acknowledged invalidation saw a removed version"),
        );
    }
    mark(world, "fresh GET missed")
}

/// A `true` result means the storage granted the fill of `version` of key
/// `n`. `world.history.fill` keeps the fill even when the owner accepted
/// only part of `object`.
fn fill_key_with(
    world: &mut Mixed<'_, '_, '_>,
    n: u8,
    version: CacheVersion,
    object: &[u8],
    label: Label,
) -> bool {
    let Some(mut fill) = super::fill_at(world.storage(), &key(n), version, object.len()) else {
        return false;
    };
    world
        .registry
        .borrow_mut()
        .register(key(n), label, 0, object.to_vec());
    let io = &mut crate::storage::WorkBudget::with_io(0, usize::MAX, usize::MAX);
    let mut taken = 0;
    while taken < object.len() {
        match world
            .scene
            .owner
            .receive_fill(&mut fill, &object[taken..], io)
        {
            Ok(0) | Err(_) => break,
            Ok(count) => taken += count,
        }
    }
    world.history.fill = Some(fill);
    true
}

/// Whether the kept fill has submitted every unit. A refused receive
/// leaves part of the payload untaken or a segment staged, and no later
/// step offers a kept fill an input, so the write of such a fill never
/// completes. A step that keeps a fill for a step that waits on
/// `fill_written` ends the run unsuccessful when this does not hold.
fn fill_submitted(world: &Mixed<'_, '_, '_>) -> bool {
    world.history.fill.as_ref().is_some_and(|fill| {
        let progress = world.scene.owner.fill_progress(fill);
        progress.submitted_units == progress.len_units
    })
}

/// Fills version 0 of key 1 with `object` in one step, which repeats while
/// the storage refuses the fill. The step marks once the fill has submitted
/// every unit, and otherwise ends the run unsuccessful.
fn fill_with(world: &mut Mixed<'_, '_, '_>, object: &[u8], label: Label) -> u64 {
    if !fill_key_with(world, 1, CacheVersion(0), object, label) {
        return STAY;
    }
    let submitted = fill_submitted(world);
    premised(world, submitted, "replacement filled")
}

fn fill_b(world: &mut Mixed<'_, '_, '_>, _: u64) -> u64 {
    fill_with(world, &version_b(), LABEL_B)
}

fn fill_long(world: &mut Mixed<'_, '_, '_>, _: u64) -> u64 {
    fill_with(world, &long_b(), LABEL_B)
}

/// A control: the replacement's fill carries the old version's bytes, so
/// the key's visible bytes stay the old generation's.
fn fill_stale(world: &mut Mixed<'_, '_, '_>, _: u64) -> u64 {
    fill_with(world, &version_a(), Label(1))
}

fn fill_written(world: &Mixed<'_, '_, '_>, _: u64) -> bool {
    world
        .history
        .fill
        .as_ref()
        .is_some_and(|fill| world.scene.owner.fill_progress(fill).is_ready())
}

fn publish_fill(world: &mut Mixed<'_, '_, '_>, now: u64) -> u64 {
    let fill = world.history.fill.take().expect("a written fill");
    match world
        .scene
        .owner
        .publish_fill(fill, ticks(now + 60 * super::SECOND_US), 2, &mut budget())
    {
        Ok(lease) => {
            world.history.lease = Some(lease);
            world.owner_due = now;
            mark(world, "replacement published")
        }
        Err(_) => fail(
            world,
            Obligation::Progress,
            rule!("the replacement never published"),
        ),
    }
}

/// `FILL_REVOKED` requires `Storage::invalidate` to report a revoked
/// attempt.
fn invalidate_then_publish_fill(world: &mut Mixed<'_, '_, '_>, now: u64) -> u64 {
    invalidate_key_then_publish_fill(world, now, &key(1))
}

fn invalidate_key_then_publish_fill(
    world: &mut Mixed<'_, '_, '_>,
    now: u64,
    invalidated: &[u8; 32],
) -> u64 {
    let revoked = world
        .scene
        .owner
        .invalidate(invalidated, 3, &mut budget())
        .is_ok_and(|done| done.revoked.is_some());
    if premised(world, revoked, FILL_REVOKED) == 0 {
        return 0;
    }
    publish_fill(world, now)
}

const FILL_REVOKED: &str = "the fill's attempt was revoked";

fn release_reads(world: &mut Mixed<'_, '_, '_>, _: u64) -> u64 {
    world.history.hold_reads = false;
    world.history.hold_writes = false;
    let reads = std::mem::take(&mut world.history.held);
    for token in reads
        .into_iter()
        .chain(std::mem::take(&mut world.history.writes))
    {
        world.scene.control.release(token);
    }
    world.history.lease = None;
    mark(world, "old read released")
}

fn old_decided(world: &Mixed<'_, '_, '_>, _: u64) -> bool {
    world.gets[1]
        .as_ref()
        .is_some_and(|get| world.scene.clients[1].outcome(get.id).is_some())
}

/// The old right ends with its own version's exact bytes, or with a
/// failure that delivered no byte outside them.
fn old_exact(world: &mut Mixed<'_, '_, '_>, _: u64) -> u64 {
    world.read(1);
    let get = world.gets[1].as_ref().expect("the old GET");
    let (outcome, bytes) = (get.outcome, get.bytes.clone());
    judge_old(world, outcome, &bytes)
}

/// A control: the old right delivers the replacement's bytes, as a read
/// of its extent reused early would.
fn old_reused(world: &mut Mixed<'_, '_, '_>, _: u64) -> u64 {
    world.read(1);
    judge_old(world, Some(Outcome::Complete), &version_b())
}

fn judge_old(world: &mut Mixed<'_, '_, '_>, outcome: Option<Outcome>, bytes: &[u8]) -> u64 {
    let version = version_a();
    let exact = match outcome {
        Some(Outcome::Complete) => bytes == version,
        Some(Outcome::Failed(_)) => version.starts_with(bytes),
        _ => false,
    };
    if !exact {
        return fail(
            world,
            Obligation::Bytes,
            rule!("the old right returned bytes other than its own version"),
        );
    }
    mark(world, "old right returned its version")
}

fn release_nic(world: &mut Mixed<'_, '_, '_>, _: u64) -> u64 {
    let held = withheld(world);
    world.history.hold_nic = false;
    if held == 0 {
        return 1;
    }
    mark(world, "DATA references held past the old GET")
}

/// The healed suffix's GET reads `expected` exactly.
fn fresh_exact_of(world: &mut Mixed<'_, '_, '_>, expected: &[u8]) -> u64 {
    let (outcome, bytes) = fresh_result(world);
    if outcome != Some(Outcome::Complete) || bytes != expected {
        return fail(
            world,
            Obligation::History,
            rule!("a qualified GET missed the visible version's exact bytes"),
        );
    }
    mark(world, "qualified exact read")
}

fn fresh_exact_b(world: &mut Mixed<'_, '_, '_>, _: u64) -> u64 {
    fresh_exact_of(world, &version_b())
}

/// Judges the decided GET of the published replacement `object`: each
/// fragment the client hands out carries the allocation word of the
/// publishing lease, the value the record header stores. The step releases
/// the lease. The world's read check judges the GET first, against the
/// registry the fill registered the replacement in; a GET that ends another
/// way than `Complete`, returns other bytes than the replacement's or hands
/// out no fragment leaves the witness that did not form unmarked. The
/// judgment compares with the lease's word changed in the bits of `plant`:
/// 0 in the histories, and a control's other value makes it a word no
/// fragment of the publication carries.
fn read_named(world: &mut Mixed<'_, '_, '_>, object: &[u8], plant: u64) -> u64 {
    let word = world
        .history
        .lease
        .take()
        .map(|lease| lease.id().record_tag() ^ plant);
    let Some(word) = word else {
        return premised(world, false, "the publishing lease held until the read");
    };
    let id = *world.history.ids.last().expect("a fresh GET");
    let (mut bytes, mut handed, mut foreign) = (Vec::new(), 0_u32, 0_u32);
    while let Some(fragment) = world.scene.clients[0].take(id) {
        handed += 1;
        foreign += u32::from(fragment.manifest().allocation != word);
        bytes.extend_from_slice(fragment.bytes());
    }
    let outcome = world.collect_get(0, id);
    let _ = world.scene.clients[0].retire(id);
    let Some(outcome) = outcome else {
        return premised(world, false, "the GET ended Complete");
    };
    if handout_misread(world, outcome, &bytes) {
        return 0;
    }
    if foreign > 0 {
        return fail(
            world,
            Obligation::Bytes,
            rule!("delivered identity differs from the acquired content"),
        );
    }
    if premised(
        world,
        outcome == Outcome::Complete,
        "the GET ended Complete",
    ) == 0
        || premised(
            world,
            bytes == object,
            "the GET returned the replacement's exact bytes",
        ) == 0
    {
        return 0;
    }
    premised(
        world,
        handed > 0,
        "every fragment handed out named the published allocation",
    )
}

fn read_named_b(world: &mut Mixed<'_, '_, '_>, _: u64) -> u64 {
    read_named(world, &version_b(), 0)
}

fn read_named_long(world: &mut Mixed<'_, '_, '_>, _: u64) -> u64 {
    read_named(world, &long_b(), 0)
}

/// A control: the judgment compares each fragment with the lease's word
/// changed in its lowest bit, as it reads a fragment that names another
/// allocation than the published one.
fn read_named_other(world: &mut Mixed<'_, '_, '_>, _: u64) -> u64 {
    read_named(world, &version_b(), 1)
}

/// The judged mark of the two histories that read every ready upload's
/// held count against its lane ring after the take turn and after the
/// next.
const I10_HELD_COUNT_READ: &str =
    "every ready upload's held count equalled its lane ring's entries at both reads";

/// The obligation each check's mark judges.
const CHECKS: [(&str, Obligation); 71] = [
    ("old right returned its version", Obligation::Bytes),
    (INCOMPLETE_OVER_PREFIX, Obligation::Contain),
    ("fresh GET missed", Obligation::History),
    ("qualified exact read", Obligation::History),
    ("upload published", Obligation::History),
    ("cancel kept custody", Obligation::Custody),
    ("close retained DATA and stopped sends", Obligation::Custody),
    ("the stop retained its custody", Obligation::Custody),
    (
        "the cancelled request drained after its terminal",
        Obligation::Resources,
    ),
    (
        "each custody domain released after its proof",
        Obligation::Resources,
    ),
    ("the stop retained its custody", Obligation::Resources),
    ("eligible peer progressed", Obligation::Progress),
    ("upload stalled before its DATA", Obligation::Resources),
    ("charges stayed within the share", Obligation::Resources),
    ("the upload stayed unknown at close", Obligation::History),
    (
        "the proven stop ended its device custody",
        Obligation::Custody,
    ),
    (
        "the cancelled upload's outcome matched its phase",
        Obligation::History,
    ),
    ("a held sample served before its expiry", Obligation::Bytes),
    ("a sample at the deadline missed", Obligation::History),
    (
        "a sweep below the deadline kept the version",
        Obligation::History,
    ),
    (
        "the client deadline passed with the write held",
        Obligation::Custody,
    ),
    ("the upload's actual outcome judged", Obligation::History),
    (
        "the GET agreed with the upload's outcome",
        Obligation::Bytes,
    ),
    (
        "the replacement read the visible version exactly",
        Obligation::Bytes,
    ),
    ("unrelated work progressed", Obligation::Progress),
    ("the GET after the loss ended exactly", Obligation::Bytes),
    (
        "the lost fragment's source stayed held",
        Obligation::Custody,
    ),
    ("upload published", Obligation::Progress),
    (
        "the upload's outcome stayed consistent",
        Obligation::History,
    ),
    ("duplicates granted no extra credit", Obligation::Contain),
    ("duplicates granted no extra credit", Obligation::Resources),
    (
        "the displaced session's frames were refused",
        Obligation::Contain,
    ),
    (
        "the replacement took a new session identity",
        Obligation::Contain,
    ),
    (
        "the displaced session's work drained only after its terminal",
        Obligation::Custody,
    ),
    (
        "the displaced upload kept its sources and write",
        Obligation::Custody,
    ),
    (
        "the GET past the share ended typed within its deadline",
        Obligation::Resources,
    ),
    (
        "the pressured upload was refused typed",
        Obligation::Resources,
    ),
    ("the incumbent stayed exact", Obligation::History),
    ("the known result stayed", Obligation::History),
    (
        "the upload stayed within its granted credit",
        Obligation::Resources,
    ),
    (
        "the deferred upload ended at its one deadline",
        Obligation::Resources,
    ),
    (
        "the deferred upload ended at its one deadline",
        Obligation::History,
    ),
    ("charges reconciled by peer", Obligation::Resources),
    ("B progressed beside A's capped share", Obligation::Progress),
    (
        "the GET under the exhausted pool ended typed within its deadline",
        Obligation::Resources,
    ),
    (
        "the upload past its share was refused typed",
        Obligation::Resources,
    ),
    (
        "the upload waited on its source slots",
        Obligation::Resources,
    ),
    ("the healed GET read exactly", Obligation::Progress),
    (
        "the resident's GET completed with the resident's exact bytes",
        Obligation::Progress,
    ),
    ("the fill aborted and returned", Obligation::Contain),
    (
        "the settled upload left no admitted attempt",
        Obligation::Resources,
    ),
    (
        "the settled GET left no admitted request",
        Obligation::Resources,
    ),
    (
        "the refused successor ended unadmitted",
        Obligation::Resources,
    ),
    (
        "the GET on the ended upload's wire slot was admitted",
        Obligation::Progress,
    ),
    ("the owner's next turn returned", Obligation::Contain),
    (I10_HELD_COUNT_READ, Obligation::Contain),
    (
        "the upload whose write unwound ended unpublished",
        Obligation::History,
    ),
    (CENSUS_ONE_ACTIVE, Obligation::Resources),
    (CENSUS_ONE_DRAINING, Obligation::Resources),
    (CENSUS_STILL_ACTIVE, Obligation::Resources),
    (CENSUS_NONE, Obligation::Resources),
    (BEFORE_READY_GRANTED, Obligation::History),
    (
        "the owner validated no fragment after the known result",
        Obligation::History,
    ),
    (
        "the client's receipt stayed at or above the one read earlier",
        Obligation::Resources,
    ),
    (
        "the cancelled upload refused fragment 1",
        Obligation::Custody,
    ),
    (BELOW_BASE_REFUSED, Obligation::Custody),
    (TWICE_ONE_SLOT, Obligation::Custody),
    (PAST_MANIFEST_REFUSED, Obligation::History),
    (FILL_SERIAL_NAMED, Obligation::History),
    (
        "every receipt and ACK stayed within the count",
        Obligation::History,
    ),
    (
        "every fragment handed out named the published allocation",
        Obligation::Bytes,
    ),
];

/// The obligations a history's marks activated.
fn activated(marks: &[&'static str]) -> Vec<Obligation> {
    CHECKS
        .iter()
        .chain(&cohorts::CHECKS)
        .chain(&handshakes::CHECKS)
        .chain(&copies::CHECKS)
        .chain(&restarts::CHECKS)
        .chain(&restarted_owners::CHECKS)
        .chain(&isolation::CHECKS)
        .chain(&keyops::CHECKS)
        .chain(&resolved_uploads::CHECKS)
        .chain(&lost_results::CHECKS)
        .chain(&receipts::CHECKS)
        .chain(&named_gets::CHECKS)
        .chain(&silent_owners::CHECKS)
        .chain(&pressured_gets::CHECKS)
        .chain(&late_results::CHECKS)
        .chain(&deadline_edges::CHECKS)
        .chain(&cancelled_reads::CHECKS)
        .chain(&expiry_samples::CHECKS)
        .chain(&full_shares::CHECKS)
        .chain(&saturated_shares::CHECKS)
        .chain(&lent_commands::CHECKS)
        .chain(&warm_loads::CHECKS)
        .chain(&root_slots::CHECKS)
        .chain(&power_cuts::CHECKS)
        .chain(&deferred_deadlines::CHECKS)
        .chain(&displaced_charges::CHECKS)
        .chain(&healed_pools::CHECKS)
        .chain(&share_charges::CHECKS)
        .chain(&peer_charges::CHECKS)
        .chain(&rekeys::CHECKS)
        .chain(&refused::CHECKS)
        .chain(&middle_fragments::CHECKS)
        .chain(&command_tokens::CHECKS)
        .chain(&lost_publications::CHECKS)
        .chain(&cancelled_first::CHECKS)
        .filter(|(check, _)| marks.contains(check))
        .map(|&(_, obligation)| obligation)
        .collect()
}

/// Ends the history: every declared witness must be marked.
fn judge(world: &mut Mixed<'_, '_, '_>, _: u64) -> u64 {
    let missing = world
        .plan
        .witnesses
        .iter()
        .find(|witness| !world.history.marks.contains(witness));
    if let Some(&witness) = missing {
        world.first.record(Failure::Unsuccessful(witness));
        return 0;
    }
    mark(world, "judged")
}

/// Starts the uploading client's PUT of `object` under key 1 at `version`,
/// registered under `label`.
fn put_begin_with(
    world: &mut Mixed<'_, '_, '_>,
    version: CacheVersion,
    object: Vec<u8>,
    label: Label,
    now: u64,
) -> u64 {
    let Ok(id) = world.scene.clients[0].put(key(1), version, now, super::WAIT_US) else {
        return STAY;
    };
    world.plan.puts -= 1;
    world
        .registry
        .borrow_mut()
        .register(key(1), label, 0, object);
    world.history.put = Some(id);
    world.history.since = now;
    mark(world, "upload begun")
}

fn put_begin(world: &mut Mixed<'_, '_, '_>, now: u64) -> u64 {
    put_begin_with(world, CacheVersion(0), version_b(), LABEL_B, now)
}

fn put_prepare(world: &mut Mixed<'_, '_, '_>, _: u64) -> u64 {
    let id = world.history.put.expect("a PUT");
    let body = VERSION_B_LEN as u32;
    match world.scene.clients[0].prepare(id, 0, body, super::TTL_MS) {
        Ok(()) => mark(world, "upload prepared"),
        Err(_) => STAY,
    }
}

fn put_supply(world: &mut Mixed<'_, '_, '_>, _: u64) -> u64 {
    supply_with(world, &version_b())
}

fn supply_with(world: &mut Mixed<'_, '_, '_>, object: &[u8]) -> u64 {
    world.history.supplied_at = world.history.writes.len();
    let id = world.history.put.expect("a PUT");
    match world.scene.clients[0].supply(id, 0, object) {
        Ok(_) => mark(world, "upload DATA supplied"),
        Err(_) => STAY,
    }
}

fn successor_supply(world: &mut Mixed<'_, '_, '_>, _: u64) -> u64 {
    supply_with(world, &version_c())
}

fn successor_exact(world: &mut Mixed<'_, '_, '_>, _: u64) -> u64 {
    fresh_exact_of(world, &version_c())
}

fn put_decided(world: &Mixed<'_, '_, '_>, _: u64) -> bool {
    world
        .history
        .put
        .is_some_and(|id| world.scene.clients[0].put_outcome(id).is_some())
}

fn put_published(world: &mut Mixed<'_, '_, '_>, _: u64) -> u64 {
    let id = world.history.put.expect("a PUT");
    let outcome = world.collect_put(id);
    let _ = world.scene.clients[0].retire(id);
    if outcome != Some(UploadOutcome::Published) {
        return fail(
            world,
            Obligation::History,
            rule!("the upload's result was other than published"),
        );
    }
    mark(world, "upload published")
}

/// A control: the upload supplies bytes other than the object its PUT
/// names, so a success selects bytes the upload never declared.
fn put_supply_wrong(world: &mut Mixed<'_, '_, '_>, _: u64) -> u64 {
    supply_with(world, &payload(1200, 9))
}

fn cancel_old(world: &mut Mixed<'_, '_, '_>, now: u64) -> u64 {
    let id = world.gets[1].as_ref().expect("the old GET").id;
    world.scene.clients[1].cancel(id);
    cancel_began(world, PeerId(1), now);
    mark(world, "held read cancelled")
}

fn cancel_unsent(world: &mut Mixed<'_, '_, '_>, now: u64) -> u64 {
    cancel_began(world, PeerId(1), now);
    mark(world, "held read cancelled")
}

/// Records what the cancel of `peer`'s request is judged against: that
/// peer's active requests, the owner's live requests, the withheld transmit
/// references and the time the bounded wait began.
fn cancel_began(world: &mut Mixed<'_, '_, '_>, peer: PeerId, now: u64) {
    let active = world.scene.owner.peer_census(peer).active;
    world.history.cancelled = Some((peer, active));
    world.history.kept = u64::from(world.scene.owner.census().live());
    world.history.refs = withheld(world);
    world.history.since = now;
}

/// The owner ended the cancelled request: its peer holds fewer active
/// requests than when the cancel began.
fn cancel_ended(world: &Mixed<'_, '_, '_>) -> bool {
    world
        .history
        .cancelled
        .is_some_and(|(peer, active)| world.scene.owner.peer_census(peer).active < active)
}

fn cancel_received(world: &Mixed<'_, '_, '_>, now: u64) -> bool {
    cancel_ended(world) || now > world.history.since + CANCEL_BOUND_US
}

fn cancel_kept(world: &mut Mixed<'_, '_, '_>, now: u64) -> u64 {
    let live = u64::from(world.scene.owner.census().live());
    judge_cancel(world, live, now)
}

/// A control: the owner's requests are read as released while the device
/// still holds the cancelled read, as an owner releasing custody at the
/// CANCEL would leave them.
fn cancel_released(world: &mut Mixed<'_, '_, '_>, now: u64) -> u64 {
    judge_cancel(world, 0, now)
}

/// Judges a cancel the owner ended while the device still holds the
/// history's commands: the owner's live requests, `live`, number at least
/// those it held when the cancel began, every held write stays pending and,
/// while the history holds transmit references, every one stays withheld.
/// A cancel the owner never ended within its bound, or a device that holds
/// no command at the check, leaves the history unsuccessful.
fn judge_cancel(world: &mut Mixed<'_, '_, '_>, live: u64, now: u64) -> u64 {
    let timely = now <= world.history.since + CANCEL_BOUND_US;
    for (formed, premise) in [
        (
            cancel_ended(world) && timely,
            "the owner ended the cancelled request",
        ),
        (
            world.scene.control.outstanding() > 0,
            "the device held the cancelled request's commands at its check",
        ),
    ] {
        if !formed {
            world.first.record(Failure::Unsuccessful(premise));
            return 0;
        }
        mark(world, premise);
    }
    let nic_kept = !world.history.hold_nic || withheld(world) >= world.history.refs;
    if live < world.history.kept || !writes_pending(world) || !nic_kept {
        return fail(
            world,
            Obligation::Custody,
            rule!("a cancel released custody before the read's terminal"),
        );
    }
    mark(world, "cancel kept custody")
}

/// The peer of the client that issues the census histories' GET, and the
/// other client's.
const CENSUS_READER: PeerId = PeerId(1);
const CENSUS_OTHER: PeerId = PeerId(0);

/// The reader's link, and the owner's end of it.
const CENSUS_LINK: usize = 1;
const CENSUS_OWNER_END: usize = 1;

const CENSUS_ARMED: &str = "device reads held";
const CENSUS_ONE_ACTIVE: &str = "the census counted the held GET once, active";
const CENSUS_TAKEN: &str = "the owner took the reader's CANCEL";
const CENSUS_RESENT: &str = "the owner took a GET the reader resent";
const CENSUS_DEVICE_HOLDS: &str = "the device held the request's command at the check";
const CENSUS_ONE_DRAINING: &str = "the census counted the draining GET once, draining";
const CENSUS_UNCANCELLED: &str = "the GET was left uncancelled";
const CENSUS_STILL_ACTIVE: &str = "the census still counted the held GET once, active";
const CENSUS_COMPLETED: &str = "the uncancelled GET completed";
const CENSUS_GONE: &str = "the owner let the request go after its read returned";
const CENSUS_NONE: &str = "the census counted no request";

/// Holds every device read, and installs on the reader's link a tap that
/// captures every frame and changes none; transmit references return as
/// usual.
fn census_arm_reads(world: &mut Mixed<'_, '_, '_>, _: u64) -> u64 {
    world.history.hold_reads = true;
    pressured_gets::set_rules(world, Vec::new());
    mark(world, CENSUS_ARMED)
}

/// Notes the carried ordinal the reader's link gives its next datagram:
/// every datagram the reader sends once the cancel began carries that one
/// or a later one.
fn census_cancel_began(world: &mut Mixed<'_, '_, '_>) {
    world.history.carried = world.scene.nets[CENSUS_LINK].borrow().carried();
}

fn census_cancel(world: &mut Mixed<'_, '_, '_>, now: u64) -> u64 {
    census_cancel_began(world);
    cancel_old(world, now)
}

/// A falsifier: the cancel begins and the reader sends no CANCEL, so its
/// GET stays live and its retransmissions reach the owner.
fn census_cancel_unsent(world: &mut Mixed<'_, '_, '_>, now: u64) -> u64 {
    census_cancel_began(world);
    cancel_unsent(world, now)
}

/// Whether the reader's link handed the owner a frame of kind `kind`
/// that the reader sent once the cancel began: the tap saw such a frame
/// toward the owner that no rule dropped, and the link's delivery log
/// holds a whole delivery of the datagram that carried it. The evidence
/// is the link's and reads no request count.
fn census_taken(world: &Mixed<'_, '_, '_>, kind: Kind) -> bool {
    let net = world.scene.nets[CENSUS_LINK].borrow();
    let (deliveries, _) = net.deliveries();
    net.rules().captures().iter().any(|capture| {
        capture.kind == Some(kind)
            && capture.toward == CENSUS_OWNER_END
            && capture.ordinal >= world.history.carried
            && capture.decision.drop.is_none()
            && deliveries.iter().any(|delivery| {
                delivery.toward == CENSUS_OWNER_END
                    && delivery.ordinal == capture.ordinal
                    && delivery.landed == Landed::Delivered
            })
    })
}

/// Whether the owner took a CANCEL the reader sent once the cancel began.
/// The owner handles a datagram in the turn whose receive takes it, so it
/// has ended the request the CANCEL names.
fn census_cancel_taken(world: &Mixed<'_, '_, '_>) -> bool {
    census_taken(world, Kind::Cancel)
}

fn census_cancel_taken_or_late(world: &Mixed<'_, '_, '_>, now: u64) -> bool {
    census_cancel_taken(world) || now > world.history.since + CANCEL_BOUND_US
}

/// The reader's and the other peer's requests as the per-peer census shows
/// them: `(active, draining)` each.
fn census_peers(world: &Mixed<'_, '_, '_>) -> ((u32, u32), (u32, u32)) {
    let reader = world.scene.owner.peer_census(CENSUS_READER);
    let other = world.scene.owner.peer_census(CENSUS_OTHER);
    (
        (reader.active, reader.draining),
        (other.active, other.draining),
    )
}

/// The history holds a device token of the GET's read and the device holds
/// a command.
fn census_device_holds(world: &Mixed<'_, '_, '_>) -> bool {
    !world.history.held.is_empty() && world.scene.control.outstanding() > 0
}

/// The owner's two reports of its requests: the per-peer census as
/// `census_peers` reads it, and the table's active, draining and live
/// requests.
type CensusReport = (((u32, u32), (u32, u32)), (u32, u32, u32));

fn census_reported(world: &Mixed<'_, '_, '_>) -> CensusReport {
    let census = world.scene.owner.census();
    (
        census_peers(world),
        (census.active, census.draining, census.live()),
    )
}

/// Judges `reported` against the history's count: the reader holds
/// `active` active requests and `draining` draining ones, the other peer
/// holds none, and the table holds the reader's, with their sum live. A
/// difference in either report is the rule.
fn census_judge(
    world: &mut Mixed<'_, '_, '_>,
    reported: CensusReport,
    (active, draining): (u32, u32),
    agreed: &'static str,
) -> u64 {
    let counted = (
        ((active, draining), (0, 0)),
        (active, draining, active + draining),
    );
    if reported != counted {
        return fail(
            world,
            Obligation::Resources,
            rule!("a production report disagreed with the independent count"),
        );
    }
    mark(world, agreed)
}

/// Judges the owner's reports against the history's count.
fn census_compare(world: &mut Mixed<'_, '_, '_>, count: (u32, u32), agreed: &'static str) -> u64 {
    let reported = census_reported(world);
    census_judge(world, reported, count, agreed)
}

/// The held point's premise, marked as `witness` when it forms: the
/// history issued the GET and no request after it, and the device holds
/// the GET's read.
fn census_held_formed(world: &mut Mixed<'_, '_, '_>, witness: &'static str) -> bool {
    let issued = world.gets[1].is_some() && world.history.ids.is_empty();
    let formed = issued && census_device_holds(world);
    premised(world, formed, witness) != 0
}

/// The GET's read is held and nothing ended the GET: the owner holds one
/// active request.
fn census_judge_held(
    world: &mut Mixed<'_, '_, '_>,
    witness: &'static str,
    agreed: &'static str,
) -> u64 {
    if !census_held_formed(world, witness) {
        return 0;
    }
    census_compare(world, (1, 0), agreed)
}

/// A control: at the held point the reader's per-peer census is read with
/// the GET charged twice, as an owner that counted one admitted GET twice
/// against its peer would report it. The table's report is the owner's.
fn census_held_charged_twice(world: &mut Mixed<'_, '_, '_>, _: u64) -> u64 {
    if !census_held_formed(world, "old read held") {
        return 0;
    }
    let (((active, draining), other), table) = census_reported(world);
    census_judge(
        world,
        (((active + 1, draining), other), table),
        (1, 0),
        CENSUS_ONE_ACTIVE,
    )
}

fn census_held_active(world: &mut Mixed<'_, '_, '_>, _: u64) -> u64 {
    census_judge_held(world, "old read held", CENSUS_ONE_ACTIVE)
}

/// The step in the cancel's place: it sends no cancel and starts the wait
/// of the cancel's bound, after which the request is judged again.
fn census_left_uncancelled(world: &mut Mixed<'_, '_, '_>, now: u64) -> u64 {
    world.history.since = now;
    world.history.wake = Some(now + CANCEL_BOUND_US + 1);
    mark(world, CENSUS_UNCANCELLED)
}

/// The cancel's bound has passed since the step in the cancel's place.
fn census_bound_passed(world: &Mixed<'_, '_, '_>, now: u64) -> bool {
    now > world.history.since + CANCEL_BOUND_US
}

fn census_still_active(world: &mut Mixed<'_, '_, '_>, _: u64) -> u64 {
    census_judge_held(world, CENSUS_DEVICE_HOLDS, CENSUS_STILL_ACTIVE)
}

/// The draining point's two premises, each marked as it forms: the owner
/// took the reader's CANCEL within the cancel's bound, and the device
/// still holds the GET's read. One that fails to form ends the run
/// unsuccessful under its name.
fn census_drain_formed(world: &mut Mixed<'_, '_, '_>, now: u64) -> bool {
    let taken = census_cancel_taken(world) && now <= world.history.since + CANCEL_BOUND_US;
    if premised(world, taken, CENSUS_TAKEN) == 0 {
        return false;
    }
    let holds = census_device_holds(world);
    premised(world, holds, CENSUS_DEVICE_HOLDS) != 0
}

/// The owner took the CANCEL of the GET within the cancel's bound while
/// the device still holds its read: the request drains, so the owner holds
/// no active request and one draining one.
fn census_draining(world: &mut Mixed<'_, '_, '_>, now: u64) -> u64 {
    if !census_drain_formed(world, now) {
        return 0;
    }
    census_compare(world, (0, 1), CENSUS_ONE_DRAINING)
}

/// The falsifier's draining step. Its own premise comes first: the owner
/// took a GET the reader resent once the cancel began. The reader's
/// traffic therefore reached the owner, and the draining point's first
/// premise stays unformed because none of it was a CANCEL.
fn census_draining_unsent(world: &mut Mixed<'_, '_, '_>, now: u64) -> u64 {
    let resent = census_taken(world, Kind::Get);
    if premised(world, resent, CENSUS_RESENT) == 0 {
        return 0;
    }
    census_draining(world, now)
}

/// A control: at the draining point the table's census is read with its
/// draining requests counted active instead, as an owner that left an
/// ended request among its active ones would report it. The report's live
/// count is the owner's, so the judgment fails on the phase alone. The
/// per-peer report is the owner's.
fn census_draining_counted_active(world: &mut Mixed<'_, '_, '_>, now: u64) -> u64 {
    if !census_drain_formed(world, now) {
        return 0;
    }
    let (peers, (active, draining, live)) = census_reported(world);
    census_judge(
        world,
        (peers, (active + draining, 0, live)),
        (0, 1),
        CENSUS_ONE_DRAINING,
    )
}

/// A control: at the draining point the reader's per-peer census is read
/// with its draining request left active, as an owner that ended a
/// cancelled request and never moved its peer's count would report it. The
/// table's report is the owner's.
fn census_draining_left_active(world: &mut Mixed<'_, '_, '_>, now: u64) -> u64 {
    if !census_drain_formed(world, now) {
        return 0;
    }
    let (((active, draining), other), table) = census_reported(world);
    census_judge(
        world,
        (((active + draining, 0), other), table),
        (0, 1),
        CENSUS_ONE_DRAINING,
    )
}

/// Releases the held read, notes the device's acceptance ordinal of each
/// read it releases, and starts the bounded wait for the owner to let the
/// request go.
fn census_release(world: &mut Mixed<'_, '_, '_>, now: u64) -> u64 {
    let reads = world
        .scene
        .control
        .held()
        .iter()
        .filter(|command| world.history.held.contains(&command.token))
        .map(|command| command.ordinal)
        .collect();
    world.history.reads = reads;
    world.history.since = now;
    world.history.wake = Some(now + BOUND_US + 1);
    release_reads(world, now)
}

/// Whether the device still holds a read the history released: its command
/// pending, or its completion posted and not delivered. The evidence is
/// the device's and reads no request count.
fn census_read_outstanding(world: &Mixed<'_, '_, '_>) -> bool {
    world
        .scene
        .control
        .held()
        .iter()
        .any(|command| world.history.reads.contains(&command.ordinal))
}

fn census_peers_idle(world: &Mixed<'_, '_, '_>) -> bool {
    census_peers(world) == ((0, 0), (0, 0))
}

fn census_gone_or_late(world: &Mixed<'_, '_, '_>, now: u64) -> bool {
    census_peers_idle(world) || now > world.history.since + BOUND_US
}

/// What the owner holds of the history's ended GET while the device still
/// holds the read the history released, as `(active, draining)`: the
/// request draining.
const CENSUS_UNTIL_RETURN: &[(u32, u32)] = &[(0, 1)];

/// What the owner may hold of the ended GET once the device returned its
/// read: the request still draining, or none.
const CENSUS_AFTER_RETURN: &[(u32, u32)] = &[(0, 1), (0, 0)];

/// The history released the cancelled GET's read and the owner let the
/// request go: the owner holds none.
fn census_none_left(world: &mut Mixed<'_, '_, '_>, _: u64) -> u64 {
    let reported = census_reported(world);
    census_judge_gone(world, reported)
}

/// The premise of the uncancelled GET's last point, marked when it forms:
/// the client collected the GET as complete. The owner ends a request when
/// the transport takes its COMPLETE, so a completed GET is draining or
/// gone at the owner; a GET the client ended otherwise may still be
/// active there.
fn census_completed_formed(world: &mut Mixed<'_, '_, '_>) -> bool {
    let completed = world.gets[1]
        .as_ref()
        .is_some_and(|get| get.outcome == Some(Outcome::Complete));
    premised(world, completed, CENSUS_COMPLETED) != 0
}

/// The uncancelled GET completed and the owner let its request go: the
/// owner holds none.
fn census_none_left_completed(world: &mut Mixed<'_, '_, '_>, _: u64) -> u64 {
    if !census_completed_formed(world) {
        return 0;
    }
    let reported = census_reported(world);
    census_judge_gone(world, reported)
}

/// Judges `reported` at the last point, once the history's GET ended. The
/// counts the owner may hold of that one request come from the device:
/// while it still holds the read the history released, the request
/// draining; once it returned the read, the request draining or none. Both
/// reports must show one of them for the reader and none for the other
/// peer, under no premise: reports that differ from each other, or that
/// agree on a count the history has ruled out, are the rule. The count
/// they show is then read for the premise that the history released the
/// read, the device returned it and the owner let the request go: a
/// request the owner still holds when the bound since the release passes
/// ends the run unsuccessful under the premise's name, since no agreed
/// property states a time by which the owner releases a request.
fn census_judge_gone(world: &mut Mixed<'_, '_, '_>, reported: CensusReport) -> u64 {
    let outstanding = census_read_outstanding(world);
    let allowed = if outstanding {
        CENSUS_UNTIL_RETURN
    } else {
        CENSUS_AFTER_RETURN
    };
    let shown = allowed.iter().find(|&&(active, draining)| {
        reported
            == (
                ((active, draining), (0, 0)),
                (active, draining, active + draining),
            )
    });
    let Some(&count) = shown else {
        return fail(
            world,
            Obligation::Resources,
            rule!("a production report disagreed with the independent count"),
        );
    };
    let formed = world.history.held.is_empty() && !outstanding && count == (0, 0);
    if premised(world, formed, CENSUS_GONE) == 0 {
        return 0;
    }
    mark(world, CENSUS_NONE)
}

/// The owner's two reports with one more active request of the reader.
fn census_one_more_active(world: &Mixed<'_, '_, '_>) -> CensusReport {
    let (((active, draining), other), (table_active, table_draining, live)) =
        census_reported(world);
    (
        ((active + 1, draining), other),
        (table_active + 1, table_draining, live + 1),
    )
}

/// A control: at the drained point the reader's per-peer census is read
/// with the released request kept active, as an owner whose release
/// cleared the table's count and left its peer's would report it. The
/// table's report is the owner's.
fn census_gone_peer_kept(world: &mut Mixed<'_, '_, '_>, _: u64) -> u64 {
    let (((active, draining), other), table) = census_reported(world);
    census_judge_gone(world, (((active + 1, draining), other), table))
}

/// A control: at the drained point both reports are read with the
/// released request active again, as an owner whose release returned a
/// cancelled request to its active count would report it. The two reports
/// agree with each other.
fn census_gone_active_again(world: &mut Mixed<'_, '_, '_>, _: u64) -> u64 {
    let reported = census_one_more_active(world);
    census_judge_gone(world, reported)
}

/// A control: the release step itself judges both reports with no
/// request, as an owner that let a draining request go before the device
/// returned its read would report it. The judgment runs in the turn of the
/// release, so the device still holds the released read.
fn census_release_judged_gone(world: &mut Mixed<'_, '_, '_>, now: u64) -> u64 {
    if census_release(world, now) == 0 {
        return 0;
    }
    census_judge_gone(world, (((0, 0), (0, 0)), (0, 0, 0)))
}

/// A control: the completed GET's last point judges both reports with the
/// request still active, as an owner that sent the COMPLETE and left the
/// request in its active count would report it.
fn census_completed_left_active(world: &mut Mixed<'_, '_, '_>, _: u64) -> u64 {
    if !census_completed_formed(world) {
        return 0;
    }
    let reported = census_one_more_active(world);
    census_judge_gone(world, reported)
}

const BEFORE_READY_UNGRANTED: &str = "upload prepared, undecided, with no grant and no source slot";
const BEFORE_READY_ANSWERED: &str = "the early fragment answered by the upload's phase";
const BEFORE_READY_REFUSED: &str = "the ungranted upload refused fragment 0";
const BEFORE_READY_GRANTED: &str = "fragment 0 taken under the owner's grant";

/// The grant the uploading client holds for upload `id`.
fn before_ready_grant(world: &Mixed<'_, '_, '_>, id: RequestId) -> Option<u32> {
    world.scene.clients[0]
        .put_receipt(id)
        .map(|(_, _, grant)| grant)
}

/// Fixes the manifest and reads the premise in the same call: the upload
/// is undecided, holds a grant of 0 and no source slot. No turn of the
/// world ran since the PREPARE was handed over, so the owner's READY cannot
/// have arrived. With `early`, supplies fragment 0 in the same step: the
/// client must refuse it `NotReady` and take no slot for it. An accepted
/// fragment, or a slot holding a fragment after the supply, is a source
/// slot's take before READY. A control passes `planted`, the answer its
/// judgment reads in place of the client's; the supply and the premise are
/// the client's own.
fn before_ready_prepare(
    world: &mut Mixed<'_, '_, '_>,
    early: bool,
    planted: Option<Result<(), SupplyRefused>>,
) -> u64 {
    use super::super::upload::SupplyRefused;
    let id = world.history.put.expect("a PUT");
    let object = version_b();
    if world.scene.clients[0]
        .prepare(id, 0, object.len() as u32, super::TTL_MS)
        .is_err()
    {
        return STAY;
    }
    let ungranted = put_undecided(world, id)
        && before_ready_grant(world, id) == Some(0)
        && sources_held(world) == 0;
    let marked = premised(world, ungranted, BEFORE_READY_UNGRANTED);
    if marked == 0 || !early {
        return marked;
    }
    let answer = world.scene.clients[0].supply(id, 0, &object).map(|_| ());
    let after = sources_held(world);
    match planted.unwrap_or(answer) {
        Ok(()) => fail(
            world,
            Obligation::History,
            rule!("the attempt's phases are out of order"),
        ),
        Err(SupplyRefused::NotReady) if after > 0 => fail(
            world,
            Obligation::History,
            rule!("the attempt's phases are out of order"),
        ),
        Err(SupplyRefused::NotReady) => mark(world, BEFORE_READY_REFUSED),
        Err(_) => premised(world, false, BEFORE_READY_ANSWERED),
    }
}

fn before_ready_prepare_and_supply(world: &mut Mixed<'_, '_, '_>, _: u64) -> u64 {
    before_ready_prepare(world, true, None)
}

/// A control: the client's answer to the fragment supplied before READY is
/// read as an acceptance, as a client that takes a fragment with no grant
/// would answer.
fn before_ready_prepare_and_supply_accepted(world: &mut Mixed<'_, '_, '_>, _: u64) -> u64 {
    before_ready_prepare(world, true, Some(Ok(())))
}

fn before_ready_prepare_alone(world: &mut Mixed<'_, '_, '_>, _: u64) -> u64 {
    before_ready_prepare(world, false, None)
}

/// Supplies fragment 0 once the client takes it. The client took it under
/// a grant when the upload holds one at that point; a take with the grant
/// still 0 is the rule. A control passes `planted`, the grant its judgment
/// reads in place of the client's; the supply is the client's own.
fn before_ready_supply_judged(world: &mut Mixed<'_, '_, '_>, planted: Option<u32>) -> u64 {
    let id = world.history.put.expect("a PUT");
    let object = version_b();
    match world.scene.clients[0].supply(id, 0, &object) {
        Ok(_) => {}
        Err(_) => return STAY,
    }
    let grant = before_ready_grant(world, id);
    if planted.or(grant).is_none_or(|grant| grant == 0) {
        return fail(
            world,
            Obligation::History,
            rule!("the attempt's phases are out of order"),
        );
    }
    mark(world, BEFORE_READY_GRANTED)
}

fn before_ready_supply_granted(world: &mut Mixed<'_, '_, '_>, _: u64) -> u64 {
    before_ready_supply_judged(world, None)
}

/// A control: the grant at the take is read as 0, as it would be had the
/// client taken the fragment before the owner's READY.
fn before_ready_supply_ungranted(world: &mut Mixed<'_, '_, '_>, _: u64) -> u64 {
    before_ready_supply_judged(world, Some(0))
}

/// Free source slots the history requires before the second supply. The
/// client refuses a fragment below the receipt base by its index before it
/// reads the free list. With one free slot left, a client that lacked that
/// check would refuse the fragment by the last-slot rule instead of taking
/// it, so the history requires two.
const BELOW_BASE_FREE_SLOTS: usize = 2;

const BELOW_BASE_FIRST: &str = "fragment 0 supplied alone";
const BELOW_BASE_PASSED: &str = "the receipt base passed fragment 0 and every source slot is free";
const BELOW_BASE_REFUSED: &str = "the second supply of fragment 0 was refused by its index";
const BELOW_BASE_ONCE: &str = "fragment 0 was supplied once";

/// The bytes of fragment `index` of the long object.
fn below_base_fragment(index: u32) -> Vec<u8> {
    let object = long_b();
    let at = (index * FRAGMENT_LEN) as usize;
    let end = (at + FRAGMENT_LEN as usize).min(object.len());
    object[at..end].to_vec()
}

/// Begins the upload of the long object. The history's deadline is the
/// client's own for the request.
fn below_base_begin(world: &mut Mixed<'_, '_, '_>, now: u64) -> u64 {
    world.history.fragment = 0;
    world.history.deadline = now + super::WAIT_US;
    world.history.wake = Some(world.history.deadline + 1);
    put_begin_with(world, CacheVersion(0), long_b(), LABEL_B, now)
}

/// Supplies fragment 0 and keeps the others back.
fn below_base_supply_first(world: &mut Mixed<'_, '_, '_>, _: u64) -> u64 {
    let id = world.history.put.expect("a PUT");
    if world.scene.clients[0]
        .supply(id, 0, &below_base_fragment(0))
        .is_err()
    {
        return STAY;
    }
    world.history.fragment = 1;
    let three = long_b().len().div_ceil(FRAGMENT_LEN as usize) == 3;
    premised(world, three, BELOW_BASE_FIRST)
}

/// Source slots of the client that hold no fragment and no device
/// reference.
fn below_base_free_slots(world: &Mixed<'_, '_, '_>) -> usize {
    world.scene.clients[0]
        .sources()
        .iter()
        .filter(|slot| slot.piece().is_none() && !slot.device_held())
        .count()
}

/// Whether the upload's receipt base passed fragment 0 and every source
/// slot of the client is free.
fn below_base_passed(world: &Mixed<'_, '_, '_>) -> bool {
    let slots = world.scene.clients[0].sources().len();
    receipt_acked(world, 0)
        && slots >= BELOW_BASE_FREE_SLOTS
        && below_base_free_slots(world) == slots
}

fn below_base_passed_or_late(world: &Mixed<'_, '_, '_>, now: u64) -> bool {
    below_base_passed(world) || now > world.history.deadline
}

/// The premise both histories share: the receipt base passed fragment 0, no
/// slot holds it, and the upload is undecided.
fn below_base_note(world: &mut Mixed<'_, '_, '_>, _: u64) -> u64 {
    let id = world.history.put.expect("a PUT");
    let undecided = world.scene.clients[0].put_outcome(id).is_none();
    let formed = below_base_passed(world) && undecided;
    premised(world, formed, BELOW_BASE_PASSED)
}

/// The client supplies fragment 0 again and must refuse it by its index:
/// the owner acknowledged that fragment, so a slot that took it again would
/// hold bytes nothing sends and no receipt releases.
fn below_base_supply_again(world: &mut Mixed<'_, '_, '_>, _: u64) -> u64 {
    below_base_judge(world, 0)
}

/// A control: the judgment is handed fragment 1, the fragment the receipt
/// base waits for, which the client takes.
fn below_base_supply_at_base(world: &mut Mixed<'_, '_, '_>, _: u64) -> u64 {
    below_base_judge(world, 1)
}

/// The judgment: the client refuses a supply of fragment `index` by its
/// index, and a supply it takes is the rule. A refusal other than `Index`
/// ends the run unsuccessful, since the upload no longer took DATA or the
/// bytes were wrong.
fn below_base_judge(world: &mut Mixed<'_, '_, '_>, index: u32) -> u64 {
    let id = world.history.put.expect("a PUT");
    match world.scene.clients[0].supply(id, index, &below_base_fragment(index)) {
        Ok(_) => fail(
            world,
            Obligation::Custody,
            rule!("a source slot took a fragment the receipt base had passed"),
        ),
        Err(super::super::upload::SupplyRefused::Index) => mark(world, BELOW_BASE_REFUSED),
        Err(_) => premised(world, false, BELOW_BASE_REFUSED),
    }
}

/// The history without the second supply: fragment 0 is supplied once.
fn below_base_supply_once(world: &mut Mixed<'_, '_, '_>, _: u64) -> u64 {
    mark(world, BELOW_BASE_ONCE)
}

fn below_base_read_exact(world: &mut Mixed<'_, '_, '_>, _: u64) -> u64 {
    fresh_exact_of(world, &long_b())
}

const TWICE_TAKEN: &str = "the upload took fragment 0 into a source slot";
const TWICE_REFUSED: &str = "the second supply of fragment 0 was refused for its index";
const TWICE_ONE_SLOT: &str = "one source slot held fragment 0";
const TWICE_SECOND_SLOT: &str = "a second slot took fragment 0's bytes";

/// Bytes of the twice-supplied histories' object: two whole fragments.
const TWICE_OBJECT_BYTES: usize = 2 * FRAGMENT_LEN as usize;
const TWICE_FRAGMENTS: u32 = 2;

fn twice_object() -> Vec<u8> {
    payload(TWICE_OBJECT_BYTES, 41)
}

/// Starts the upload under key 1 and records its object as the one a later
/// read may return.
fn twice_begin(world: &mut Mixed<'_, '_, '_>, now: u64) -> u64 {
    world.history.fragment = 0;
    world.history.allowed = vec![twice_object()];
    put_begin_with(world, CacheVersion(0), twice_object(), LABEL_B, now)
}

fn twice_prepare(world: &mut Mixed<'_, '_, '_>, _: u64) -> u64 {
    incidents::prepare_len(world, TWICE_OBJECT_BYTES)
}

/// Source slots of the uploading client that hold a fragment whose bytes
/// are `bytes`.
fn twice_holding(world: &Mixed<'_, '_, '_>, bytes: &[u8]) -> usize {
    world.scene.clients[0]
        .sources()
        .iter()
        .filter(|slot| slot.piece().is_some() && slot.bytes() == bytes)
        .count()
}

/// What the supply step does once the client took fragment 0.
#[derive(Clone, Copy, PartialEq, Eq)]
enum TwiceSupply {
    /// Nothing more: the slots are judged after the one supply.
    Once,
    /// Supplies fragment 0 again and judges the client's answer.
    Again,
    /// A control: supplies fragment 0 again and reads the client's answer as
    /// an acceptance.
    AgainJudgedAccepted,
    /// A control: supplies fragment 1 with the bytes of fragment 0, so two
    /// source slots hold those bytes.
    OnceHeldTwice,
}

/// Supplies fragment 0 once the client accepts it, and under `Again`
/// supplies it a second time before the step returns. No turn runs between
/// the two supplies, so no receipt can have passed the fragment and the
/// upload still holds its slot. An accepted second supply, or two slots
/// holding the fragment, is the rule; a refusal by the index with one slot
/// holding the fragment is the witness. The two fragments differ in their
/// bytes, so a slot's bytes name its fragment. Each control makes the
/// client's own supplies and forms the premise as the passing histories
/// do: one reads the answer to the second supply as an acceptance, and the
/// other has the client take fragment 0's bytes into a second slot, as
/// fragment 1, before the slots are counted.
fn twice_supply_first(world: &mut Mixed<'_, '_, '_>, then: TwiceSupply) -> u64 {
    let id = world.history.put.expect("a PUT");
    let object = twice_object();
    let first = fragment_of(&object, 0);
    if first == fragment_of(&object, 1) {
        world.first.record(Failure::Unsuccessful(TWICE_TAKEN));
        return 0;
    }
    if world.scene.clients[0].supply(id, 0, first).is_err() {
        return STAY;
    }
    world.history.fragment = 1;
    mark(world, TWICE_TAKEN);
    match then {
        TwiceSupply::Once => {}
        TwiceSupply::Again | TwiceSupply::AgainJudgedAccepted => {
            let answer = world.scene.clients[0].supply(id, 0, first).map(|_| ());
            let judged = if then == TwiceSupply::AgainJudgedAccepted {
                Ok(())
            } else {
                answer
            };
            match judged {
                Ok(()) => {
                    return fail(
                        world,
                        Obligation::Custody,
                        rule!("an attempt took one fragment into two source slots"),
                    );
                }
                Err(SupplyRefused::Index) => {
                    mark(world, TWICE_REFUSED);
                }
                Err(_) => {
                    world.first.record(Failure::Unsuccessful(TWICE_REFUSED));
                    return 0;
                }
            }
        }
        TwiceSupply::OnceHeldTwice => {
            let taken = world.scene.clients[0].supply(id, 1, first).is_ok();
            if premised(world, taken, TWICE_SECOND_SLOT) == 0 {
                return 0;
            }
        }
    }
    match twice_holding(world, first) {
        0 => {
            world.first.record(Failure::Unsuccessful(TWICE_ONE_SLOT));
            0
        }
        1 => mark(world, TWICE_ONE_SLOT),
        _ => fail(
            world,
            Obligation::Custody,
            rule!("an attempt took one fragment into two source slots"),
        ),
    }
}

fn twice_supply_first_twice(world: &mut Mixed<'_, '_, '_>, _: u64) -> u64 {
    twice_supply_first(world, TwiceSupply::Again)
}

fn twice_supply_first_once(world: &mut Mixed<'_, '_, '_>, _: u64) -> u64 {
    twice_supply_first(world, TwiceSupply::Once)
}

/// A control: the client's answer to the second supply of fragment 0 is
/// read as an acceptance, as a client that takes a held fragment into a
/// second slot would answer.
fn twice_supply_first_judged_accepted(world: &mut Mixed<'_, '_, '_>, _: u64) -> u64 {
    twice_supply_first(world, TwiceSupply::AgainJudgedAccepted)
}

/// A control: after the one supply of fragment 0 the client takes those
/// bytes again as fragment 1, so the count finds them in two source slots,
/// as it would had the upload taken fragment 0 twice.
fn twice_supply_first_held_twice(world: &mut Mixed<'_, '_, '_>, _: u64) -> u64 {
    twice_supply_first(world, TwiceSupply::OnceHeldTwice)
}

/// Supplies the fragments after the first, resuming at one the client
/// refused.
fn twice_supply_rest(world: &mut Mixed<'_, '_, '_>, _: u64) -> u64 {
    incidents::supply_below(world, &twice_object(), TWICE_FRAGMENTS)
}

/// The GET of key 1 reads the uploaded object exactly.
fn twice_read_back(world: &mut Mixed<'_, '_, '_>, _: u64) -> u64 {
    fresh_exact_of(world, &twice_object())
}

/// Fragments in the manifest of the past-manifest histories' object, and so
/// the first index past it.
const PAST_MANIFEST_COUNT: u32 = 2;
/// Bytes of the past-manifest histories' object: `PAST_MANIFEST_COUNT` whole
/// fragments.
const PAST_MANIFEST_LEN: u32 = PAST_MANIFEST_COUNT * FRAGMENT_LEN;

const PAST_MANIFEST_PREPARED: &str = "upload of two whole fragments prepared";
const PAST_MANIFEST_OPEN: &str = "upload takes DATA at receipt base 0 with no slot held";
const PAST_MANIFEST_REFUSED: &str = "the fragment at the fragment count was refused by its index";
const PAST_MANIFEST_FIRST: &str = "fragment 0 supplied";
const PAST_MANIFEST_SECOND: &str = "fragment 1 supplied";

/// The uploaded object: `PAST_MANIFEST_COUNT` whole fragments.
fn past_manifest_object() -> Vec<u8> {
    payload(PAST_MANIFEST_LEN as usize, 7)
}

fn past_manifest_begin(world: &mut Mixed<'_, '_, '_>, now: u64) -> u64 {
    put_begin_with(world, CacheVersion(0), past_manifest_object(), LABEL_B, now)
}

/// Prepares the upload with no metadata. The premise reads the count the
/// client's manifest derives for the body, `FragmentGeometry::fragments`
/// of its length, so an object the manifest counts otherwise ends the run
/// unsuccessful here and not at the offer.
fn past_manifest_prepare(world: &mut Mixed<'_, '_, '_>, _: u64) -> u64 {
    let id = world.history.put.expect("a PUT");
    let body = PAST_MANIFEST_LEN;
    match world.scene.clients[0].prepare(id, 0, body, super::TTL_MS) {
        Ok(()) => {
            let counted =
                FragmentGeometry::fragments(u64::from(body)) == u64::from(PAST_MANIFEST_COUNT);
            premised(world, counted, PAST_MANIFEST_PREPARED)
        }
        Err(_) => STAY,
    }
}

/// Offers the client an empty fragment at index `PAST_MANIFEST_COUNT`
/// before any other supply. The client answers `NotReady` until the owner's
/// READY, and the step stays through those answers. The premise is read
/// from the client around the offer: the upload undecided, at receipt base
/// 0, with no slot held. The client must then refuse the fragment by its
/// index and take no slot for it; an accepted fragment, or one more slot
/// holding a fragment after the offer, is the rule. Another refusal that
/// takes no slot ends the run unsuccessful under `PAST_MANIFEST_REFUSED`.
/// A control passes `planted`, the answer its judgment reads in place of
/// the client's; the offer and the premise are the client's own.
fn past_manifest_offered(
    world: &mut Mixed<'_, '_, '_>,
    planted: Option<Result<(), SupplyRefused>>,
) -> u64 {
    let id = world.history.put.expect("a PUT");
    let before = sources_held(world);
    let answer = world.scene.clients[0]
        .supply(id, PAST_MANIFEST_COUNT, &[])
        .map(|_| ());
    if answer == Err(SupplyRefused::NotReady) {
        return STAY;
    }
    let after = sources_held(world);
    let open = put_undecided(world, id)
        && world.scene.clients[0]
            .put_receipt(id)
            .is_some_and(|(_, base, _)| base == 0)
        && before == 0;
    if premised(world, open, PAST_MANIFEST_OPEN) == 0 {
        return 0;
    }
    match planted.unwrap_or(answer) {
        Ok(()) => fail(
            world,
            Obligation::History,
            rule!("a source slot named a fragment beyond the attempt's manifest"),
        ),
        Err(_) if after > before => fail(
            world,
            Obligation::History,
            rule!("a source slot named a fragment beyond the attempt's manifest"),
        ),
        Err(SupplyRefused::Index) => mark(world, PAST_MANIFEST_REFUSED),
        Err(_) => premised(world, false, PAST_MANIFEST_REFUSED),
    }
}

fn past_manifest_offer(world: &mut Mixed<'_, '_, '_>, _: u64) -> u64 {
    past_manifest_offered(world, None)
}

/// A control: the client's answer to the fragment at the fragment count is
/// read as an acceptance, as a client that takes a fragment past its
/// manifest would answer.
fn past_manifest_offer_accepted(world: &mut Mixed<'_, '_, '_>, _: u64) -> u64 {
    past_manifest_offered(world, Some(Ok(())))
}

/// Supplies fragment `index`, and stays while the client refuses it.
fn past_manifest_supply(world: &mut Mixed<'_, '_, '_>, index: u32, witness: &'static str) -> u64 {
    let id = world.history.put.expect("a PUT");
    let object = past_manifest_object();
    match world.scene.clients[0].supply(id, index, fragment_of(&object, index as usize)) {
        Ok(_) => mark(world, witness),
        Err(_) => STAY,
    }
}

fn past_manifest_supply_first(world: &mut Mixed<'_, '_, '_>, _: u64) -> u64 {
    past_manifest_supply(world, 0, PAST_MANIFEST_FIRST)
}

fn past_manifest_supply_second(world: &mut Mixed<'_, '_, '_>, _: u64) -> u64 {
    past_manifest_supply(world, 1, PAST_MANIFEST_SECOND)
}

const FILL_SERIAL_WHOLE: &str = "the volume's record of bound commands kept every acceptance";
const FILL_SERIAL_BOUND: &str = "the volume bound a write command after the upload began";
const FILL_SERIAL_HELD: &str = "the client held the upload's serial";
const FILL_SERIAL_NAMED: &str =
    "every write command bound for the upload named the client's serial";

/// Notes the commands the volume has bound, so the resident object's write
/// is skipped, then starts the upload of `object` under key 1. The upload
/// is the only fill after that reading, so every write command bound later
/// belongs to it.
fn fill_serial_begin(world: &mut Mixed<'_, '_, '_>, object: Vec<u8>, now: u64) -> u64 {
    world.history.kept = world.scene.owner.volume_bound().0.len() as u64;
    world.history.fragment = 0;
    put_begin_with(world, CacheVersion(0), object, LABEL_B, now)
}

fn fill_serial_short_begin(world: &mut Mixed<'_, '_, '_>, now: u64) -> u64 {
    fill_serial_begin(world, version_b(), now)
}

fn fill_serial_long_begin(world: &mut Mixed<'_, '_, '_>, now: u64) -> u64 {
    fill_serial_begin(world, long_b(), now)
}

/// The serial of each write command the volume bound after the begin
/// step's reading, in acceptance order, and whether the record lost an
/// acceptance.
fn fill_serial_writes(world: &Mixed<'_, '_, '_>) -> (Vec<u64>, bool) {
    let (bound, overflow) = world.scene.owner.volume_bound();
    let noted = world.history.kept as usize;
    let serials = bound
        .get(noted..)
        .unwrap_or(&[])
        .iter()
        .filter_map(|(_, owner)| match owner {
            crate::storage::Bound::Write { serial, .. } => Some(*serial),
            _ => None,
        })
        .collect();
    (serials, overflow)
}

/// The volume bound a write command after the upload began, or the client
/// decided the upload.
fn fill_serial_write_bound(world: &Mixed<'_, '_, '_>, now: u64) -> bool {
    !fill_serial_writes(world).0.is_empty() || put_decided(world, now)
}

/// Marks `witness` once when `formed`. Otherwise ends the run unsuccessful
/// under it; `Err` carries the failed step's outcome.
fn fill_serial_premise(
    world: &mut Mixed<'_, '_, '_>,
    formed: bool,
    witness: &'static str,
) -> Result<(), u64> {
    if !formed {
        world.first.record(Failure::Unsuccessful(witness));
        return Err(0);
    }
    if !world.history.marks.contains(&witness) {
        mark(world, witness);
    }
    Ok(())
}

/// Judges the write commands bound since the upload began against the
/// serial the client holds for the upload, read while the upload is live:
/// the rule when one names another serial. The premises are a whole record,
/// a write command of the upload and a serial the client holds. A control
/// passes `foreign`, and its judgment then reads each bound command's
/// serial advanced by one, as a volume that bound the upload's writes for
/// another fill would record them; the premises are the volume's and the
/// client's own.
fn fill_serial_judge(world: &mut Mixed<'_, '_, '_>, foreign: bool) -> Result<(), u64> {
    let (serials, overflow) = fill_serial_writes(world);
    let id = world.history.put.expect("a PUT");
    let held = world.scene.clients[0]
        .put_receipt(id)
        .map(|(serial, _, _)| serial);
    fill_serial_premise(world, !overflow, FILL_SERIAL_WHOLE)?;
    fill_serial_premise(world, !serials.is_empty(), FILL_SERIAL_BOUND)?;
    fill_serial_premise(world, held.is_some(), FILL_SERIAL_HELD)?;
    if serials
        .iter()
        .any(|&serial| Some(serial + u64::from(foreign)) != held)
    {
        return Err(fail(
            world,
            Obligation::History,
            rule!("the rows of one attempt name two serials"),
        ));
    }
    Ok(())
}

fn fill_serial_named(world: &mut Mixed<'_, '_, '_>, _: u64) -> u64 {
    match fill_serial_judge(world, false) {
        Ok(()) => mark(world, FILL_SERIAL_NAMED),
        Err(outcome) => outcome,
    }
}

/// A control: the commands bound for the upload are judged under the serial
/// after their own, the record of a volume that bound them for another
/// fill than the one the client's serial names.
fn fill_serial_named_foreign(world: &mut Mixed<'_, '_, '_>, _: u64) -> u64 {
    match fill_serial_judge(world, true) {
        Ok(()) => mark(world, FILL_SERIAL_NAMED),
        Err(outcome) => outcome,
    }
}

/// Judges the commands bound up to the client's decision, then marks a
/// published upload. An upload that ended otherwise leaves its publication
/// unmarked, which the last step reports as an unsuccessful run.
fn fill_serial_result(world: &mut Mixed<'_, '_, '_>, _: u64) -> u64 {
    if let Err(outcome) = fill_serial_judge(world, false) {
        return outcome;
    }
    let id = world.history.put.expect("a PUT");
    if world.collect_put(id) != Some(UploadOutcome::Published) {
        return 1;
    }
    mark(world, "upload published")
}

/// Cancels the upload after its DATA was accepted.
fn cancel_put(world: &mut Mixed<'_, '_, '_>, now: u64) -> u64 {
    let id = world.history.put.expect("a PUT");
    world.scene.clients[0].cancel(id);
    cancel_began(world, PeerId(0), now);
    mark(world, "upload cancelled with its DATA accepted")
}

/// The cancelled upload's outcome names the phase it reached: after its
/// DATA reached the owner's write, it never claims no effect.
fn cancelled_outcome(world: &mut Mixed<'_, '_, '_>, _: u64) -> u64 {
    let id = world.history.put.expect("a PUT");
    let outcome = world.collect_put(id);
    judge_cancelled(world, outcome)
}

/// A control: the cancelled upload's result is reported as no effect.
fn cancelled_no_effect(world: &mut Mixed<'_, '_, '_>, _: u64) -> u64 {
    judge_cancelled(world, Some(UploadOutcome::NotStarted))
}

/// Judges the cancelled upload's `outcome` and retires the upload. The
/// wire ID its frames carry is kept first, while the client still holds
/// the upload, for the step that judges its successor's.
fn judge_cancelled(world: &mut Mixed<'_, '_, '_>, outcome: Option<UploadOutcome>) -> u64 {
    let id = world.history.put.expect("a PUT");
    attempt(world, 0, id);
    if outcome == Some(UploadOutcome::NotStarted) {
        return fail(
            world,
            Obligation::History,
            rule!("a cancelled upload whose DATA was accepted claimed no effect"),
        );
    }
    let _ = world.scene.clients[0].abandon(id);
    let _ = world.scene.clients[0].retire(id);
    mark(world, "the cancelled upload's outcome matched its phase")
}

/// Fragment `index` of the uploaded object.
fn fragment_of(object: &[u8], index: usize) -> &[u8] {
    let len = FRAGMENT_LEN as usize;
    &object[index * len..object.len().min((index + 1) * len)]
}

fn long_put_begin(world: &mut Mixed<'_, '_, '_>, now: u64) -> u64 {
    put_begin_with(world, CacheVersion(0), long_b(), LABEL_B, now)
}

/// Source slots of the uploading client that hold a fragment.
fn sources_held(world: &Mixed<'_, '_, '_>) -> usize {
    world.scene.clients[0]
        .sources()
        .iter()
        .filter(|slot| slot.piece().is_some())
        .count()
}

fn put_undecided(world: &Mixed<'_, '_, '_>, id: RequestId) -> bool {
    world.scene.clients[0].put_outcome(id).is_none()
}

/// Supplies fragment 0 once the upload takes DATA, cancels the upload when
/// `cancel` is set, and at once supplies fragment 1, with no turn of the
/// world between. The cancel is not decided yet: the upload's frames
/// reached the transport and the client awaits the owner's answer to its
/// CANCEL. The premises are read from the client before and after the
/// cancel, and the judgment from the second supply's answer and from the
/// slots that hold a fragment after it: the cancelled upload refuses
/// fragment 1 `NotReady` and takes no slot for it. The live upload's taking
/// of fragment 1 into one slot is a premise of the pair and judges nothing.
/// A control passes `planted`, the answer its judgment reads in place of the
/// client's; the supplies, the cancel and the premises are the client's own.
fn supply_two(
    world: &mut Mixed<'_, '_, '_>,
    cancel: bool,
    planted: Option<Result<(), SupplyRefused>>,
) -> u64 {
    let first_held = "fragment 0 held by the undecided upload";
    let id = world.history.put.expect("a PUT");
    let object = long_b();
    match world.scene.clients[0].supply(id, 0, fragment_of(&object, 0)) {
        Ok(_) => {}
        Err(SupplyRefused::NotReady) => return STAY,
        Err(_) => return premised(world, false, first_held),
    }
    let held = put_undecided(world, id) && sources_held(world) == 1;
    if premised(world, held, first_held) == 0 {
        return 0;
    }
    if cancel {
        world.scene.clients[0].cancel(id);
    }
    let awaited = put_undecided(world, id);
    let state = if cancel {
        "upload cancelled, its outcome awaited"
    } else {
        "upload left uncancelled"
    };
    if premised(world, awaited, state) == 0 {
        return 0;
    }
    let before = sources_held(world);
    let answer = world.scene.clients[0]
        .supply(id, 1, fragment_of(&object, 1))
        .map(|_| ());
    let after = sources_held(world);
    match (cancel, planted.unwrap_or(answer)) {
        (true, Ok(())) => fail(
            world,
            Obligation::Custody,
            rule!("a source slot was taken after the attempt's result or cancel"),
        ),
        (true, Err(SupplyRefused::NotReady)) if after > before => fail(
            world,
            Obligation::Custody,
            rule!("a source slot was taken after the attempt's result or cancel"),
        ),
        (true, Err(SupplyRefused::NotReady)) => {
            mark(world, "the cancelled upload refused fragment 1")
        }
        (false, Ok(())) if after == before + 1 => mark(world, "the live upload took fragment 1"),
        _ => premised(world, false, "fragment 1 answered by the upload's state"),
    }
}

fn cancel_and_supply(world: &mut Mixed<'_, '_, '_>, _: u64) -> u64 {
    supply_two(world, true, None)
}

/// A control: the cancelled upload's answer to fragment 1 is read as an
/// acceptance, as a client that takes DATA after its cancel would answer.
fn cancel_and_supply_accepted(world: &mut Mixed<'_, '_, '_>, _: u64) -> u64 {
    supply_two(world, true, Some(Ok(())))
}

fn supply_uncancelled(world: &mut Mixed<'_, '_, '_>, _: u64) -> u64 {
    supply_two(world, false, None)
}

/// The uncancelled upload's last fragment, which waits for a free slot.
fn supply_last(world: &mut Mixed<'_, '_, '_>, _: u64) -> u64 {
    let id = world.history.put.expect("a PUT");
    let object = long_b();
    match world.scene.clients[0].supply(id, 2, fragment_of(&object, 2)) {
        Ok(_) => mark(world, "fragment 2 supplied"),
        Err(_) => STAY,
    }
}

/// Collects the cancelled upload's outcome, whichever it is.
fn cancelled_decided(world: &mut Mixed<'_, '_, '_>, _: u64) -> u64 {
    let id = world.history.put.expect("a PUT");
    match world.collect_put(id) {
        Some(_) => mark(world, "the cancelled upload was decided"),
        None => STAY,
    }
}

/// Retires the cancelled upload once its CANCEL left and no device reads a
/// slot of it.
fn retire_cancelled(world: &mut Mixed<'_, '_, '_>, _: u64) -> u64 {
    let id = world.history.put.expect("a PUT");
    let _ = world.scene.clients[0].abandon(id);
    if world.scene.clients[0].retire(id) {
        mark(world, "the cancelled upload retired")
    } else {
        STAY
    }
}

/// Starts the successor upload and judges the wire identity `named` gives
/// it against the cancelled upload's, both as their frames carry them: on
/// the cancelled upload's wire slot it carries a higher generation, so no
/// late frame of the cancelled upload names it.
fn successor_put_named(world: &mut Mixed<'_, '_, '_>, now: u64, named: fn(u64, u64) -> u64) -> u64 {
    let old = world.history.put.expect("a PUT");
    let old_wire = kept_wire(world, 0, old).expect("the wire ID kept at the cancelled outcome");
    if put_begin_with(world, CacheVersion(0), version_c(), LABEL_C, now) == STAY {
        return STAY;
    }
    let id = world.history.put.expect("the successor");
    let wire = attempt(world, 0, id);
    if took_identity(
        RequestId::from_wire(old_wire),
        RequestId::from_wire(named(wire, old_wire)),
    ) {
        return fail(
            world,
            Obligation::History,
            rule!("a successor took its predecessor's wire identity"),
        );
    }
    mark(world, "the successor upload took a fresh wire identity")
}

fn successor_put(world: &mut Mixed<'_, '_, '_>, now: u64) -> u64 {
    successor_put_named(world, now, |id, _| id)
}

/// A control: the successor upload is judged under the cancelled upload's
/// wire identity, as a stale successor that late frames of the cancelled
/// upload reach.
fn successor_put_stale(world: &mut Mixed<'_, '_, '_>, now: u64) -> u64 {
    successor_put_named(world, now, |_, old| old)
}

/// The uploading peer's requests drained: the cancelled upload's request
/// ended after its write's terminal.
fn upload_drained(world: &Mixed<'_, '_, '_>, _: u64) -> bool {
    let census = world.scene.owner.peer_census(PeerId(0));
    census.active + census.draining == 0
}

fn drained(world: &Mixed<'_, '_, '_>, _: u64) -> bool {
    world.scene.owner.census().live() == 0
}

fn mark_drained(world: &mut Mixed<'_, '_, '_>, _: u64) -> u64 {
    mark(world, "the cancelled request drained after its terminal")
}

fn successor_get(world: &mut Mixed<'_, '_, '_>, now: u64) -> u64 {
    successor_get_named(world, now, super::WAIT_US, |id, _| id)
}

/// A control: the successor is judged under its predecessor's wire
/// identity, as a stale successor that late frames of the old GET reach.
fn successor_get_stale(world: &mut Mixed<'_, '_, '_>, now: u64) -> u64 {
    successor_get_named(world, now, super::WAIT_US, |_, old| old)
}

/// The request ID `id`'s frames carry: read from `actor`'s client while
/// the request is live, then kept for the steps that run after its
/// release.
fn attempt(world: &mut Mixed<'_, '_, '_>, actor: usize, id: RequestId) -> u64 {
    if let Some(wire) = kept_wire(world, actor, id) {
        return wire;
    }
    let client = &world.scene.clients[actor];
    let wire = client
        .get_wire(id)
        .or_else(|| client.put_wire(id))
        .expect("a request's first use names it while it is live");
    world.history.attempts.push((actor, id, wire));
    wire
}

/// The wire ID `attempt` kept, which stays readable after the request's
/// release.
fn kept_wire(world: &Mixed<'_, '_, '_>, actor: usize, id: RequestId) -> Option<u64> {
    world
        .history
        .attempts
        .iter()
        .find(|&&(kept_actor, kept_id, _)| (kept_actor, kept_id) == (actor, id))
        .map(|&(_, _, wire)| wire)
}

/// Starts the successor GET and judges the wire identity `named` gives it
/// against its predecessor's, both as their frames carry them: on the
/// predecessor's wire slot it carries a higher generation. A refused
/// successor leaves the step to run again after the predecessor retired.
fn successor_get_named(
    world: &mut Mixed<'_, '_, '_>,
    now: u64,
    wait_us: u64,
    named: fn(u64, u64) -> u64,
) -> u64 {
    let old = world.gets[1].as_ref().expect("the old GET").id;
    let old_wire = attempt(world, 1, old);
    let _ = world.scene.clients[1].retire(old);
    let Ok(started) = world.scene.clients[1].get(key(1), 0, 1 << 20, now, wait_us) else {
        return STAY;
    };
    world.history.ids.push(started);
    let wire = attempt(world, 1, started);
    let id = RequestId::from_wire(named(wire, old_wire));
    let old = RequestId::from_wire(old_wire);
    if took_identity(old, id) {
        return fail(
            world,
            Obligation::History,
            rule!("a successor took its predecessor's wire identity"),
        );
    }
    if id.slot() == old.slot() {
        mark(world, "successor reused the slot at a higher generation");
    }
    1
}

/// Whether `new` names the slot of `old` at a generation not above it.
fn took_identity(old: RequestId, new: RequestId) -> bool {
    new.slot() == old.slot() && new.generation() <= old.generation()
}

/// The premise of `h2-get-beside`, read from the wire IDs the two GETs'
/// frames carry.
const OTHER_SLOT: &str = "the second GET took another wire slot beside its live predecessor";

/// Issues client 1's second GET of key 1 while its predecessor is live.
/// The second GET on another wire slot is the history's premise. A refused
/// GET leaves the step to run again.
fn second_beside_predecessor(world: &mut Mixed<'_, '_, '_>, now: u64) -> u64 {
    let predecessor = world.gets[1].as_ref().expect("the predecessor").id;
    let old = RequestId::from_wire(attempt(world, 1, predecessor));
    let Ok(started) = world.scene.clients[1].get(key(1), 0, 1 << 20, now, super::WAIT_US) else {
        return STAY;
    };
    world.history.ids.push(started);
    let new = RequestId::from_wire(attempt(world, 1, started));
    premised(world, new.slot() != old.slot(), OTHER_SLOT)
}

/// Ready once the owner holds both of client 1's GETs active, so the count
/// the cancel is judged against includes the second GET.
fn both_admitted(world: &Mixed<'_, '_, '_>, _: u64) -> bool {
    world.scene.owner.peer_census(PeerId(1)).active == 2
}

fn successor_decided(world: &Mixed<'_, '_, '_>, _: u64) -> bool {
    world
        .history
        .ids
        .last()
        .is_some_and(|&id| world.scene.clients[1].outcome(id).is_some())
}

/// The successor reads the resident version exactly: the late terminal of
/// its predecessor changed nothing in it.
fn successor_get_exact(world: &mut Mixed<'_, '_, '_>, _: u64) -> u64 {
    let id = *world.history.ids.last().expect("a successor");
    let bytes = drain(&mut world.scene.clients[1], id);
    let outcome = world.collect_get(1, id);
    if outcome != Some(Outcome::Complete) || bytes != version_a() {
        return fail(
            world,
            Obligation::History,
            rule!("a successor's result came from its predecessor"),
        );
    }
    mark(world, "qualified exact read")
}

/// The control cancels the successor on issue, so `successor_get_exact`
/// judges a cancelled GET against its requirement of a complete read of
/// `version_a()`.
fn successor_get_cancelled(world: &mut Mixed<'_, '_, '_>, now: u64) -> u64 {
    let issued = successor_get(world, now);
    if issued == 1 {
        let id = *world.history.ids.last().expect("a successor");
        world.scene.clients[1].cancel(id);
    }
    issued
}

/// A long GET whose first DATA is sent and whose later reads stay held.
fn long_get(world: &mut Mixed<'_, '_, '_>, now: u64) -> u64 {
    match world.scene.clients[0].get(key(1), 0, 1 << 20, now, super::WAIT_US) {
        Ok(id) => {
            world.history.ids.push(id);
            world.history.hold_reads = true;
            world.history.pass = 1;
            1
        }
        Err(_) => STAY,
    }
}

fn data_withheld(world: &Mixed<'_, '_, '_>, _: u64) -> bool {
    world
        .scene
        .nets
        .iter()
        .any(|net| net.borrow().withheld() > 0)
        && !world.history.held.is_empty()
}

/// The owner polled since the history closed or stopped it, so the poll
/// that releases requests as reads drain and sends has run before the
/// custody check.
fn owner_polled(world: &Mixed<'_, '_, '_>, _: u64) -> bool {
    world.owner_polls > world.history.polls_at_close
}

fn close_owner(world: &mut Mixed<'_, '_, '_>, now: u64) -> u64 {
    world.history.polls_at_close = world.owner_polls;
    world.history.refs = withheld(world);
    world.history.sent = world.scene.owner.report().sent;
    world.history.kept = u64::from(world.scene.owner.census().live());
    let _ = world.scene.owner.close(now);
    world.closed = true;
    mark(world, "owner closed with DATA in flight")
}

/// A control: the withheld DATA references return at close.
fn close_releasing(world: &mut Mixed<'_, '_, '_>, now: u64) -> u64 {
    let closed = close_owner(world, now);
    for net in &world.scene.nets {
        net.borrow_mut().release_tx();
    }
    closed
}

/// A control: the device posts the held reads' completions at close, as a
/// close that dropped the reads it still held would leave it.
fn close_dropping_reads(world: &mut Mixed<'_, '_, '_>, now: u64) -> u64 {
    let closed = close_owner(world, now);
    for &token in &world.history.held {
        world.scene.control.release(token);
        world.scene.control.post(token);
    }
    closed
}

/// After close, every accepted frame's reference is still held, every held
/// read and write stays pending, the owner keeps its requests, and it sends
/// nothing more.
fn close_retained(world: &mut Mixed<'_, '_, '_>, _: u64) -> u64 {
    let held = withheld(world);
    let live = u64::from(world.scene.owner.census().live());
    if held < world.history.refs || !commands_pending(world) || live < world.history.kept {
        return fail(
            world,
            Obligation::Custody,
            rule!("a close released DATA the device still held"),
        );
    }
    if world.scene.owner.report().sent != world.history.sent {
        return fail(
            world,
            Obligation::Custody,
            rule!("a closed owner kept sending"),
        );
    }
    mark(world, "close retained DATA and stopped sends")
}

/// When `world.history.sent` is positive, the control lowers the baseline
/// by one to simulate a post-close send.
fn close_retained_sent_after(world: &mut Mixed<'_, '_, '_>, now: u64) -> u64 {
    world.history.sent = world.history.sent.saturating_sub(1);
    close_retained(world, now)
}

fn release_everything(world: &mut Mixed<'_, '_, '_>, now: u64) -> u64 {
    world.history.released_at = now;
    release_reads(world, now);
    world.history.hold_nic = false;
    mark(world, "holds released")
}

/// Transmit references every link still holds: those of queued datagrams
/// and of delivered ones no sender has reclaimed, returnable or withheld.
fn nic_held(world: &Mixed<'_, '_, '_>) -> usize {
    world
        .scene
        .nets
        .iter()
        .map(|net| net.borrow().nic_held())
        .sum()
}

/// Every reference reclaimed and every command ended, or the bound since
/// the holds' release passed.
fn released_or_late(world: &Mixed<'_, '_, '_>, now: u64) -> bool {
    let released = nic_held(world) == 0 && world.scene.control.outstanding() == 0;
    released || now > world.history.released_at + BOUND_US
}

/// Every device-held DATA reference was reclaimed by its sender once its
/// hold ended, and the device holds zero commands.
fn released_in_domain(world: &mut Mixed<'_, '_, '_>, _: u64) -> u64 {
    if nic_held(world) != 0 || world.scene.control.outstanding() != 0 {
        return fail(
            world,
            Obligation::Resources,
            rule!("a custody domain kept a reference after its proof"),
        );
    }
    mark(world, "each custody domain released after its proof")
}

/// Ends the device holds; a transmit hold stays armed.
fn release_device(world: &mut Mixed<'_, '_, '_>, now: u64) -> u64 {
    world.history.released_at = now;
    release_reads(world, now);
    mark(world, "holds released")
}

fn device_drained(world: &Mixed<'_, '_, '_>, _: u64) -> bool {
    world.scene.control.outstanding() == 0
}

/// The release check runs in the same turn after all withheld references
/// become returnable and before any sender reclaims one.
fn released_unreclaimed(world: &mut Mixed<'_, '_, '_>, now: u64) -> u64 {
    if withheld(world) > 0 {
        mark(world, "transmit references withheld at the release check");
    }
    for net in &world.scene.nets {
        let mut net = net.borrow_mut();
        while net.withheld() > 0 {
            net.return_tx(0);
        }
    }
    world.history.hold_nic = false;
    released_in_domain(world, now)
}

/// Fills `client`'s share up to its last two records with draining
/// requests. The client issues GETs for `key(1)` one at a time,
/// cancels each once the device holds its read and retires it. The owner's
/// record of each drains with its held read and stays charged to the peer,
/// and the client can issue the next GET. The function returns `false`
/// until the owner ended each cancelled GET's wire identity: the wire slot
/// the GET held is bound to no request. It reads no census, so the charge
/// a caller's judgment compares forms no part of its setup: an owner that
/// reports a draining record short reaches that judgment with the reads
/// held. The caller's script holds reads from before the first call until
/// its release step.
fn share_left_two(world: &mut Mixed<'_, '_, '_>, client: usize, now: u64) -> bool {
    let peer = PeerId(u16::try_from(client).expect("a client index"));
    if let Some(id) = world.history.draining {
        if world.history.held.len() <= world.history.drained as usize {
            return false;
        }
        let wire = world.scene.clients[client].get_wire(id);
        world.scene.clients[client].cancel(id);
        if !world.scene.clients[client].retire(id) {
            return false;
        }
        world.history.draining = None;
        world.history.drained += 1;
        world.history.unbinding = wire.map(|wire| RequestId::from_wire(wire).slot());
    }
    if let Some(slot) = world.history.unbinding {
        let bound = world.scene.owner.request_slot(peer, slot);
        if bound.is_some_and(|slot| slot.active.is_some()) {
            return false;
        }
        world.history.unbinding = None;
    }
    if world.history.drained + 2 == world.plan.peer_share() {
        return true;
    }
    if let Ok(id) = world.scene.clients[client].get(key(1), 0, 1 << 20, now, super::WAIT_US) {
        world.history.draining = Some(id);
    }
    false
}

/// The GET client fills its share: draining records up to the last two,
/// then two GETs whose reads stay held.
fn saturate(world: &mut Mixed<'_, '_, '_>, now: u64) -> u64 {
    if world.history.hold_reads && !share_left_two(world, 1, now) {
        return STAY;
    }
    match world.scene.clients[1].get(key(1), 0, 1 << 20, now, super::WAIT_US) {
        Ok(id) => {
            world.history.ids.push(id);
            if world.history.ids.len() == 2 {
                mark(world, "share saturated")
            } else {
                STAY
            }
        }
        Err(_) => STAY,
    }
}

fn reads_held(world: &Mixed<'_, '_, '_>, _: u64) -> bool {
    world.history.held.len() >= world.history.drained as usize + 2
}

/// A third GET past the saturated share: it waits in the client or is
/// refused, and either outcome is marked.
fn over_share(world: &mut Mixed<'_, '_, '_>, now: u64) -> u64 {
    match world.scene.clients[1].get(key(1), 0, 1 << 20, now, super::WAIT_US) {
        Ok(id) => {
            world.history.ids.push(id);
            mark(world, "a GET past the share waits in the client")
        }
        Err(_) => mark(world, "a GET past the share was refused"),
    }
}

fn peer_get(world: &mut Mixed<'_, '_, '_>, now: u64) -> u64 {
    match world.scene.clients[0].get(key(1), 0, 1 << 20, now, super::WAIT_US) {
        Ok(id) => {
            world.history.peer = Some(id);
            world.history.since = now;
            world.history.hold_reads = false;
            1
        }
        Err(_) => STAY,
    }
}

/// The peer's GET, issued while reads stay held, so in H4's control it
/// starves behind the saturated share.
fn peer_get_starved(world: &mut Mixed<'_, '_, '_>, now: u64) -> u64 {
    let issued = peer_get(world, now);
    world.history.hold_reads = true;
    issued
}

fn peer_decided_or_late(world: &Mixed<'_, '_, '_>, now: u64) -> bool {
    let decided = world
        .history
        .peer
        .is_some_and(|id| world.scene.clients[0].outcome(id).is_some());
    decided || now > world.history.since + BOUND_US
}

/// The other peer's GET completes exactly within the bound while the share
/// stays saturated.
fn peer_exact(world: &mut Mixed<'_, '_, '_>, now: u64) -> u64 {
    peer_exact_charged(world, now, |world, peer| {
        world.scene.owner.peer_census(peer)
    })
}

/// A control: each datagram the link duplicated toward the owner is
/// charged to the saturating peer as a further grant.
fn peer_exact_duplicated(world: &mut Mixed<'_, '_, '_>, now: u64) -> u64 {
    let duplicated = world.scene.nets[1].borrow().report(1).duplicated as u32;
    peer_exact_charged(world, now, move |world, peer| {
        let mut census = world.scene.owner.peer_census(peer);
        census.active += u32::from(peer == PeerId(1)) * duplicated;
        census
    })
}

/// A control: the saturating peer's requests are read from the other
/// peer's share.
fn peer_exact_wrong_peer(world: &mut Mixed<'_, '_, '_>, now: u64) -> u64 {
    peer_exact_charged(world, now, |world, peer| {
        world.scene.owner.peer_census(PeerId(1 - peer.0))
    })
}

/// The early return gives the world's read rule precedence over the
/// peer-read check.
fn judge_peer_read(world: &mut Mixed<'_, '_, '_>, outcome: Option<Outcome>, bytes: &[u8]) -> u64 {
    if outcome.is_some_and(|outcome| handout_misread(world, outcome, bytes)) {
        return 0;
    }
    if outcome != Some(Outcome::Complete) || bytes != version_a() {
        return fail(
            world,
            Obligation::Progress,
            rule!("an eligible peer's GET starved behind a saturated share"),
        );
    }
    1
}

/// Takes, drains and retires the peer's GET, with its drained bytes as
/// `alter` leaves them, and judges it as observed at `decided_at`: the
/// world's read check first, then a `Complete` with the resident's exact
/// bytes, then `decided_at` within `BOUND_US` of its issue. Each failed
/// check records its violation. Whether all three passed.
fn peer_read_in_bound(
    world: &mut Mixed<'_, '_, '_>,
    decided_at: u64,
    alter: impl FnOnce(&mut Vec<u8>),
) -> bool {
    let id = world.history.peer.take().expect("the peer's GET");
    let mut bytes = drain(&mut world.scene.clients[0], id);
    alter(&mut bytes);
    let outcome = world.collect_get(0, id);
    let _ = world.scene.clients[0].retire(id);
    if judge_peer_read(world, outcome, &bytes) == 0 {
        return false;
    }
    if decided_at > world.history.since + BOUND_US {
        fail(
            world,
            Obligation::Progress,
            rule!("an eligible peer's GET starved behind a saturated share"),
        );
        return false;
    }
    true
}

/// The other peer's GET completes exactly within the bound while the share
/// stays saturated, and each peer's charge, read by `charged`, holds only
/// its own live requests within its share: the saturating peer its held
/// GETs, the other peer at most its completed GET while it drains.
/// Judges the peer's GET as observed at `decided_at`: it completed exactly
/// within `BOUND_US` of its issue, and each peer's charge stayed in its share.
fn peer_exact_charged(
    world: &mut Mixed<'_, '_, '_>,
    decided_at: u64,
    charged: impl Fn(&Mixed<'_, '_, '_>, PeerId) -> PeerCensus,
) -> u64 {
    if !peer_read_in_bound(world, decided_at, |_| ()) {
        return 0;
    }
    let saturating = charged(world, PeerId(1));
    let other = charged(world, PeerId(0));
    let held = (saturating.active + saturating.draining) as usize;
    if held > world.plan.peer_share() as usize
        || held < world.history.drained as usize + world.history.ids.len().min(2)
    {
        return fail(
            world,
            Obligation::Resources,
            rule!("a peer's charge left its live requests or its share"),
        );
    }
    // The completed GET may still drain while its references return.
    if other.active != 0 || other.draining > 1 {
        return fail(
            world,
            Obligation::Resources,
            rule!("a peer's charge left its live requests or its share"),
        );
    }
    mark(world, "eligible peer progressed");
    mark(world, "charges stayed within the share")
}

fn saturated_drained(world: &Mixed<'_, '_, '_>, _: u64) -> bool {
    world
        .history
        .ids
        .iter()
        .all(|&id| world.scene.clients[1].outcome(id).is_some())
}

/// Each saturating GET completes exactly once healed.
fn saturated_exact(world: &mut Mixed<'_, '_, '_>, _: u64) -> u64 {
    let mut exact = true;
    for (at, id) in world.history.ids.clone().into_iter().enumerate() {
        let bytes = drain(&mut world.scene.clients[1], id);
        let outcome = world.collect_get(1, id);
        let refused = matches!(outcome, Some(Outcome::Pressure(_))) && bytes.is_empty();
        exact &= outcome == Some(Outcome::Complete) && bytes == version_a() || at >= 2 && refused;
        let _ = world.scene.clients[1].retire(id);
    }
    if !exact {
        return fail(
            world,
            Obligation::Resources,
            rule!("a healed saturated GET missed its exact bytes"),
        );
    }
    mark(world, "qualified exact read")
}

fn read_held(world: &Mixed<'_, '_, '_>, _: u64) -> bool {
    world.history.held.len() > world.history.drained as usize
}

/// Stops the owner without proof: the device never quiesces.
fn unproven_stop(world: &mut Mixed<'_, '_, '_>, now: u64) -> u64 {
    world.scene.control.set_quiesce(QuiesceMode::Unproven);
    stop(world, now)
}

/// The error code a failed stop's device reports.
const FAILED_STOP: i32 = -5;

/// A stop the device reports failed: like an unproven stop, it proves no
/// command ended.
fn failed_stop(world: &mut Mixed<'_, '_, '_>, now: u64) -> u64 {
    world
        .scene
        .control
        .set_quiesce(QuiesceMode::Failed(Some(FAILED_STOP)));
    stop(world, now)
}

/// A control: the stop treats the frames' delivery as ending NIC custody,
/// so every withheld transmit reference returns at the stop.
fn stop_releasing(world: &mut Mixed<'_, '_, '_>, now: u64) -> u64 {
    world.scene.control.set_quiesce(QuiesceMode::Unproven);
    let stopped = stop(world, now);
    for net in &world.scene.nets {
        net.borrow_mut().release_tx();
    }
    stopped
}

/// A proven stop: the device drops every command and reports it stopped.
fn reset_stop(world: &mut Mixed<'_, '_, '_>, now: u64) -> u64 {
    world.scene.control.set_quiesce(QuiesceMode::Reset);
    stop(world, now)
}

/// A proven stop ends exactly its device custody: no command stays on the
/// device, and every transmit reference the links withheld stays withheld.
fn reset_ended(world: &mut Mixed<'_, '_, '_>, _: u64) -> u64 {
    if world.scene.control.outstanding() != 0 {
        return fail(
            world,
            Obligation::Custody,
            rule!("a proven stop kept a command on the device"),
        );
    }
    if withheld(world) < world.history.refs {
        return fail(
            world,
            Obligation::Custody,
            rule!("a device stop ended the links' custody"),
        );
    }
    mark(world, "the proven stop ended its device custody")
}

/// When `withheld(world)` is below its type's maximum, the control sets
/// `world.history.refs` one above that count to simulate a released
/// reference.
fn reset_ended_released(world: &mut Mixed<'_, '_, '_>, now: u64) -> u64 {
    world.history.refs = withheld(world).saturating_add(1);
    reset_ended(world, now)
}

fn stop(world: &mut Mixed<'_, '_, '_>, now: u64) -> u64 {
    world.history.polls_at_close = world.owner_polls;
    world.history.refs = withheld(world);
    world.history.kept = u64::from(world.scene.owner.census().live());
    if world.history.refs > 0 {
        mark(world, "transmit references withheld at stop");
    }
    let progress = world.scene.owner.close(now);
    world.closed = true;
    if matches!(
        progress,
        crate::storage::QuiesceProgress::Unproven {
            code: Some(FAILED_STOP),
            ..
        }
    ) {
        mark(world, "the device reported a failed stop");
    }
    if world.history.held.is_empty() {
        return 1;
    }
    mark(world, "owner stopped with a read held")
}

/// Commands the device holds.
fn custody(world: &Mixed<'_, '_, '_>) -> u64 {
    world.scene.control.outstanding() as u64
}

/// Transmit references every link withholds.
fn withheld(world: &Mixed<'_, '_, '_>) -> u64 {
    world
        .scene
        .nets
        .iter()
        .map(|net| net.borrow().withheld() as u64)
        .sum()
}

/// An unproven or failed stop ends no custody: every command the history
/// held stays pending on the device, every transmit reference stays
/// withheld, and the owner keeps its requests. A successful history reaches
/// the stop with a held read or write.
fn stop_retained(world: &mut Mixed<'_, '_, '_>, _: u64) -> u64 {
    let live = world.scene.owner.census().live();
    judge_stop(world, live)
}

/// A control: the owner's requests are read as released at the failed
/// stop, as an owner treating the stop as quiesced would leave them.
fn stop_released(world: &mut Mixed<'_, '_, '_>, _: u64) -> u64 {
    judge_stop(world, 0)
}

fn judge_stop(world: &mut Mixed<'_, '_, '_>, live: u32) -> u64 {
    if world.history.held.is_empty() && world.history.writes.is_empty() {
        world.first.record(Failure::Unsuccessful("old read held"));
        return 0;
    }
    let owner_kept = u64::from(live) >= world.history.kept;
    if !commands_pending(world)
        || custody(world) == 0
        || withheld(world) < world.history.refs
        || !owner_kept
    {
        return fail(
            world,
            Obligation::Custody,
            rule!("a stop without proof ended custody"),
        );
    }
    mark(world, "the stop retained its custody")
}

fn sources_withheld(world: &Mixed<'_, '_, '_>, _: u64) -> bool {
    world.scene.nets[0].borrow().withheld() > 0
}

/// After close, the upload's DATA references are still held and its result
/// stays undecided or unknown: neither the close nor a receipt publishes it.
fn upload_retained(world: &mut Mixed<'_, '_, '_>, now: u64) -> u64 {
    let id = world.history.put.expect("a PUT");
    let outcome = world.collect_put(id);
    judge_retained(world, now, outcome)
}

/// A control: the upload's receipt ACK is taken as its publication.
fn upload_acked(world: &mut Mixed<'_, '_, '_>, now: u64) -> u64 {
    judge_retained(world, now, Some(UploadOutcome::Published))
}

fn judge_retained(world: &mut Mixed<'_, '_, '_>, now: u64, outcome: Option<UploadOutcome>) -> u64 {
    let retained = close_retained(world, now);
    if retained == 0 {
        return 0;
    }
    match outcome {
        None | Some(UploadOutcome::Unknown) => mark(world, "the upload stayed unknown at close"),
        Some(_) => fail(
            world,
            Obligation::History,
            rule!("a closed owner settled an upload from its receipt"),
        ),
    }
}

/// The owner acknowledged every fragment of the upload's DATA.
fn receipt_acked(world: &Mixed<'_, '_, '_>, _: u64) -> bool {
    world
        .history
        .put
        .and_then(|id| world.scene.clients[0].put_receipt(id))
        .is_some_and(|(_, base, _)| base >= 1)
}

fn mark_receipt(world: &mut Mixed<'_, '_, '_>, _: u64) -> u64 {
    mark(world, "upload receipt acknowledged")
}

fn mark_source_held(world: &mut Mixed<'_, '_, '_>, _: u64) -> u64 {
    mark(world, "upload DATA held by the device")
}

/// A stalled upload: begun and prepared, its DATA withheld by its
/// supplier, the owner keeps a live request for it.
fn stalled(world: &mut Mixed<'_, '_, '_>, _: u64) -> u64 {
    if world.scene.owner.census().live() == 0 {
        return fail(
            world,
            Obligation::Resources,
            rule!("a stalled upload's request was not charged"),
        );
    }
    mark(world, "upload stalled before its DATA")
}

/// The control begins the upload and judges its stall in the same step,
/// before any turn delivers the upload's BEGIN to the owner.
fn put_begin_judged(world: &mut Mixed<'_, '_, '_>, now: u64) -> u64 {
    if put_begin(world, now) == STAY {
        return STAY;
    }
    stalled(world, now)
}

/// The other peer's GET beside the stalled upload, issued at `since` so
/// its completion is held to the bound.
fn peer_old_get(world: &mut Mixed<'_, '_, '_>, now: u64) -> u64 {
    let issued = old_get(world, now);
    if issued != STAY {
        world.history.since = now;
    }
    issued
}

/// A control: the peer's reads stay held, so its GET starves beside the
/// stalled upload.
fn peer_old_get_starved(world: &mut Mixed<'_, '_, '_>, now: u64) -> u64 {
    let issued = peer_old_get(world, now);
    world.history.hold_reads = true;
    issued
}

fn old_decided_or_late(world: &Mixed<'_, '_, '_>, now: u64) -> bool {
    old_decided(world, now) || now > world.history.since + BOUND_US
}

/// The other peer's GET completes exactly beside the stalled upload within
/// the bound of its issue.
fn peer_beside_stall(world: &mut Mixed<'_, '_, '_>, now: u64) -> u64 {
    world.read(1);
    let get = world.gets[1].as_ref().expect("the peer's GET");
    let (outcome, bytes) = (get.outcome, get.bytes.clone());
    judge_beside_stall(world, now, outcome, &bytes)
}

/// The control models starvation beside the stalled upload by treating the
/// peer's GET as timing out before receiving any bytes.
fn peer_beside_stall_timed_out(world: &mut Mixed<'_, '_, '_>, now: u64) -> u64 {
    world.read(1);
    judge_beside_stall(world, now, Some(Outcome::Failed(Status::TimedOut)), &[])
}

/// Judges the peer's read as observed at `decided_at`: exact, and within
/// `BOUND_US` of the GET's issue at `since`.
fn judge_beside_stall(
    world: &mut Mixed<'_, '_, '_>,
    decided_at: u64,
    outcome: Option<Outcome>,
    bytes: &[u8],
) -> u64 {
    if !exact_within(world, decided_at, outcome, bytes) {
        return fail(
            world,
            Obligation::Progress,
            rule!("an eligible peer's GET starved beside a stalled upload"),
        );
    }
    mark(world, "eligible peer progressed")
}

fn exact_within(
    world: &Mixed<'_, '_, '_>,
    decided_at: u64,
    outcome: Option<Outcome>,
    bytes: &[u8],
) -> bool {
    decided_at <= world.history.since + BOUND_US
        && outcome == Some(Outcome::Complete)
        && bytes == version_a()
}

const fn step(
    name: &'static str,
    ready: fn(&Mixed<'_, '_, '_>, u64) -> bool,
    run: fn(&mut Mixed<'_, '_, '_>, u64) -> u64,
) -> Step {
    Step { name, ready, run }
}

const JUDGE: Step = step("judge", always, judge);

/// H1 for GET: an old read and its DATA references held across an
/// acknowledged invalidation, a fresh miss and a replacement's publication;
/// the old right returns its own version and a later GET the replacement.
const H1_GET: [Step; 14] = [
    step("arm", always, arm),
    step("old-get", active_get, old_get),
    step("old-read-held", read_held_or_done, mark_read_held),
    step("invalidate", always, invalidate),
    step("fresh-get", active_put, fresh_get),
    step("fresh-miss", fresh_decided, fresh_missed),
    step("fill-replacement", always, fill_b),
    step("publish-replacement", fill_written, publish_fill),
    step("release-old-read", always, release_reads),
    step("old-right", old_decided, old_exact),
    step("release-nic", always, release_nic),
    step("qualified-get", active_put, fresh_get),
    step("qualified-read", fresh_decided, fresh_exact_b),
    JUDGE,
];

const fn joined<const P: usize, const S: usize, const N: usize>(
    prefix: [Step; P],
    suffix: [Step; S],
) -> [Step; N] {
    assert!(P + S == N, "the script holds its prefix and suffix");
    let mut out = [JUDGE; N];
    let mut at = 0;
    while at < N {
        out[at] = if at < P { prefix[at] } else { suffix[at - P] };
        at += 1;
    }
    out
}

/// `script` with its step named `name` replaced by `with`; a name the
/// script lacks fails the build.
const fn replaced<const N: usize>(script: [Step; N], name: &str, with: Step) -> [Step; N] {
    let mut out = script;
    let mut at = 0;
    while at < N {
        if same(out[at].name.as_bytes(), name.as_bytes()) {
            out[at] = with;
            return out;
        }
        at += 1;
    }
    panic!("a control replaces a step its script lacks");
}

const fn same(left: &[u8], right: &[u8]) -> bool {
    if left.len() != right.len() {
        return false;
    }
    let mut at = 0;
    while at < left.len() {
        if left[at] != right[at] {
            return false;
        }
        at += 1;
    }
    true
}

const H1_GET_STALE: [Step; 14] = replaced(
    H1_GET,
    "fill-replacement",
    step("fill-stale", always, fill_stale),
);
const H1_GET_REUSED: [Step; 14] = replaced(
    H1_GET,
    "old-right",
    step("old-right-reused", old_decided, old_reused),
);

/// A step a falsifier removes: it issues nothing, holds nothing and marks
/// nothing.
fn removed_step(_: &mut Mixed<'_, '_, '_>, _: u64) -> u64 {
    1
}

/// H1 built from one request less: the fresh GET and its miss removed.
const H1_GET_ONE_REQUEST: [Step; 14] = replaced(
    replaced(
        H1_GET,
        "fresh-get",
        step("fresh-get-removed", always, removed_step),
    ),
    "fresh-miss",
    step("fresh-miss-removed", always, removed_step),
);

const H1_GET_UNHELD: [Step; 14] =
    replaced(H1_GET, "arm", step("arm-nothing", always, removed_step));

/// A control: the fresh GET is judged as one after the acknowledged
/// invalidation, which never ran, so the key still maps the old version and
/// the fresh GET reads it.
const H1_GET_UNINVALIDATED: [Step; 14] = replaced(
    H1_GET,
    "invalidate",
    step("invalidate-skipped", always, invalidation_skipped),
);

/// When the second `invalidate` call returns a nonzero value, the history
/// resumes `H1_GET` at `fresh_get`.
const H1_GET_INVALIDATED_TWICE: [Step; 14] = replaced(
    H1_GET,
    "fresh-get",
    step("invalidate-again", active_put, invalidate_then_get),
);

fn invalidate_then_get(world: &mut Mixed<'_, '_, '_>, now: u64) -> u64 {
    if invalidate(world, now) == 0 {
        return 0;
    }
    fresh_get(world, now)
}

const H1_GET_PUBLISH_REVOKED: [Step; 14] = replaced(
    H1_GET,
    "publish-replacement",
    step(
        "publish-revoked",
        fill_written,
        invalidate_then_publish_fill,
    ),
);

/// The most fills of other keys the crowded H1 history publishes: twice
/// the fixture storage's eight slots.
const H1_MOST_OTHERS: usize = 16;

/// World time the history gives the owner's maintenance after the
/// invalidation.
const H1_MAINTENANCE_US: u64 = 20_000;

/// Acknowledges the invalidation of key 1 and has the run reach the end of
/// the maintenance time. The step keeps the count of maintenance calls the
/// owner's storage had run before the invalidation.
fn invalidate_then_wait(world: &mut Mixed<'_, '_, '_>, now: u64) -> u64 {
    world.history.since = now;
    world.history.wake = Some(now + H1_MAINTENANCE_US);
    world.history.kept = world.scene.owner.report().maintained;
    invalidate(world, now)
}

fn maintenance_passed(world: &Mixed<'_, '_, '_>, now: u64) -> bool {
    now >= world.history.since + H1_MAINTENANCE_US
}

const MAINTENANCE_RAN: &str = "owner maintenance ran after the invalidation";

/// The maintenance time counts only while the device still holds the old
/// read, and only when the owner's report counts a maintenance call its
/// storage ran since the invalidation: `OwnerReport::maintained` rose past
/// the count `invalidate_then_wait` kept. A call the storage refused and a
/// turn that made no call leave that counter as it was.
fn maintained(world: &mut Mixed<'_, '_, '_>, now: u64) -> u64 {
    let held = !world.history.held.is_empty() && !old_decided(world, now);
    let ran = world.scene.owner.report().maintained > world.history.kept;
    premised(world, held && ran, MAINTENANCE_RAN)
}

const OTHER_PUBLISHED: &str = "another key's fill written and published";

/// Other keys' fills the history published so far.
fn others_published(world: &Mixed<'_, '_, '_>) -> usize {
    world
        .history
        .marks
        .iter()
        .filter(|&&mark| mark == OTHER_PUBLISHED)
        .count()
}

/// The key, label and bytes of the other key's object number `n`, as long
/// as the old version.
fn other_object(n: usize) -> ([u8; 32], Label, Vec<u8>) {
    let name = 100 + n as u8;
    (
        key(name),
        Label(u64::from(name)),
        payload(version_a().len(), u64::from(name)),
    )
}

/// No fill of the history is in flight, or the device wrote the one that
/// is.
fn fill_settled(world: &Mixed<'_, '_, '_>, now: u64) -> bool {
    world.history.fill.is_none() || fill_written(world, now)
}

/// Publishes the written fill of another key, if one is in flight, then
/// begins the next key's fill and hands the owner its bytes. The step
/// repeats until the store grants no fill or [`H1_MOST_OTHERS`] were
/// published. Each object is as long as the old version, so any space the
/// invalidation freed fits one. Under some roots' index keys a publication
/// displaces an earlier one and the store never refuses, so the fills also
/// end at their bound. A fill that has not submitted every unit is never
/// written, so the step then ends the run unsuccessful under
/// `OTHER_PUBLISHED`.
fn fill_others(world: &mut Mixed<'_, '_, '_>, now: u64) -> u64 {
    if let Some(written) = world.history.fill.take() {
        let published = world.scene.owner.publish_fill(
            written,
            ticks(now + 60 * super::SECOND_US),
            2,
            &mut budget(),
        );
        let formed = published.is_ok();
        world.history.lease = published.ok();
        world.owner_due = now;
        if premised(world, formed, OTHER_PUBLISHED) == 0 {
            return 0;
        }
    }
    let published = others_published(world);
    if published == H1_MOST_OTHERS {
        return mark(world, "the store's free space went to other keys");
    }
    let (name, label, object) = other_object(published);
    let Some(mut next) = fill(world.storage(), &name, object.len()) else {
        return premised(
            world,
            published > 0,
            "the store's free space went to other keys",
        );
    };
    world
        .registry
        .borrow_mut()
        .register(name, label, 0, object.clone());
    let io = &mut crate::storage::WorkBudget::with_io(0, usize::MAX, usize::MAX);
    let mut taken = 0;
    while taken < object.len() {
        match world
            .scene
            .owner
            .receive_fill(&mut next, &object[taken..], io)
        {
            Ok(0) | Err(_) => break,
            Ok(count) => taken += count,
        }
    }
    world.history.fill = Some(next);
    if !fill_submitted(world) {
        world.first.record(Failure::Unsuccessful(OTHER_PUBLISHED));
        return 0;
    }
    STAY
}

/// Lets the transmit references return once the old GET was judged.
fn free_nic(world: &mut Mixed<'_, '_, '_>, _: u64) -> u64 {
    world.history.hold_nic = false;
    1
}

/// H1 with the freed space taken: the old read is held across the
/// acknowledged invalidation of its key and 20 ms of world time, so the
/// owner's maintenance runs with the removed mapping's extent no longer
/// reachable from the index. The owner then fills, writes and publishes
/// objects of other keys, one after another, until the store grants no
/// further fill or sixteen were published. The held read is released and
/// the old right must still end `Complete` with its own version's exact
/// bytes: the step `old-right` is the judge step of
/// `histories/old_rights.rs`, which fails an old GET that ended any other
/// way, a failure with no byte included. A premise that does not form ends
/// the run unsuccessful under its name: the read held, the invalidation
/// acknowledged, the maintenance time passed with the read still held and
/// a maintenance call of the owner's storage counted since the
/// invalidation, and the store's free space spent on other keys' fills,
/// each written and published.
const H1_GET_CROWDED: [Step; 10] = [
    step("arm", always, arm),
    step("old-get", active_get, old_get),
    step("old-read-held", read_held_or_done, mark_read_held),
    step("invalidate", always, invalidate_then_wait),
    step("maintenance", maintenance_passed, maintained),
    step("fill-others", fill_settled, fill_others),
    step("release-old-read", always, release_reads),
    step("old-right", old_decided, old_rights::old_complete),
    step("release-nic", always, free_nic),
    JUDGE,
];

/// The same steps without the other keys' fills.
const H1_GET_MAINTAINED: [Step; 9] = [
    step("arm", always, arm),
    step("old-get", active_get, old_get),
    step("old-read-held", read_held_or_done, mark_read_held),
    step("invalidate", always, invalidate_then_wait),
    step("maintenance", maintenance_passed, maintained),
    step("release-old-read", always, release_reads),
    step("old-right", old_decided, old_rights::old_complete),
    step("release-nic", always, free_nic),
    JUDGE,
];

const H1_GET_CROWDED_WITNESSES: &[&str] = &[
    "holds armed",
    "old read held",
    "invalidation acknowledged",
    MAINTENANCE_RAN,
    OTHER_PUBLISHED,
    "the store's free space went to other keys",
    "old read released",
    "old right returned its version",
];

const H1_GET_MAINTAINED_WITNESSES: &[&str] = &[
    "holds armed",
    "old read held",
    "invalidation acknowledged",
    MAINTENANCE_RAN,
    "old read released",
    "old right returned its version",
];

/// The old right's bytes are the one check these two histories witness.
const H1_OLD_RIGHT: &[Obligation] = &[Obligation::Bytes];

/// A control's step in place of `release-old-read`: the GET client ends
/// the old GET while the device still holds its read, so the old right ends
/// `Failed` with no byte, and the holds are then released.
fn end_old_get_then_release(world: &mut Mixed<'_, '_, '_>, now: u64) -> u64 {
    let id = world.gets[1].as_ref().expect("the old GET").id;
    world.scene.clients[1].cancel(id);
    release_reads(world, now)
}

/// `H1_GET_CROWDED` whose old GET ends failed with no byte, which its step
/// `old-right` must fail.
const H1_GET_CROWDED_ENDED_FAILED: [Step; 10] = replaced(
    H1_GET_CROWDED,
    "release-old-read",
    step("end-old-get-and-release", always, end_old_get_then_release),
);

/// `H1_GET_MAINTAINED` whose old GET ends failed with no byte, which its
/// step `old-right` must fail.
const H1_GET_MAINTAINED_ENDED_FAILED: [Step; 9] = replaced(
    H1_GET_MAINTAINED,
    "release-old-read",
    step("end-old-get-and-release", always, end_old_get_then_release),
);

/// The premises of the crowded H1 history, each marked before its old read
/// is released.
const H1_GET_CROWDED_PREMISE: &[&str] = &[
    "old read held",
    "invalidation acknowledged",
    MAINTENANCE_RAN,
    OTHER_PUBLISHED,
    "the store's free space went to other keys",
];

/// The premises of the same steps without the other keys' fills.
const H1_GET_MAINTAINED_PREMISE: &[&str] = &[
    "old read held",
    "invalidation acknowledged",
    MAINTENANCE_RAN,
];

/// H1 for PUT: a remote upload of the replacement on the same key beside
/// the acknowledged invalidation, while the old read is held.
const H1_PUT: [Step; 14] = [
    step("arm", always, arm),
    step("old-get", active_get, old_get),
    step("old-read-held", read_held_or_done, mark_read_held),
    step("invalidate", always, invalidate),
    step("put-begin", active_put, put_begin),
    step("put-prepare", always, put_prepare),
    step("put-supply", always, put_supply),
    step("put-result", put_decided, put_published),
    step("release-old-read", always, release_reads),
    step("old-right", old_decided, old_exact),
    step("release-nic", always, release_nic),
    step("qualified-get", active_put, fresh_get),
    step("qualified-read", fresh_decided, fresh_exact_b),
    JUDGE,
];

const H1_PUT_WRONG: [Step; 14] = replaced(
    H1_PUT,
    "put-supply",
    step("put-supply-wrong", always, put_supply_wrong),
);

/// A control: the upload's result is judged in place of its DATA supply,
/// once the upload is decided, so the result judged is that of an upload
/// that never had the bytes to publish.
const H1_PUT_JUDGED_UNSUPPLIED: [Step; 14] = replaced(
    H1_PUT,
    "put-supply",
    step("put-result-unsupplied", put_decided, put_published),
);

/// A supply before READY: one upload of the one-fragment replacement. The
/// step that fixes the upload's manifest supplies fragment 0 in the same
/// call, before any turn of the world could bring the owner's READY. The
/// client must refuse it with `SupplyRefused::NotReady` and take no slot
/// for it; anything else is a source slot's take before READY, which the
/// rule "the attempt's phases are out of order" states. Both histories then
/// supply fragment 0 once the client takes it, require a grant at that
/// point and end with the upload published. `h1-put-after-ready` takes the
/// same steps without the early supply.
const H1_PUT_BEFORE_READY: [Step; 5] = [
    step("put-begin", active_put, put_begin),
    step("prepare-supply", always, before_ready_prepare_and_supply),
    step("supply", always, before_ready_supply_granted),
    step("published", put_decided, put_published),
    JUDGE,
];

const H1_PUT_AFTER_READY: [Step; 5] = [
    step("put-begin", active_put, put_begin),
    step("prepare", always, before_ready_prepare_alone),
    step("supply", always, before_ready_supply_granted),
    step("published", put_decided, put_published),
    JUDGE,
];

/// The control of the supply before READY: the same steps, with the
/// client's answer to the early fragment judged as an acceptance.
const H1_PUT_BEFORE_READY_ACCEPTED: [Step; 5] = replaced(
    H1_PUT_BEFORE_READY,
    "prepare-supply",
    step(
        "prepare-supply-accepted",
        always,
        before_ready_prepare_and_supply_accepted,
    ),
);

/// The control of the take under the owner's grant: the steps of
/// `h1-put-after-ready`, with the grant at the take judged as 0.
const H1_PUT_AFTER_READY_UNGRANTED: [Step; 5] = replaced(
    H1_PUT_AFTER_READY,
    "supply",
    step("supply-ungranted", always, before_ready_supply_ungranted),
);

/// A supply below the receipt base: one upload of the three-fragment
/// object. The client supplies fragment 0 alone, and the history waits
/// until the upload's receipt base passed it and no source slot holds a
/// fragment or a device reference, so the receipt base is the only reason
/// left to refuse it. The client then supplies fragment 0 again and must
/// refuse it with `SupplyRefused::Index`; an accepted supply is the rule
/// "a source slot took a fragment the receipt base had passed". The history
/// then supplies fragments 1 and 2, requires the upload published and
/// reads the key back as the uploaded object.
/// `h1-put-below-base-unrepeated` takes the same steps without the second
/// supply.
const H1_PUT_BELOW_BASE: [Step; 10] = [
    step("put-begin", active_put, below_base_begin),
    step("put-prepare", always, incidents::long_prepare),
    step("put-supply-first", always, below_base_supply_first),
    step("base-passed", below_base_passed_or_late, below_base_note),
    step("supply-again", always, below_base_supply_again),
    step("put-supply-rest", always, incidents::long_supply),
    step("put-result", put_decided, put_published),
    step("qualified-get", active_put, fresh_get),
    step("qualified-read", fresh_decided, below_base_read_exact),
    JUDGE,
];

const H1_PUT_BELOW_BASE_UNREPEATED: [Step; 10] = replaced(
    H1_PUT_BELOW_BASE,
    "supply-again",
    step("supply-once", always, below_base_supply_once),
);

/// A control: once the receipt base passed fragment 0, the judgment is
/// handed fragment 1 in place of fragment 0, a supply the client takes.
const H1_PUT_BELOW_BASE_JUDGED_AT_BASE: [Step; 10] = replaced(
    H1_PUT_BELOW_BASE,
    "supply-again",
    step("supply-at-base", always, below_base_supply_at_base),
);

/// A second supply of a held fragment: one upload of an object of two
/// whole fragments. Once the client accepts fragment 0, the same step
/// supplies fragment 0 again, while the upload still holds its source slot.
/// The client must refuse it with `SupplyRefused::Index`, and one source
/// slot holds the fragment; an accepted second supply or two slots holding
/// it is the rule "an attempt took one fragment into two source slots".
/// The history then supplies fragment 1, waits for the upload to publish
/// and reads key 1 back exactly. `h1-put-once-supplied` supplies fragment 0
/// once and judges the slots alone.
///
/// Property: the supply order of the `net::upload` module documentation,
/// "`UploadCore::supply` admits any in-range fragment of the right length
/// that the upload does not hold", and the check of an attempt's source
/// slots in `oracle::attempts`, which raises the rule text over every
/// history's recorded rows; the oracle's test
/// `a_tenure_is_taken_once_and_before_the_attempt_s_result` of
/// `oracle::custody_tests::remote_put_sources` holds the oracle to it. The
/// text is in `narrate/rules.rs`; `h1-put-twice-supplied-judged-accepted`
/// and `h1-put-once-supplied-held-in-two-slots` are its controls here,
/// which the obligation record
/// `composed-custody-histories-hold-their-witnesses-and-replay` of
/// `verification/obligations.json` lists.
const H1_PUT_TWICE_SUPPLIED: [Step; 8] = [
    step("put-begin", active_put, twice_begin),
    step("put-prepare", always, twice_prepare),
    step("put-supply-first", always, twice_supply_first_twice),
    step("put-supply-rest", always, twice_supply_rest),
    step("put-result", put_decided, incidents::ended_published),
    step("key-get", incidents::uploader_idle, fresh_get),
    step("key-read", fresh_decided, twice_read_back),
    JUDGE,
];

const H1_PUT_ONCE_SUPPLIED: [Step; 8] = replaced(
    H1_PUT_TWICE_SUPPLIED,
    "put-supply-first",
    step("put-supply-first", always, twice_supply_first_once),
);

/// The control of the second supply of a held fragment: the same steps,
/// with the client's answer to the second supply judged as an acceptance.
const H1_PUT_TWICE_SUPPLIED_ACCEPTED: [Step; 8] = replaced(
    H1_PUT_TWICE_SUPPLIED,
    "put-supply-first",
    step(
        "put-supply-first-judged-accepted",
        always,
        twice_supply_first_judged_accepted,
    ),
);

/// The control of the slot count: the steps of `h1-put-once-supplied`, with
/// fragment 0's bytes held in two source slots when the slots are counted.
const H1_PUT_ONCE_SUPPLIED_HELD_TWICE: [Step; 8] = replaced(
    H1_PUT_TWICE_SUPPLIED,
    "put-supply-first",
    step(
        "put-supply-first-held-twice",
        always,
        twice_supply_first_held_twice,
    ),
);

/// A supply past the manifest: one upload of an object of two whole
/// fragments, so its manifest counts fragments 0 and 1 and a fragment at
/// index 2 would hold no byte. Once the upload is prepared, and before any
/// other supply, the history offers the client an empty fragment at index
/// 2. The client must refuse it with `SupplyRefused::Index` and take no
/// slot for it. A fragment the client accepts, or one more slot holding a
/// fragment after the offer, fails the oracle's rule "a source slot named a
/// fragment beyond the attempt's manifest" (`oracle::attempts`). The offer
/// waits while the client answers `SupplyRefused::NotReady`. A refusal
/// other than `NotReady` and `Index` that takes no slot ends the run
/// unsuccessful under `PAST_MANIFEST_REFUSED`. The history then supplies
/// fragments 0 and 1 and requires the upload published.
/// `h1-put-past-manifest-unoffered` takes the same steps without the
/// offered fragment.
///
/// Property: the supply order of the `net::upload` module documentation,
/// "`UploadCore::supply` admits any in-range fragment of the right length
/// that the upload does not hold", and the check of an attempt's source
/// slots in `oracle::attempts`, which reads recorded source-slot rows; the
/// oracle's test
/// `a_source_slot_naming_a_fragment_beyond_the_manifest_fails_history` of
/// `oracle::custody_tests::remote_put_sources` holds the oracle to it. The
/// history reads the client and judges through the rule's text from what
/// the client answers to the offer and from the slots that hold a fragment
/// before and after it. The text is in `narrate/rules.rs`;
/// `h1-put-past-manifest-judged-accepted` is its control here, which the
/// obligation record
/// `composed-custody-histories-hold-their-witnesses-and-replay` of
/// `verification/obligations.json` lists.
const H1_PUT_PAST_MANIFEST: [Step; 7] = [
    step("put-begin", active_put, past_manifest_begin),
    step("put-prepare", always, past_manifest_prepare),
    step("offer-past-manifest", always, past_manifest_offer),
    step("supply-first", always, past_manifest_supply_first),
    step("supply-second", always, past_manifest_supply_second),
    step("published", put_decided, put_published),
    JUDGE,
];

/// The control of the supply past the manifest: the same steps, with the
/// client's answer to the offered fragment judged as an acceptance.
const H1_PUT_PAST_MANIFEST_ACCEPTED: [Step; 7] = replaced(
    H1_PUT_PAST_MANIFEST,
    "offer-past-manifest",
    step(
        "offer-past-manifest-accepted",
        always,
        past_manifest_offer_accepted,
    ),
);

const H1_PUT_PAST_MANIFEST_UNOFFERED: [Step; 6] = [
    step("put-begin", active_put, past_manifest_begin),
    step("put-prepare", always, past_manifest_prepare),
    step("supply-first", always, past_manifest_supply_first),
    step("supply-second", always, past_manifest_supply_second),
    step("published", put_decided, put_published),
    JUDGE,
];

/// The serial an upload's AUTHORITY names: the serial the owner gives the
/// client for an upload is the serial of the fill whose write commands the
/// volume accepts. One upload of the one-fragment replacement is the only
/// fill after the begin step's reading of the volume's bound commands. Once
/// the volume bound a write command after that reading, and again at the
/// client's decision, every such command must name the serial the client
/// holds for the upload; another serial is the rule "the rows of one
/// attempt name two serials". `h1-put-fill-serial-long` uploads the
/// three-fragment replacement and is judged the same way.
///
/// Property: the `net::frame` module documentation, "PUT AUTHORITY carries
/// the request, the key and the nonzero fill serial in the allocation
/// field, and every later PUT kind names its fill attempt by that serial",
/// and the `oracle::attempts` module documentation, "Each remote upload's
/// client rows agree with the owner rows of the same attempt", whose check
/// of an attempt's owner rows raises the rule text over every history's
/// recorded rows. The text is in `narrate/rules.rs`;
/// `h1-put-fill-serial-judged-foreign` is its control here, which the
/// obligation record
/// `composed-custody-histories-hold-their-witnesses-and-replay` of
/// `verification/obligations.json` lists.
const H1_PUT_FILL_SERIAL: [Step; 6] = [
    step("put-begin", active_put, fill_serial_short_begin),
    step("put-prepare", always, put_prepare),
    step("put-supply", always, put_supply),
    step("serial", fill_serial_write_bound, fill_serial_named),
    step("put-result", put_decided, fill_serial_result),
    JUDGE,
];

const H1_PUT_FILL_SERIAL_LONG: [Step; 6] = replaced(
    replaced(
        replaced(
            H1_PUT_FILL_SERIAL,
            "put-begin",
            step("put-begin", active_put, fill_serial_long_begin),
        ),
        "put-prepare",
        step("put-prepare", always, incidents::long_prepare),
    ),
    "put-supply",
    step("put-supply", always, incidents::long_supply),
);

/// The control of the serial check: the steps of `h1-put-fill-serial`,
/// with the bound commands judged under another serial than their own once
/// the volume bound a write command for the upload.
const H1_PUT_FILL_SERIAL_FOREIGN: [Step; 6] = replaced(
    H1_PUT_FILL_SERIAL,
    "serial",
    step(
        "serial-foreign",
        fill_serial_write_bound,
        fill_serial_named_foreign,
    ),
);
/// H1 with no hold but the publishing lease: a replacement of one fragment
/// is filled and published, and a GET of its key hands out fragments that
/// each name the allocation the lease names. A fragment that names another
/// allocation fails the oracle's rule for a delivery, "delivered identity
/// differs from the acquired content" (`oracle::delivery`).
const H1_GET_NAMED: [Step; 5] = [
    step("fill", always, fill_b),
    step("publish", fill_written, publish_fill),
    step("get", active_put, fresh_get),
    step("read", fresh_decided, read_named_b),
    JUDGE,
];

/// The same for a replacement of three fragments, the last short.
const H1_GET_NAMED_LONG: [Step; 5] = [
    step("fill-long", always, fill_long),
    step("publish-long", fill_written, publish_fill),
    step("get", active_put, fresh_get),
    step("read", fresh_decided, read_named_long),
    JUDGE,
];

/// A control of `H1_GET_NAMED`: its read step judges the same fragments
/// against another word than the lease names.
const H1_GET_NAMED_OTHER: [Step; 5] = [
    step("fill", always, fill_b),
    step("publish", fill_written, publish_fill),
    step("get", active_put, fresh_get),
    step("read", fresh_decided, read_named_other),
    JUDGE,
];

/// H2 for GET: a held read's GET cancelled, its request kept until the
/// read's late terminal, then a successor on the same wire slot at a higher
/// generation reading the resident version exactly.
///
/// Property of the successor's wire identity: the `client_namespace` module
/// documentation, "a slot reused by any operation carries a higher
/// generation", whose tests the obligation record
/// `wire-identity-bounds-every-effect` of `verification/obligations.json`
/// lists. The successor's step judges it through the rule text "a successor
/// took its predecessor's wire identity" of `narrate/rules.rs`.
const H2_GET: [Step; 10] = [
    step("arm", always, arm),
    step("old-get", active_get, old_get),
    step("old-read-held", read_held, mark_read_held),
    step("cancel", always, cancel_old),
    step("cancel-kept", cancel_received, cancel_kept),
    step("release-old-read", always, release_reads),
    step("drained", drained, mark_drained),
    step("successor-get", active_get, successor_get),
    step("successor-read", successor_decided, successor_get_exact),
    JUDGE,
];

const H2_GET_STALE: [Step; 10] = replaced(
    H2_GET,
    "successor-get",
    step("successor-get-stale", active_get, successor_get_stale),
);

const H2_GET_UNCANCELLED: [Step; 10] = replaced(
    H2_GET,
    "cancel",
    step("cancel-unsent", always, cancel_unsent),
);

const H2_GET_SUCCESSOR_AS_CANCELLED: [Step; 10] = replaced(
    H2_GET,
    "successor-get",
    step(
        "successor-get-cancelled",
        active_get,
        successor_get_cancelled,
    ),
);

const H2_GET_EARLY: [Step; 10] = replaced(
    H2_GET,
    "cancel-kept",
    step("cancel-released", cancel_received, cancel_released),
);

/// H2 for the owner's request census (`Owner::census`: `active`,
/// `draining` and `live()`): the report agrees with the history's own
/// count of the requests the owner holds. Property: the `net::requests`
/// module documentation, "Each live request is active or draining, and
/// counts against its peer's share and the table's total" and "Draining
/// requests keep their slot and their share until released"; the
/// obligation record `ended-get-drains-until-three-ends` of
/// `verification/obligations.json` states how long an ended GET drains: "a
/// draining request waits for its error, its read and its device returns".
/// The history issues one GET, through the second client, and nothing
/// else, so the owner holds at most that one request. Each point's
/// premises are the history's own evidence: it issued the GET and holds
/// the device tokens of its read, so the read has not returned; it
/// cancelled the GET or did not; the reader's link handed the owner the
/// reader's CANCEL within the cancel's bound, which the link's tap and
/// delivery log show, so the owner ended the cancelled request; it
/// released the read. From these it states what the owner holds at three
/// points, and each step judges both of the owner's reports, the per-peer
/// census and the table's, against that: one request active while the
/// read is held; none active and one draining, one live, once the owner
/// ended the cancelled request while the device still holds its read;
/// none once the read returned. `h2-get` judges `live() >= kept` at the
/// cancel and so passes an over-count; a report that differs here, the
/// reader's GET charged twice, the cancelled request left active or
/// released under its held read, is "a production report disagreed with
/// the independent count". A point the history cannot establish from its
/// own evidence ends the run unsuccessful under that point's name. At the
/// last point the history has no evidence of its own that the owner let
/// the request go, and knows which counts the owner may hold: while the
/// device still holds the read the history released, the request
/// draining; once the device returned it, the request draining or none.
/// Reports that differ from each other or that agree on another count are
/// the rule; the count they show is then read for the premise, so a
/// request still draining when the bound since the release passes ends
/// the run unsuccessful.
const H2_GET_CENSUS: [Step; 10] = [
    step("arm", always, census_arm_reads),
    step("old-get", active_get, old_get),
    step("old-read-held", read_held, census_held_active),
    step("cancel", always, census_cancel),
    step("draining", census_cancel_taken_or_late, census_draining),
    step("release-old-read", always, census_release),
    step("drained", census_gone_or_late, census_none_left),
    step("successor-get", active_get, successor_get),
    step("successor-read", successor_decided, successor_get_exact),
    JUDGE,
];

/// A control: the draining point judges a census that counts the draining
/// request active, so the comparison fails through its rule while the
/// live counts agree.
const H2_GET_CENSUS_COUNTED_ACTIVE: [Step; 10] = replaced(
    H2_GET_CENSUS,
    "draining",
    step(
        "draining-counted-active",
        census_cancel_taken_or_late,
        census_draining_counted_active,
    ),
);

/// A control: the draining point judges a per-peer census that leaves the
/// cancelled request active, so the comparison fails through its rule on
/// the per-peer report alone.
const H2_GET_CENSUS_LEFT_ACTIVE: [Step; 10] = replaced(
    H2_GET_CENSUS,
    "draining",
    step(
        "draining-left-active",
        census_cancel_taken_or_late,
        census_draining_left_active,
    ),
);

/// A control: the drained point judges a per-peer census that keeps the
/// released request beside a table that holds none, so the two reports
/// fail through the rule on their disagreement.
const H2_GET_CENSUS_PEER_KEPT: [Step; 10] = replaced(
    H2_GET_CENSUS,
    "drained",
    step(
        "drained-peer-kept",
        census_gone_or_late,
        census_gone_peer_kept,
    ),
);

/// A control: the drained point judges two reports that agree on the
/// released request being active again, a count the history has ruled
/// out, so they fail through the rule.
const H2_GET_CENSUS_ACTIVE_AGAIN: [Step; 10] = replaced(
    H2_GET_CENSUS,
    "drained",
    step(
        "drained-active-again",
        census_gone_or_late,
        census_gone_active_again,
    ),
);

/// A control: the release step judges two reports of no request while the
/// device still holds the read it releases, so they fail through the rule.
const H2_GET_CENSUS_GONE_BEFORE_RETURN: [Step; 10] = replaced(
    H2_GET_CENSUS,
    "release-old-read",
    step("release-judged-gone", always, census_release_judged_gone),
);

/// A falsifier: the reader sends no CANCEL, so the draining point's first
/// premise never forms. Its draining step first requires that the owner
/// took a GET the reader resent once the cancel began, so the run ends
/// under the draining premise only where the reader's traffic arrived.
const H2_GET_CENSUS_CANCEL_UNSENT: [Step; 10] = replaced(
    replaced(
        H2_GET_CENSUS,
        "cancel",
        step("cancel-unsent", always, census_cancel_unsent),
    ),
    "draining",
    step(
        "draining-unsent",
        census_cancel_taken_or_late,
        census_draining_unsent,
    ),
);

/// A control: the held point judges a per-peer census that charges the
/// reader's GET twice, so the comparison fails through its rule on the
/// per-peer report alone.
const H2_GET_CENSUS_CHARGED_TWICE: [Step; 10] = replaced(
    H2_GET_CENSUS,
    "old-read-held",
    step(
        "old-read-held-charged-twice",
        read_held,
        census_held_charged_twice,
    ),
);

/// The same GET with no cancel: one request active when the read is first
/// held, and again once the cancel's bound has passed with no cancel sent,
/// where the cancelled GET is judged draining at the latest; the read is
/// released and the GET completes with the resident object. That it
/// completed is the last point's premise: the owner ended the request when
/// its COMPLETE was sent, so it holds the request draining or holds none,
/// as after a cancel.
const H2_GET_CENSUS_UNCANCELLED: [Step; 9] = [
    step("arm", always, census_arm_reads),
    step("old-get", active_get, old_get),
    step("old-read-held", read_held, census_held_active),
    step("no-cancel", always, census_left_uncancelled),
    step("still-active", census_bound_passed, census_still_active),
    step("release-old-read", always, census_release),
    step("old-read", old_decided, old_exact),
    step("completed", census_gone_or_late, census_none_left_completed),
    JUDGE,
];

/// A control: the completed GET's last point judges two reports that
/// agree on the request being active still, so they fail through the rule.
const H2_GET_CENSUS_COMPLETED_LEFT_ACTIVE: [Step; 9] = replaced(
    H2_GET_CENSUS_UNCANCELLED,
    "completed",
    step(
        "completed-left-active",
        census_gone_or_late,
        census_completed_left_active,
    ),
);

/// The steps of H2 for GET with the second GET issued before the cancel,
/// while its predecessor still holds its wire slot. That the second GET
/// takes another wire slot is a premise, which ends the run unsuccessful
/// when it does not form. The cancel waits until the owner admitted the
/// second GET, and the transmit references are released before the drain,
/// as H1 releases them, because the second GET's DATA is sent while the
/// history withholds them.
///
/// Property: a cancelled GET keeps its request until the device ends the
/// read it holds, here with a second request of the client live, and the
/// second GET reads the resident version exactly through the cancel and
/// the drain. The history judges the first through the rule text "a cancel
/// released custody before the read's terminal" and the second through "a
/// successor's result came from its predecessor", whose second GET stands
/// beside its predecessor here. Both texts are in `narrate/rules.rs`,
/// `h2-get` judges both, and the obligation record
/// `composed-custody-histories-hold-their-witnesses-and-replay` of
/// `verification/obligations.json` lists their controls.
const H2_GET_BESIDE: [Step; 11] = [
    step("arm", always, arm),
    step("old-get", active_get, old_get),
    step("old-read-held", read_held, mark_read_held),
    step("second-get", active_get, second_beside_predecessor),
    step("cancel", both_admitted, cancel_old),
    step("cancel-kept", cancel_received, cancel_kept),
    step("release-old-read", always, release_reads),
    step("second-read", successor_decided, successor_get_exact),
    step("release-nic", always, release_nic),
    step("drained", drained, mark_drained),
    JUDGE,
];

/// H2 for PUT: an upload abandoned with its DATA accepted while the GET's
/// read is held; the upload's successor uploads again under a wire identity
/// the abandoned upload never had and publishes. The successor's wire
/// identity is judged under the property the documentation of `H2_GET`
/// cites.
const H2_PUT: [Step; 20] = [
    step("arm", always, arm_writes),
    step("old-get", active_get, old_get),
    step("old-read-held", read_held, mark_read_held),
    step("put-begin", active_put, put_begin),
    step("put-prepare", always, put_prepare),
    step("put-supply", always, put_supply),
    step("write-held", write_held, mark_write_held),
    step("cancel-put", always, cancel_put),
    step("cancel-kept", cancel_received, cancel_kept),
    step("release-old-read", always, release_everything),
    step("cancelled-outcome", put_decided, cancelled_outcome),
    step("cancelled-drained", upload_drained, mark_drained),
    step("successor-put", active_put, successor_put),
    step("successor-prepare", always, put_prepare),
    step("successor-supply", always, successor_supply),
    step("successor-result", put_decided, put_published),
    step("returned", released_or_late, released_in_domain),
    step("qualified-get", active_put, fresh_get),
    step("qualified-read", fresh_decided, successor_exact),
    JUDGE,
];

const H2_PUT_NO_EFFECT: [Step; 20] = replaced(
    H2_PUT,
    "cancelled-outcome",
    step("cancelled-no-effect", put_decided, cancelled_no_effect),
);

const H2_PUT_STALE: [Step; 20] = replaced(
    H2_PUT,
    "successor-put",
    step("successor-put-stale", active_put, successor_put_stale),
);

/// H2 for PUT, a supply after the cancel: a three-fragment upload is
/// cancelled between its first two fragments' supplies, while its outcome
/// is still awaited. The cancelled upload refuses the second fragment and
/// takes no source slot for it, is then decided and retires. A fragment the
/// cancelled upload accepts, or one more slot holding a fragment after the
/// supply, fails the oracle's rule "a source slot was taken after the
/// attempt's result or cancel" (`oracle::attempts`). The worlds record no
/// source-slot rows, so the history judges through the rule's text from
/// what the client answers to a supply.
const H2_PUT_SUPPLY: [Step; 6] = [
    step("put-begin", active_put, long_put_begin),
    step("put-prepare", always, incidents::long_prepare),
    step("cancel-supply", always, cancel_and_supply),
    step("cancelled-outcome", put_decided, cancelled_decided),
    step("cancelled-retired", always, retire_cancelled),
    JUDGE,
];

/// The control of the supply after the cancel: the same steps, with the
/// cancelled upload's answer to the second fragment judged as an
/// acceptance.
const H2_PUT_SUPPLY_ACCEPTED: [Step; 6] = replaced(
    H2_PUT_SUPPLY,
    "cancel-supply",
    step("cancel-supply-accepted", always, cancel_and_supply_accepted),
);

/// The same supplies with no cancel: the upload takes the second fragment
/// into a slot, takes the third, and publishes.
const H2_PUT_SUPPLY_UNCANCELLED: [Step; 6] = [
    step("put-begin", active_put, long_put_begin),
    step("put-prepare", always, incidents::long_prepare),
    step("supply", always, supply_uncancelled),
    step("supply-last", always, supply_last),
    step("published", put_decided, put_published),
    JUDGE,
];

/// H3 for GET: a three-fragment GET with its first DATA accepted and its
/// references held, its later reads held, then a close before any suffix
/// retry; the close keeps every reference and sends nothing more, and each
/// reference returns only once its hold ends.
const H3_GET: [Step; 9] = [
    step("arm", always, arm_nic),
    step("fill-long", always, fill_long),
    step("publish-long", fill_written, publish_fill),
    step("long-get", active_put, long_get),
    step("close", data_withheld, close_owner),
    step("close-retained", owner_polled, close_retained),
    step("release", always, release_everything),
    step("returned", released_or_late, released_in_domain),
    JUDGE,
];

/// The premise the close of `H3_GET_READ` marks, and the name an
/// unsuccessful run carries when it fails to form.
const UNSENT: &str = "no transmit reference at the close";

/// Closes the owner while no link holds a transmit reference, so a held
/// read's drain proof alone keeps a request. A reference on a link is a
/// premise that failed to form.
fn close_unsent(world: &mut Mixed<'_, '_, '_>, now: u64) -> u64 {
    if nic_held(world) != 0 {
        world.first.record(Failure::Unsuccessful(UNSENT));
        return 0;
    }
    mark(world, UNSENT);
    close_owner(world, now)
}

/// H3 for a GET with its read alone held. An ended request leaves the
/// owner's table only when it holds no chunk, the NIC holds no reference to
/// its DATA, and the volume proves its read drained. `H3_GET` closes the
/// owner with a read and a transmit reference held together, so either of
/// the last two guards alone keeps its request. This script holds the GET's
/// first read, so the owner has no byte of the object to send, and the
/// drain proof is the only guard: after the close and one poll the held
/// read is still pending on the device and the owner keeps its requests.
const H3_GET_READ: [Step; 8] = [
    step("arm", always, arm),
    step("old-get", active_get, old_get),
    step("old-read-held", read_held, mark_read_held),
    step("close", always, close_unsent),
    step("close-retained", owner_polled, close_retained),
    step("release", always, release_everything),
    step("returned", released_or_late, released_in_domain),
    JUDGE,
];

/// The sibling: every hold ends before the close, which waits until the
/// device drained and each link's transmit references returned. The GET's
/// request has left by then, so the two scripts differ at the close only in
/// the read the device holds, and the closed owner has no request to keep.
const H3_GET_READ_DRAINED: [Step; 8] = [
    step("arm", always, arm),
    step("old-get", active_get, old_get),
    step("old-read-held", read_held, mark_read_held),
    step("release", always, release_everything),
    step("close", released_or_late, close_unsent),
    step("close-retained", owner_polled, close_retained),
    step("returned", released_or_late, released_in_domain),
    JUDGE,
];

const H3_GET_RELEASING: [Step; 9] = replaced(
    H3_GET,
    "close",
    step("close-releasing", data_withheld, close_releasing),
);

const H3_GET_SENT_AFTER_CLOSE: [Step; 9] = replaced(
    H3_GET,
    "close-retained",
    step(
        "close-retained-sent-after",
        owner_polled,
        close_retained_sent_after,
    ),
);

const H3_GET_DROPPING: [Step; 9] = replaced(
    H3_GET,
    "close",
    step("close-dropping", data_withheld, close_dropping_reads),
);

const H3_GET_UNRECLAIMED: [Step; 9] = replaced(
    replaced(
        H3_GET,
        "release",
        step("release-device", always, release_device),
    ),
    "returned",
    step("returned-unreclaimed", device_drained, released_unreclaimed),
);

/// H4 for GET: one peer's share of four filled by two draining records and
/// two GETs, every read held, and a further GET issued past it, while the
/// other peer's GET completes exactly within the bound; healed, the
/// saturating GETs complete exactly.
const H4_GET: [Step; 10] = [
    step("arm", always, arm_duplicates),
    step("saturate", active_get, saturate),
    step("reads-held", reads_held, |world, _| {
        mark(world, "saturating reads held")
    }),
    step("over-share", always, over_share),
    step("peer-get", active_put, peer_get),
    step("peer-read", peer_decided_or_late, peer_exact),
    step("release", always, release_everything),
    step("healed", saturated_drained, saturated_exact),
    step("nic", released_or_late, released_in_domain),
    JUDGE,
];

/// Every frame between the saturating peer and the owner is duplicated,
/// so each request, receipt and ACK arrives twice.
fn arm_duplicates(world: &mut Mixed<'_, '_, '_>, now: u64) -> u64 {
    let duplicated = super::super::link::Faults {
        duplicate: 100,
        ..Default::default()
    };
    let mut net = world.scene.nets[1].borrow_mut();
    net.set_faults(0, duplicated);
    net.set_faults(1, duplicated);
    drop(net);
    arm(world, now)
}

const H4_GET_DUPLICATED: [Step; 10] = replaced(
    H4_GET,
    "peer-read",
    step(
        "peer-read-duplicated",
        peer_decided_or_late,
        peer_exact_duplicated,
    ),
);

const H4_GET_WRONG_PEER: [Step; 10] = replaced(
    H4_GET,
    "peer-read",
    step(
        "peer-read-wrong-peer",
        peer_decided_or_late,
        peer_exact_wrong_peer,
    ),
);

const H4_GET_STARVED: [Step; 10] = replaced(
    H4_GET,
    "peer-get",
    step("peer-get-starved", active_put, peer_get_starved),
);

/// H5 for GET: a long GET's first DATA sent with its references withheld
/// and a later read held before an unproven stop; the stop retains the
/// read, the DATA references and the request.
const H5_GET: [Step; 8] = [
    step("arm", always, arm_nic),
    step("fill-long", always, fill_long),
    step("publish-long", fill_written, publish_fill),
    step("long-get", active_put, long_get),
    step("old-read-held", data_withheld, mark_read_held),
    step("stop", always, unproven_stop),
    step("stop-retained", owner_polled, stop_retained),
    JUDGE,
];

/// H5 with a proven stop: the reset ends exactly the device custody of the
/// held read and keeps the links' DATA references.
const H5_GET_RESET: [Step; 8] = replaced(
    replaced(H5_GET, "stop", step("stop", always, reset_stop)),
    "stop-retained",
    step("stop-ended", owner_polled, reset_ended),
);

const H5_GET_RESET_RELEASING: [Step; 8] = replaced(
    H5_GET_RESET,
    "stop-ended",
    step("stop-ended-released", owner_polled, reset_ended_released),
);

/// A control: the stop judged as proven is an unproven one, so the device
/// keeps the one held read.
const H5_GET_RESET_UNPROVEN: [Step; 8] = replaced(
    H5_GET_RESET,
    "stop",
    step("stop-unproven", always, unproven_stop),
);

const H5_GET_NO_READ: [Step; 8] = replaced(
    replaced(
        H5_GET,
        "long-get",
        step("long-get-removed", always, removed_step),
    ),
    "old-read-held",
    step("old-read-held-removed", always, removed_step),
);

/// H5 with a failed stop: the stop retains the read's custody as an
/// unproven one does.
const H5_GET_FAILED_STOP: [Step; 8] =
    replaced(H5_GET, "stop", step("failed-stop", always, failed_stop));

const H5_GET_RELEASING: [Step; 8] = replaced(
    H5_GET,
    "stop",
    step("stop-releasing", always, stop_releasing),
);

const H5_GET_FAILED: [Step; 8] = replaced(
    H5_GET_FAILED_STOP,
    "stop-retained",
    step("failed-as-quiesced", owner_polled, stop_released),
);

/// H3 for PUT: an upload's DATA accepted with its device references held
/// when the owner closes; the close keeps them, the upload stays unknown,
/// and each reference returns only once its hold ends.
const H3_PUT: [Step; 12] = [
    step("arm", always, arm_nic_writes),
    step("put-begin", active_put, put_begin),
    step("put-prepare", always, put_prepare),
    step("put-supply", always, put_supply),
    step("source-held", sources_withheld, mark_source_held),
    step("write-held", write_held, mark_write_held),
    step("receipt-acked", receipt_acked, mark_receipt),
    step("close", always, close_owner),
    step("close-retained", owner_polled, upload_retained),
    step("release", always, release_everything),
    step("returned", released_or_late, released_in_domain),
    JUDGE,
];

const H3_PUT_RELEASING: [Step; 12] = replaced(
    H3_PUT,
    "close",
    step("close-releasing", always, close_releasing),
);

const H3_PUT_ACKED: [Step; 12] = replaced(
    H3_PUT,
    "close-retained",
    step("close-acked", owner_polled, upload_acked),
);

/// H4 mixed: a stalled upload keeps its request live while
/// the other peer's GET completes exactly within the bound; healed, the
/// upload publishes and a GET reads it exactly.
const H4_PUT: [Step; 10] = [
    step("put-begin", active_put, put_begin),
    step("put-prepare", always, put_prepare),
    step("stalled", always, stalled),
    step("peer-get", active_get, peer_old_get),
    step("peer-read", old_decided_or_late, peer_beside_stall),
    step("put-supply", always, put_supply),
    step("put-result", put_decided, put_published),
    step("qualified-get", active_put, fresh_get),
    step("qualified-read", fresh_decided, fresh_exact_b),
    JUDGE,
];

/// The control judges the stall while the upload's BEGIN awaits delivery
/// to the owner.
const H4_PUT_JUDGED_AT_BEGIN: [Step; 10] = replaced(
    H4_PUT,
    "put-begin",
    step("put-begin-judged", active_put, put_begin_judged),
);

const H4_PUT_TIMED_OUT: [Step; 10] = replaced(
    H4_PUT,
    "peer-read",
    step(
        "peer-read-timed-out",
        old_decided_or_late,
        peer_beside_stall_timed_out,
    ),
);

const H4_PUT_STARVED: [Step; 10] = replaced(
    H4_PUT,
    "peer-get",
    step("peer-get-starved", active_get, peer_old_get_starved),
);

/// H5 for PUT: an upload's DATA held by the device and a GET's read held
/// before an unproven stop; the stop retains both.
const H5_PUT: [Step; 12] = [
    step("arm", always, arm_writes),
    step("put-begin", active_put, put_begin),
    step("put-prepare", always, put_prepare),
    step("put-supply", always, put_supply),
    step("source-held", sources_withheld, mark_source_held),
    step("write-held", write_held, mark_write_held),
    step("receipt-acked", receipt_acked, mark_receipt),
    step("old-get", active_get, old_get),
    step("old-read-held", read_held_or_done, mark_read_held),
    step("stop", always, unproven_stop),
    step("stop-retained", owner_polled, stop_retained),
    JUDGE,
];

const H5_PUT_NO_READ: [Step; 12] = replaced(
    H5_PUT,
    "old-get",
    step("old-get-removed", always, removed_step),
);

const H5_PUT_ACKED: [Step; 12] =
    replaced(H5_PUT, "stop", step("stop-acked", always, stop_releasing));

const H5_PUT_FAILED_STOP: [Step; 12] =
    replaced(H5_PUT, "stop", step("failed-stop", always, failed_stop));

const H5_PUT_FAILED: [Step; 12] = replaced(
    H5_PUT_FAILED_STOP,
    "stop-retained",
    step("failed-as-quiesced", owner_polled, stop_released),
);

/// H5 for PUT with a proven stop: the reset ends the device custody of the
/// held read and write while the links keep the upload's DATA references.
const H5_PUT_RESET: [Step; 12] = replaced(
    replaced(H5_PUT, "stop", step("stop", always, reset_stop)),
    "stop-retained",
    step("stop-ended", owner_polled, reset_ended),
);

const HANDED_OUT: &str = "a prefix was handed out with later reads held";
const ENDED_AFTER_HANDOUT: &str = "the GET ended with no further fragment";
const INCOMPLETE_OVER_PREFIX: &str = "the ended GET is Incomplete over its prefix";
const HANDOUT_DRAINED: &str = "the owner's requests drained after the release";

/// Marks `witness` when `formed`, and otherwise ends the run unsuccessful
/// under it.
fn premised(world: &mut Mixed<'_, '_, '_>, formed: bool, witness: &'static str) -> u64 {
    if !formed {
        world.first.record(Failure::Unsuccessful(witness));
        return 0;
    }
    mark(world, witness)
}

/// The history's long GET.
fn handout_id(world: &Mixed<'_, '_, '_>) -> RequestId {
    *world.history.ids.last().expect("the long GET")
}

/// The hold caught a later read, which the owner submits once the first
/// read's bytes reached it, or the GET was decided, after which no fragment
/// arrives.
fn prefix_due(world: &Mixed<'_, '_, '_>, now: u64) -> bool {
    !world.history.held.is_empty() || fresh_decided(world, now)
}

/// Takes every fragment the client holds for the GET, in order. The step
/// waits while the undecided GET has delivered none. The premise forms when
/// the taken bytes are a nonempty, strict prefix by length of the published
/// object and the GET is still undecided with a later read held.
fn take_prefix(world: &mut Mixed<'_, '_, '_>, _: u64) -> u64 {
    let id = handout_id(world);
    collect(&mut world.scene.clients[0], id, &mut world.history.taken);
    let undecided = world.scene.clients[0].outcome(id).is_none();
    let taken = world.history.taken.len();
    if taken == 0 && undecided {
        return STAY;
    }
    let formed = taken > 0 && taken < LONG_B_LEN && undecided && !world.history.held.is_empty();
    premised(world, formed, HANDED_OUT)
}

/// The client cancels the GET; a GET its own deadline decided first ended
/// the same way, with no fragment after the prefix.
fn cancel_after_handout(world: &mut Mixed<'_, '_, '_>, now: u64) -> u64 {
    let id = handout_id(world);
    world.scene.clients[0].cancel(id);
    world.history.since = now;
    let decided = world.scene.clients[0].outcome(id).is_some();
    premised(world, decided, ENDED_AFTER_HANDOUT)
}

/// The GET's outcome and every byte it handed out over the history; the
/// request then retires. `None` while the GET is undecided.
fn handout_ended(world: &mut Mixed<'_, '_, '_>) -> Option<(Outcome, Vec<u8>)> {
    let id = handout_id(world);
    collect(&mut world.scene.clients[0], id, &mut world.history.taken);
    let outcome = world.collect_get(0, id)?;
    let _ = world.scene.clients[0].retire(id);
    Some((outcome, std::mem::take(&mut world.history.taken)))
}

/// Records what the world's read check found: a violation through `fail`,
/// which counts it only with the premise witnessed.
fn misread_failed(world: &mut Mixed<'_, '_, '_>, failure: Failure) -> u64 {
    match failure {
        Failure::Violation(obligation, rule) => fail(world, obligation, rule),
        other => {
            world.first.record(other);
            0
        }
    }
}

/// Judges `outcome` and `bytes` as the world judges a decided GET of key 1
/// and records a failure that read check finds. Whether it found one.
fn handout_misread(world: &mut Mixed<'_, '_, '_>, outcome: Outcome, bytes: &[u8]) -> bool {
    let failure = super::misread(&world.registry.borrow(), &key(1), true, outcome, bytes);
    failure.is_some_and(|failure| {
        misread_failed(world, failure);
        true
    })
}

/// Judges `outcome` and `bytes` by the world's read check against the
/// published replacement alone, and records a failure that check finds.
/// Whether it found one. The world's registry holds every content of key 1,
/// the resident object the replacement removed among them, so
/// [`handout_misread`] accepts a failed read over bytes that start that
/// object. The history's GET was issued after the replacement's
/// publication, so the verified prefix of a read it failed is a prefix of
/// the replacement.
fn handout_stale(world: &mut Mixed<'_, '_, '_>, outcome: Outcome, bytes: &[u8]) -> bool {
    let mut published = Registry::new(1);
    published.register(key(1), LABEL_B, 0, long_b());
    let failure = super::misread(&published, &key(1), true, outcome, bytes);
    failure.is_some_and(|failure| {
        misread_failed(world, failure);
        true
    })
}

/// The ended GET's outcome and bytes are read and judged.
fn ended_incomplete(world: &mut Mixed<'_, '_, '_>, _: u64) -> u64 {
    let Some((outcome, bytes)) = handout_ended(world) else {
        return STAY;
    };
    judge_incomplete(world, outcome, &bytes)
}

/// A control: the judgment is handed the bytes the ended GET handed out
/// under a miss, which the world's read check fails.
fn ended_missing(world: &mut Mixed<'_, '_, '_>, _: u64) -> u64 {
    let Some((_, bytes)) = handout_ended(world) else {
        return STAY;
    };
    judge_incomplete(world, Outcome::Missing, &bytes)
}

/// A control: the judgment is handed the ended GET as `Incomplete` over the
/// first half of the resident object the replacement removed, an ending the
/// world's read check accepts against its registry of every content of the
/// key.
fn ended_stale(world: &mut Mixed<'_, '_, '_>, _: u64) -> u64 {
    if handout_ended(world).is_none() {
        return STAY;
    }
    let stale = version_a();
    judge_incomplete(
        world,
        Outcome::Incomplete(Status::Cancelled),
        &stale[..stale.len() / 2],
    )
}

/// The ended GET handed out bytes, so it is `Incomplete` and its bytes are
/// a prefix of the published object; a miss, a pressure refusal or a
/// failure with those bytes is the read check's violation, and so is an
/// `Incomplete` ending over bytes that differ from the published object's
/// prefix. An ending other than `Incomplete`, and an `Incomplete` ending
/// over zero bytes, is a hold that did not form.
fn judge_incomplete(world: &mut Mixed<'_, '_, '_>, outcome: Outcome, bytes: &[u8]) -> u64 {
    if handout_misread(world, outcome, bytes) {
        return 0;
    }
    let Outcome::Incomplete(_) = outcome else {
        return premised(world, false, INCOMPLETE_OVER_PREFIX);
    };
    if handout_stale(world, outcome, bytes) {
        return 0;
    }
    premised(world, !bytes.is_empty(), INCOMPLETE_OVER_PREFIX)
}

/// The released GET's outcome and bytes are read and judged.
fn handout_exact(world: &mut Mixed<'_, '_, '_>, _: u64) -> u64 {
    let Some((outcome, bytes)) = handout_ended(world) else {
        return STAY;
    };
    judge_exact(world, outcome, &bytes)
}

/// A control: the judgment is handed the released GET as one that ended
/// `Incomplete` over the first half of the bytes it handed out, an ending
/// the world's read check accepts.
fn handout_short(world: &mut Mixed<'_, '_, '_>, _: u64) -> u64 {
    let Some((_, bytes)) = handout_ended(world) else {
        return STAY;
    };
    judge_exact(
        world,
        Outcome::Incomplete(Status::Cancelled),
        &bytes[..bytes.len() / 2],
    )
}

/// With its reads released the GET completes, and the prefix with the
/// bytes taken after it is the published object.
fn judge_exact(world: &mut Mixed<'_, '_, '_>, outcome: Outcome, bytes: &[u8]) -> u64 {
    if handout_misread(world, outcome, bytes) {
        return 0;
    }
    if outcome != Outcome::Complete || bytes != long_b() {
        return fail(
            world,
            Obligation::History,
            rule!("a qualified GET missed the visible version's exact bytes"),
        );
    }
    mark(world, "qualified exact read")
}

/// Ends a handout history. Its step waits until the owner holds no live
/// request; the drain is marked from the owner's census, and then every
/// declared witness must be marked.
fn judge_drained(world: &mut Mixed<'_, '_, '_>, now: u64) -> u64 {
    let drained = drained(world, now);
    if premised(world, drained, HANDOUT_DRAINED) == 0 {
        return 0;
    }
    judge(world, now)
}

/// H2 for a GET that handed bytes out: a three-fragment GET whose first
/// read runs while every later one is held, so only a prefix reaches the
/// client, which hands it to the application. The client then cancels the
/// GET, which must end `Incomplete` over a prefix of the published object,
/// never as a miss, a pressure refusal or a failure with bytes. The held
/// reads are then released, and the last step waits until the owner holds
/// no live request, so the history ends with the owner's request drained.
const H2_GET_HANDOUT: [Step; 8] = [
    step("fill-long", always, fill_long),
    step("publish-long", fill_written, publish_fill),
    step("long-get", active_put, long_get),
    step("take-prefix", prefix_due, take_prefix),
    step("end", always, cancel_after_handout),
    step("outcome", fresh_decided, ended_incomplete),
    step("release", always, release_reads),
    step("judge", drained, judge_drained),
];

/// The sibling: the held reads are released in place of the cancel, the GET
/// completes, and the bytes taken before and after the release are the
/// published object exactly.
const H2_GET_HANDOUT_RELEASED: [Step; 8] = replaced(
    replaced(
        H2_GET_HANDOUT,
        "end",
        step("release-in-place", always, release_reads),
    ),
    "outcome",
    step("outcome", fresh_decided, handout_exact),
);

const H2_GET_HANDOUT_MISSING: [Step; 8] = replaced(
    H2_GET_HANDOUT,
    "outcome",
    step("outcome-missing", fresh_decided, ended_missing),
);

const H2_GET_HANDOUT_STALE: [Step; 8] = replaced(
    H2_GET_HANDOUT,
    "outcome",
    step("outcome-stale", fresh_decided, ended_stale),
);

const H2_GET_HANDOUT_SHORT: [Step; 8] = replaced(
    H2_GET_HANDOUT_RELEASED,
    "outcome",
    step("outcome-short", fresh_decided, handout_short),
);

const H2_HANDOUT_PREMISE: &[&str] = &[HANDED_OUT, ENDED_AFTER_HANDOUT];
const H2_HANDOUT_RELEASED_PREMISE: &[&str] = &[HANDED_OUT];

const H2_HANDOUT_WITNESSES: &[&str] = &[
    "replacement published",
    HANDED_OUT,
    ENDED_AFTER_HANDOUT,
    INCOMPLETE_OVER_PREFIX,
    "old read released",
    HANDOUT_DRAINED,
];

const H2_HANDOUT_RELEASED_WITNESSES: &[&str] = &[
    "replacement published",
    HANDED_OUT,
    "old read released",
    "qualified exact read",
    HANDOUT_DRAINED,
];

/// What a history's run must end in.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Expect {
    Pass,
    /// The named check fails it with this rule.
    Violation(Obligation, &'static str),
    /// This declared witness or premise never fired. The text is printable
    /// ASCII of fewer than 41 bytes: a summary prints at most 41 bytes of
    /// an unsuccessful rule, and a sweep credits the ending only when the
    /// printed text is shorter than that, which shows it was not cut, and
    /// equals the declaration.
    Unsuccessful(&'static str),
}

impl Expect {
    /// The first failure a run ending as declared records.
    fn failure(self) -> Option<Failure> {
        match self {
            Self::Pass => None,
            Self::Violation(obligation, rule) => {
                Some(Failure::Violation(obligation, cataloged(rule)))
            }
            Self::Unsuccessful(witness) => Some(Failure::Unsuccessful(witness)),
        }
    }
}

/// One composed history: its name, family, script, the witnesses its
/// marks must hold, the obligations it judges and what its run must end in.
pub(crate) struct History {
    pub(crate) name: &'static str,
    pub(super) script: &'static [Step],
    pub(super) witnesses: &'static [&'static str],
    pub(super) obligations: &'static [Obligation],
    pub(crate) expect: Expect,
    /// The marks a run must hold before `fail` records the history's
    /// declared violation, a control's kill or a pin's failure; a run that
    /// lacks one records the history Unsuccessful under it.
    pub(super) premise: &'static [&'static str],
    /// Uploads the script starts: the plan's `puts` budget, which admission
    /// holds against the manifest's `upload_attempts`.
    pub(super) uploads: u32,
    /// Source bytes the clients hold at once, which admission holds against
    /// the manifest's `source_bytes`.
    pub(super) source_bytes: u32,
    /// The plan's GET budget per client.
    pub(super) gets: [u32; 2],
    /// Owner relaunches the script runs. Admission compares them with the
    /// manifest's `restarts`, and compares the one dead bundle a
    /// relaunching script holds with its `bundles`.
    pub(super) relaunches: u32,
    /// A peer owner runs beside the scripted one, whose actors admission
    /// holds against the manifest's `actors`.
    pub(super) peer_owner: bool,
    /// The storage the scripted owner serves from.
    pub(super) geometry: super::Geometry,
    /// Write commands the owner's PUT core may submit in one turn, the
    /// owner's own value when `None`.
    pub(super) put_commands: Option<usize>,
    /// Source slots client 1 holds.
    pub(super) second_sources: u32,
}

const H1_WITNESSES: &[&str] = &[
    "old read held",
    "invalidation acknowledged",
    "fresh GET missed",
    "replacement published",
    "old right returned its version",
    "DATA references held past the old GET",
    "qualified exact read",
];
const H1_PUT_WITNESSES: &[&str] = &[
    "old read held",
    "invalidation acknowledged",
    "upload DATA supplied",
    "upload published",
    "old right returned its version",
    "DATA references held past the old GET",
    "qualified exact read",
];
const H1_BEFORE_READY_WITNESSES: &[&str] = &[
    "upload begun",
    BEFORE_READY_UNGRANTED,
    BEFORE_READY_REFUSED,
    BEFORE_READY_GRANTED,
    "upload published",
];
const H1_AFTER_READY_WITNESSES: &[&str] = &[
    "upload begun",
    BEFORE_READY_UNGRANTED,
    BEFORE_READY_GRANTED,
    "upload published",
];
/// The mark both judging steps hold before they judge.
const H1_BEFORE_READY_PREMISE: &[&str] = &[BEFORE_READY_UNGRANTED];
const H1_BELOW_BASE_WITNESSES: &[&str] = &[
    "upload prepared",
    BELOW_BASE_FIRST,
    BELOW_BASE_PASSED,
    BELOW_BASE_REFUSED,
    "upload DATA supplied",
    "upload published",
    "qualified exact read",
];
const H1_BELOW_BASE_UNREPEATED_WITNESSES: &[&str] = &[
    "upload prepared",
    BELOW_BASE_FIRST,
    BELOW_BASE_PASSED,
    BELOW_BASE_ONCE,
    "upload DATA supplied",
    "upload published",
    "qualified exact read",
];
const H1_TWICE_SUPPLIED_WITNESSES: &[&str] = &[
    "upload begun",
    "upload prepared",
    TWICE_TAKEN,
    TWICE_REFUSED,
    TWICE_ONE_SLOT,
    "upload DATA supplied",
    incidents::ENDED_PUBLISHED,
    "qualified exact read",
];
/// The mark the supply step holds before it judges the second supply.
const H1_TWICE_SUPPLIED_PREMISE: &[&str] = &[TWICE_TAKEN];
/// The marks the supply step holds before it counts the slots of the
/// control that holds the bytes twice.
const H1_HELD_TWICE_PREMISE: &[&str] = &[TWICE_TAKEN, TWICE_SECOND_SLOT];
const H1_ONCE_SUPPLIED_WITNESSES: &[&str] = &[
    "upload begun",
    "upload prepared",
    TWICE_TAKEN,
    TWICE_ONE_SLOT,
    "upload DATA supplied",
    incidents::ENDED_PUBLISHED,
    "qualified exact read",
];
const H1_PAST_MANIFEST_WITNESSES: &[&str] = &[
    "upload begun",
    PAST_MANIFEST_PREPARED,
    PAST_MANIFEST_OPEN,
    PAST_MANIFEST_REFUSED,
    PAST_MANIFEST_FIRST,
    PAST_MANIFEST_SECOND,
    "upload published",
];
/// The marks the offer step holds before it judges the client's answer.
const H1_PAST_MANIFEST_PREMISE: &[&str] = &[PAST_MANIFEST_PREPARED, PAST_MANIFEST_OPEN];
const H1_PAST_MANIFEST_UNOFFERED_WITNESSES: &[&str] = &[
    "upload begun",
    PAST_MANIFEST_PREPARED,
    PAST_MANIFEST_FIRST,
    PAST_MANIFEST_SECOND,
    "upload published",
];
const H1_FILL_SERIAL_WITNESSES: &[&str] = &[
    FILL_SERIAL_WHOLE,
    FILL_SERIAL_BOUND,
    FILL_SERIAL_HELD,
    FILL_SERIAL_NAMED,
    "upload published",
];
/// The marks the serial step holds before it judges the bound commands.
const H1_FILL_SERIAL_PREMISE: &[&str] = &[FILL_SERIAL_WHOLE, FILL_SERIAL_BOUND, FILL_SERIAL_HELD];
const H1_NAMED_WITNESSES: &[&str] = &[
    "replacement published",
    "the GET ended Complete",
    "the GET returned the replacement's exact bytes",
    "every fragment handed out named the published allocation",
];
const H2_WITNESSES: &[&str] = &[
    "old read held",
    "held read cancelled",
    "the owner ended the cancelled request",
    "cancel kept custody",
    "the cancelled request drained after its terminal",
    "successor reused the slot at a higher generation",
    "qualified exact read",
];
const H2_CENSUS_WITNESSES: &[&str] = &[
    CENSUS_ARMED,
    "old read held",
    CENSUS_ONE_ACTIVE,
    "held read cancelled",
    CENSUS_TAKEN,
    CENSUS_DEVICE_HOLDS,
    CENSUS_ONE_DRAINING,
    CENSUS_GONE,
    CENSUS_NONE,
    "qualified exact read",
];
const H2_CENSUS_UNCANCELLED_WITNESSES: &[&str] = &[
    CENSUS_ARMED,
    "old read held",
    CENSUS_ONE_ACTIVE,
    CENSUS_UNCANCELLED,
    CENSUS_DEVICE_HOLDS,
    CENSUS_STILL_ACTIVE,
    CENSUS_COMPLETED,
    CENSUS_GONE,
    CENSUS_NONE,
    "old right returned its version",
];
const H2_BESIDE_WITNESSES: &[&str] = &[
    "old read held",
    OTHER_SLOT,
    "held read cancelled",
    "the owner ended the cancelled request",
    "cancel kept custody",
    "qualified exact read",
    "the cancelled request drained after its terminal",
];
const H2_PUT_WITNESSES: &[&str] = &[
    "old read held",
    "upload DATA supplied",
    "owner write held",
    "upload cancelled with its DATA accepted",
    "the owner ended the cancelled request",
    "cancel kept custody",
    "the cancelled upload's outcome matched its phase",
    "the cancelled request drained after its terminal",
    "the successor upload took a fresh wire identity",
    "upload published",
    "each custody domain released after its proof",
    "qualified exact read",
];
const H2_PUT_SUPPLY_WITNESSES: &[&str] = &[
    "upload begun",
    "upload prepared",
    "fragment 0 held by the undecided upload",
    "upload cancelled, its outcome awaited",
    "the cancelled upload refused fragment 1",
    "the cancelled upload was decided",
    "the cancelled upload retired",
];
const H2_PUT_SUPPLY_PREMISE: &[&str] = &[
    "upload prepared",
    "fragment 0 held by the undecided upload",
    "upload cancelled, its outcome awaited",
];
const H2_PUT_UNCANCELLED_WITNESSES: &[&str] = &[
    "upload begun",
    "upload prepared",
    "fragment 0 held by the undecided upload",
    "upload left uncancelled",
    "the live upload took fragment 1",
    "fragment 2 supplied",
    "upload published",
];
const H2_PUT_UNCANCELLED_PREMISE: &[&str] = &[
    "upload prepared",
    "fragment 0 held by the undecided upload",
    "upload left uncancelled",
];
const H3_WITNESSES: &[&str] = &[
    "replacement published",
    "owner closed with DATA in flight",
    "close retained DATA and stopped sends",
    "each custody domain released after its proof",
];
const H3_READ_WITNESSES: &[&str] = &[
    "old read held",
    UNSENT,
    "owner closed with DATA in flight",
    "close retained DATA and stopped sends",
    "each custody domain released after its proof",
];
const H3_READ_DRAINED_WITNESSES: &[&str] = &[
    "old read held",
    "old read released",
    UNSENT,
    "owner closed with DATA in flight",
    "close retained DATA and stopped sends",
    "each custody domain released after its proof",
];
const H4_WITNESSES: &[&str] = &[
    "share saturated",
    "saturating reads held",
    "eligible peer progressed",
    "charges stayed within the share",
    "qualified exact read",
];
const H3_PUT_WITNESSES: &[&str] = &[
    "upload DATA supplied",
    "upload DATA held by the device",
    "owner write held",
    "upload receipt acknowledged",
    "owner closed with DATA in flight",
    "close retained DATA and stopped sends",
    "the upload stayed unknown at close",
    "each custody domain released after its proof",
];
const H4_PUT_WITNESSES: &[&str] = &[
    "upload stalled before its DATA",
    "eligible peer progressed",
    "upload published",
    "qualified exact read",
];
const H5_PUT_WITNESSES: &[&str] = &[
    "upload DATA supplied",
    "upload DATA held by the device",
    "owner write held",
    "upload receipt acknowledged",
    "old read held",
    "owner stopped with a read held",
    "the stop retained its custody",
];
const H5_PUT_RESET_WITNESSES: &[&str] = &[
    "upload DATA held by the device",
    "owner write held",
    "old read held",
    "transmit references withheld at stop",
    "owner stopped with a read held",
    "the proven stop ended its device custody",
];
const H5_PUT_FAILED_WITNESSES: &[&str] = &[
    "upload DATA held by the device",
    "owner write held",
    "upload receipt acknowledged",
    "old read held",
    "the device reported a failed stop",
    "owner stopped with a read held",
    "the stop retained its custody",
];
const H5_FAILED_WITNESSES: &[&str] = &[
    "old read held",
    "transmit references withheld at stop",
    "the device reported a failed stop",
    "owner stopped with a read held",
    "the stop retained its custody",
];
const H5_RESET_WITNESSES: &[&str] = &[
    "old read held",
    "transmit references withheld at stop",
    "owner stopped with a read held",
    "the proven stop ended its device custody",
];
const H5_WITNESSES: &[&str] = &[
    "old read held",
    "transmit references withheld at stop",
    "owner stopped with a read held",
    "the stop retained its custody",
];

const H1: &[Obligation] = &[Obligation::Bytes, Obligation::History];
/// `H1` with `Progress`: the declaration of `h1-get-publish-revoked`, whose
/// violation fails the replacement's publication.
const H1_PROGRESS: &[Obligation] = &[Obligation::Bytes, Obligation::History, Obligation::Progress];
const H1_TWICE_SUPPLIED: &[Obligation] = &[Obligation::Custody, Obligation::History];
const HISTORY: &[Obligation] = &[Obligation::History];
const BYTES: &[Obligation] = &[Obligation::Bytes];
/// The declaration of `h1-put-below-base` and its control: the refusal of
/// the second supply is a custody check, and the publication and the exact
/// read are history checks.
const H1_BELOW_BASE: &[Obligation] = &[Obligation::Custody, Obligation::History];
const CUSTODY: &[Obligation] = &[Obligation::Custody];
const CUSTODY_RESOURCES: &[Obligation] = &[Obligation::Custody, Obligation::Resources];
const CUSTODY_HISTORY: &[Obligation] = &[
    Obligation::Custody,
    Obligation::Resources,
    Obligation::History,
];
const H4: &[Obligation] = &[Obligation::Resources, Obligation::Progress];
const RESOURCES_HISTORY: &[Obligation] = &[Obligation::Resources, Obligation::History];
const BYTES_RESOURCES: &[Obligation] = &[Obligation::Bytes, Obligation::Resources];

const fn history(
    name: &'static str,
    script: &'static [Step],
    witnesses: &'static [&'static str],
    obligations: &'static [Obligation],
    expect: Expect,
) -> History {
    History {
        name,
        script,
        witnesses,
        obligations,
        expect,
        premise: &[],
        uploads: 0,
        source_bytes: super::OBJECT_LEN,
        gets: [0, 1],
        relaunches: 0,
        peer_owner: false,
        geometry: super::Geometry::Fixture,
        put_commands: None,
        second_sources: 0,
    }
}

/// `history` over the two-slot storage.
const fn cramped(history: History) -> History {
    History {
        geometry: super::Geometry::Cramped,
        ..history
    }
}

/// `Geometry::Warm` uses the fixture's shape and storage whose recovery limits admit a warm attach.
const fn warm(history: History) -> History {
    History {
        geometry: super::Geometry::Warm,
        ..history
    }
}

/// `history` over the sequence storage.
const fn sequenced(history: History) -> History {
    History {
        geometry: super::Geometry::Sequenced,
        ..history
    }
}

/// `history` over devices whose persistence unit is 16384 bytes.
const fn wide(history: History) -> History {
    History {
        geometry: super::Geometry::WideUnit,
        ..history
    }
}

/// `history` over the storage whose read share is one command.
const fn one_read_command(history: History) -> History {
    History {
        geometry: super::Geometry::OneReadCommand,
        ..history
    }
}

/// `history` under [`FOUR_SLOTS`](crate::net::owner_tests::FOUR_SLOTS): its script holds two requests of one
/// client live beside the scene's setup GET.
const fn four_slots(history: History) -> History {
    History {
        geometry: super::Geometry::FourSlots,
        ..history
    }
}

/// `history` whose script starts `uploads` uploads.
const fn uploading(history: History, uploads: u32) -> History {
    History { uploads, ..history }
}

/// `history` whose uploading client holds `source_bytes` at once.
const fn sourcing(history: History, source_bytes: u32) -> History {
    History {
        source_bytes,
        ..history
    }
}

/// `history` whose script relaunches the owner `relaunches` times.
const fn relaunching(history: History, relaunches: u32) -> History {
    History {
        relaunches,
        ..history
    }
}

/// `history` with a peer owner beside its scripted owner.
const fn paired(history: History) -> History {
    History {
        peer_owner: true,
        ..history
    }
}

const fn getting(history: History, gets: [u32; 2]) -> History {
    History { gets, ..history }
}

/// A control: `history` whose kill counts only once `premise` is marked.
const fn control(history: History, premise: &'static [&'static str]) -> History {
    History { premise, ..history }
}

impl History {
    /// `Ok` when `loaded` ended complete with the outcome and violation
    /// code this history declares and, for an unsuccessful ending, its first
    /// unsuccessful check records the whole declared witness. A record holds
    /// at most `PAYLOAD - 3` bytes of a witness, so a declared witness of
    /// that length or more is refused: its record cannot tell it from a
    /// longer text with the same prefix.
    pub(crate) fn ends_as_declared(&self, loaded: &Loaded) -> Result<(), String> {
        let Terminal::Complete { outcome, .. } = loaded.terminal else {
            return Err(format!("{}: {:?}", self.name, loaded.terminal));
        };
        let declared = match self.expect {
            Expect::Pass => (Ending::Pass, None),
            Expect::Violation(obligation, rule) => (
                Ending::Violation,
                Some(super::bundle::failure_code(&Failure::Violation(
                    obligation,
                    cataloged(rule),
                ))),
            ),
            Expect::Unsuccessful(_) => (Ending::Unsuccessful, None),
        };
        let witnessed = match self.expect {
            Expect::Unsuccessful(witness) => {
                witness.len() < crate::sim::trace::PAYLOAD - 3
                    && super::bundle::unsuccessful_rule(loaded).as_deref() == Some(witness)
            }
            Expect::Violation(obligation, rule) => {
                let declared = Failure::Violation(obligation, cataloged(rule));
                let recorded = super::replay::violated(loaded);
                [Site::Run, Site::Settled]
                    .into_iter()
                    .any(|site| recorded == Some(FailureIdentity::of_failure(&declared, site)))
            }
            Expect::Pass => true,
        };
        if (outcome, loaded.violation) == declared && witnessed {
            return Ok(());
        }
        Err(format!(
            "{}: ended {outcome:?} {:?} {:?}, declared {:?}",
            self.name,
            loaded.violation,
            super::bundle::unsuccessful_rule(loaded),
            self.expect
        ))
    }
}

pub(crate) const HISTORIES: [History; 95] = [
    history("h1-get", &H1_GET, H1_WITNESSES, H1, Expect::Pass),
    control(
        history(
            "h1-get-stale",
            &H1_GET_STALE,
            H1_WITNESSES,
            H1,
            Expect::Violation(
                Obligation::History,
                "a qualified GET missed the visible version's exact bytes",
            ),
        ),
        &[
            "old read held",
            "invalidation acknowledged",
            "fresh GET missed",
            "replacement published",
        ],
    ),
    control(
        history(
            "h1-get-reused",
            &H1_GET_REUSED,
            H1_WITNESSES,
            H1,
            Expect::Violation(
                Obligation::Bytes,
                "the old right returned bytes other than its own version",
            ),
        ),
        &["old read held", "invalidation acknowledged"],
    ),
    history(
        "h1-get-unheld",
        &H1_GET_UNHELD,
        H1_WITNESSES,
        H1,
        Expect::Unsuccessful("old read held"),
    ),
    history(
        "h1-get-one-request",
        &H1_GET_ONE_REQUEST,
        H1_WITNESSES,
        H1,
        Expect::Unsuccessful("fresh GET missed"),
    ),
    control(
        history(
            "h1-get-held-across-other-fills",
            &H1_GET_CROWDED,
            H1_GET_CROWDED_WITNESSES,
            H1_OLD_RIGHT,
            Expect::Pass,
        ),
        H1_GET_CROWDED_PREMISE,
    ),
    control(
        history(
            "h1-get-held-across-maintenance",
            &H1_GET_MAINTAINED,
            H1_GET_MAINTAINED_WITNESSES,
            H1_OLD_RIGHT,
            Expect::Pass,
        ),
        H1_GET_MAINTAINED_PREMISE,
    ),
    control(
        history(
            "h1-get-held-across-other-fills-ended-failed",
            &H1_GET_CROWDED_ENDED_FAILED,
            H1_GET_CROWDED_WITNESSES,
            H1_OLD_RIGHT,
            Expect::Violation(Obligation::Bytes, old_rights::ENDED_SHORT),
        ),
        H1_GET_CROWDED_PREMISE,
    ),
    control(
        history(
            "h1-get-held-across-maintenance-ended-failed",
            &H1_GET_MAINTAINED_ENDED_FAILED,
            H1_GET_MAINTAINED_WITNESSES,
            H1_OLD_RIGHT,
            Expect::Violation(Obligation::Bytes, old_rights::ENDED_SHORT),
        ),
        H1_GET_MAINTAINED_PREMISE,
    ),
    uploading(
        history("h1-put", &H1_PUT, H1_PUT_WITNESSES, H1, Expect::Pass),
        1,
    ),
    control(
        uploading(
            history(
                "h1-put-wrong",
                &H1_PUT_WRONG,
                H1_PUT_WITNESSES,
                H1,
                Expect::Violation(
                    Obligation::History,
                    "a qualified GET missed the visible version's exact bytes",
                ),
            ),
            1,
        ),
        &[
            "old read held",
            "invalidation acknowledged",
            "upload published",
        ],
    ),
    sourcing(
        uploading(
            history(
                "h1-put-twice-supplied",
                &H1_PUT_TWICE_SUPPLIED,
                H1_TWICE_SUPPLIED_WITNESSES,
                H1_TWICE_SUPPLIED,
                Expect::Pass,
            ),
            1,
        ),
        TWICE_OBJECT_BYTES as u32,
    ),
    sourcing(
        uploading(
            history(
                "h1-put-once-supplied",
                &H1_PUT_ONCE_SUPPLIED,
                H1_ONCE_SUPPLIED_WITNESSES,
                H1_TWICE_SUPPLIED,
                Expect::Pass,
            ),
            1,
        ),
        TWICE_OBJECT_BYTES as u32,
    ),
    control(
        sourcing(
            uploading(
                history(
                    "h1-put-twice-supplied-judged-accepted",
                    &H1_PUT_TWICE_SUPPLIED_ACCEPTED,
                    H1_TWICE_SUPPLIED_WITNESSES,
                    H1_TWICE_SUPPLIED,
                    Expect::Violation(
                        Obligation::Custody,
                        "an attempt took one fragment into two source slots",
                    ),
                ),
                1,
            ),
            TWICE_OBJECT_BYTES as u32,
        ),
        H1_TWICE_SUPPLIED_PREMISE,
    ),
    control(
        sourcing(
            uploading(
                history(
                    "h1-put-once-supplied-held-in-two-slots",
                    &H1_PUT_ONCE_SUPPLIED_HELD_TWICE,
                    H1_ONCE_SUPPLIED_WITNESSES,
                    H1_TWICE_SUPPLIED,
                    Expect::Violation(
                        Obligation::Custody,
                        "an attempt took one fragment into two source slots",
                    ),
                ),
                1,
            ),
            TWICE_OBJECT_BYTES as u32,
        ),
        H1_HELD_TWICE_PREMISE,
    ),
    uploading(
        history(
            "h1-put-before-ready",
            &H1_PUT_BEFORE_READY,
            H1_BEFORE_READY_WITNESSES,
            HISTORY,
            Expect::Pass,
        ),
        1,
    ),
    uploading(
        history(
            "h1-put-after-ready",
            &H1_PUT_AFTER_READY,
            H1_AFTER_READY_WITNESSES,
            HISTORY,
            Expect::Pass,
        ),
        1,
    ),
    control(
        uploading(
            history(
                "h1-put-before-ready-judged-accepted",
                &H1_PUT_BEFORE_READY_ACCEPTED,
                H1_BEFORE_READY_WITNESSES,
                HISTORY,
                Expect::Violation(Obligation::History, "the attempt's phases are out of order"),
            ),
            1,
        ),
        H1_BEFORE_READY_PREMISE,
    ),
    control(
        uploading(
            history(
                "h1-put-after-ready-judged-ungranted",
                &H1_PUT_AFTER_READY_UNGRANTED,
                H1_AFTER_READY_WITNESSES,
                HISTORY,
                Expect::Violation(Obligation::History, "the attempt's phases are out of order"),
            ),
            1,
        ),
        H1_BEFORE_READY_PREMISE,
    ),
    uploading(
        history(
            "h1-put-below-base",
            &H1_PUT_BELOW_BASE,
            H1_BELOW_BASE_WITNESSES,
            H1_BELOW_BASE,
            Expect::Pass,
        ),
        1,
    ),
    uploading(
        history(
            "h1-put-below-base-unrepeated",
            &H1_PUT_BELOW_BASE_UNREPEATED,
            H1_BELOW_BASE_UNREPEATED_WITNESSES,
            HISTORY,
            Expect::Pass,
        ),
        1,
    ),
    uploading(
        history(
            "h1-put-past-manifest",
            &H1_PUT_PAST_MANIFEST,
            H1_PAST_MANIFEST_WITNESSES,
            HISTORY,
            Expect::Pass,
        ),
        1,
    ),
    uploading(
        history(
            "h1-put-past-manifest-unoffered",
            &H1_PUT_PAST_MANIFEST_UNOFFERED,
            H1_PAST_MANIFEST_UNOFFERED_WITNESSES,
            HISTORY,
            Expect::Pass,
        ),
        1,
    ),
    control(
        uploading(
            history(
                "h1-put-past-manifest-judged-accepted",
                &H1_PUT_PAST_MANIFEST_ACCEPTED,
                H1_PAST_MANIFEST_WITNESSES,
                HISTORY,
                Expect::Violation(
                    Obligation::History,
                    "a source slot named a fragment beyond the attempt's manifest",
                ),
            ),
            1,
        ),
        H1_PAST_MANIFEST_PREMISE,
    ),
    getting(
        uploading(
            history(
                "h1-put-fill-serial",
                &H1_PUT_FILL_SERIAL,
                H1_FILL_SERIAL_WITNESSES,
                HISTORY,
                Expect::Pass,
            ),
            1,
        ),
        [0, 0],
    ),
    getting(
        uploading(
            history(
                "h1-put-fill-serial-long",
                &H1_PUT_FILL_SERIAL_LONG,
                H1_FILL_SERIAL_WITNESSES,
                HISTORY,
                Expect::Pass,
            ),
            1,
        ),
        [0, 0],
    ),
    control(
        getting(
            uploading(
                history(
                    "h1-put-fill-serial-judged-foreign",
                    &H1_PUT_FILL_SERIAL_FOREIGN,
                    H1_FILL_SERIAL_WITNESSES,
                    HISTORY,
                    Expect::Violation(
                        Obligation::History,
                        "the rows of one attempt name two serials",
                    ),
                ),
                1,
            ),
            [0, 0],
        ),
        H1_FILL_SERIAL_PREMISE,
    ),
    history(
        "h1-get-names-its-allocation",
        &H1_GET_NAMED,
        H1_NAMED_WITNESSES,
        BYTES,
        Expect::Pass,
    ),
    history(
        "h1-get-long-names-its-allocation",
        &H1_GET_NAMED_LONG,
        H1_NAMED_WITNESSES,
        BYTES,
        Expect::Pass,
    ),
    control(
        history(
            "h1-get-judged-by-another-allocation",
            &H1_GET_NAMED_OTHER,
            H1_NAMED_WITNESSES,
            BYTES,
            Expect::Violation(
                Obligation::Bytes,
                "delivered identity differs from the acquired content",
            ),
        ),
        &["replacement published"],
    ),
    history(
        "h2-get",
        &H2_GET,
        H2_WITNESSES,
        CUSTODY_HISTORY,
        Expect::Pass,
    ),
    control(
        history(
            "h2-get-early",
            &H2_GET_EARLY,
            H2_WITNESSES,
            CUSTODY_HISTORY,
            Expect::Violation(
                Obligation::Custody,
                "a cancel released custody before the read's terminal",
            ),
        ),
        &[
            "old read held",
            "held read cancelled",
            "the device held the cancelled request's commands at its check",
        ],
    ),
    control(
        history(
            "h2-get-stale",
            &H2_GET_STALE,
            H2_WITNESSES,
            CUSTODY_HISTORY,
            Expect::Violation(
                Obligation::History,
                "a successor took its predecessor's wire identity",
            ),
        ),
        &[
            "old read held",
            "held read cancelled",
            "cancel kept custody",
            "the cancelled request drained after its terminal",
        ],
    ),
    four_slots(history(
        "h2-get-beside",
        &H2_GET_BESIDE,
        H2_BESIDE_WITNESSES,
        CUSTODY_HISTORY,
        Expect::Pass,
    )),
    history(
        "h2-get-uncancelled",
        &H2_GET_UNCANCELLED,
        H2_WITNESSES,
        CUSTODY_HISTORY,
        Expect::Unsuccessful("the owner ended the cancelled request"),
    ),
    history(
        "h2-get-census",
        &H2_GET_CENSUS,
        H2_CENSUS_WITNESSES,
        RESOURCES_HISTORY,
        Expect::Pass,
    ),
    history(
        "h2-get-census-uncancelled",
        &H2_GET_CENSUS_UNCANCELLED,
        H2_CENSUS_UNCANCELLED_WITNESSES,
        BYTES_RESOURCES,
        Expect::Pass,
    ),
    control(
        history(
            "h2-get-census-counted-active",
            &H2_GET_CENSUS_COUNTED_ACTIVE,
            H2_CENSUS_WITNESSES,
            RESOURCES_HISTORY,
            Expect::Violation(
                Obligation::Resources,
                "a production report disagreed with the independent count",
            ),
        ),
        &[
            "old read held",
            "held read cancelled",
            CENSUS_TAKEN,
            CENSUS_DEVICE_HOLDS,
        ],
    ),
    control(
        history(
            "h2-get-census-left-active",
            &H2_GET_CENSUS_LEFT_ACTIVE,
            H2_CENSUS_WITNESSES,
            RESOURCES_HISTORY,
            Expect::Violation(
                Obligation::Resources,
                "a production report disagreed with the independent count",
            ),
        ),
        &[
            "old read held",
            "held read cancelled",
            CENSUS_TAKEN,
            CENSUS_DEVICE_HOLDS,
        ],
    ),
    control(
        history(
            "h2-get-census-peer-kept",
            &H2_GET_CENSUS_PEER_KEPT,
            H2_CENSUS_WITNESSES,
            RESOURCES_HISTORY,
            Expect::Violation(
                Obligation::Resources,
                "a production report disagreed with the independent count",
            ),
        ),
        &[CENSUS_ONE_DRAINING, "old read released"],
    ),
    control(
        history(
            "h2-get-census-active-again",
            &H2_GET_CENSUS_ACTIVE_AGAIN,
            H2_CENSUS_WITNESSES,
            RESOURCES_HISTORY,
            Expect::Violation(
                Obligation::Resources,
                "a production report disagreed with the independent count",
            ),
        ),
        &[CENSUS_ONE_DRAINING, "old read released"],
    ),
    control(
        history(
            "h2-get-census-gone-before-return",
            &H2_GET_CENSUS_GONE_BEFORE_RETURN,
            H2_CENSUS_WITNESSES,
            RESOURCES_HISTORY,
            Expect::Violation(
                Obligation::Resources,
                "a production report disagreed with the independent count",
            ),
        ),
        &[CENSUS_ONE_DRAINING, "old read released"],
    ),
    control(
        history(
            "h2-get-census-completed-left-active",
            &H2_GET_CENSUS_COMPLETED_LEFT_ACTIVE,
            H2_CENSUS_UNCANCELLED_WITNESSES,
            BYTES_RESOURCES,
            Expect::Violation(
                Obligation::Resources,
                "a production report disagreed with the independent count",
            ),
        ),
        &[CENSUS_STILL_ACTIVE, CENSUS_COMPLETED],
    ),
    history(
        "h2-get-census-cancel-unsent",
        &H2_GET_CENSUS_CANCEL_UNSENT,
        H2_CENSUS_WITNESSES,
        RESOURCES_HISTORY,
        Expect::Unsuccessful(CENSUS_TAKEN),
    ),
    control(
        history(
            "h2-get-census-charged-twice",
            &H2_GET_CENSUS_CHARGED_TWICE,
            H2_CENSUS_WITNESSES,
            RESOURCES_HISTORY,
            Expect::Violation(
                Obligation::Resources,
                "a production report disagreed with the independent count",
            ),
        ),
        &[CENSUS_ARMED, "old read held"],
    ),
    uploading(
        four_slots(history(
            "h2-put",
            &H2_PUT,
            H2_PUT_WITNESSES,
            CUSTODY_HISTORY,
            Expect::Pass,
        )),
        2,
    ),
    control(
        uploading(
            four_slots(history(
                "h2-put-no-effect",
                &H2_PUT_NO_EFFECT,
                H2_PUT_WITNESSES,
                CUSTODY_HISTORY,
                Expect::Violation(
                    Obligation::History,
                    "a cancelled upload whose DATA was accepted claimed no effect",
                ),
            )),
            2,
        ),
        &[
            "owner write held",
            "upload cancelled with its DATA accepted",
            "cancel kept custody",
        ],
    ),
    control(
        uploading(
            four_slots(history(
                "h2-put-stale",
                &H2_PUT_STALE,
                H2_PUT_WITNESSES,
                CUSTODY_HISTORY,
                Expect::Violation(
                    Obligation::History,
                    "a successor took its predecessor's wire identity",
                ),
            )),
            2,
        ),
        &[
            "owner write held",
            "upload cancelled with its DATA accepted",
            "cancel kept custody",
            "the cancelled upload's outcome matched its phase",
            "the cancelled request drained after its terminal",
        ],
    ),
    control(
        uploading(
            history(
                "h2-put-cancelled-takes-no-fragment",
                &H2_PUT_SUPPLY,
                H2_PUT_SUPPLY_WITNESSES,
                CUSTODY,
                Expect::Pass,
            ),
            1,
        ),
        H2_PUT_SUPPLY_PREMISE,
    ),
    control(
        uploading(
            history(
                "h2-put-uncancelled-takes-each-fragment",
                &H2_PUT_SUPPLY_UNCANCELLED,
                H2_PUT_UNCANCELLED_WITNESSES,
                &[Obligation::History],
                Expect::Pass,
            ),
            1,
        ),
        H2_PUT_UNCANCELLED_PREMISE,
    ),
    control(
        uploading(
            history(
                "h2-put-cancelled-judged-accepted",
                &H2_PUT_SUPPLY_ACCEPTED,
                H2_PUT_SUPPLY_WITNESSES,
                CUSTODY,
                Expect::Violation(
                    Obligation::Custody,
                    "a source slot was taken after the attempt's result or cancel",
                ),
            ),
            1,
        ),
        H2_PUT_SUPPLY_PREMISE,
    ),
    history(
        "h3-get",
        &H3_GET,
        H3_WITNESSES,
        CUSTODY_RESOURCES,
        Expect::Pass,
    ),
    control(
        history(
            "h3-get-releasing",
            &H3_GET_RELEASING,
            H3_WITNESSES,
            CUSTODY_RESOURCES,
            Expect::Violation(
                Obligation::Custody,
                "a close released DATA the device still held",
            ),
        ),
        &["replacement published", "owner closed with DATA in flight"],
    ),
    control(
        history(
            "h3-get-dropping",
            &H3_GET_DROPPING,
            H3_WITNESSES,
            CUSTODY_RESOURCES,
            Expect::Violation(
                Obligation::Custody,
                "a close released DATA the device still held",
            ),
        ),
        &["replacement published", "owner closed with DATA in flight"],
    ),
    control(
        history(
            "h3-get-unreclaimed",
            &H3_GET_UNRECLAIMED,
            H3_WITNESSES,
            CUSTODY_RESOURCES,
            Expect::Violation(
                Obligation::Resources,
                "a custody domain kept a reference after its proof",
            ),
        ),
        &[
            "owner closed with DATA in flight",
            "close retained DATA and stopped sends",
            "transmit references withheld at the release check",
        ],
    ),
    uploading(
        history(
            "h3-put",
            &H3_PUT,
            H3_PUT_WITNESSES,
            CUSTODY_HISTORY,
            Expect::Pass,
        ),
        1,
    ),
    control(
        uploading(
            history(
                "h3-put-releasing",
                &H3_PUT_RELEASING,
                H3_PUT_WITNESSES,
                CUSTODY_HISTORY,
                Expect::Violation(
                    Obligation::Custody,
                    "a close released DATA the device still held",
                ),
            ),
            1,
        ),
        &[
            "upload DATA held by the device",
            "owner write held",
            "owner closed with DATA in flight",
        ],
    ),
    control(
        uploading(
            history(
                "h3-put-acked",
                &H3_PUT_ACKED,
                H3_PUT_WITNESSES,
                CUSTODY_HISTORY,
                Expect::Violation(
                    Obligation::History,
                    "a closed owner settled an upload from its receipt",
                ),
            ),
            1,
        ),
        &[
            "upload DATA held by the device",
            "owner write held",
            "upload receipt acknowledged",
            "owner closed with DATA in flight",
        ],
    ),
    four_slots(history("h4-get", &H4_GET, H4_WITNESSES, H4, Expect::Pass)),
    uploading(
        history("h4-put", &H4_PUT, H4_PUT_WITNESSES, H4, Expect::Pass),
        1,
    ),
    control(
        uploading(
            history(
                "h4-put-starved",
                &H4_PUT_STARVED,
                H4_PUT_WITNESSES,
                H4,
                Expect::Violation(
                    Obligation::Progress,
                    "an eligible peer's GET starved beside a stalled upload",
                ),
            ),
            1,
        ),
        &["upload stalled before its DATA"],
    ),
    control(
        uploading(
            history(
                "h4-put-timed-out",
                &H4_PUT_TIMED_OUT,
                H4_PUT_WITNESSES,
                H4,
                Expect::Violation(
                    Obligation::Progress,
                    "an eligible peer's GET starved beside a stalled upload",
                ),
            ),
            1,
        ),
        &["upload stalled before its DATA"],
    ),
    control(
        four_slots(history(
            "h4-get-starved",
            &H4_GET_STARVED,
            H4_WITNESSES,
            H4,
            Expect::Violation(
                Obligation::Progress,
                "an eligible peer's GET starved behind a saturated share",
            ),
        )),
        &["share saturated", "saturating reads held"],
    ),
    control(
        four_slots(history(
            "h4-get-duplicated",
            &H4_GET_DUPLICATED,
            H4_WITNESSES,
            H4,
            Expect::Violation(
                Obligation::Resources,
                "a peer's charge left its live requests or its share",
            ),
        )),
        &["share saturated", "saturating reads held"],
    ),
    control(
        four_slots(history(
            "h4-get-wrong-peer",
            &H4_GET_WRONG_PEER,
            H4_WITNESSES,
            H4,
            Expect::Violation(
                Obligation::Resources,
                "a peer's charge left its live requests or its share",
            ),
        )),
        &["share saturated", "saturating reads held"],
    ),
    history(
        "h5-get",
        &H5_GET,
        H5_WITNESSES,
        CUSTODY_RESOURCES,
        Expect::Pass,
    ),
    history(
        "h5-get-no-read",
        &H5_GET_NO_READ,
        H5_WITNESSES,
        CUSTODY_RESOURCES,
        Expect::Unsuccessful("old read held"),
    ),
    history(
        "h5-get-reset",
        &H5_GET_RESET,
        H5_RESET_WITNESSES,
        CUSTODY,
        Expect::Pass,
    ),
    history(
        "h5-get-failed-stop",
        &H5_GET_FAILED_STOP,
        H5_FAILED_WITNESSES,
        CUSTODY_RESOURCES,
        Expect::Pass,
    ),
    control(
        history(
            "h5-get-releasing",
            &H5_GET_RELEASING,
            H5_WITNESSES,
            CUSTODY_RESOURCES,
            Expect::Violation(Obligation::Custody, "a stop without proof ended custody"),
        ),
        &[
            "old read held",
            "transmit references withheld at stop",
            "owner stopped with a read held",
        ],
    ),
    control(
        history(
            "h5-get-failed",
            &H5_GET_FAILED,
            H5_FAILED_WITNESSES,
            CUSTODY_RESOURCES,
            Expect::Violation(Obligation::Custody, "a stop without proof ended custody"),
        ),
        &[
            "old read held",
            "transmit references withheld at stop",
            "the device reported a failed stop",
            "owner stopped with a read held",
        ],
    ),
    uploading(
        history(
            "h5-put",
            &H5_PUT,
            H5_PUT_WITNESSES,
            CUSTODY_RESOURCES,
            Expect::Pass,
        ),
        1,
    ),
    uploading(
        history(
            "h5-put-no-read",
            &H5_PUT_NO_READ,
            H5_PUT_WITNESSES,
            CUSTODY_RESOURCES,
            Expect::Unsuccessful("old read held"),
        ),
        1,
    ),
    uploading(
        history(
            "h5-put-failed-stop",
            &H5_PUT_FAILED_STOP,
            H5_PUT_FAILED_WITNESSES,
            CUSTODY_RESOURCES,
            Expect::Pass,
        ),
        1,
    ),
    control(
        uploading(
            history(
                "h5-put-acked",
                &H5_PUT_ACKED,
                H5_PUT_WITNESSES,
                CUSTODY_RESOURCES,
                Expect::Violation(Obligation::Custody, "a stop without proof ended custody"),
            ),
            1,
        ),
        &[
            "upload DATA held by the device",
            "owner write held",
            "upload receipt acknowledged",
            "old read held",
            "owner stopped with a read held",
        ],
    ),
    control(
        uploading(
            history(
                "h5-put-failed",
                &H5_PUT_FAILED,
                H5_PUT_FAILED_WITNESSES,
                CUSTODY_RESOURCES,
                Expect::Violation(Obligation::Custody, "a stop without proof ended custody"),
            ),
            1,
        ),
        &[
            "upload DATA held by the device",
            "owner write held",
            "upload receipt acknowledged",
            "old read held",
            "the device reported a failed stop",
            "owner stopped with a read held",
        ],
    ),
    uploading(
        history(
            "h5-put-reset",
            &H5_PUT_RESET,
            H5_PUT_RESET_WITNESSES,
            CUSTODY,
            Expect::Pass,
        ),
        1,
    ),
    control(
        history(
            "h1-get-reused-unpremised",
            &H1_GET_REUSED,
            H1_WITNESSES,
            H1,
            Expect::Unsuccessful("a premise no step marks"),
        ),
        &["a premise no step marks"],
    ),
    history(
        "h2-get-cancelled-after-handout",
        &H2_GET_HANDOUT,
        H2_HANDOUT_WITNESSES,
        &[Obligation::Contain],
        Expect::Pass,
    ),
    history(
        "h2-get-released-after-handout",
        &H2_GET_HANDOUT_RELEASED,
        H2_HANDOUT_RELEASED_WITNESSES,
        &[Obligation::History],
        Expect::Pass,
    ),
    control(
        history(
            "h2-get-handout-judged-missing",
            &H2_GET_HANDOUT_MISSING,
            H2_HANDOUT_WITNESSES,
            &[Obligation::Contain],
            Expect::Violation(Obligation::Contain, "a refused read exposed bytes"),
        ),
        H2_HANDOUT_PREMISE,
    ),
    control(
        history(
            "h2-get-handout-judged-stale",
            &H2_GET_HANDOUT_STALE,
            H2_HANDOUT_WITNESSES,
            &[Obligation::Contain],
            Expect::Violation(Obligation::Contain, PREFIX_MISREAD),
        ),
        H2_HANDOUT_PREMISE,
    ),
    control(
        history(
            "h2-get-handout-judged-short",
            &H2_GET_HANDOUT_SHORT,
            H2_HANDOUT_RELEASED_WITNESSES,
            &[Obligation::History],
            Expect::Violation(
                Obligation::History,
                "a qualified GET missed the visible version's exact bytes",
            ),
        ),
        H2_HANDOUT_RELEASED_PREMISE,
    ),
    history(
        "h3-get-read-held",
        &H3_GET_READ,
        H3_READ_WITNESSES,
        CUSTODY_RESOURCES,
        Expect::Pass,
    ),
    history(
        "h3-get-read-drained",
        &H3_GET_READ_DRAINED,
        H3_READ_DRAINED_WITNESSES,
        CUSTODY_RESOURCES,
        Expect::Pass,
    ),
    control(
        uploading(
            history(
                "h1-put-judged-unsupplied",
                &H1_PUT_JUDGED_UNSUPPLIED,
                H1_PUT_WITNESSES,
                H1,
                Expect::Violation(
                    Obligation::History,
                    "the upload's result was other than published",
                ),
            ),
            1,
        ),
        &["invalidation acknowledged", "upload prepared"],
    ),
    control(
        uploading(
            history(
                "h1-put-below-base-judged-at-base",
                &H1_PUT_BELOW_BASE_JUDGED_AT_BASE,
                H1_BELOW_BASE_WITNESSES,
                H1_BELOW_BASE,
                Expect::Violation(
                    Obligation::Custody,
                    "a source slot took a fragment the receipt base had passed",
                ),
            ),
            1,
        ),
        &[BELOW_BASE_PASSED],
    ),
    control(
        history(
            "h1-get-invalidated-twice",
            &H1_GET_INVALIDATED_TWICE,
            H1_WITNESSES,
            H1,
            Expect::Violation(Obligation::History, "the invalidation removed no mapping"),
        ),
        &["invalidation acknowledged"],
    ),
    control(
        history(
            "h1-get-uninvalidated",
            &H1_GET_UNINVALIDATED,
            H1_WITNESSES,
            H1,
            Expect::Violation(
                Obligation::History,
                "a GET after the acknowledged invalidation saw a removed version",
            ),
        ),
        &["holds armed", "old read held"],
    ),
    control(
        history(
            "h1-get-publish-revoked",
            &H1_GET_PUBLISH_REVOKED,
            H1_WITNESSES,
            H1_PROGRESS,
            Expect::Violation(Obligation::Progress, "the replacement never published"),
        ),
        &[
            "invalidation acknowledged",
            "fresh GET missed",
            "replacement filled",
            FILL_REVOKED,
        ],
    ),
    control(
        uploading(
            history(
                "h4-put-judged-at-begin",
                &H4_PUT_JUDGED_AT_BEGIN,
                H4_PUT_WITNESSES,
                H4,
                Expect::Violation(
                    Obligation::Resources,
                    "a stalled upload's request was not charged",
                ),
            ),
            1,
        ),
        &["upload begun"],
    ),
    control(
        history(
            "h5-get-reset-unproven",
            &H5_GET_RESET_UNPROVEN,
            H5_RESET_WITNESSES,
            CUSTODY,
            Expect::Violation(
                Obligation::Custody,
                "a proven stop kept a command on the device",
            ),
        ),
        &["old read held"],
    ),
    control(
        history(
            "h2-get-successor-as-cancelled",
            &H2_GET_SUCCESSOR_AS_CANCELLED,
            H2_WITNESSES,
            CUSTODY_HISTORY,
            Expect::Violation(
                Obligation::History,
                "a successor's result came from its predecessor",
            ),
        ),
        &[
            "held read cancelled",
            "cancel kept custody",
            "the cancelled request drained after its terminal",
            "successor reused the slot at a higher generation",
        ],
    ),
    control(
        history(
            "h3-get-sent-after-close",
            &H3_GET_SENT_AFTER_CLOSE,
            H3_WITNESSES,
            CUSTODY_RESOURCES,
            Expect::Violation(Obligation::Custody, "a closed owner kept sending"),
        ),
        &["replacement published", "owner closed with DATA in flight"],
    ),
    control(
        history(
            "h5-get-reset-releasing",
            &H5_GET_RESET_RELEASING,
            H5_RESET_WITNESSES,
            CUSTODY,
            Expect::Violation(
                Obligation::Custody,
                "a device stop ended the links' custody",
            ),
        ),
        &[
            "old read held",
            "transmit references withheld at stop",
            "owner stopped with a read held",
        ],
    ),
];

/// Whether every step ran.
fn complete(world: &Mixed<'_, '_, '_>) -> bool {
    world.scripted == world.plan.script.len() || world.first.get().is_some()
}

/// Every composed history: the custody histories, the incident histories,
/// the cohorts, the relaunch histories, the isolation histories, the
/// key-operation histories, the sibling families, then the scenario
/// histories.
pub(crate) fn every() -> impl Iterator<Item = &'static History> {
    HISTORIES
        .iter()
        .chain(incidents::descending::DESCENDING.iter())
        .chain(incidents::unknowns::UNKNOWNS.iter())
        .chain(incidents::INCIDENTS.iter())
        .chain(incidents::RETRIED_PREPARES.iter())
        .chain(incidents::RESENT_FRAGMENTS.iter())
        .chain(incidents::PROVEN_STOP_CLOSES.iter())
        .chain(incidents::ACKS_AFTER_A_LATER_ONE.iter())
        .chain(incidents::CONSUMED_FRAGMENTS_RESENT.iter())
        .chain(incidents::DEADLINE_HELD_SOURCES.iter())
        .chain(incidents::SOURCES_PAST_A_LOST_SEND.iter())
        .chain(incidents::SWEEPS_BELOW_A_DEADLINE.iter())
        .chain(incidents::ACKS_WITHIN_THE_MANIFEST.iter())
        .chain(incidents::RETENTION_UNDER_A_STALLED_RECEIPT.iter())
        .chain(cohorts::COHORTS.iter())
        .chain(handshakes::HANDSHAKES.iter())
        .chain(copies::COPIES.iter())
        .chain(restarts::RESTARTS.iter())
        .chain(isolation::PAIRED.iter())
        .chain(covered_successors::COVERED_SUCCESSORS.iter())
        .chain(keyops::KEYOPS.iter())
        .chain(healed_uploads::HEALED_UPLOADS.iter())
        .chain(stalled_uploads::STALLED_UPLOADS.iter())
        .chain(resolved_uploads::RESOLVED_UPLOADS.iter())
        .chain(delayed_results::DELAYED_RESULTS.iter())
        .chain(lost_results::LOST_RESULTS.iter())
        .chain(window_grants::WINDOW_GRANTS.iter())
        .chain(lost_completes::LOST_COMPLETES.iter())
        .chain(closed_references::CLOSED_REFERENCES.iter())
        .chain(old_rights::OLD_RIGHTS.iter())
        .chain(held_writes::HELD_WRITES.iter())
        .chain(second_gets::SECOND_GETS.iter())
        .chain(retained_rows::RETAINED_ROWS.iter())
        .chain(lost_publications::LOST_PUBLICATIONS.iter())
        .chain(warm_loads::WARM_LOADS.iter())
        .chain(root_slots::ROOT_SLOTS.iter())
        .chain(power_cuts::POWER_CUTS.iter())
        .chain(scenarios())
}

fn scenarios() -> impl Iterator<Item = &'static History> {
    receipts::RECEIPTS
        .iter()
        .chain(named_gets::NAMED_GETS.iter())
        .chain(silent_owners::SILENT_OWNERS.iter())
        .chain(pressured_gets::PRESSURED_GETS.iter())
        .chain(late_results::LATE_RESULTS.iter())
        .chain(deadline_edges::DEADLINE_EDGES.iter())
        .chain(cancelled_uploads::CANCELLED_UPLOADS.iter())
        .chain(cancelled_reads::CANCELLED_READS.iter())
        .chain(expiry_samples::EXPIRY_SAMPLES.iter())
        .chain(full_shares::FULL_SHARES.iter())
        .chain(saturated_shares::SATURATED_SHARES.iter())
        .chain(saturated_shares::WAITING_READS.iter())
        .chain(lent_commands::LENT_COMMANDS.iter())
        .chain(retained::RETAINED_GETS.iter())
        .chain(deferred_deadlines::DEFERRED_DEADLINES.iter())
        .chain(displaced_charges::DISPLACED_CHARGES.iter())
        .chain(healed_pools::HEALED_POOLS.iter())
        .chain(restarted_owners::RESTARTED_OWNERS.iter())
        .chain(deferred_outcomes::DEFERRED_OUTCOMES.iter())
        .chain(share_charges::SHARE_CHARGES.iter())
        .chain(peer_charges::PEER_CHARGES.iter())
        .chain(rekeys::REKEYS.iter())
        .chain(refused::REFUSED_GETS.iter())
        .chain(grant_refused::GRANT_REFUSED.iter())
        .chain(middle_fragments::MIDDLE_FRAGMENTS.iter())
        .chain(command_tokens::COMMAND_TOKENS.iter())
        .chain(cancelled_first::CANCELLED_FIRST.iter())
}

/// The scenario a history's name selects.
pub(super) fn named(name: &str, root: u64) -> Option<super::bundle::Scenario> {
    every()
        .find(|history| history.name == name)
        .map(|history| scenario_of(history, root))
}

/// The scenario `history` runs under `root`.
fn scenario_of(history: &'static History, root: u64) -> super::bundle::Scenario {
    let profile = Profile {
        name: history.name,
        declared: Vec::new(),
        root,
    };
    let plan = Plan {
        gets: history.gets,
        puts: history.uploads,
        source_bytes: history.source_bytes,
        read_resident: true,
        withheld_tx: true,
        script: history.script,
        witnesses: history.witnesses,
        premise: history.premise,
        relaunches: history.relaunches,
        peer_owner: history.peer_owner,
        geometry: history.geometry,
        put_commands: history.put_commands,
        second_sources: history.second_sources,
        ..QUIET
    };
    (profile, plan, complete)
}

#[cfg(test)]
mod tests {
    use crate::sim::manifest::Manifest;
    use crate::sim::trace::{Outcome, Terminal, load};
    use crate::storage::device::{RefusalReason, SubmitRefusal};

    use super::super::bundle::{Refusal, admit, held_by, traced};
    use super::super::replay::{Replayed, replay};
    use super::{Expect, HISTORIES};

    pub(super) fn manifest(name: &str) -> Manifest {
        let text = crate::sim::manifest_tests::sample(name, &"a".repeat(64), "x86_64-linux");
        Manifest::parse(&text).expect("a valid manifest")
    }

    /// Admission compares the manifest's `upload_attempts`, `scripted`,
    /// `source_bytes`, `restarts` and `bundles` with the uploads, steps,
    /// source bytes, owner relaunches and dead bundles each history's
    /// script needs: it admits a manifest at each need and refuses one
    /// below it.
    #[test]
    fn every_history_holds_its_script_against_the_manifest() {
        for history in super::every() {
            let steps = history.script.len() as u64;
            let actors = held_by(history.name)
                .expect("a listed history")
                .into_iter()
                .find(|(key, _)| *key == "actors")
                .expect("an actors bound")
                .1;
            for (key, held) in [
                ("actors", actors),
                ("upload_attempts", u64::from(history.uploads)),
                ("scripted", steps),
                ("source_bytes", u64::from(history.source_bytes)),
                ("restarts", u64::from(history.relaunches)),
                ("bundles", u64::from(history.relaunches > 0)),
            ] {
                let exact = manifest(history.name).with(key, held);
                assert!(admit(&exact).is_ok(), "{}: {key} = {held}", history.name);
                if held > 0 {
                    let short = manifest(history.name).with(key, held - 1);
                    assert_eq!(
                        admit(&short).err(),
                        Some(Refusal::Bound(key)),
                        "{}: {key} = {}",
                        history.name,
                        held - 1
                    );
                }
            }
        }
    }

    /// Each control's and falsifier's run records the exact failure its
    /// declaration names: the named rule, or the witness or premise that
    /// never fired.
    #[test]
    fn every_history_records_its_declared_failure() {
        for history in super::every() {
            assert_eq!(
                first_failure(history.name, 3),
                history.expect.failure(),
                "{}",
                history.name
            );
        }
    }

    /// The first failure the run of history `name` under `root` records.
    pub(super) fn first_failure(name: &str, root: u64) -> Option<super::Failure> {
        let history = super::every().find(|history| history.name == name);
        ended(history.expect(name), root).1
    }

    /// How the run of `history` under `root` ended, and the first failure
    /// it records. The run takes no bundle, so it serves a history outside
    /// the listing too. A run that records an unsuccessful first failure
    /// has an `Unsuccessful` terminal whether it reached its goal or a
    /// limit stopped it; the end separates the two.
    pub(super) fn run_end(
        history: &'static super::History,
        root: u64,
    ) -> (crate::sim::turn::End, Option<super::Failure>) {
        let (profile, plan, goal) = super::scenario_of(history, root);
        let chooser = profile.recorder(&super::super::sites_for(&plan));
        let (ran, first, _) =
            super::super::mixed_run(chooser, &profile, plan, goal, super::super::LIMITS, &mut ());
        (ran.report.end, first)
    }

    /// A passing run and a run that a limit stops before its script ends
    /// both record no first failure. The terminal separates them: the
    /// stopped run ends `Inconclusive`.
    pub(super) fn ended(
        history: &'static super::History,
        root: u64,
    ) -> (Terminal, Option<super::Failure>) {
        ended_of(super::scenario_of(history, root))
    }

    fn ended_of(
        (profile, plan, goal): super::super::bundle::Scenario,
    ) -> (Terminal, Option<super::Failure>) {
        let chooser = profile.recorder(&super::super::sites_for(&plan));
        let declares_put = profile.declares(crate::sim::action::ActionKind::PutInvoke);
        let (ran, first, puts) =
            super::super::mixed_run(chooser, &profile, plan, goal, super::super::LIMITS, &mut ());
        let (terminal, _) = super::super::bundle::judge(
            ran.report.end,
            first.as_ref(),
            ran.audit,
            (declares_put, puts),
            ran.boundaries,
        );
        (terminal, first)
    }

    /// Under three pinned roots the run of `history` ends complete with
    /// the outcome it declares and records the first failure it
    /// declares. A run a limit stops ends `Inconclusive`.
    pub(super) fn ends_as_it_declares(history: &'static super::History) {
        let declared = match history.expect {
            Expect::Pass => Outcome::Pass,
            Expect::Unsuccessful(_) => Outcome::Unsuccessful,
            Expect::Violation(..) => Outcome::Violation,
        };
        for root in [3, 7_677_221_855_602_090_617, 10_289_227_118_843_548_305] {
            let (terminal, first) = ended(history, root);
            assert!(
                matches!(terminal, Terminal::Complete { outcome, .. } if outcome == declared),
                "{} at {root}: {terminal:?}",
                history.name
            );
            assert_eq!(
                first,
                history.expect.failure(),
                "{} at {root}",
                history.name
            );
        }
    }

    /// The device refuses its next submit for a full queue, which a
    /// receive reports as `TableFull`.
    pub(super) fn refuse_next(world: &super::Mixed<'_, '_, '_>) {
        let reason = RefusalReason::QueueFull;
        world
            .scene
            .control
            .refuse_next(SubmitRefusal { reason, code: None });
    }

    /// Refuses the device's next submit and runs `fill_others`, whose
    /// receive takes the next key's whole object and leaves its one
    /// segment staged. The run's ending judges what the step made of the
    /// kept fill.
    fn fill_others_refused(world: &mut super::Mixed<'_, '_, '_>, now: u64) -> u64 {
        refuse_next(world);
        super::fill_others(world, now)
    }

    /// `fill_others` ends the run unsuccessful under the premise of the
    /// other keys' publications when a refused submit left the segment of
    /// the fill it keeps staged: the step runs again only once that fill is
    /// written, and nothing offers the fill an input, so the run would wait
    /// to a limit.
    #[test]
    fn a_fill_of_another_key_that_left_a_segment_staged_ends_the_run_unsuccessful() {
        const REFUSED: [super::Step; 10] = super::replaced(
            super::H1_GET_CROWDED,
            "fill-others",
            super::step("fill-others", super::fill_settled, fill_others_refused),
        );
        static CROWDED_OVER_A_STAGED_SEGMENT: super::History = super::history(
            "h1-get-other-fill-a-submit-refused",
            &REFUSED,
            super::H1_GET_CROWDED_WITNESSES,
            super::H1_OLD_RIGHT,
            Expect::Unsuccessful(super::OTHER_PUBLISHED),
        );
        ends_as_it_declares(&CROWDED_OVER_A_STAGED_SEGMENT);
    }

    fn invalidate_key_2_then_publish_fill(world: &mut super::Mixed<'_, '_, '_>, now: u64) -> u64 {
        super::invalidate_key_then_publish_fill(world, now, &super::key(2))
    }

    /// Invalidating key 2 leaves the fill of key 1 eligible to publish, so
    /// the premise `FILL_REVOKED` of `h1-get-publish-revoked` stays
    /// unformed and the run reports `Failure::Unsuccessful(FILL_REVOKED)`.
    #[test]
    fn an_invalidation_that_revokes_no_attempt_ends_unsuccessful_under_the_premise() {
        const UNREVOKED: [super::Step; 14] = super::replaced(
            super::H1_GET_PUBLISH_REVOKED,
            "publish-revoked",
            super::step(
                "publish-unrevoked",
                super::fill_written,
                invalidate_key_2_then_publish_fill,
            ),
        );
        let (profile, mut plan, goal) =
            super::named("h1-get-publish-revoked", 3).expect("the control");
        assert!(plan.premise.contains(&super::FILL_REVOKED));
        plan.script = &UNREVOKED;
        assert_eq!(
            ended_of((profile, plan, goal)).1,
            Some(super::Failure::Unsuccessful(super::FILL_REVOKED))
        );
    }

    fn cancel_before_the_rest(world: &mut super::Mixed<'_, '_, '_>, _: u64) -> u64 {
        let id = world.history.put.expect("a PUT");
        world.scene.clients[0].cancel(id);
        1
    }

    /// An upload cancelled before its second fragment is supplied never
    /// publishes, so the premise `ENDED_PUBLISHED` of the read-back stays
    /// unformed and the run reports `Failure::Unsuccessful(ENDED_PUBLISHED)`.
    /// The later GET reads the resident version exactly, which is no
    /// violation of the read.
    #[test]
    fn an_upload_that_ends_unpublished_ends_its_history_unsuccessful_under_the_premise() {
        const CANCELLED: [super::Step; 8] = super::replaced(
            super::H1_PUT_TWICE_SUPPLIED,
            "put-supply-rest",
            super::step("put-cancel", super::always, cancel_before_the_rest),
        );
        let (profile, mut plan, goal) =
            super::named("h1-put-twice-supplied", 3).expect("the history");
        plan.script = &CANCELLED;
        assert_eq!(
            ended_of((profile, plan, goal)).1,
            Some(super::Failure::Unsuccessful(
                super::incidents::ENDED_PUBLISHED
            ))
        );
    }

    /// The roots the sibling families' seeded test pins: a small one and two
    /// drawn from the 64-bit range.
    pub(super) const ROOTS: [u64; 3] = [11, 4_302_617_955_180_736_441, 15_611_090_472_388_207_913];

    /// The families that each hold one property's history, its sibling and
    /// the controls and falsifiers of their checks.
    const SIBLING_FAMILIES: [&[super::History]; 12] = [
        &super::healed_uploads::HEALED_UPLOADS,
        &super::stalled_uploads::STALLED_UPLOADS,
        &super::resolved_uploads::RESOLVED_UPLOADS,
        &super::lost_results::LOST_RESULTS,
        &super::window_grants::WINDOW_GRANTS,
        &super::lost_completes::LOST_COMPLETES,
        &super::closed_references::CLOSED_REFERENCES,
        &super::old_rights::OLD_RIGHTS,
        &super::held_writes::HELD_WRITES,
        &super::second_gets::SECOND_GETS,
        &super::retained_rows::RETAINED_ROWS,
        &super::lost_publications::LOST_PUBLICATIONS,
    ];

    /// Each sibling family's control declares the rule its family's check
    /// raises and a premise its run marks before that check, and each
    /// falsifier declares the premise its run leaves unformed. The families
    /// hold no other history that expects a failure. The seeded test below
    /// runs each of them under the pinned roots.
    #[test]
    fn every_sibling_family_control_fails_through_its_named_check() {
        use crate::oracle::Obligation::{Bytes, Contain, History, Resources};
        let killed = [
            (
                "wg1-put-grant-counted",
                Resources,
                "a duplicate fragment created credit",
            ),
            (
                "ru1-put-result-left-unknown",
                History,
                "a delayed matching RESULT left the unknown upload unresolved",
            ),
            (
                "or1-get-ended-over-a-prefix",
                Bytes,
                "the old right ended without its version",
            ),
            (
                "rr1-put-begin-judged-as-no-frame",
                Contain,
                "a PUT frame naming a GET changed more than its counter",
            ),
            (
                "lp1-ready-fill-judged-as-published",
                History,
                "a ready fill was published on a lost volume",
            ),
        ];
        let unsuccessful = [(
            "lp1-ready-fill-on-a-live-volume-judged-as-lost",
            "the volume was lost under the ready fill",
        )];
        let controls: Vec<_> = SIBLING_FAMILIES
            .into_iter()
            .flatten()
            .filter(|history| history.expect != Expect::Pass)
            .collect();
        assert_eq!(controls.len(), killed.len() + unsuccessful.len());
        for (name, obligation, rule) in killed {
            let control = controls.iter().find(|h| h.name == name).expect(name);
            assert_eq!(
                control.expect,
                Expect::Violation(obligation, rule),
                "{name}"
            );
            assert!(!control.premise.is_empty(), "{name} declares its premise");
        }
        for (name, witness) in unsuccessful {
            let falsifier = controls.iter().find(|h| h.name == name).expect(name);
            assert_eq!(falsifier.expect, Expect::Unsuccessful(witness), "{name}");
        }
    }

    /// Records `history` under `root` and requires that it ends as it
    /// declares and that its bundle replays to an equal digest.
    pub(super) fn ends_as_declared_at(history: &super::History, root: u64) {
        let (bytes, loaded) = recorded(history.name, root);
        assert_eq!(
            history.ends_as_declared(&loaded),
            Ok(()),
            "{} at {root}",
            history.name
        );
        assert_eq!(
            replay(&bytes).expect("a replay").0,
            Replayed::Reproduced,
            "{} at {root}",
            history.name
        );
    }

    /// The bundle history `name` records under `root`, and its load.
    pub(super) fn recorded(name: &str, root: u64) -> (Vec<u8>, crate::sim::trace::Loaded) {
        let mut manifest = manifest(name);
        manifest.root = root;
        let records = manifest.capacity().records();
        let bytes = traced(admit(&manifest).expect("admitted"), Vec::new()).sink;
        let loaded = load(&bytes, records).expect("a loadable bundle");
        (bytes, loaded)
    }

    /// Each family that holds one property's history and its sibling is
    /// recorded under each pinned root: every history ends as it declares
    /// and its bundle replays to an equal digest, so its ending holds under
    /// each interleaving these roots select.
    #[test]
    fn every_sibling_family_history_ends_as_declared_and_replays_equal_under_pinned_roots() {
        for history in SIBLING_FAMILIES.into_iter().flatten() {
            for root in ROOTS {
                ends_as_declared_at(history, root);
            }
        }
    }

    /// A GET that handed a prefix out ends `Incomplete` over it once
    /// cancelled and completes exactly once its reads are released, under
    /// each pinned root, and each control of the two judgments ends in its
    /// violation there.
    #[test]
    fn a_get_that_handed_bytes_out_ends_as_declared_under_pinned_roots() {
        for name in [
            "h2-get-cancelled-after-handout",
            "h2-get-released-after-handout",
            "h2-get-handout-judged-missing",
            "h2-get-handout-judged-stale",
            "h2-get-handout-judged-short",
        ] {
            let history = HISTORIES.iter().find(|h| h.name == name).expect(name);
            for root in ROOTS {
                ends_as_declared_at(history, root);
            }
        }
    }

    fn handout_as_complete(world: &mut super::Mixed<'_, '_, '_>, _: u64) -> u64 {
        if super::handout_ended(world).is_none() {
            return super::STAY;
        }
        super::judge_incomplete(world, super::Outcome::Complete, &super::long_b())
    }

    fn handout_without_bytes(world: &mut super::Mixed<'_, '_, '_>, _: u64) -> u64 {
        if super::handout_ended(world).is_none() {
            return super::STAY;
        }
        let cancelled = super::Outcome::Incomplete(super::Status::Cancelled);
        super::judge_incomplete(world, cancelled, &[])
    }

    /// The premise `INCOMPLETE_OVER_PREFIX` forms only for an `Incomplete`
    /// ending over bytes. The steps of `h2-get-cancelled-after-handout` end
    /// unsuccessful under it, and record no violation, when the judgment is
    /// handed the GET as complete with the published object and as
    /// `Incomplete` over no bytes, two endings the world's read check
    /// accepts, under each pinned root.
    #[test]
    fn a_handout_that_ended_complete_or_over_no_bytes_leaves_its_premise_unformed() {
        const COMPLETE: [super::Step; 8] = super::replaced(
            super::H2_GET_HANDOUT,
            "outcome",
            super::step("outcome", super::fresh_decided, handout_as_complete),
        );
        const EMPTY: [super::Step; 8] = super::replaced(
            super::H2_GET_HANDOUT,
            "outcome",
            super::step("outcome", super::fresh_decided, handout_without_bytes),
        );
        let scripts: [&'static [super::Step]; 2] = [&COMPLETE, &EMPTY];
        for (at, script) in scripts.into_iter().enumerate() {
            for root in ROOTS {
                let (profile, mut plan, goal) =
                    super::named("h2-get-cancelled-after-handout", root).expect("the history");
                plan.script = script;
                assert_eq!(
                    ended_of((profile, plan, goal)).1,
                    Some(super::Failure::Unsuccessful(super::INCOMPLETE_OVER_PREFIX)),
                    "script {at} at {root}"
                );
            }
        }
    }

    #[test]
    fn each_shared_check_text_control_ends_as_declared_under_a_wide_root() {
        for name in [
            "h1-put-judged-unsupplied",
            "h1-get-invalidated-twice",
            "h1-get-uninvalidated",
            "h1-get-publish-revoked",
            "h4-put-judged-at-begin",
            "h5-get-reset-unproven",
            "h2-get-successor-as-cancelled",
            "h3-get-sent-after-close",
            "h5-get-reset-releasing",
        ] {
            let history = HISTORIES.iter().find(|h| h.name == name).expect(name);
            ends_as_declared_at(history, ROOTS[1]);
            assert_eq!(
                first_failure(name, ROOTS[1]),
                history.expect.failure(),
                "{name}"
            );
        }
    }

    /// Passing requires completion because a run stopped by a limit can
    /// record zero failures.
    #[test]
    fn the_pinned_roots_of_both_histories_pass_and_replay_equal() {
        for name in ["h3-get-read-held", "h3-get-read-drained"] {
            let history = HISTORIES.iter().find(|h| h.name == name).expect(name);
            assert_eq!(history.expect, Expect::Pass, "{name}");
            for root in [1, 2, 3] {
                ends_as_declared_at(history, root);
            }
        }
    }

    /// The owner's request census equals the history's own count under
    /// each sampled root, with the held GET cancelled and left uncancelled.
    /// A run that a limit stops before its last step records no failure
    /// either, so each run is also recorded: it ends as declared, a pass,
    /// and its bundle replays to an equal digest.
    #[test]
    fn the_census_counts_a_held_get_once_through_its_cancel_and_drain() {
        for name in ["h2-get-census", "h2-get-census-uncancelled"] {
            let history = HISTORIES.iter().find(|h| h.name == name).expect(name);
            assert_eq!(history.expect, Expect::Pass, "{name}");
            for root in [3, 7_677_221_855_602_090_617, 10_289_227_118_843_548_305] {
                assert_eq!(first_failure(name, root), None, "{name} under {root}");
                ends_as_declared_at(history, root);
            }
        }
    }

    /// Each census control fails through its rule under each sampled root:
    /// a table census that counts the draining GET active disagrees with
    /// the history's count although the live counts are equal, and so do a
    /// per-peer census that charges the held GET twice and one that leaves
    /// the cancelled GET active; a per-peer census that keeps the released
    /// GET disagrees with a table that holds none, and two reports that
    /// agree on the released GET being active again, on no request while
    /// the device holds the released read, or on the completed GET being
    /// active still disagree with the counts the history allows.
    #[test]
    fn each_census_control_fails_the_census_comparison() {
        for name in [
            "h2-get-census-counted-active",
            "h2-get-census-charged-twice",
            "h2-get-census-left-active",
            "h2-get-census-peer-kept",
            "h2-get-census-active-again",
            "h2-get-census-gone-before-return",
            "h2-get-census-completed-left-active",
        ] {
            let history = HISTORIES.iter().find(|h| h.name == name).expect(name);
            for root in [3, 7_677_221_855_602_090_617, 10_289_227_118_843_548_305] {
                assert_eq!(
                    first_failure(name, root),
                    Some(super::Failure::Violation(
                        crate::oracle::Obligation::Resources,
                        rule!("a production report disagreed with the independent count"),
                    )),
                    "{name} under {root}"
                );
                ends_as_declared_at(history, root);
            }
        }
    }

    /// The census falsifier ends unsuccessful under the draining point's
    /// first premise under each sampled root. Its own premise precedes
    /// that one, so each run shows a resent GET that the owner took once
    /// the cancel began and that did not form the premise of a CANCEL.
    #[test]
    fn a_resent_get_forms_no_cancel_premise() {
        let name = "h2-get-census-cancel-unsent";
        let history = HISTORIES.iter().find(|h| h.name == name).expect(name);
        for root in [3, 7_677_221_855_602_090_617, 10_289_227_118_843_548_305] {
            assert_eq!(
                first_failure(name, root),
                Some(super::Failure::Unsuccessful(super::CENSUS_TAKEN)),
                "{name} under {root}"
            );
            ends_as_declared_at(history, root);
        }
    }

    /// What eight owner miscounts end in, each read at the point that
    /// first shows it. A GET charged twice in both reports, a cancelled
    /// request released while the device holds its read, a released request
    /// that the peer's count keeps beside a table that holds none, a
    /// released request that both reports show active again or draining
    /// twice, a request both reports drop in the turn of the release, and
    /// a completed request both reports show active still fail through the
    /// rule. A request both reports still show draining once after its
    /// read returned leaves the drained point's premise unformed.
    #[test]
    fn an_owner_miscount_fails_the_rule_or_leaves_the_drained_premise_unformed() {
        use super::{Failure, Mixed, Step, replaced, step};
        const RULE: Failure = Failure::Violation(
            crate::oracle::Obligation::Resources,
            rule!("a production report disagreed with the independent count"),
        );
        fn charged_twice(world: &mut Mixed<'_, '_, '_>, _: u64) -> u64 {
            if !super::census_held_formed(world, "old read held") {
                return 0;
            }
            let reported = (((2, 0), (0, 0)), (2, 0, 2));
            super::census_judge(world, reported, (1, 0), super::CENSUS_ONE_ACTIVE)
        }
        fn released_at_the_cancel(world: &mut Mixed<'_, '_, '_>, now: u64) -> u64 {
            if !super::census_drain_formed(world, now) {
                return 0;
            }
            let reported = (((0, 0), (0, 0)), (0, 0, 0));
            super::census_judge(world, reported, (0, 1), super::CENSUS_ONE_DRAINING)
        }
        fn never_released(world: &mut Mixed<'_, '_, '_>, _: u64) -> u64 {
            super::census_judge_gone(world, (((0, 1), (0, 0)), (0, 1, 1)))
        }
        fn kept_by_the_peer_alone(world: &mut Mixed<'_, '_, '_>, _: u64) -> u64 {
            super::census_judge_gone(world, (((1, 0), (0, 0)), (0, 0, 0)))
        }
        fn active_again(world: &mut Mixed<'_, '_, '_>, _: u64) -> u64 {
            super::census_judge_gone(world, (((1, 0), (0, 0)), (1, 0, 1)))
        }
        fn held_twice(world: &mut Mixed<'_, '_, '_>, _: u64) -> u64 {
            super::census_judge_gone(world, (((0, 2), (0, 0)), (0, 2, 2)))
        }
        const CHARGED: [Step; 10] = replaced(
            super::H2_GET_CENSUS,
            "old-read-held",
            step("old-read-held-charged", super::read_held, charged_twice),
        );
        const RELEASED: [Step; 10] = replaced(
            super::H2_GET_CENSUS,
            "draining",
            step(
                "draining-released",
                super::census_cancel_taken_or_late,
                released_at_the_cancel,
            ),
        );
        const KEPT: [Step; 10] = replaced(
            super::H2_GET_CENSUS,
            "drained",
            step("drained-kept", super::census_gone_or_late, never_released),
        );
        const PEER_KEPT: [Step; 10] = replaced(
            super::H2_GET_CENSUS,
            "drained",
            step(
                "drained-peer-kept",
                super::census_gone_or_late,
                kept_by_the_peer_alone,
            ),
        );
        const ACTIVE_AGAIN: [Step; 10] = replaced(
            super::H2_GET_CENSUS,
            "drained",
            step(
                "drained-active-again",
                super::census_gone_or_late,
                active_again,
            ),
        );
        const HELD_TWICE: [Step; 10] = replaced(
            super::H2_GET_CENSUS,
            "drained",
            step("drained-held-twice", super::census_gone_or_late, held_twice),
        );
        fn completed_left_active(world: &mut Mixed<'_, '_, '_>, _: u64) -> u64 {
            super::census_judge_gone(world, (((1, 0), (0, 0)), (1, 0, 1)))
        }
        const COMPLETED_ACTIVE: [Step; 9] = replaced(
            super::H2_GET_CENSUS_UNCANCELLED,
            "completed",
            step(
                "completed-left-active",
                super::census_gone_or_late,
                completed_left_active,
            ),
        );
        let cancelled = "h2-get-census";
        let scripts: [(&str, &'static [Step], Failure); 8] = [
            (cancelled, &CHARGED, RULE),
            (cancelled, &RELEASED, RULE),
            (cancelled, &KEPT, Failure::Unsuccessful(super::CENSUS_GONE)),
            (cancelled, &PEER_KEPT, RULE),
            (cancelled, &ACTIVE_AGAIN, RULE),
            (cancelled, &HELD_TWICE, RULE),
            (cancelled, &super::H2_GET_CENSUS_GONE_BEFORE_RETURN, RULE),
            ("h2-get-census-uncancelled", &COMPLETED_ACTIVE, RULE),
        ];
        let endings: Vec<_> = scripts
            .iter()
            .map(|&(name, script, _)| {
                let (profile, mut plan, goal) = super::named(name, 3).expect("the history");
                plan.script = script;
                ended_of((profile, plan, goal)).1
            })
            .collect();
        let declared: Vec<_> = scripts
            .into_iter()
            .map(|(.., ending)| Some(ending))
            .collect();
        assert_eq!(endings, declared);
    }

    /// The supply after a cancel and its uncancelled sibling end as declared
    /// and replay equal under three pinned roots. Passing requires
    /// completion: a run that a refused supply or retire holds at its step
    /// until a limit records no failure.
    #[test]
    fn a_supply_after_a_cancel_and_its_sibling_pass_under_pinned_roots() {
        for name in [
            "h2-put-cancelled-takes-no-fragment",
            "h2-put-uncancelled-takes-each-fragment",
        ] {
            let history = HISTORIES.iter().find(|h| h.name == name).expect(name);
            assert_eq!(history.expect, Expect::Pass, "{name}");
            for root in [1, 250, 500] {
                ends_as_declared_at(history, root);
            }
        }
    }

    /// The control of the supply after a cancel ends in its violation and
    /// replays equal under the same three roots.
    #[test]
    fn a_supply_after_a_cancel_judged_accepted_fails_custody_under_pinned_roots() {
        let name = "h2-put-cancelled-judged-accepted";
        let history = HISTORIES.iter().find(|h| h.name == name).expect(name);
        assert_eq!(
            history.expect,
            Expect::Violation(
                crate::oracle::Obligation::Custody,
                "a source slot was taken after the attempt's result or cancel",
            ),
            "{name}"
        );
        for root in [1, 250, 500] {
            ends_as_declared_at(history, root);
        }
    }

    /// A fragment offered at the fragment count is refused by its index under
    /// three pinned roots, and the upload publishes with and without the
    /// offer. Each history declares `History` alone, the obligation its
    /// script's judgments fail: the offer's rule in the history that makes
    /// the offer, and `put_published` in both. Passing requires completion:
    /// a run that a refused supply holds at its step until a limit records
    /// no failure, so each run must also end as declared and replay equal.
    #[test]
    fn a_supply_past_the_manifest_is_refused_at_pinned_roots() {
        for name in ["h1-put-past-manifest", "h1-put-past-manifest-unoffered"] {
            let history = HISTORIES.iter().find(|h| h.name == name).expect(name);
            assert_eq!(history.expect, Expect::Pass, "{name}");
            assert_eq!(
                history.obligations,
                &[crate::oracle::Obligation::History],
                "{name}"
            );
            for root in [1, 250, 500] {
                assert_eq!(first_failure(name, root), None, "{name} under {root}");
                ends_as_declared_at(history, root);
            }
        }
    }

    /// The control of the supply past the manifest ends in its violation
    /// and replays equal under the same three roots.
    #[test]
    fn a_supply_past_the_manifest_judged_accepted_fails_history_under_pinned_roots() {
        let name = "h1-put-past-manifest-judged-accepted";
        let history = HISTORIES.iter().find(|h| h.name == name).expect(name);
        assert_eq!(
            history.expect,
            Expect::Violation(
                crate::oracle::Obligation::History,
                "a source slot named a fragment beyond the attempt's manifest",
            ),
            "{name}"
        );
        for root in [1, 250, 500] {
            ends_as_declared_at(history, root);
        }
    }

    /// The successor history and its counterpart beside a live predecessor
    /// end as declared and replay equal at the pinned roots. Passing
    /// requires completion: a run that a refused GET holds at its step until
    /// a limit records no failure.
    #[test]
    fn the_successor_histories_pass_at_pinned_roots() {
        for name in ["h2-get", "h2-get-beside"] {
            let history = HISTORIES.iter().find(|h| h.name == name).expect(name);
            assert_eq!(history.expect, Expect::Pass, "{name}");
            for root in [1, 250, 500] {
                ends_as_declared_at(history, root);
            }
        }
    }

    /// The controls of the GET's and the upload's successor identity check
    /// end in the violation and replay equal under the same three roots.
    #[test]
    fn a_successor_judged_under_its_predecessors_identity_fails_under_pinned_roots() {
        for name in ["h2-get-stale", "h2-put-stale"] {
            let history = HISTORIES.iter().find(|h| h.name == name).expect(name);
            assert_eq!(
                history.expect,
                Expect::Violation(
                    crate::oracle::Obligation::History,
                    "a successor took its predecessor's wire identity",
                ),
                "{name}"
            );
            for root in [1, 250, 500] {
                ends_as_declared_at(history, root);
            }
        }
    }

    /// The upload's successor passes under the same three roots with its
    /// wire identity read from its frames' ID.
    #[test]
    fn an_upload_successor_passes_under_pinned_roots() {
        let name = "h2-put";
        let history = HISTORIES.iter().find(|h| h.name == name).expect(name);
        assert_eq!(history.expect, Expect::Pass, "{name}");
        for root in [1, 250, 500] {
            ends_as_declared_at(history, root);
        }
    }

    /// The reading refuses an equal or lower generation on the
    /// predecessor's slot and accepts a higher generation there and any
    /// generation on another slot.
    #[test]
    fn the_reading_refuses_a_reused_identity_on_one_slot_only() {
        let wire =
            |slot: u64, generation: u64| super::RequestId::from_wire(slot << 48 | generation);
        let old = wire(3, 7);
        let verdicts = [wire(3, 7), wire(3, 6), wire(3, 8), wire(4, 7), wire(4, 0)]
            .map(|new| super::took_identity(old, new));
        assert_eq!(verdicts, [true, true, false, false, false]);
    }

    /// Every write command the volume binds for an upload names the serial the
    /// client holds for it, under three pinned roots, for an upload of one
    /// fragment and of three: each root ends with the declared pass and
    /// replays equal. Passing requires completion: a run that a limit stops
    /// at a waiting step records no failure.
    #[test]
    fn an_uploads_write_commands_name_the_clients_serial_at_pinned_roots() {
        for name in ["h1-put-fill-serial", "h1-put-fill-serial-long"] {
            let history = HISTORIES.iter().find(|h| h.name == name).expect(name);
            assert_eq!(history.expect, Expect::Pass, "{name}");
            for root in [1, 250, 500] {
                ends_as_declared_at(history, root);
            }
        }
    }

    /// The control of the serial check ends in its violation and replays
    /// equal under the same three roots.
    #[test]
    fn an_uploads_write_commands_judged_under_another_serial_fail_history_under_pinned_roots() {
        let name = "h1-put-fill-serial-judged-foreign";
        let history = HISTORIES.iter().find(|h| h.name == name).expect(name);
        assert_eq!(
            history.expect,
            Expect::Violation(
                crate::oracle::Obligation::History,
                "the rows of one attempt name two serials",
            ),
            "{name}"
        );
        for root in [1, 250, 500] {
            ends_as_declared_at(history, root);
        }
    }

    /// A supply of a fragment the receipt base passed is refused by its index
    /// under three pinned roots, and the upload publishes with and without
    /// that supply. Each run ends as its history declares and replays
    /// equal, so a run a limit stopped fails here, and the control of the
    /// judgment ends in its violation under the same roots.
    #[test]
    fn a_supply_below_the_receipt_base_is_refused_at_pinned_roots() {
        for name in [
            "h1-put-below-base",
            "h1-put-below-base-unrepeated",
            "h1-put-below-base-judged-at-base",
        ] {
            let history = HISTORIES.iter().find(|h| h.name == name).expect(name);
            for root in [1, 250, 500] {
                ends_as_declared_at(history, root);
            }
        }
    }

    /// A second supply of a fragment the upload still holds is refused by its
    /// index under three pinned roots, and one source slot holds the fragment
    /// with and without that supply. Each run ends as its history declares
    /// and replays equal, so a run a limit stopped fails here, and the two
    /// controls of the judgment, one for the answer to the second supply and
    /// one for the slot count, end in their violation under the same roots.
    #[test]
    fn a_second_supply_of_a_held_fragment_is_refused_at_pinned_roots() {
        for name in [
            "h1-put-twice-supplied",
            "h1-put-once-supplied",
            "h1-put-twice-supplied-judged-accepted",
            "h1-put-once-supplied-held-in-two-slots",
        ] {
            let history = HISTORIES.iter().find(|h| h.name == name).expect(name);
            for root in [1, 250, 500] {
                ends_as_declared_at(history, root);
            }
        }
    }

    /// A fragment supplied before the owner's READY is refused under three
    /// pinned roots, and the fragment is taken under the owner's grant with
    /// and without the early supply.
    /// Passing requires completion: a run that a limit stops before its
    /// script ends records no failure either, so each run must also end as
    /// its history declares and replay to an equal digest.
    #[test]
    fn a_supply_before_ready_is_refused_at_pinned_roots() {
        for name in ["h1-put-before-ready", "h1-put-after-ready"] {
            let history = HISTORIES.iter().find(|h| h.name == name).expect(name);
            assert_eq!(history.expect, Expect::Pass, "{name}");
            for root in [1, 250, 500] {
                assert_eq!(first_failure(name, root), None, "{name} under {root}");
                ends_as_declared_at(history, root);
            }
        }
    }

    /// The two controls of the supply before READY end in their violation
    /// and replay equal under the same three roots.
    #[test]
    fn a_supply_before_ready_judged_out_of_order_fails_history_under_pinned_roots() {
        for name in [
            "h1-put-before-ready-judged-accepted",
            "h1-put-after-ready-judged-ungranted",
        ] {
            let history = HISTORIES.iter().find(|h| h.name == name).expect(name);
            assert_eq!(
                history.expect,
                Expect::Violation(
                    crate::oracle::Obligation::History,
                    "the attempt's phases are out of order",
                ),
                "{name}"
            );
            for root in [1, 250, 500] {
                ends_as_declared_at(history, root);
            }
        }
    }

    /// A GET of a published replacement of one fragment, and of three, hands
    /// out fragments that each name the published allocation under three
    /// pinned roots. Passing requires completion: a run whose GET a limit
    /// stops undecided records no failure, so each run must also end as
    /// declared and replay equal.
    #[test]
    fn a_get_names_its_allocation_at_pinned_roots() {
        for name in [
            "h1-get-names-its-allocation",
            "h1-get-long-names-its-allocation",
        ] {
            let history = HISTORIES.iter().find(|h| h.name == name).expect(name);
            assert_eq!(history.expect, Expect::Pass, "{name}");
            for root in [1, 250, 500] {
                assert_eq!(first_failure(name, root), None, "{name} under {root}");
                ends_as_declared_at(history, root);
            }
        }
    }

    /// The control that judges the same fragments by another allocation
    /// word ends in its violation and replays equal under the same three
    /// roots.
    #[test]
    fn a_get_judged_by_another_allocation_fails_bytes_under_pinned_roots() {
        let name = "h1-get-judged-by-another-allocation";
        let history = HISTORIES.iter().find(|h| h.name == name).expect(name);
        assert_eq!(
            history.expect,
            Expect::Violation(
                crate::oracle::Obligation::Bytes,
                "delivered identity differs from the acquired content",
            ),
            "{name}"
        );
        for root in [1, 250, 500] {
            assert_eq!(
                first_failure(name, root),
                history.expect.failure(),
                "{name} under {root}"
            );
            ends_as_declared_at(history, root);
        }
    }

    /// The duplicated-charge control fails through its rule under roots
    /// whose owner had sent the saturating peer no frame when the other
    /// peer's read was judged: its planted charge counts the datagrams the
    /// link duplicated toward the owner, and the saturating GETs the owner
    /// holds by then are among them.
    #[test]
    fn the_duplicated_charge_control_fails_before_the_owner_answers_the_saturating_peer() {
        let control = super::every()
            .find(|history| history.name == "h4-get-duplicated")
            .expect("a listed control");
        assert!(matches!(control.expect, Expect::Violation(..)));
        for root in [1564, 1654, 1801] {
            assert_eq!(
                first_failure(control.name, root),
                control.expect.failure(),
                "{root}"
            );
        }
    }

    /// Each obligation a passing history declares must appear in the
    /// `CHECKS` entry for at least one of its witnesses, in every family
    /// `every` chains.
    #[test]
    fn every_passing_history_activates_the_obligations_it_declares() {
        let passing = super::every().filter(|h| h.expect == Expect::Pass);
        let (mut restarted, mut isolated) = (false, false);
        let mut unwitnessed = Vec::new();
        for history in passing {
            let activated = super::activated(history.witnesses);
            for obligation in history.obligations {
                if !activated.contains(obligation) {
                    unwitnessed.push(format!("{}: {obligation:?}", history.name));
                }
            }
            restarted |= activated.contains(&crate::oracle::Obligation::Restart);
            isolated |= activated.contains(&crate::oracle::Obligation::Isolation);
        }
        assert!(
            unwitnessed.is_empty(),
            "declared obligations with no witnessed check: {unwitnessed:#?}"
        );
        assert!(restarted, "a passing history witnesses its restart check");
        assert!(isolated, "a passing history witnesses its isolation check");
    }

    /// The obligation a control's violation fails is one its own
    /// declaration lists. A control may declare more than the passing
    /// history its script derives from: `h1-get-publish-revoked` declares
    /// `H1_PROGRESS`, while `h1-get` declares `H1`.
    #[test]
    fn every_control_declares_the_obligation_its_violation_fails() {
        let undeclared: Vec<_> = super::every()
            .filter_map(|history| match history.expect {
                Expect::Violation(obligation, _) if !history.obligations.contains(&obligation) => {
                    Some(format!("{}: {obligation:?}", history.name))
                }
                _ => None,
            })
            .collect();
        assert!(
            undeclared.is_empty(),
            "violations of an undeclared obligation: {undeclared:#?}"
        );
    }

    /// The family record pairs `TEST` with each distinct `Expect::Violation`
    /// rule text in `HISTORIES` exactly once.
    #[test]
    fn the_family_record_lists_each_declared_violation_in_full() {
        const RECORD: &str = "composed-custody-histories-hold-their-witnesses-and-replay";
        const TEST: &str =
            "net::world_tests::histories::tests::every_history_ends_as_declared_and_replays_equal";
        let records = crate::net::terminal_tests::OBLIGATIONS["records"]
            .as_array()
            .expect("the catalog's records");
        let record = records
            .iter()
            .find(|record| record["id"] == RECORD)
            .expect("the family's record");
        let mut listed: Vec<&str> = record["controls"]
            .as_array()
            .expect("the record's controls")
            .iter()
            .map(|control| {
                assert_eq!(control["test"], TEST, "{control}");
                control["violation"].as_str().expect("a control's text")
            })
            .collect();
        let mut declared: Vec<&str> = HISTORIES
            .iter()
            .filter_map(|history| match history.expect {
                Expect::Violation(_, rule) => Some(rule),
                _ => None,
            })
            .collect();
        listed.sort_unstable();
        declared.sort_unstable();
        declared.dedup();
        assert_eq!(listed, declared);
    }

    /// Every history is recorded once under its manifest: it ends as it
    /// declares and replays equal. A control's declared end is its named
    /// rule, under its premise, and a falsifier's is unsuccessful, so the one
    /// recording shows each control fails through its named check and each
    /// falsifier ends unsuccessful;
    /// `every_history_records_its_declared_failure` checks which witness or
    /// premise never fired.
    #[test]
    fn every_history_ends_as_declared_and_replays_equal() {
        use crate::oracle::Obligation::{Bytes, Contain, Custody, History, Progress, Resources};
        let killed = [
            (
                "h1-get-stale",
                History,
                "a qualified GET missed the visible version's exact bytes",
            ),
            (
                "h1-get-reused",
                Bytes,
                "the old right returned bytes other than its own version",
            ),
            (
                "h1-get-held-across-other-fills-ended-failed",
                Bytes,
                "the old right ended without its version",
            ),
            (
                "h1-get-held-across-maintenance-ended-failed",
                Bytes,
                "the old right ended without its version",
            ),
            (
                "h1-put-wrong",
                History,
                "a qualified GET missed the visible version's exact bytes",
            ),
            (
                "h2-get-early",
                Custody,
                "a cancel released custody before the read's terminal",
            ),
            (
                "h2-get-stale",
                History,
                "a successor took its predecessor's wire identity",
            ),
            (
                "h2-put-no-effect",
                History,
                "a cancelled upload whose DATA was accepted claimed no effect",
            ),
            (
                "h2-put-stale",
                History,
                "a successor took its predecessor's wire identity",
            ),
            (
                "h2-put-cancelled-judged-accepted",
                Custody,
                "a source slot was taken after the attempt's result or cancel",
            ),
            (
                "h1-put-past-manifest-judged-accepted",
                History,
                "a source slot named a fragment beyond the attempt's manifest",
            ),
            (
                "h1-put-twice-supplied-judged-accepted",
                Custody,
                "an attempt took one fragment into two source slots",
            ),
            (
                "h1-put-once-supplied-held-in-two-slots",
                Custody,
                "an attempt took one fragment into two source slots",
            ),
            (
                "h1-put-fill-serial-judged-foreign",
                History,
                "the rows of one attempt name two serials",
            ),
            (
                "h1-get-judged-by-another-allocation",
                Bytes,
                "delivered identity differs from the acquired content",
            ),
            (
                "h1-put-before-ready-judged-accepted",
                History,
                "the attempt's phases are out of order",
            ),
            (
                "h1-put-after-ready-judged-ungranted",
                History,
                "the attempt's phases are out of order",
            ),
            (
                "h3-get-releasing",
                Custody,
                "a close released DATA the device still held",
            ),
            (
                "h3-get-dropping",
                Custody,
                "a close released DATA the device still held",
            ),
            (
                "h3-get-unreclaimed",
                Resources,
                "a custody domain kept a reference after its proof",
            ),
            (
                "h3-put-releasing",
                Custody,
                "a close released DATA the device still held",
            ),
            (
                "h3-put-acked",
                History,
                "a closed owner settled an upload from its receipt",
            ),
            (
                "h4-get-starved",
                Progress,
                "an eligible peer's GET starved behind a saturated share",
            ),
            (
                "h4-put-starved",
                Progress,
                "an eligible peer's GET starved beside a stalled upload",
            ),
            (
                "h4-put-timed-out",
                Progress,
                "an eligible peer's GET starved beside a stalled upload",
            ),
            (
                "h4-get-duplicated",
                Resources,
                "a peer's charge left its live requests or its share",
            ),
            (
                "h4-get-wrong-peer",
                Resources,
                "a peer's charge left its live requests or its share",
            ),
            (
                "h5-get-releasing",
                Custody,
                "a stop without proof ended custody",
            ),
            (
                "h5-get-failed",
                Custody,
                "a stop without proof ended custody",
            ),
            (
                "h5-put-acked",
                Custody,
                "a stop without proof ended custody",
            ),
            (
                "h5-put-failed",
                Custody,
                "a stop without proof ended custody",
            ),
            (
                "h2-get-handout-judged-missing",
                Contain,
                "a refused read exposed bytes",
            ),
            (
                "h2-get-handout-judged-stale",
                Contain,
                "a failed read exposed bytes outside the verified prefix",
            ),
            (
                "h2-get-handout-judged-short",
                History,
                "a qualified GET missed the visible version's exact bytes",
            ),
            (
                "h1-put-judged-unsupplied",
                History,
                "the upload's result was other than published",
            ),
            (
                "h1-put-below-base-judged-at-base",
                Custody,
                "a source slot took a fragment the receipt base had passed",
            ),
            (
                "h1-get-invalidated-twice",
                History,
                "the invalidation removed no mapping",
            ),
            (
                "h1-get-uninvalidated",
                History,
                "a GET after the acknowledged invalidation saw a removed version",
            ),
            (
                "h1-get-publish-revoked",
                Progress,
                "the replacement never published",
            ),
            (
                "h4-put-judged-at-begin",
                Resources,
                "a stalled upload's request was not charged",
            ),
            (
                "h5-get-reset-unproven",
                Custody,
                "a proven stop kept a command on the device",
            ),
            (
                "h2-get-successor-as-cancelled",
                History,
                "a successor's result came from its predecessor",
            ),
            (
                "h3-get-sent-after-close",
                Custody,
                "a closed owner kept sending",
            ),
            (
                "h5-get-reset-releasing",
                Custody,
                "a device stop ended the links' custody",
            ),
            (
                "h2-get-census-counted-active",
                Resources,
                "a production report disagreed with the independent count",
            ),
            (
                "h2-get-census-charged-twice",
                Resources,
                "a production report disagreed with the independent count",
            ),
            (
                "h2-get-census-left-active",
                Resources,
                "a production report disagreed with the independent count",
            ),
            (
                "h2-get-census-peer-kept",
                Resources,
                "a production report disagreed with the independent count",
            ),
            (
                "h2-get-census-active-again",
                Resources,
                "a production report disagreed with the independent count",
            ),
            (
                "h2-get-census-gone-before-return",
                Resources,
                "a production report disagreed with the independent count",
            ),
            (
                "h2-get-census-completed-left-active",
                Resources,
                "a production report disagreed with the independent count",
            ),
        ];
        for (name, obligation, rule) in killed {
            let declared = HISTORIES.iter().find(|h| h.name == name).expect(name);
            assert_eq!(
                declared.expect,
                Expect::Violation(obligation, rule),
                "{name}"
            );
            assert!(!declared.premise.is_empty(), "{name} declares its premise");
        }
        let falsifiers = [
            "h1-get-unheld",
            "h1-get-one-request",
            "h1-get-reused-unpremised",
            "h5-get-no-read",
            "h5-put-no-read",
            "h2-get-uncancelled",
            "h2-get-census-cancel-unsent",
        ];
        for name in falsifiers {
            let declared = HISTORIES.iter().find(|h| h.name == name).expect(name);
            assert!(matches!(declared.expect, Expect::Unsuccessful(_)), "{name}");
        }
        let controls = HISTORIES
            .iter()
            .filter(|h| h.expect != Expect::Pass)
            .count();
        assert_eq!(controls, killed.len() + falsifiers.len());
        for history in &HISTORIES {
            let manifest = manifest(history.name);
            let bytes = traced(admit(&manifest).expect("admitted"), Vec::new()).sink;
            let loaded = load(&bytes, 1_000_000).expect("a loadable bundle");
            assert_eq!(history.ends_as_declared(&loaded), Ok(()));
            let other = HISTORIES
                .iter()
                .find(|h| h.expect != history.expect)
                .expect("a history declaring another end");
            assert!(other.ends_as_declared(&loaded).is_err(), "{}", history.name);
            assert_eq!(
                replay(&bytes).expect("a replay").0,
                Replayed::Reproduced,
                "{}",
                history.name
            );
        }
    }

    #[test]
    fn every_scenario_history_ends_as_declared_and_replays_equal() {
        for history in super::scenarios() {
            ends_as_declared_at(history, manifest(history.name).root);
        }
    }

    #[test]
    fn every_passing_scenario_history_passes_and_replays_under_pinned_roots() {
        for history in super::scenarios().filter(|h| h.expect == Expect::Pass) {
            for root in [1, 250, 500] {
                ends_as_declared_at(history, root);
            }
        }
    }

    /// A pressured GET ends by its one deadline, with its refusals lost and
    /// with one delivered, under two roots drawn from the 64-bit range.
    #[test]
    fn a_pressured_get_ends_by_its_deadline_under_roots_of_the_64_bit_range() {
        for name in ["pg1-get-refusals-dropped", "pg1-get-refusal-delivered"] {
            let history = super::scenarios().find(|h| h.name == name).expect(name);
            assert_eq!(history.expect, Expect::Pass, "{name}");
            for root in [7_677_221_855_602_090_617, 10_289_227_118_843_548_305] {
                ends_as_declared_at(history, root);
            }
        }
    }

    #[test]
    fn a_scenario_history_a_limit_stops_is_no_pass() {
        let name = "lr1-put-result-late";
        let cut = manifest(name).with("turns", 8);
        let bytes = traced(admit(&cut).expect("admitted"), Vec::new()).sink;
        let loaded = load(&bytes, cut.capacity().records()).expect("a loadable bundle");
        assert_eq!(loaded.violation, None);
        assert!(
            matches!(
                loaded.terminal,
                Terminal::Complete {
                    outcome: Outcome::Inconclusive,
                    ..
                }
            ),
            "{:?}",
            loaded.terminal
        );
        let history = super::scenarios().find(|h| h.name == name).expect(name);
        assert_eq!(history.expect, Expect::Pass);
        assert!(history.ends_as_declared(&loaded).is_err());
    }

    #[test]
    fn a_rule_that_shares_the_declared_rule_s_recorded_bytes_ends_as_no_declaration() {
        use super::super::super::observe::Failure;
        use super::super::bundle::{IDENTITY, Site, failure_code, identity_event};
        const LOST: &str = "a retained entry outside every damage set was lost on host loss";
        const UNSERVED: &str =
            "a retained entry outside every damage set was never served after host loss";
        let name = "h1-get-stale";
        let history = HISTORIES.iter().find(|h| h.name == name).expect(name);
        let Expect::Violation(obligation, _) = history.expect else {
            panic!("{name} declares a violation");
        };
        let (_, mut loaded) = recorded(name, manifest(name).root);
        assert_eq!(history.ends_as_declared(&loaded), Ok(()));
        let lost = Failure::Violation(obligation, rule!(LOST));
        assert_eq!(
            failure_code(&lost),
            failure_code(&Failure::Violation(obligation, rule!(UNSERVED))),
            "premise: the two rules share the bytes a violation record keeps"
        );
        loaded.violation = Some(failure_code(&lost));
        let identity = loaded
            .events
            .iter_mut()
            .rev()
            .find(|event| event.kind == IDENTITY)
            .expect("the recorded identity");
        let site = identity.payload[4];
        identity.payload = identity_event(&lost, Site::Run).payload;
        identity.payload[4] = site;
        let declared = |rule| super::History {
            expect: Expect::Violation(obligation, rule),
            ..*history
        };
        assert_eq!(declared(LOST).ends_as_declared(&loaded), Ok(()));
        assert!(declared(UNSERVED).ends_as_declared(&loaded).is_err());
    }

    #[test]
    fn every_scenario_control_fails_through_its_named_check() {
        use crate::oracle::Obligation::{
            Bytes, Contain, Custody, History, Isolation, Progress, Resources,
        };
        let killed = [
            (
                "rc1-put-receipt-as-publication",
                History,
                "an upload claimed publication without a delivered RESULT",
            ),
            (
                "rc1-put-unknown-as-published",
                History,
                "an upload claimed publication without a delivered RESULT",
            ),
            (
                "rc1-put-counted-result-as-published",
                History,
                "an upload claimed publication without a delivered RESULT",
            ),
            (
                "ng1-put-cancel-moved-the-slot",
                Contain,
                "a PUT frame naming a GET changed more than its counter",
            ),
            (
                "ng1-no-frame-counted",
                Contain,
                "a PUT frame naming a GET changed more than its counter",
            ),
            (
                "so1-put-result-lost-as-not-started",
                History,
                "an attempt that did not publish published",
            ),
            (
                "so1-put-result-lost-as-published",
                History,
                "an upload claimed publication without a delivered RESULT",
            ),
            (
                "so1-put-result-delivered-as-unknown",
                History,
                "the upload's result was other than published",
            ),
            (
                "pg1-get-undecided-past-deadline",
                Resources,
                "a pressured request outlived its one deadline",
            ),
            (
                "pg1-get-refusal-delivered-untyped",
                Resources,
                "a GET past the share ended without a typed pressure outcome",
            ),
            (
                "lr1-put-late-as-published",
                History,
                "a timed-out upload claimed publication before its RESULT",
            ),
            (
                "lr1-put-late-as-no-effect",
                History,
                "a timed-out upload claimed no effect after its DATA reached the owner",
            ),
            (
                "lr1-put-in-time-unpublished",
                History,
                "the upload's result was other than published",
            ),
            (
                "lr1-put-in-time-uncounted",
                History,
                "an upload claimed publication without a delivered RESULT",
            ),
            (
                "de1-publish-below-judged-reached",
                History,
                "a publication at or past its deadline",
            ),
            (
                "cr1-get-uncancelled-released",
                Custody,
                "a cancel released custody before the read's terminal",
            ),
            (
                "cr1-get-uncancelled-failed-read",
                Bytes,
                "the old right ended without its version",
            ),
            (
                "cr1-get-on-the-slot-of-a-cancelled-get-judged-after-a-send",
                History,
                "a cancelled GET's read end sent a frame or changed its successor",
            ),
            (
                "ex1-get-below-judged-at-the-expiry",
                History,
                "a GET at its expiry sample served the version",
            ),
            (
                "ex1-get-at-judged-below-the-expiry",
                Bytes,
                "a sample below the deadline missed the live version",
            ),
            (
                "fs1-get-capped-late",
                Resources,
                "a GET past a peer's share outlived its one deadline",
            ),
            (
                "fs1-get-capped-read-complete",
                Resources,
                "a GET past a peer's share ended without a typed pressure outcome",
            ),
            (
                "fs1-b-uncharged",
                Resources,
                "a retained GET left its peer's share before its release",
            ),
            (
                "fs1-b-late",
                Progress,
                "an eligible peer's GET starved behind a saturated share",
            ),
            (
                "fs1-wrong-peer",
                Resources,
                "a peer's share was charged with another peer's work",
            ),
            (
                "ss1-open-share-peer-late",
                Progress,
                "an eligible peer's GET starved behind a saturated share",
            ),
            (
                "ss1-open-share-get-read-as-refused",
                Progress,
                "an eligible peer's GET starved behind a saturated share",
            ),
            (
                "ss2-three-commands-peer-late",
                Progress,
                "an eligible peer's GET starved behind a saturated share",
            ),
            (
                "ss2-three-commands-trader-read-as-missing",
                Resources,
                "a healed saturated GET missed its exact bytes",
            ),
            (
                "ss2-three-commands-trader-read-altered",
                Resources,
                "a healed saturated GET missed its exact bytes",
            ),
            (
                "ss2-three-commands-peer-read-altered",
                Bytes,
                "a complete read returned bytes other than the label's content",
            ),
            (
                "ss2-three-commands-peer-late-read-altered",
                Bytes,
                "a complete read returned bytes other than the label's content",
            ),
            (
                "ss2-three-commands-trader-read-corrupted",
                Bytes,
                "a complete read returned bytes other than the label's content",
            ),
            (
                "ss2-one-command-trader-read-corrupted-at-exit",
                Bytes,
                "a complete read returned bytes other than the label's content",
            ),
            (
                "ss1-open-share-get-past-read-as-missing",
                Resources,
                "a healed saturated GET missed its exact bytes",
            ),
            (
                "lw1-accepted-turn-judged-as-bound",
                Progress,
                "a write command went to a peer at its share while a peer below its share waited",
            ),
            (
                "rt1-get-judged-uncharged",
                Resources,
                "a retained GET left its peer's share before its release",
            ),
            (
                "dc1-get-drained-judged-charged",
                Resources,
                "a peer's charge left its live requests or its share",
            ),
            (
                "dc1-get-held-judged-dropped",
                Custody,
                "a displacement dropped the old session's live charges",
            ),
            (
                "hp1-get-with-the-pool-still-held",
                Progress,
                "unrelated work stalled or read bytes outside the visible versions",
            ),
            (
                "ro1-cancel-across-an-owner-restart-judged-as-sent",
                Isolation,
                "a lost session's CANCEL was sent under its successor",
            ),
            (
                "sc1-get-past-share-judged-admitted",
                Resources,
                "a peer's charge left its live requests or its share",
            ),
            (
                "sc1-get-share-judged-uncharged",
                Resources,
                "a peer's charge left its live requests or its share",
            ),
            (
                "sc1-get-past-share-judged-admitted-uncharged",
                Resources,
                "a peer's charge left its live requests or its share",
            ),
            (
                "pc1-get-and-upload-judged-on-the-other-peer",
                Resources,
                "a peer's share was charged with another peer's work",
            ),
            (
                "pc1-get-beside-one-judged-late",
                Progress,
                "an eligible peer's GET starved behind a saturated share",
            ),
            (
                "pc1-get-beside-one-judged-late-after-a",
                Progress,
                "an eligible peer's GET starved behind a saturated share",
            ),
            (
                "pc1-get-beside-one-read-held",
                Progress,
                "an eligible peer's GET starved behind a saturated share",
            ),
            (
                "rk1-get-after-a-rekey-judged-late",
                Progress,
                "a healed request stalled past its bound",
            ),
            (
                "rk1-get-after-a-rekey-judged-past-its-turns",
                Progress,
                "a healed request stalled past its bound",
            ),
            (
                "rk1-get-with-keys-kept-judged-as-rekeyed",
                Progress,
                "a healed request settled without its update",
            ),
            (
                "rk1-get-with-keys-kept-read-altered",
                History,
                "a qualified GET missed the visible version's exact bytes",
            ),
            (
                "rk1-get-with-keys-kept-read-incomplete",
                History,
                "a qualified GET missed the visible version's exact bytes",
            ),
            (
                "rf1-get-refused-judged-as-readmitted",
                Resources,
                "a settled GET's row held an admitted request",
            ),
            (
                "rf1-get-refused-judged-unsettled",
                Resources,
                "a refused GET's wire identity stayed unsettled",
            ),
            (
                "gr1-get-refused-for-its-grant-judged-as-admitted",
                Resources,
                "a settled GET's row held an admitted request",
            ),
            (
                "gr1-get-refused-for-its-grant-judged-unsettled",
                Resources,
                "a refused GET's wire identity stayed unsettled",
            ),
            (
                "df2-put-unsupplied-judged-past-its-wait",
                Resources,
                "a deferred upload outlived its one deadline",
            ),
            (
                "df1-put-unsupplied-judged-not-started",
                History,
                "a deferred upload ended with an outcome its deadline cannot give",
            ),
            (
                "mf1-get-middle-data-dropped-read-altered",
                Bytes,
                "a complete read returned bytes other than the label's content",
            ),
            (
                "mf1-get-middle-data-dropped-read-as-resident",
                History,
                "a qualified GET missed the visible version's exact bytes",
            ),
            (
                "ct1-reads-in-sequence-second-read-altered",
                Bytes,
                "a complete read returned bytes other than the label's content",
            ),
            (
                "ct1-reads-in-sequence-second-token-read-as-first",
                Custody,
                "an exclusive custodian retook an incarnation it had returned",
            ),
            (
                "ca1-get-behind-its-cancel-judged-as-admitted",
                Resources,
                "a settled GET's row held an admitted request",
            ),
            (
                "ca1-get-ahead-of-its-cancel-judged-with-its-read-held",
                Resources,
                "a settled GET's row held an admitted request",
            ),
        ];
        let unsuccessful = [
            (
                "ss1-get-beside-a-drained-share",
                "saturating reads held at the peer's read",
            ),
            (
                "ss2-peer-read-submitted-as-waiting",
                "the peer's read waited for the command",
            ),
            (
                "ro1-cancel-ahead-of-the-handshake",
                "the cancel's poll activated a session",
            ),
            (
                "ro1-cancel-across-a-renumbered-restart-judged-as-same",
                "the session took the lost one's epoch",
            ),
            (
                "ro1-cancel-across-an-owner-restart-judged-as-renumbered",
                "the session took another epoch",
            ),
            (
                "ro1-cancel-repeated-across-an-owner-restart",
                "the activating poll handed a frame out",
            ),
            (
                "ss2-three-commands-trader-read-as-refused",
                "a terminal met the next GET at the owner",
            ),
            (
                "ss2-one-command-trade-unsent",
                "a terminal met the next GET at the owner",
            ),
            (
                "ss2-one-command-trader-read-as-refused-at-exit",
                "a terminal met the next GET at the owner",
            ),
            (
                "ss2-one-command-peer-wait-read-as-uncounted",
                "the peer's read waited for the command",
            ),
            (
                "ss2-one-command-peer-read-as-submitted",
                "the peer's read took a free command",
            ),
            (
                "ss2-three-commands-peer-wait-read-as-counted",
                "the peer's read waited for the command",
            ),
            (
                "ss2-one-command-trader-read-as-undecided-at-exit",
                "a trader decided at the exit",
            ),
            (
                "ss2-one-command-trades-stalled",
                "a terminal met the next GET at the owner",
            ),
            (
                "gr1-get-inside-its-window-judged-as-refused",
                "the owner refused the first GET",
            ),
            (
                "gr1-get-refused-for-its-grant-judged-as-inside",
                "the owner admitted the first GET",
            ),
            (
                "gr1-get-refused-for-its-grant-sent-once",
                "the owner's serve core took both GETs",
            ),
            (
                "sc1-get-share-held-get-ended",
                "the peer's share was full at the owner",
            ),
            (
                "sc1-get-share-held-read-ended",
                "the peer's share was full at the owner",
            ),
            (
                "ca1-get-behind-its-cancel-judged-unnamed",
                "the slot's watermark names the GET",
            ),
            (
                "ca1-get-ahead-of-its-cancel-judged-as-behind",
                "the GET landed behind its CANCEL",
            ),
            (
                "ca1-get-behind-its-cancel-judged-as-ahead",
                "the GET landed ahead of its CANCEL",
            ),
        ];
        let controls: Vec<_> = super::scenarios()
            .filter(|h| h.expect != Expect::Pass)
            .collect();
        assert_eq!(controls.len(), killed.len() + unsuccessful.len());
        let declared = killed
            .map(|(name, obligation, rule)| (name, Expect::Violation(obligation, rule)))
            .into_iter()
            .chain(unsuccessful.map(|(name, witness)| (name, Expect::Unsuccessful(witness))));
        for (name, expect) in declared {
            let control = controls.iter().find(|h| h.name == name).expect(name);
            assert_eq!(control.expect, expect, "{name}");
            assert!(!control.premise.is_empty(), "{name} declares its premise");
            assert_eq!(first_failure(name, 3), expect.failure(), "{name}");
        }
    }

    mod old_right_beside_other_fills {
        use crate::oracle::Obligation::Bytes;

        use super::super::old_rights::ENDED_SHORT;
        use super::super::{
            Expect, Failure, H1_GET_MAINTAINED, HISTORIES, MAINTENANCE_RAN, Mixed, Step,
            maintained, maintenance_passed, named, release_reads, replaced, step,
        };
        use super::{ended_of, ends_as_declared_at};

        const NAMES: [&str; 2] = [
            "h1-get-held-across-other-fills",
            "h1-get-held-across-maintenance",
        ];

        /// Each history's control, whose old GET the client ends before its
        /// read is released.
        const CONTROLS: [&str; 2] = [
            "h1-get-held-across-other-fills-ended-failed",
            "h1-get-held-across-maintenance-ended-failed",
        ];

        /// Both histories declare a pass and end in it at four pinned roots.
        /// Each recording's pass needs the run's end at its goal, no first
        /// failure and a passing audit of the links and the device, and the
        /// recording replays to an equal digest. At root 21 the store never
        /// refuses a fill, so the fills of other keys end at their bound.
        #[test]
        fn both_histories_pass_at_pinned_roots() {
            for name in NAMES {
                let history = HISTORIES.iter().find(|h| h.name == name).expect(name);
                assert_eq!(history.expect, Expect::Pass, "{name}");
                for root in [1, 21, 250, 500] {
                    ends_as_declared_at(history, root);
                }
            }
        }

        /// The owner's count of maintenance calls is kept again as the step
        /// runs, so the step reads no call since the count it compares with.
        fn maintained_with_no_call_counted(world: &mut Mixed<'_, '_, '_>, now: u64) -> u64 {
            world.history.kept = world.scene.owner.report().maintained;
            maintained(world, now)
        }

        /// The history releases the old read ahead of the premise.
        fn maintained_after_the_release(world: &mut Mixed<'_, '_, '_>, now: u64) -> u64 {
            release_reads(world, now);
            maintained(world, now)
        }

        /// The GET client ends the old GET ahead of the premise.
        fn maintained_after_the_get_ended(world: &mut Mixed<'_, '_, '_>, now: u64) -> u64 {
            let id = world.gets[1].as_ref().expect("the old GET").id;
            world.scene.clients[1].cancel(id);
            maintained(world, now)
        }

        const NO_CALL_COUNTED: [Step; 9] = replaced(
            H1_GET_MAINTAINED,
            "maintenance",
            step(
                "maintenance-uncounted",
                maintenance_passed,
                maintained_with_no_call_counted,
            ),
        );
        const READ_RELEASED: [Step; 9] = replaced(
            H1_GET_MAINTAINED,
            "maintenance",
            step(
                "maintenance-after-release",
                maintenance_passed,
                maintained_after_the_release,
            ),
        );
        const GET_ENDED: [Step; 9] = replaced(
            H1_GET_MAINTAINED,
            "maintenance",
            step(
                "maintenance-after-the-get-ended",
                maintenance_passed,
                maintained_after_the_get_ended,
            ),
        );

        /// The premise of the maintenance step needs each of its three
        /// conditions: a maintenance call the owner's report counted since
        /// the invalidation, the old read still held by the history, and the
        /// old GET undecided. With one of them unmet and the other two as the
        /// history leaves them, the run ends unsuccessful under the premise,
        /// at the four pinned roots.
        #[test]
        fn the_maintenance_premise_stays_unformed_with_one_condition_unmet() {
            let scripts: [(&str, &'static [Step]); 3] = [
                ("no call counted", &NO_CALL_COUNTED),
                ("the read released", &READ_RELEASED),
                ("the old GET ended", &GET_ENDED),
            ];
            for (unmet, script) in scripts {
                for root in [1, 21, 250, 500] {
                    let (profile, mut plan, goal) = named(NAMES[1], root).expect(NAMES[1]);
                    plan.script = script;
                    assert_eq!(
                        ended_of((profile, plan, goal)).1,
                        Some(Failure::Unsuccessful(MAINTENANCE_RAN)),
                        "{unmet} at {root}"
                    );
                }
            }
        }

        /// An old GET that ends `Failed` with no byte fails each history's
        /// step `old-right` through the rule of the old right's version, at
        /// the same four roots, and each recording replays equal.
        #[test]
        fn an_old_get_that_ends_failed_fails_both_histories_at_pinned_roots() {
            for name in CONTROLS {
                let history = HISTORIES.iter().find(|h| h.name == name).expect(name);
                assert_eq!(
                    history.expect,
                    Expect::Violation(Bytes, ENDED_SHORT),
                    "{name}"
                );
                for root in [1, 21, 250, 500] {
                    ends_as_declared_at(history, root);
                }
            }
        }
    }
}
