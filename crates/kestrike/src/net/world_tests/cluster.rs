//! The generated cluster world: several production owners, each with its
//! own storage, device and two links, and two logical clients, each one
//! request driver that holds a session with every owner, all driven by one
//! turn controller from one chooser.
//!
//! A profile in [`PROFILES`] declares ranges, and the run's root draws the
//! topology inside them before any owner starts: the owner count, the key
//! count and the hot key. The swarm family's root also selects the shape
//! itself, as [`swarm`] describes. Every key routes to one owner by the declared
//! contract `key % owners`. A logical client is the request driver the
//! hardware runs, over the test transport that joins its link to each
//! owner: its endpoint `i` is owner `i`, its slot `i` declares the shard
//! owner `i` announces, it opens every session itself and it routes each
//! key by the key function the run gives both drivers, the contract's
//! [`key_number`]. The controller turns each driver by one candidate of
//! its client. Logical client 0 uploads and both clients
//! read, so competing GETs and PUTs meet on shared keys, and each client's
//! requests cross owners as the keys they name route.
//!
//! A profile stands its partitions on the fixture's geometry, or names an
//! attach shape: each partition's storage then holds the shape's members
//! over room for whole extents, its stand's buffers, device and command
//! table the shape's buffer length and depth, and the stand's attach
//! requires the shape's own admission, the one a serving gate asks.
//!
//! A run alternates fault phases and healthy phases on one retained world.
//! The drivers open their sessions in the run, from their first turns, and
//! the first fault phase issues its first operation once each client has
//! held a session with every owner, so its operations are drawn from every
//! partition and both clients; a session that ends later holds no
//! operation back but its own partition's.
//! A fault phase turns on the profile's link faults, device faults and
//! delayed transmit returns and issues its budget of generated operations,
//! each selected by the chooser among the operations valid in the current
//! state; a hot key's operations take more candidate slots. A device fault
//! makes a write or read command report an I/O error after it moved no
//! byte, or, as a torn write or a partial read, after it moved a prefix of
//! whole sectors, so the upload that wrote it ends unpublished and the GET
//! that read it ends with no complete object. The phase ends as its last
//! operation is issued, or, when the profile sustains its faults, once the
//! outcome of every GET and upload it issued was also collected; an
//! invalidate it issued through a driver can end behind the heal. The healthy
//! phase that follows turns the faults off and drains every outstanding
//! operation: it waits until the outcome of every GET and upload was
//! collected, the terminal of every invalidate a driver accepted was
//! collected, no owner holds an active or draining request and no link
//! holds a device reference. It then probes every owner: client 0
//! publishes a fresh version
//! of a key the owner holds and the other client must read exactly that
//! version. An owner whose storage stopped its fills behind a failed write
//! refuses that upload with `StoragePressure`. The refusal counts as the
//! probed owner's where the endpoint whose reply decided the upload is
//! that owner, and the other client's read then credits the probe by one
//! of two answers alone: a complete read that passed every check at the
//! probed owner, or a miss that the reply of the probed owner decided, as
//! the read's terminal names the deciding endpoint. A probe's miss that
//! another endpoint decided is the routing rule's violation, and one
//! whose terminal names no endpoint is no owner's answer and fails
//! nothing; neither credits the probe. A
//! client keeps an upload's source slot while a link holds a device
//! reference to it, and its driver retires an ended request in a turn of
//! its own. The judgment of a probed owner asks each driver whether every
//! collected GET, upload and invalidate left its table, an invalidate's
//! entry that stands counting as an unretired request does, and asks the
//! engines themselves:
//! each client's engine at that owner for a live request and a receive
//! reservation, and client 0's for an upload and a source slot. The
//! healthy drain collects each tracked invalidate ahead of the phase's
//! first probe, each collected handle is held for its owner's judgment of
//! that phase, and a handle that a partition collects behind its owner's
//! judgment waits for the next phase's judgment, with none behind the
//! last. An entry
//! that left a driver's table says nothing of a slot its engine holds. So
//! once the owner's links hold no reference, an engine's request or
//! reservation, a source slot or an upload that stands with every request
//! retired fails the judgment at once, and behind the wait of
//! [`RETIRE_WAIT_US`] that an unretired request gets for those turns, no
//! unretired request and none of those may remain. A probe that fails three
//! times, or a healed owner that keeps finished work's resources, ends the
//! run unsuccessful.
//!
//! The drivers send each key's operations to the owner their key function
//! names, which is the owner the checker's contract names; the wrong-owner
//! control gives them a function that sends key 0's to the next owner. The
//! checker takes the owner that decided an operation from the driver's
//! report of the endpoint whose reply decided it. A read that did not end
//! complete and whose terminal
//! names no such endpoint is judged under the endpoint whose engine
//! handed it bytes, or, with neither, under the partition that tracks it.
//! Each endpoint is read at its full width: a number that no owner of the
//! run has names no owner, and a GET whose terminal names another
//! endpoint than the one whose engine handed it bytes, by the driver's
//! mark of its own takes, is judged under no owner. So is a complete
//! read of an object that holds a byte where no mark of a take names
//! the one endpoint that handed it its fragments, whatever endpoint its
//! terminal names: the mark stands with the record of the fragments'
//! bytes and without it. Such a GET could
//! read no upload, and where it ended complete it fails the routing
//! rule. The turn's record holds the endpoint as the terminal gives it,
//! and names no owner where a complete read or a publication names none.
//! A complete read, a publication or an
//! acknowledged INVALIDATE that another owner than the contract names for
//! its key decided, or whose terminal names no owner of the run, fails the
//! routing rule where its terminal is collected, and raises no floor and
//! earns no count. A publication counts only under a terminal that holds
//! its admission and carries no status, which a failed put's alone does,
//! and an acknowledgment only under one that holds its admission, the
//! turn in which a transport took the INVALIDATE: a terminal that reads
//! either without them, and an invalidate's terminal that reads an ending
//! a driver writes for no invalidate, earns nothing and ends the run
//! unsuccessful under [`UNSHOWN`]. A complete read and a publication are held to the
//! contract's owner by two comparisons in one order: the owner the upload
//! was sent to, as the checker recorded it, first, and the endpoint the
//! terminal names second. A publication whose upload the checker holds
//! no record of fails the first. The checker keeps, beside the run's first
//! failure and outside the trace, which of the two raised the rule's
//! violation and at which judgment ([`Checker::raised`]). Every uploaded
//! object's
//! bytes name its key, version and
//! the owner it was sent to, and the checker matches each completed GET
//! against the uploads it recorded. A complete GET whose bytes are not
//! exactly one upload of its key at its uploaded length, an incomplete GET
//! whose exposed bytes are not a prefix of one such upload, a read of an
//! upload its owner reported as not published, a key served from an owner
//! the contract does not name, or a version older than the newest
//! publication collected or read before the GET was issued, or one an
//! invalidation completed before the GET was issued removed, is a
//! violation. NOT KEPT for a read that did not end complete: the routing
//! rule is raised at a complete read and at a probe's miss. A generated
//! GET's miss that another owner's reply decided counts as a miss, and
//! an incomplete GET whose bytes another owner handed it fails the rule
//! on bytes of a version or owner it could not read. So are an incomplete GET that exposed no bytes; an owner
//! whose index binds a version it reported as not published, one an
//! invalidation removed, one its acknowledged INVALIDATE covers, one
//! older than a publication of the key at that
//! owner, or another version than a publication it reports; a removal
//! report that disagrees with the owner's index; and a report that a
//! version an invalidation removed was not published. Each owner's stopped
//! boundaries, and its state once the run ends, also run the registry and
//! media check every mixed run uses. A control profile whose run records
//! no failure ends as [`unmet`] names: unsuccessful under [`NO_EFFECT`]
//! when it finished before its plant did what a rule forbids, and under
//! [`UNSEEN`] when the plant did and no check failed.
//!
//! A profile may rest the world idle for a virtual gap between a healthy
//! phase and the next fault phase, and cuts a reporting window every
//! `window` phases and at its last phase, in the middle of a fault phase
//! while operations are outstanding, so a phase count `window` does not
//! divide ends in a shorter final window. When the profile compacts, no
//! check failed and every audit passed, the cut retires each key's uploads
//! below its floor, every outstanding GET's floor and every upload whose
//! outcome is still to be reported, and the registry content of those
//! uploads. A GET issued since, or still outstanding, legally returns only
//! a retained version, so a GET that returns a retired version is still a
//! stale read, and every pending outcome report still finds its upload.
//!
//! A GET with outcome `Missing`, `Pressure` or `Failed` exposes zero bytes.
//! A driver's terminal carries a complete object alone and names `Failed`
//! and `Incomplete` alike, so the checker takes two things from the
//! driver in test builds, each kept apart from the other where the
//! driver's own step makes it: the outcome the engine gave the GET, which
//! stands with the GET's operation as the step read it ahead of the
//! terminal, and the bytes of the fragments the step took, which the
//! driver's test record holds. It judges a GET whose terminal an engine's
//! outcome supplied under that outcome against those bytes. A GET whose
//! terminal the driver wrote with no outcome of an engine, at its
//! deadline or by the caller's cancel, is named the driver's
//! ([`Ended::Driver`]): the checker
//! makes no outcome up for it, and holds the bytes its steps took, if
//! any, to a prefix of one upload the GET could read. A GET that no
//! endpoint of its slot admitted ([`Ended::Unadmitted`]) is held apart
//! from those: no step of it ran at an engine, so a byte or the mark of
//! a take under it fails as a byte does under an outcome that hands none
//! out. Each of these endings, and the driver's refusal of an object an
//! engine completed, counts only where its cause stands: the cancel is
//! the one the GET's issuer asked for, the deadline is the one the GET
//! was submitted with, neither terminal names an endpoint, since no
//! reply of an owner decided it, a GET that no endpoint admitted has no
//! admission
//! time and names no endpoint, and the refused object's manifest named
//! allocation zero, by one more fact of the driver's test record. A
//! cancel and a refusal at admission end a GET ahead of its deadline,
//! and the deadline ends it at or behind it: the time is the time of
//! the clients' turn that took the terminal from its driver, and not the
//! time the terminal states. A
//! terminal whose cause does not stand contradicts that record or the
//! issuer, and ends the run unsuccessful under [`UNCAUSED`], unless the
//! bytes of its GET break a rule of the cache, which then fails the run
//! first. The bytes the
//! checker judges have these two sources: a complete GET's are its
//! terminal's, and every other GET's are the record of the fragments its
//! steps took. Where the driver's mark says a step took a fragment of a
//! GET that did not end complete and the record holds no entry of it, or
//! an entry with no byte, the
//! read fails as an incomplete GET that exposed none, or, where no
//! endpoint admitted the GET, under the rule of an outcome that hands
//! none out; and where the record holds bytes of such a GET under no
//! mark of a take, the read fails under that second rule. A turn's
//! observation has no variant for such a GET and keeps the layout
//! [`laid_out`] states; the checker reads no outcome of the observation.
//!
//! In a profile with versioned sessions each owner holds a fenced
//! coverage over a store of its own. An upload names its cache version,
//! one above its checker version. An invalidation is
//! client 0's INVALIDATE of its key over every version the key has taken;
//! the owner removes the key's object when it first holds the frame's
//! entry, a cover event writes the coverage page, and the owner then sends
//! INVALIDATED.
//! Where the owner that acknowledged is the one the key's contract
//! names, the turn of client 0's driver that receives the acknowledgment
//! raises the key's floor past those versions, so a GET issued later that
//! returns one of them is a stale read, and marks each upload of the key
//! to that owner up to those versions as covered. Another owner's
//! acknowledgment does neither: it is the routing rule's violation. The owner's index that binds one binds a version
//! an acknowledged invalidation covered. The binding is judged when the
//! acknowledgment arrives, when an upload's publication is collected and
//! at each stopped boundary, while the checker carries the upload. An
//! upload admitted
//! before the INVALIDATE that publishes after it is such a binding. The
//! driver sends each INVALIDATE at most once. Where its endpoint holds a
//! session and a route, the turn right behind its submit sends it, unless
//! the transport refuses the frame or a sent invalidate of its key and
//! interval is pending, and it then waits for a later turn. Where its
//! endpoint holds no session or no route at that offer, the invalidate
//! ends there unsent, as `OwnerUnavailable`: the generator issues an
//! invalidate whether or not client 0 holds a session with its owner.
//! When the links lose a sent INVALIDATE or the
//! owner's INVALIDATED, the invalidate ends unacknowledged, at its
//! deadline, at its endpoint's next session or where a withdrawn route
//! withholds its endpoint's session. Each of these endings
//! raises no floor and covers nothing. A direct
//! invalidation alone reports its removal, so the checks of that report
//! against the owner's index, and the rule against reporting a removed
//! version as not published, judge direct invalidations only.
//!
//! Node lifecycle, session lifecycle, membership and placement are
//! unsupported here; a run reports them as unavailable dimensions.

use std::cell::RefCell;
use std::rc::Rc;

use crate::oracle::{Label, Obligation, RuleText};
use crate::sim::action::{ActionKind, Profile};
use crate::sim::choice::{CANDIDATE_LEN, Candidate, ChoiceError, Chooser, Domain, Site};
use crate::sim::entropy::{DrawRefusal, draw, key_pair, key_pair_site, nonce_site};
use crate::sim::trace::Event;
use crate::sim::turn::{Defect, End, Hook, Limits, Report, World, run_hooked};
use crate::storage::device::sim::{Report as Honesty, ScriptReason, ScriptRefusal, Stage};
use crate::storage::owner_fixture::{Fault, leak_unit, set_clock};
use crate::storage::store::Client as StoreClient;
use crate::storage::store::sim::{MemLog, Shared};
use crate::storage::store_tests::seeded_under;
use crate::storage::{
    AllocationId, AttachShape, CacheVersion, CommandToken, DeviceStatus, EXTENT_PAYLOAD, Operation,
    SECTOR, SlotIndex, WorkBudget,
};

use super::super::audit::{Audit, Class, Verdict};
use super::super::driver::{
    KEY_NUMBER_BASE, KeyFunction, Outcome, Request, SessionPolicy, Submit, Terminal, key_number,
};
use super::super::fetch::Outcome as Fetched;
use super::super::frame::Status;
use super::super::geometry::FRAGMENT_LEN;
use super::super::link::{Draws, Faults, LinkLimits, TxRelease};
use super::super::observe::{Failure, FirstFailure, Lenses, Registry, boundary, conserved};
use super::super::owner_tests::{FOUR_SLOTS, OWNER, PRINCIPALS, key, payload};
use super::super::ownership::Shard;
use super::super::put_tests::{Drawn, Routing, Stand, fenced_coverage, stands_drawn};
use super::super::rules::MANIFEST;
use super::super::upload::UploadOutcome;
use super::bundle::Collected;
use super::{
    Geometry, LINK_TURN_US, STAGES, TTL_MS, WAIT_US, WorldKind, check_turn_limits, poll_owner,
    ticks, upload_code,
};
use clients::{Clients, Decided, Handle, Logical, Released};

pub(crate) mod causes;
mod clients;
mod order;
#[cfg(test)]
mod order_tests;
mod swarm;
#[cfg(test)]
mod tests;

/// The generator version every cluster profile's record names. It names a
/// root's draws and candidates, the layout of its record and the minima
/// its profile's recorded runs were judged under, and rises where a change
/// moves one of those; any other change of what the harness judges, or of
/// what one turn's record holds at the same draws, leaves it.
pub(crate) const GENERATOR: u8 = 7;

/// The most owners a cluster profile admits.
pub(crate) const MAX_OWNERS: u8 = 4;

/// The most keys a cluster profile admits.
pub(crate) const MAX_KEYS: u8 = 8;

/// Logical clients: client 0 uploads and reads, client 1 reads.
pub(crate) const CLIENTS: usize = 2;

/// Probe attempts a healthy phase gives each owner before the run ends
/// unsuccessful.
const PROBES: u32 = 3;

/// How long the resource judgment of a probed owner waits, behind the last
/// device reference its links returned, for a driver to retire a decided
/// request: sixteen link turns. A driver retires an ended request in the
/// first of its turns in which the engine lets the request go, a GET once
/// its CANCEL has left and an upload once the device has returned its
/// source slots. A driver whose ended request waits names its turn's own
/// time, so it turns at least once a link turn, and a healthy phase's links
/// refuse no send, so the CANCEL leaves in the driver's next turn and the
/// request retires in that turn. Two link turns therefore bound a
/// retirement, and the wait allows eight times that.
const RETIRE_WAIT_US: u64 = 16 * LINK_TURN_US;

/// The wait before a failed probe's next attempt: a request's deadline plus
/// the owner's linger, past which the owner holds no result of a request
/// the fault phase left, so the retry meets none of them.
const RETRY_WAIT_US: u64 = WAIT_US + OWNER.serve.linger_us;

/// Operations each logical client's driver holds at once: a profile's GETs
/// in flight at every owner, client 0's upload at each, and the
/// invalidates of one fault phase that have no terminal yet. A driver
/// whose table is full refuses a submit, and the run counts that
/// operation as refused.
const ENTRIES: u32 = 256;

/// The body cap of every GET and PUT of a logical client's driver, above
/// every size a profile uploads; a GET's buffer holds it.
const BODY_CAP: u32 = 1 << 20;

/// The session policy of each logical client's driver: the backoff's
/// ceiling at four opening times of the fixtures' client, five bootstrap
/// frames 5 ms apart, and the silence floor at the retry interval of its
/// fetch and its upload.
const POLICY: SessionPolicy = SessionPolicy {
    backoff_ceiling_us: 100_000,
    silence_floor_us: 3_000,
};

/// The shard the owner of cell `cell` announces and its slot declares: the
/// fixtures' shard for cell 0 and the next number for each next cell, so
/// the slots' shards rise in cell order. The number is a function of the
/// owner's place alone and takes no draw.
fn shard_of(cell: u8) -> Shard {
    let first = crate::storage::store_tests::shard().get();
    Shard::new(first + u32::from(cell)).expect("a shard number above the fixtures' own")
}

/// The wrong-owner control's key function: [`key_number`]'s slot for every
/// key but key 0, whose operations go to the slot after it.
fn next_owner_for_key_zero(key: &[u8; 32], slots: u32) -> u32 {
    let slot = key_number(key, slots);
    if key[0] == KEY_BASE && slots > 0 {
        (slot + 1) % slots
    } else {
        slot
    }
}

/// A deliberately wrong cluster behavior a control profile plants.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Plant {
    None,
    /// The drivers' key function sends key 0's operations to the owner
    /// after the one its contract names.
    WrongOwner,
    /// A completed GET of a key with two publications returns the older
    /// publication's bytes.
    StaleRead,
    /// A completed GET issued before the latest window cut returns the
    /// bytes of the version just below its floor: a delayed completion that
    /// crosses a cut with stale bytes.
    LateStale,
    /// At owner 0's next collected upload, client 0's engine of that owner
    /// keeps a decided upload request that nothing retires, so its request
    /// slot stays held: a leaked credit.
    Leak,
    /// A payload byte of a bound object on owner 0's device changes.
    Corrupt,
    /// A completed GET hands its client a last byte other than the one the
    /// owner sent.
    Misread,
    /// Client 0's INVALIDATE names a key no upload takes, which routes as
    /// its own key does, and the run
    /// tracks it as the INVALIDATE of its own key: an acknowledged
    /// invalidation that removed nothing, which leaves the key's object
    /// bound. It takes effect only in a shape that invalidates over
    /// versioned sessions.
    Unremoved,
    /// Owner 0's first poll once the plant is armed reserves one payload
    /// unit from its extent allocator and records it in no slot, which the
    /// conservation rule judges at the end of that turn.
    LeakedUnit,
    /// Owner 0's first poll once the plant is armed with a datagram due
    /// toward it arms that owner's multiplexer's swallow, so its next
    /// receive that fills a slot drops the last lease it filled and reports
    /// one fewer, which the datagram accounts check judges at that
    /// partition's next stopped boundary.
    Uncounted,
    /// The plant selects at most one read of a run, a complete read of the
    /// hot key's first version under the depth 1 orders of [`order`], and
    /// changes the last byte that read hands its client.
    Depth1,
    /// [`Plant::Depth1`] under the depth 2 orders.
    Depth2,
    /// [`Plant::Depth1`] under the depth 3 orders.
    Depth3,
    /// Once the plant is armed, the terminal an engine gives a GET that
    /// ended incomplete reads `Failed` with its status where the driver's
    /// step reads it, ahead of the driver's record of the engine's outcome
    /// and of the driver's own terminal: an engine that reports a failure
    /// behind a fragment it handed out.
    FailedBehind,
    /// At the first read a partition collects once the plant is armed, the
    /// reading client's engine of that partition's owner keeps a decided
    /// GET request that no entry of its driver's table holds and nothing
    /// retires: the slot of a driver that releases a get's entry and keeps
    /// the engine's request.
    KeptSlot,
    /// At the first complete read a partition collects from its own owner
    /// once the plant is armed, the reading client's engine of that owner
    /// is asked for the read's key again, under the driver. The plant
    /// takes that GET's first fragment, cancels the GET and, once the
    /// engine sent its CANCEL, retires its request, and keeps the
    /// fragment's lease: a receive reservation that no live request holds.
    KeptLease,
}

/// One device's faults, each the percentage of its write commands or of
/// its read commands that fail: `write_error` and `read_error` move no
/// byte and report an I/O error, `write_torn` lands a prefix of whole
/// sectors and `read_partial` writes one into the buffer, each then
/// reporting an I/O error. An operation's two rates sum to at most 100.
/// A command draws once, as the selection that executes it is applied,
/// against its operation's rates in force then, and two zero rates draw
/// nothing; a hit of a prefix kind draws its prefix length at the same
/// site. A torn write the device refuses on a range its persistence
/// profile qualifies fails with the no-byte error instead. A generated
/// profile draws honest faults only: each fails its command and reports
/// the failure.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct DeviceFaults {
    pub(crate) write_error: u64,
    pub(crate) read_error: u64,
    pub(crate) write_torn: u64,
    pub(crate) read_partial: u64,
}

/// A device with every fault off.
const SOUND: DeviceFaults = DeviceFaults {
    write_error: 0,
    read_error: 0,
    write_torn: 0,
    read_partial: 0,
};

/// The least of each reached quantity a profile requires before its run
/// counts. The generated workload's publications and reads contribute to
/// `published`, `hits` and `cross`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Minima {
    pub(crate) published: u64,
    pub(crate) hits: u64,
    /// Exact reads by a logical client that has, with this read, read from
    /// two or more owners.
    pub(crate) cross: u64,
    pub(crate) faults: u64,
    pub(crate) healthy: u64,
    /// Publications that bound a slot an earlier publication at the same
    /// owner bound.
    pub(crate) reused: u64,
}

/// The rule a run names once one owner's probes all failed.
pub(crate) const PROBES_FAILED: &str = "healthy work made no progress after the faults healed";

/// What a run names where a collected GET's terminal reads an ending that
/// its driver alone gives and the ending's cause does not stand: an
/// `OwnerUnavailable` with an admission time or an endpoint, or taken at
/// or behind the GET's deadline, a `Cancelled`
/// that the GET's issuer did not ask for, that names an endpoint or that
/// was taken at or behind the deadline, an `Expired` that names an
/// endpoint or was taken ahead of the
/// deadline the GET was submitted with, or an integrity failure of an
/// object an engine completed whose manifest named another allocation
/// than zero. The terminal contradicts the driver's own record or the
/// issuer, which is evidence the checker cannot judge a rule on: the run
/// is unsuccessful, the text names no rule of the cache, and no control's
/// plant produces it. Where the bytes of such a GET break a rule of the
/// cache, the run fails for that rule and not under this text.
pub(crate) const UNCAUSED: &str = "a GET's terminal names an ending whose cause does not stand";

/// What a run names where a collected put's or invalidate's terminal
/// reads an ending that its own record does not show: `Published` under a
/// status, which a failed put's terminal alone carries, or with no
/// admission; `Acknowledged` with no admission, which is the turn in which
/// a transport took its INVALIDATE; or, for an invalidate, an ending that
/// a driver writes for a get or a put alone. Such a terminal earns no
/// publication, raises no floor and earns no count. As under
/// [`UNCAUSED`], the run is unsuccessful, the text names no rule of the
/// cache, and no control's plant produces it.
pub(crate) const UNSHOWN: &str =
    "a put's or an invalidate's terminal names an ending that its record does not show";

/// The rule a run names once a healed owner kept finished work's resources.
pub(crate) const KEPT_RESOURCES: &str = "a healed owner kept the resources of finished work";

/// The rule a control's run names when its plant did what a rule forbids
/// and the run finished or stopped at a limit with no failure: the checks
/// missed the plant.
pub(crate) const UNSEEN: &str = "the control's plant met no check";

/// The rule a control's run names when it finished with no failure before
/// its plant did what a rule forbids, or, for the control that starts the
/// version counter at its end, before the counter refused an upload.
pub(crate) const NO_EFFECT: &str = "the control's plant took no effect";

/// The failure of a control's run that recorded none and ended as `end`,
/// by whether its plant `acted`: [`UNSEEN`] once the plant acted and the
/// run finished or stopped at a limit, [`NO_EFFECT`] for a run that
/// finished before the plant acted, and none for a run a limit stopped
/// before the plant acted, which stays inconclusive, or a run a hook or a
/// defect ended.
pub(crate) fn unmet(end: End, acted: bool) -> Option<Failure> {
    match (end, acted) {
        (End::Done | End::Inconclusive(_), true) => Some(Failure::Unsuccessful(UNSEEN)),
        (End::Done, false) => Some(Failure::Unsuccessful(NO_EFFECT)),
        _ => None,
    }
}

/// The dimensions a cluster run leaves unavailable, as the capability
/// listing and a bundle's summary name them.
pub(crate) const UNAVAILABLE: &str = "node-lifecycle,session-lifecycle,membership,placement";

/// One cluster profile: its ranges, workload and fault dimensions, and the
/// minima its run must reach.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Shape {
    pub(crate) name: &'static str,
    /// The inclusive range the root draws the owner count from.
    pub(crate) owners: (u8, u8),
    /// The inclusive range the root draws the key count from; the count is
    /// raised to the owner count, so every owner holds a key.
    pub(crate) keys: (u8, u8),
    /// Object lengths an upload chooses among.
    pub(crate) sizes: &'static [u32],
    /// Candidate slots the hot key's operations take; every other key's
    /// take one.
    pub(crate) hot: u8,
    /// Outstanding GETs one logical client holds at one owner.
    pub(crate) concurrency: u8,
    /// Fault phases, each followed by a healthy phase.
    pub(crate) phases: u32,
    /// Generated operations each fault phase issues.
    pub(crate) phase_ops: u32,
    /// Each link direction's faults during a fault phase.
    pub(crate) faults: Faults,
    /// Each owner's device faults during a fault phase.
    pub(crate) device: DeviceFaults,
    /// Whether a fault phase keeps its faults on, once its budget is
    /// spent, until the outcome of every GET and upload it issued was
    /// collected; `false` heals the faults as the last operation is
    /// issued. The faults are held for no tracked invalidate: the turn
    /// right behind its submit sends its INVALIDATE under the phase's
    /// faults unless the driver defers it or ends it unsent, and the phase
    /// can heal ahead of a deferred INVALIDATE and ahead of the
    /// invalidate's end. The healthy phase behind the heal holds its
    /// probes until the terminal of each tracked invalidate was collected.
    pub(crate) sustained: bool,
    /// Transmit references return after a drawn delay during a fault
    /// phase.
    pub(crate) delayed_returns: bool,
    pub(crate) invalidate: bool,
    /// Whether each owner holds a fenced coverage: each upload names its
    /// cache version, and an invalidation is client 0's INVALIDATE of
    /// every version its key has taken, which the owner acknowledges once
    /// its coverage page write commits. `false` runs owners that hold no
    /// coverage, whose uploads name cache version 0, and invalidates by
    /// calling the owner.
    pub(crate) versioned: bool,
    pub(crate) cancel: bool,
    pub(crate) plant: Plant,
    /// Windows that close before the plant takes effect.
    pub(crate) plant_after: u32,
    pub(crate) minima: Minima,
    /// Virtual microseconds the world rests after each healed phase before
    /// the next fault phase; 0 runs them back to back. The rest is idle
    /// time the controller skips.
    pub(crate) gap_us: u64,
    /// Phases per reporting window. A window cuts in the middle of its last
    /// fault phase, while its operations may still be outstanding; the
    /// run's last phase closes a final window of the phases left over.
    pub(crate) window: u32,
    /// The version the first upload of each key takes: a boundary control
    /// that reaches the version counter's end.
    first_version: u32,
    /// Whether each window cut retires the checker and registry history
    /// its carried frontier discharged; `false` keeps the whole history.
    compact: bool,
    /// The upload bound the shape declares in place of its own: a member of
    /// a drawn family declares the bound of the family's envelope.
    uploads: Option<u64>,
    /// The attach shape every partition stands on: its storage holds the
    /// shape's members over room for whole extents
    /// ([`storage_of_extents`](crate::storage::owner_fixture::storage_of_extents)),
    /// its buffers and its device's largest transfer the shape's buffer
    /// length, and its device's queue and command table the shape's depth;
    /// each stand asks the shape's admission ahead of its attach, and
    /// driver 0 holds, at that partition's endpoint, a source slot for
    /// each fragment of the shape's buffer. `None` stands every partition
    /// on the fixture's geometry.
    attach: Option<AttachShape>,
}

/// Faults of `loss`, `duplicate` and `reorder` percent and at most `delay`
/// turns of delay, with every other fault off.
const fn link_faults(loss: u64, duplicate: u64, reorder: u64, delay: u64) -> Faults {
    Faults {
        loss,
        duplicate,
        reorder,
        delay,
        stale: 0,
        truncate: 0,
        would_block: 0,
        error: 0,
        burst: 0,
        resend_loss: 0,
    }
}

const SIZES: [u32; 3] = [FRAGMENT_LEN / 2, 2 * FRAGMENT_LEN, 3 * FRAGMENT_LEN - 100];

const NO_MINIMA: Minima = Minima {
    published: 0,
    hits: 0,
    cross: 0,
    faults: 0,
    healthy: 0,
    reused: 0,
};

/// The broad profile: two to four owners, three to six keys, faulty links
/// with delayed returns, invalidations and cancels, then a healthy phase,
/// three times over.
const BROAD: Shape = Shape {
    name: "cluster-broad",
    owners: (2, 4),
    keys: (3, 6),
    sizes: &SIZES,
    hot: 3,
    concurrency: 2,
    phases: 3,
    phase_ops: 24,
    faults: link_faults(10, 10, 10, 2),
    device: SOUND,
    sustained: false,
    delayed_returns: true,
    invalidate: true,
    versioned: false,
    cancel: true,
    plant: Plant::None,
    plant_after: 0,
    gap_us: 0,
    window: 1,
    first_version: 0,
    compact: true,
    uploads: None,
    attach: None,
    minima: Minima {
        published: 4,
        hits: 1,
        cross: 0,
        faults: 1,
        healthy: 3,
        reused: 0,
    },
};

/// The pressure profile: two or three owners on the fixture geometry with
/// six to eight keys of the two largest sizes, so publications displace
/// each other and storage reuses slots.
const PRESSURE: Shape = Shape {
    name: "cluster-pressure",
    owners: (2, 3),
    keys: (6, 8),
    sizes: &[2 * FRAGMENT_LEN, 3 * FRAGMENT_LEN - 100],
    hot: 2,
    concurrency: 2,
    phases: 2,
    phase_ops: 160,
    faults: link_faults(5, 5, 5, 1),
    device: SOUND,
    sustained: false,
    delayed_returns: false,
    invalidate: false,
    versioned: false,
    cancel: false,
    plant: Plant::None,
    plant_after: 0,
    gap_us: 0,
    window: 1,
    first_version: 0,
    compact: true,
    uploads: None,
    attach: None,
    minima: Minima {
        published: 10,
        hits: 4,
        cross: 1,
        faults: 1,
        healthy: 2,
        reused: 1,
    },
};

/// The extent profile: the pressure profile's sibling on the `ebs` attach
/// shape. It runs the pressure profile's owners, keys, phases and faults,
/// with every partition on the shape and every upload one whole extent's
/// payload, 31 fragments, which a partition on the shape writes and reads
/// with one command each. Its property is the cluster checker's rule "a
/// GET returned bytes no upload of its key wrote" (`CLUSTER` of
/// `narrate::rules`), which also judges the pressure profile's runs: a
/// complete GET's bytes are exactly one upload of its key at its uploaded
/// length.
///
/// Several owners' whole extents fall at one world time, 31 fragments
/// sent and 31 read each, and a driver's turn moves as many of them as
/// its transport takes. Under `GENERATOR` 5 and the supervisor's default
/// turn limits (`turns` 20,000, `same_time` 400, `no_progress` 5,000),
/// each of the roots 1 to 500 ends done, and none fails. NOT KEPT under
/// `GENERATOR` 7: no run of those roots under those limits was made
/// under it.
const EXTENT: Shape = Shape {
    name: "cluster-extent",
    sizes: &[EXTENT_PAYLOAD as u32],
    attach: Some(AttachShape {
        write_join: 262_144,
        ..AttachShape::EBS
    }),
    minima: Minima {
        published: 6,
        hits: 8,
        cross: 4,
        faults: 1,
        healthy: 2,
        reused: 2,
    },
    ..PRESSURE
};

/// A virtual day.
const DAY_US: u64 = 86_400_000_000;

/// The long profile: 731 fault and healthy phase pairs on one retained
/// world, with a virtual day of idle rest between consecutive pairs, 730
/// days of rest plus phase time in all, past two virtual years. A reporting
/// window spans 30 phases, and a final window spans the last 11.
const LONG: Shape = Shape {
    name: "cluster-long",
    owners: (2, 3),
    keys: (4, 6),
    phases: 731,
    phase_ops: 16,
    gap_us: DAY_US,
    window: 30,
    minima: Minima {
        published: 1_000,
        hits: 100,
        cross: 1,
        faults: 500,
        healthy: 731,
        reused: 1,
    },
    ..BROAD
};

/// The controls that must still fail after window cuts retired history:
/// each plant takes effect once two windows closed.
const LATE: Shape = Shape {
    name: "cluster-late",
    phases: 12,
    window: 2,
    plant_after: 2,
    gap_us: DAY_US,
    minima: NO_MINIMA,
    ..BROAD
};

/// Every cluster profile admission accepts: the broad, pressure and long
/// profiles, the controls whose planted wrong behavior the checks must
/// fail, the swarm family's envelope and the envelope of each swarm
/// control, and the extent profile.
pub(crate) const PROFILES: [Shape; 21] = [
    BROAD,
    PRESSURE,
    Shape {
        name: "cluster-wrong-owner",
        owners: (2, 3),
        phases: 1,
        // Cancels would end the key-0 reads whose bytes expose the wrong
        // owner before they complete.
        cancel: false,
        plant: Plant::WrongOwner,
        minima: NO_MINIMA,
        ..BROAD
    },
    Shape {
        name: "cluster-stale-read",
        owners: (2, 3),
        phases: 1,
        // An invalidation turns a key's reads into misses until it is
        // republished, and a miss hands the plant no bytes to swap.
        invalidate: false,
        plant: Plant::StaleRead,
        // The plant substitutes an older publication, which the whole
        // history keeps.
        compact: false,
        minima: NO_MINIMA,
        ..BROAD
    },
    LONG,
    Shape {
        name: "cluster-late-stale",
        plant: Plant::LateStale,
        ..LATE
    },
    Shape {
        name: "cluster-late-leak",
        plant: Plant::Leak,
        ..LATE
    },
    Shape {
        name: "cluster-late-corrupt",
        plant: Plant::Corrupt,
        ..LATE
    },
    Shape {
        name: "cluster-version-end",
        phases: 1,
        first_version: u32::MAX,
        minima: NO_MINIMA,
        ..BROAD
    },
    swarm::ENVELOPE,
    swarm::control(0),
    swarm::control(1),
    swarm::control(2),
    swarm::control(3),
    swarm::control(4),
    swarm::control(5),
    swarm::control(6),
    ordered("cluster-order-1", Plant::Depth1),
    ordered("cluster-order-2", Plant::Depth2),
    ordered("cluster-order-3", Plant::Depth3),
    EXTENT,
];

const fn ordered(name: &'static str, plant: Plant) -> Shape {
    Shape {
        name,
        plant,
        minima: NO_MINIMA,
        ..BROAD
    }
}

impl Shape {
    /// Whether the profile is a control expected to fail: a planted wrong
    /// behavior, or a version counter started at its end.
    pub(crate) fn control(&self) -> bool {
        self.plant != Plant::None || self.first_version != 0
    }

    /// The most uploads a run starts: one per generated operation and one
    /// per probe attempt at every owner the profile admits, or the bound
    /// the shape declares in its place.
    pub(crate) const fn upload_attempts(&self) -> u64 {
        match self.uploads {
            Some(uploads) => uploads,
            None => {
                self.phases as u64 * (self.phase_ops as u64 + self.owners.1 as u64 * PROBES as u64)
            }
        }
    }

    /// The longest object an upload sends.
    pub(crate) fn largest(&self) -> u32 {
        self.sizes.iter().copied().max().unwrap_or(0)
    }

    /// The depth of each partition's device queue and command table: the
    /// attach shape's, or the fixture's.
    pub(crate) fn disk_depth(&self) -> u16 {
        let fixture = crate::storage::owner_fixture::DEPTH;
        self.attach.map_or(fixture, |attach| attach.table_depth)
    }

    /// Client 0's source-byte bound: the larger of the source slot pool its
    /// driver holds at a partition's endpoint and its largest upload
    /// object.
    pub(crate) fn source_bytes(&self) -> u64 {
        let slots = super::super::put_tests::sources_on(self.attach);
        let pool = u64::from(slots) * u64::from(FRAGMENT_LEN);
        u64::from(self.largest()).max(pool)
    }

    /// The profile's capability listing line.
    pub(crate) fn listing(&self) -> String {
        let Self {
            name,
            owners: (owners_low, owners_high),
            keys: (keys_low, keys_high),
            hot,
            concurrency,
            phases,
            phase_ops,
            gap_us,
            window,
            compact,
            faults:
                Faults {
                    loss,
                    duplicate,
                    reorder,
                    delay,
                    stale,
                    truncate,
                    would_block,
                    error,
                    burst: _,
                    resend_loss: _,
                },
            device:
                DeviceFaults {
                    write_error,
                    read_error,
                    write_torn,
                    read_partial,
                },
            sustained,
            delayed_returns,
            invalidate,
            versioned,
            cancel,
            minima:
                Minima {
                    published,
                    hits,
                    cross,
                    faults,
                    healthy,
                    reused,
                },
            ..
        } = *self;
        let sizes = self
            .sizes
            .iter()
            .map(u32::to_string)
            .collect::<Vec<_>>()
            .join(",");
        format!(
            "cluster: {name} generator={GENERATOR} owners={owners_low}..{owners_high} keys={keys_low}..{keys_high} clients={CLIENTS} sizes={sizes} hot_slots={hot} concurrency={concurrency} phases={phases} phase_ops={phase_ops} gap_us={gap_us} window={window} compact={compact} faults=loss:{loss},duplicate:{duplicate},reorder:{reorder},delay:{delay},stale:{stale},truncate:{truncate},would_block:{would_block},error:{error} device=write_error:{write_error},read_error:{read_error},write_torn:{write_torn},read_partial:{read_partial} sustained={sustained} delayed_returns={delayed_returns} invalidate={invalidate} versioned={versioned} cancel={cancel} minima=published:{published},hits:{hits},cross:{cross},faults:{faults},healthy:{healthy},reused:{reused} unavailable={UNAVAILABLE}\n"
        )
    }
}

/// The profile `name` names.
pub(crate) fn shape(name: &str) -> Option<&'static Shape> {
    PROFILES.iter().find(|shape| shape.name == name)
}

/// The shape a run of the profile `name` has at `root`: the profile's
/// own, or for the swarm family the member `root` selects, whose minima
/// and counts are the run's, or for a swarm control that member with the
/// control's plant.
pub(crate) fn shape_at(name: &str, root: u64) -> Option<&'static Shape> {
    if name == swarm::NAME {
        Some(swarm::member(root))
    } else {
        swarm::planted(name, root).or_else(|| shape(name))
    }
}

/// The action kinds a cluster run executes. A driver declares a put's
/// lengths and supplies its fragments in its own turns, so a run has no
/// action of either.
pub(crate) const DECLARED: [ActionKind; 6] = [
    ActionKind::Get,
    ActionKind::Read,
    ActionKind::Cancel,
    ActionKind::Invalidate,
    ActionKind::PutInvoke,
    ActionKind::PutOutcome,
];

/// The controller's selection site.
pub(crate) const SITE: Site = Site {
    domain: Domain::Workload,
    actor: 0,
    site: 1,
};
/// The actor whose entropy site the topology draw reads.
const TOPOLOGY: u16 = 90;

/// Owner `cell`'s storage key-pair actor, its owner and two clients' nonce
/// actors, and its two links' actors.
fn actors(cell: u8) -> (u16, [u16; 3], [u16; 2]) {
    let base = 100 + 10 * u16::from(cell);
    (base, [base + 1, base + 2, base + 3], [base + 4, base + 5])
}

/// The site an owner's device draws a fault for a command of `op` at; the
/// owner's storage key-pair actor `index` decides there.
fn device_site(index: u16, op: Operation) -> Site {
    Site {
        domain: Domain::Disk,
        actor: index,
        site: match op {
            Operation::Read => 1,
            Operation::Write => 2,
        },
    }
}

/// The kind of device fault one draw selects.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum DeviceKind {
    /// The command moves no byte and reports an I/O error.
    Error,
    /// The command moves a prefix of whole sectors, landed on media by a
    /// write or written into its buffer by a read, and reports an I/O
    /// error. A torn write the device refuses on a range its persistence
    /// profile qualifies moves no byte and carries the no-byte error
    /// instead.
    Prefix,
}

/// The bound below which `fault_command` draws the value that selects
/// the device kind.
const DRAW: u64 = 100;

/// The kind a draw of `drawn`, below [`DRAW`], selects for an operation
/// whose no-byte error rate is `error` and whose prefix rate is `prefix`:
/// a value below `error` selects the error, one at or above it and below
/// `error + prefix` the prefix kind, and any other value none. The two
/// rates sum to at most [`DRAW`], so each kind is selected for exactly its
/// rate's share of the values.
fn device_kind(drawn: u64, error: u64, prefix: u64) -> Option<DeviceKind> {
    if drawn < error {
        Some(DeviceKind::Error)
    } else if drawn < error + prefix {
        Some(DeviceKind::Prefix)
    } else {
        None
    }
}

/// The fault every drawn device fault attaches: for [`DeviceKind::Error`]
/// an I/O error status, and for [`DeviceKind::Prefix`] a torn write or a
/// partial read of the first `sectors` 512-byte sectors of a command of
/// `op`. `sectors` is read for the prefix kind only.
fn device_fault(op: Operation, kind: DeviceKind, sectors: u32) -> Fault {
    match (kind, op) {
        (DeviceKind::Error, _) => Fault::Status(DeviceStatus::Kernel(-libc::EIO)),
        (DeviceKind::Prefix, Operation::Write) => Fault::TornWrite { sectors },
        (DeviceKind::Prefix, Operation::Read) => Fault::PartialReadFailure { sectors },
    }
}

/// The fault a command of `op` carries in place of a torn write the device
/// refuses on a range its persistence profile qualifies: the no-byte
/// error.
fn refused_tear(op: Operation) -> Fault {
    device_fault(op, DeviceKind::Error, 0)
}

/// The device faults a run applied, by kind. A torn write hit the device
/// refused on a range its persistence profile qualifies counts in
/// `torn_refused` alone, though its command carries the no-byte error.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct Applied {
    pub(crate) write_error: u64,
    pub(crate) read_error: u64,
    /// Torn writes the device admitted.
    pub(crate) write_torn: u64,
    /// Torn write hits refused on a qualified range.
    pub(crate) torn_refused: u64,
    pub(crate) read_partial: u64,
    /// Admitted torn writes and partial reads whose prefix is longer than
    /// one sector and shorter than its command.
    pub(crate) interior: u64,
}

impl Applied {
    /// The counts of `self` and `other` added field by field.
    pub(crate) fn plus(self, other: Self) -> Self {
        Self {
            write_error: self.write_error + other.write_error,
            read_error: self.read_error + other.read_error,
            write_torn: self.write_torn + other.write_torn,
            torn_refused: self.torn_refused + other.torn_refused,
            read_partial: self.read_partial + other.read_partial,
            interior: self.interior + other.interior,
        }
    }
}

/// Every site a cluster run draws at, for the most owners any profile
/// admits.
pub(crate) fn sites() -> Vec<Site> {
    let mut sites = vec![SITE, nonce_site(TOPOLOGY)];
    for cell in 0..MAX_OWNERS {
        let (index, nonces, links) = actors(cell);
        sites.push(key_pair_site(index));
        sites.extend([Operation::Read, Operation::Write].map(|op| device_site(index, op)));
        sites.extend(nonces.map(nonce_site));
        sites.extend(
            links
                .iter()
                .flat_map(|&link| super::super::link::sites(link)),
        );
    }
    sites
}

const OWNER_POLL: u8 = 1;
/// The turn of a logical client's driver. Its candidate names the client
/// and no owner: its cell is 0 in every run.
const CLIENT_POLL: u8 = 2;
const SERVICE: u8 = 3;
const READ: u8 = 4;
/// The collection of a decided upload. Codes 5 and 6 name no event: a
/// driver prepares and supplies an upload inside its own turns. The
/// narrator keeps their names, `prepare` and `supply`, for bundles
/// recorded before generator version 5.
const OUTCOME: u8 = 7;
pub(super) const PROBE: u8 = 8;
const COVER: u8 = 9;
/// The first generated operation's code: `Cluster::apply` sends codes at
/// or above it to the workload, `PROBE` to the healthy phase's probe and
/// every other lower code to its partition, so every partition event code
/// stays below it.
const GET: u8 = 16;
const PUT: u8 = 17;
const INVALIDATE: u8 = 18;
const CANCEL: u8 = 19;

/// Outcome codes of refused and applied operations.
const REFUSED: u64 = 0;
const APPLIED: u64 = 1;

/// A cluster candidate: the workload domain, its code, the cell, the
/// client, a big-endian argument, then the key and the candidate slot.
fn candidate(code: u8, cell: u8, client: usize, arg: u32, key: u8, slot: u8) -> Candidate {
    let mut bytes = [0; CANDIDATE_LEN];
    bytes[0] = Domain::Workload as u8;
    bytes[1] = code;
    bytes[2] = cell;
    bytes[3] = client as u8;
    bytes[4..8].copy_from_slice(&arg.to_be_bytes());
    bytes[8] = key;
    bytes[9] = slot;
    Candidate(bytes)
}

/// The bytes of key `key`'s object of `version`, sent to owner `owner`:
/// a header naming all three, then a fill seeded by them.
pub(crate) fn content(key: u8, version: u32, owner: u8, len: u32) -> Vec<u8> {
    let mut out = vec![0xC1, key, owner];
    out.extend(version.to_le_bytes());
    let seed = u64::from(key) << 40 | u64::from(owner) << 32 | u64::from(version);
    out.extend(payload(len as usize - out.len(), seed));
    out
}

/// Changes the last byte of the read `bytes`, the effect of the misread
/// plant and of an ordering plant, and leaves every other byte as the
/// owner sent it. Returns whether a byte changed: an empty read has none.
fn misread(bytes: &mut [u8]) -> bool {
    let Some(last) = bytes.last_mut() else {
        return false;
    };
    *last ^= 1;
    true
}

/// The key, owner and version `bytes` name when they are exactly the
/// object [`content`] builds for them.
fn decoded(bytes: &[u8]) -> Option<(u8, u8, u32)> {
    let (key, owner, version) = header(bytes)?;
    let len = u32::try_from(bytes.len()).ok()?;
    (content(key, version, owner, len) == bytes).then_some((key, owner, version))
}

/// The key, owner and version the header of `bytes` names, when `bytes`
/// start with the header [`content`] writes.
fn header(bytes: &[u8]) -> Option<(u8, u8, u32)> {
    let [0xC1, key, owner, a, b, c, d, ..] = *bytes else {
        return None;
    };
    Some((key, owner, u32::from_le_bytes([a, b, c, d])))
}

/// The 32-byte key logical key `key` names; distinct from the object each
/// owner publishes before the run.
fn key_bytes(key: u8) -> [u8; 32] {
    super::super::owner_tests::key(KEY_BASE + key)
}

/// The cache version an upload at checker version `version` names under
/// versioned sessions: one above it. A fencing refuses a fill of cache
/// version 0 once its coverage holds any interval of the key, so no
/// upload takes that version.
fn cache_version(version: u32) -> u64 {
    u64::from(version) + 1
}

/// Whether one of `acknowledged`, each the key and newest version an
/// acknowledged INVALIDATE named, names `version` of `key`: the same key,
/// and a version up to that newest one.
fn names(acknowledged: &[(u8, u32)], key: u8, version: u32) -> bool {
    acknowledged
        .iter()
        .any(|&(named, newest)| named == key && version <= newest)
}

/// The rule a run names when an owner's fencing withdrew from its
/// coverage pages, which the store of a cluster run gives no cause for.
const WITHDRAWN: &str = "an owner's fencing withdrew from its coverage pages";

/// An invalidate client 0's driver holds with no terminal collected: its
/// handle, its key, and the newest version the key had taken when it was
/// submitted. Its interval ends at that version's cache version.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Invalidating {
    id: Handle,
    key: u8,
    newest: u32,
}

/// The key the unremoved plant's INVALIDATE names in place of `key`: one
/// no upload takes, whose first byte is `key`'s own, so the drivers route
/// it to `key`'s owner.
fn untaken(key: u8) -> [u8; 32] {
    let mut named = key_bytes(key);
    named[31] = !named[31];
    named
}

/// The fixture key index logical key 0 takes.
pub(crate) const KEY_BASE: u8 = 100;

/// The registry label of the upload of `key` at `version`.
fn upload_label(key: u8, version: u32) -> Label {
    Label(1 << 48 | u64::from(key) << 32 | u64::from(version))
}

/// The key and version an [`upload_label`] names, `None` for another label.
fn upload_of(Label(label): Label) -> Option<(u8, u32)> {
    (label >> 48 == 1).then_some((((label >> 32) & 0xFF) as u8, label as u32))
}

/// One upload the checker recorded.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Upload {
    owner: u8,
    /// The object's length.
    len: u32,
    /// Its owner published it: its outcome said so or a GET read it.
    published: bool,
    /// Its owner reported it as not published: it failed or never started.
    no_effect: bool,
    /// An invalidation removed it from its owner's index, so its owner
    /// bound it.
    removed: bool,
    /// Its owner acknowledged an INVALIDATE that covers its version, so
    /// that owner's index may not bind it from then on. The owner may
    /// have bound it before, or never: an upload the owner had not
    /// published when it held the INVALIDATE's entry is revoked or
    /// refused, and ends as not published.
    covered: bool,
}

/// What the checker holds for one key.
#[derive(Clone, Debug, Default)]
pub(crate) struct KeyState {
    /// The key's carried uploads by version: every upload at or above
    /// `retired_below`.
    uploads: std::collections::BTreeMap<u32, Upload>,
    /// The version the next upload takes, `None` once the counter ended.
    next: Option<u32>,
    /// Versions below this were retired at a window cut: each lay below
    /// the key's floor, every outstanding GET's floor and every upload
    /// whose outcome was still to be reported, so no GET issued since may
    /// return one.
    retired_below: u32,
    /// The least version a GET issued now may return: the newest collected
    /// or read publication, or past every version an invalidation removed.
    floor: u32,
    /// Some upload of the key published, retired or not.
    published: bool,
    /// `retired_below` when the upload at the counter's last version was
    /// invoked; `None` while the counter runs.
    ended_retired: Option<u32>,
}

impl KeyState {
    /// The key retains publication evidence after the upload at `version`
    /// retires.
    fn learned(&mut self, version: u32) {
        if let Some(upload) = self.uploads.get_mut(&version) {
            upload.published = true;
        }
        self.published = true;
        self.floor = self.floor.max(version);
    }
}

/// The run's coverage event, recorded before its stop event: the drawn
/// owner and key counts and hot key, then each [`Reached`] count in field
/// order as a little-endian `u32`, saturating.
pub(crate) const COVERAGE: u8 = 13;

const _: () = assert!(
    3 + 4 * Reached::COUNT <= crate::sim::trace::PAYLOAD,
    "the coverage event holds the topology and every count"
);

/// What a run reached, for its minima and its coverage event.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct Reached {
    /// Generated uploads whose collected outcome was a publication by the
    /// owner their key's contract names.
    pub(crate) published: u64,
    /// Generated GETs that read one upload exactly and passed every check.
    pub(crate) hits: u64,
    /// Generated GETs the owner answered with a miss.
    pub(crate) misses: u64,
    /// Decided generated GETs that read no complete object and found no
    /// miss: the owner refused under pressure, the request failed, timed
    /// out or was cancelled, or it ended after a partial transfer.
    pub(crate) refused: u64,
    /// Invalidations that removed a bound object, and under versioned
    /// sessions the invalidates client 0's driver ended acknowledged by
    /// the owner their key's contract names.
    pub(crate) invalidated: u64,
    /// Cancels of an undecided GET.
    pub(crate) cancelled: u64,
    /// Exact generated reads by a logical client that has, with this read,
    /// read from two or more owners through generated reads.
    pub(crate) cross: u64,
    /// Publications that bound a slot an earlier publication at the same
    /// owner bound, probes' included.
    pub(crate) reused: u64,
    /// Healthy phases whose probes passed at every owner.
    pub(crate) healthy: u64,
    /// Faults the links delivered: injected audit records.
    pub(crate) faults: u64,
}

/// The cluster checker: the routing contract, each key's carried uploads
/// by version and its retired frontier, and each logical client's exact
/// reads by owner.
struct Checker {
    owners: u8,
    keys: Vec<KeyState>,
    /// Owners each logical client has an exact read from.
    served: [Vec<bool>; CLIENTS],
    reached: Reached,
    /// The owner, key and version the last decided GET read exactly, `None`
    /// when it missed, was refused or failed a check.
    last: Option<(u8, u8, u32)>,
    /// The owner and key of the last decided GET where it was a probe's
    /// read that ended with `Missing` by the reply of the owner the key's
    /// contract names, as its terminal names the deciding endpoint; `None`
    /// behind every other GET.
    missed: Option<(u8, u8)>,
    first: FirstFailure,
    /// Which comparison of the routing rule raised the run's first
    /// failure, and at which judgment, where that failure is the rule's
    /// violation: kept beside the failure and outside the trace.
    raised: std::cell::Cell<Option<(Comparison, Judgment)>>,
    /// The most uploads the checker carried at once.
    carried: usize,
    /// Window cuts so far.
    windows: u32,
    /// The plant is armed: its windows closed.
    planted: bool,
    /// The owner at which an engine holds what a resource plant left: the
    /// request the leak plant or the kept-slot plant left unretired, or
    /// the GET the kept-lease plant began, whose first fragment's lease
    /// the plant keeps behind the request it retires.
    leaked: Option<u8>,
    /// The plant did what a rule forbids: an owner the contract does not
    /// name completed a GET of key 0, decided a publication of it or
    /// acknowledged an INVALIDATE of it, a completed GET's bytes were swapped
    /// for a version below its floor or had a byte changed, a healed probe
    /// judged the resources of the owner in [`Self::leaked`], a bound
    /// object's byte changed, a key's ended version counter refused an
    /// upload, an owner's index bound a version an INVALIDATE named when
    /// its acknowledgment arrived, or a GET issued after an acknowledged
    /// INVALIDATE of its key completed with a version that INVALIDATE
    /// named. The leaked-unit plant acts when `leak_unit` reserves its
    /// unit, and the uncounted plant acts when owner 0's transport reports
    /// its armed swallow spent. The failed-behind plant acts where a get is
    /// collected whose engine's outcome reads `Failed` though the driver's
    /// mark says a step of that get took a fragment. An ordering plant acts
    /// when it changes a
    /// read. A partition records the same binding observed later in its
    /// own [`Cell::late`], and [`Cluster::planted`] reads both. A run that
    /// finishes or stops at a limit with no failure after either missed
    /// the plant.
    acted: bool,
    order: order::Order,
}

impl Reached {
    /// The number of counts.
    pub(crate) const COUNT: usize = Self::NAMES.len();

    /// Each count in field order.
    pub(crate) fn counts(&self) -> [u64; Self::COUNT] {
        [
            self.published,
            self.hits,
            self.misses,
            self.refused,
            self.invalidated,
            self.cancelled,
            self.cross,
            self.reused,
            self.healthy,
            self.faults,
        ]
    }

    /// The names of [`counts`](Self::counts), in order.
    pub(crate) const NAMES: [&'static str; 10] = [
        "published",
        "hits",
        "misses",
        "refused",
        "invalidated",
        "cancelled",
        "cross",
        "reused",
        "healthy",
        "faults",
    ];
}

/// The drawn owner count, key count and hot key and each count a
/// [`COVERAGE`] event records.
pub(crate) fn coverage_of(event: &Event) -> (Topology, [u32; Reached::COUNT]) {
    let payload = &event.payload;
    let counts = std::array::from_fn(|at| {
        u32::from_le_bytes(
            payload[3 + 4 * at..7 + 4 * at]
                .try_into()
                .expect("four bytes"),
        )
    });
    let topology = Topology {
        owners: payload[0],
        keys: payload[1],
        hot: payload[2],
    };
    (topology, counts)
}

/// The [`COVERAGE`] event of a run over `topology` that reached `reached`.
pub(crate) fn coverage_event(topology: Topology, reached: &Reached) -> Event {
    let mut payload = [0; crate::sim::trace::PAYLOAD];
    payload[..3].copy_from_slice(&[topology.owners, topology.keys, topology.hot]);
    for (at, count) in reached.counts().into_iter().enumerate() {
        let count = u32::try_from(count).unwrap_or(u32::MAX);
        payload[3 + 4 * at..7 + 4 * at].copy_from_slice(&count.to_le_bytes());
    }
    Event {
        kind: COVERAGE,
        payload,
    }
}

/// The rule a run breaks where an owner the routing contract does not name
/// for a key decides an operation of that key: a complete GET it served, a
/// publication, or an INVALIDATE it acknowledged.
const ROUTING: &str = "a key was served from an owner its routing contract does not name";

/// Which comparison of the routing rule raised a violation.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Comparison {
    /// The owner an upload was sent to, as the checker recorded it when
    /// the upload was invoked, against the owner the contract names for
    /// the upload's key.
    Recorded,
    /// The endpoint a terminal names as the one whose reply decided it,
    /// against the owner the contract names for the operation's key.
    Endpoint,
}

/// The judgment at which the routing rule's violation was raised.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Judgment {
    /// A complete GET.
    Read,
    /// A probe's GET that ended with `Missing`.
    Miss,
    /// The collection of a publication.
    Publication,
    /// The collection of an acknowledged INVALIDATE.
    Acknowledgment,
}

/// The rule an owner breaks by reporting a version an invalidation removed
/// from its index as not published.
const REMOVED_UNPUBLISHED: &str =
    "an owner reported a version an invalidation removed as not published";

/// The rule an owner breaks by binding a version an invalidation already
/// removed from its index.
const REMOVED_REBOUND: &str = "an owner binds a version an invalidation removed";

/// The rule an owner breaks by binding a version its acknowledged
/// INVALIDATE covers: the owner removes the key's object when it first
/// holds the INVALIDATE's entry, and its coverage refuses a later fill of
/// each version the INVALIDATE names.
const COVERED_REBOUND: &str = "an owner binds a version an acknowledged invalidation covered";

impl Checker {
    fn route(&self, key: u8) -> u8 {
        key % self.owners
    }

    /// Whether `endpoint`, which the terminal of a publication or of an
    /// acknowledgment of `key` names as the endpoint whose reply decided
    /// it, is the owner the routing contract names for the key: the
    /// terminal names an endpoint, and its number, unnarrowed, is that
    /// owner's. A terminal that names no endpoint, one that names a number
    /// no owner has and another owner's decision are each the routing
    /// rule's violation, recorded here, where the decision is collected:
    /// it moves no floor and earns no count. `judgment` names the
    /// decision for [`unrouted`](Self::unrouted).
    fn routed(&self, key: u8, endpoint: Option<u32>, judgment: Judgment) -> bool {
        let routed = endpoint == Some(u32::from(self.route(key)));
        if !routed {
            self.unrouted(Comparison::Endpoint, judgment);
        }
        routed
    }

    /// Whether the publication of upload `version` of `key`, whose
    /// terminal names `endpoint`, counts at the owner the routing contract
    /// names for the key. The owner the upload was sent to, as the checker
    /// recorded it, is held against that owner first, as a complete
    /// read's is, and the endpoint the terminal names second, by
    /// [`routed`](Self::routed). An upload that the checker holds no
    /// record of names no owner it was sent to, so the first comparison
    /// has nothing to read and fails, as the second does under a terminal
    /// that names no endpoint. A failure of either is the routing
    /// rule's violation, recorded here, where the publication is
    /// collected.
    fn published_on_route(&self, key: u8, version: u32, endpoint: Option<u32>) -> bool {
        let sent = self.keys[usize::from(key)].uploads.get(&version);
        let recorded = sent.map(|upload| upload.owner);
        if recorded != Some(self.route(key)) {
            self.unrouted(Comparison::Recorded, Judgment::Publication);
            return false;
        }
        self.routed(key, endpoint, Judgment::Publication)
    }

    /// Records the routing rule's violation, and where it is the run's
    /// first failure keeps which comparison raised it and at which
    /// judgment. The trace holds the rule's text alone, which both
    /// comparisons and every judgment share.
    fn unrouted(&self, comparison: Comparison, judgment: Judgment) {
        let violation = Failure::Violation(Obligation::History, rule!(ROUTING));
        if self.first.record(violation) {
            self.raised.set(Some((comparison, judgment)));
        }
    }

    /// The version the next upload of `key` takes, or `None` once the key's
    /// version counter reached its end.
    fn next_version(&self, key: u8) -> Option<u32> {
        self.keys[usize::from(key)].next
    }

    /// Records an upload of `key` of `len` bytes sent to `owner`, the
    /// version [`next_version`](Self::next_version) named.
    fn invoked(&mut self, key: u8, owner: u8, len: u32) {
        let state = &mut self.keys[usize::from(key)];
        let Some(version) = state.next else {
            return;
        };
        state.next = version.checked_add(1);
        if state.next.is_none() {
            state.ended_retired = Some(state.retired_below);
        }
        state.uploads.insert(
            version,
            Upload {
                owner,
                len,
                published: false,
                no_effect: false,
                removed: false,
                covered: false,
            },
        );
        self.carried = self.carried.max(self.carried_now());
    }

    /// Uploads the checker carries now.
    fn carried_now(&self) -> usize {
        self.keys.iter().map(|state| state.uploads.len()).sum()
    }

    fn published(&mut self, key: u8, version: u32, probe: bool) {
        self.keys[usize::from(key)].learned(version);
        self.reached.published += u64::from(!probe);
    }

    /// Retires, for each key, every upload below both the key's floor and
    /// the least of its entries in `outstanding`, each outstanding GET's
    /// floor and each upload whose outcome is still to be reported: no GET
    /// issued later may return one, no outstanding GET may legally return
    /// one either, and every outcome report still finds its upload. The
    /// carried frontier is the floors, those entries and every upload at
    /// or above them.
    fn compact(&mut self, outstanding: &[(u8, u32)]) {
        for (key, state) in self.keys.iter_mut().enumerate() {
            let low = outstanding
                .iter()
                .filter(|(at, _)| usize::from(*at) == key)
                .map(|(_, floor)| *floor)
                .fold(state.floor, u32::min);
            state.uploads = state.uploads.split_off(&low);
            state.retired_below = state.retired_below.max(low);
        }
    }

    /// The caller reports that uploading `key` at `version` had no effect.
    /// The report contradicts a GET that already read the same version, an
    /// invalidation that already removed it, and an index that binds it.
    ///
    /// `bound` is the version the owner's index binds `key` to when the
    /// caller reports the upload outcome.
    fn unpublished(&mut self, key: u8, version: u32, bound: Option<u32>) {
        if let Some(upload) = self.keys[usize::from(key)].uploads.get_mut(&version) {
            upload.no_effect = true;
            let Upload {
                published, removed, ..
            } = *upload;
            if published {
                self.violation(rule!(
                    "an owner reported a version a GET read as not published"
                ));
            }
            if removed {
                self.violation(rule!(REMOVED_UNPUBLISHED));
            }
        }
        if bound == Some(version) {
            self.violation(rule!(
                "an owner reported a version it binds as not published"
            ));
        }
    }

    /// An invalidation of `key` completed, removing the object its owner
    /// bound, whose bytes name version `removed`: that version
    /// and every collected or read publication are removed. Uploads of one
    /// key run one at a time, so an upload still running holds a newer
    /// version and stays readable once it publishes. The removed upload is
    /// marked removed; a removal of a version its owner reported as not
    /// published, of one an earlier invalidation removed, or of one no
    /// upload of the key took, is a violation.
    ///
    /// `bound` is whether the owner's index still binds `key` once the
    /// invalidation reported the removal.
    fn invalidated(&mut self, key: u8, removed: u32, bound: bool) {
        if bound {
            self.violation(rule!(
                "an owner reported a removal while its index binds the key"
            ));
        }
        let Some(upload) = self.keys[usize::from(key)].uploads.get_mut(&removed) else {
            self.foreign(rule!(
                "an invalidation removed bytes no upload of its key wrote"
            ));
            return;
        };
        let (again, no_effect) = (upload.removed, upload.no_effect);
        upload.removed = true;
        if again {
            self.violation(rule!(REMOVED_REBOUND));
        }
        if no_effect {
            self.violation(rule!(REMOVED_UNPUBLISHED));
        }
        let state = &mut self.keys[usize::from(key)];
        let newest = state
            .uploads
            .iter()
            .rev()
            .find(|(_, upload)| upload.published)
            .map_or(removed, |(&version, _)| version.max(removed));
        match newest.checked_add(1) {
            Some(next) => state.floor = state.floor.max(next),
            None => {
                self.first.record(Failure::Unsuccessful(
                    "an invalidation's floor passed the version counter's end",
                ));
            }
        }
        self.reached.invalidated += 1;
    }

    /// The version below the next one an upload of `key` takes, `u32::MAX`
    /// once the key's counter ended; `None` while the next version is 0.
    fn taken(&self, key: u8) -> Option<u32> {
        match self.keys[usize::from(key)].next {
            Some(next) => next.checked_sub(1),
            None => Some(u32::MAX),
        }
    }

    /// The endpoint `endpoint`, as the invalidate's terminal names it,
    /// acknowledged an INVALIDATE of `key` over every version up to
    /// `newest`. Where [`routed`](Self::routed) refuses that endpoint, the
    /// acknowledgment is the routing rule's violation and changes nothing
    /// more; `false` then. The contract's owner
    /// removed the key's object when it first held the
    /// request's entry, and its coverage refuses a later fill of those
    /// versions, so a GET issued from now on may return none of them and
    /// that owner's index may bind none. Each upload of the key to
    /// that owner up to `newest` is marked covered, which
    /// [`binding_rule`](Self::binding_rule) reads while the checker
    /// carries the upload: right after this call, for the binding the
    /// index holds when the acknowledgment arrives, then when an upload's
    /// publication is collected and at every stopped boundary. An upload
    /// admitted before the INVALIDATE that publishes after it is one of
    /// them. A binding that comes and goes between those points is not
    /// observed.
    fn acknowledged(&mut self, key: u8, newest: u32, endpoint: Option<u32>) -> bool {
        if !self.routed(key, endpoint, Judgment::Acknowledgment) {
            return false;
        }
        let owner = self.route(key);
        let state = &mut self.keys[usize::from(key)];
        for (_, upload) in state.uploads.range_mut(..=newest) {
            upload.covered |= upload.owner == owner;
        }
        match newest.checked_add(1) {
            Some(next) => {
                state.floor = state.floor.max(next);
            }
            None => {
                self.first.record(Failure::Unsuccessful(
                    "an invalidation's floor passed the version counter's end",
                ));
            }
        }
        self.reached.invalidated += 1;
        true
    }

    /// An invalidation completed and reported no removal; `bound` is
    /// whether the owner's index bound the key when the call began.
    fn unremoved(&mut self, bound: bool) {
        if bound {
            self.violation(rule!(
                "an owner reported no removal while its index bound the key"
            ));
        }
    }

    /// An invalidation reported removing `removed`, where `before` is the
    /// allocation the owner's index bound the key to when the call began:
    /// a removal of any other allocation disagrees with the index. A
    /// removal while the index bound the key to none passes, since storage
    /// may end another key's mapping of the same fingerprint.
    fn removal(&self, before: Option<AllocationId>, removed: AllocationId) {
        if before.is_some_and(|before| before != removed) {
            self.violation(rule!(
                "an owner reported removing an allocation its index did not bind"
            ));
        }
    }

    fn floor(&self, key: u8) -> u32 {
        self.keys[usize::from(key)].floor
    }

    fn recorded(&self, key: u8, bytes: &[u8]) -> Option<u32> {
        let (named, written, version) = decoded(bytes)?;
        let upload = self.keys.get(usize::from(key))?.uploads.get(&version)?;
        (named == key && upload.owner == written && upload.len as usize == bytes.len())
            .then_some(version)
    }

    /// The version of `key` a read returned, when it completed and `bytes`
    /// are exactly the object an upload of `key` wrote at that version.
    fn complete_read(&self, complete: bool, key: u8, bytes: &[u8]) -> Option<u32> {
        if !complete {
            return None;
        }
        self.recorded(key, bytes)
    }

    /// The rule an index breaks by binding the upload of `key` at `version`
    /// sent to `owner`: one its owner reported as not published, one an
    /// invalidation removed or an acknowledged INVALIDATE covers, or one
    /// older than an upload of the key to the same owner whose publication
    /// was collected or read. `None` for a binding no rule refuses and for
    /// a version no upload took.
    fn binding_rule(&self, key: u8, version: u32, owner: u8) -> Option<RuleText> {
        let uploads = &self.keys.get(usize::from(key))?.uploads;
        let upload = uploads.get(&version)?;
        if upload.no_effect {
            return Some(rule!(
                "an owner binds a version it reported as not published"
            ));
        }
        if upload.removed {
            return Some(rule!(REMOVED_REBOUND));
        }
        if upload.covered {
            return Some(rule!(COVERED_REBOUND));
        }
        uploads
            .range((
                std::ops::Bound::Excluded(version),
                std::ops::Bound::Unbounded,
            ))
            .any(|(_, newer)| newer.published && newer.owner == owner)
            .then_some(rule!(
                "an owner binds a version older than one it published"
            ))
    }

    /// Judges `owner`'s index binding of `key`, `bound`, as the upload of
    /// `key` at `version` reports publication: a binding of another version,
    /// or of bytes no upload of the key wrote, and a binding
    /// [`binding_rule`](Self::binding_rule) refuses are violations. Whether
    /// the index binds this upload.
    fn collected(&self, key: u8, version: u32, owner: u8, bound: Option<Option<u32>>) -> bool {
        match bound {
            None => false,
            Some(bound) if bound != Some(version) => {
                self.violation(rule!(
                    "an owner reported a publication while its index binds another version"
                ));
                false
            }
            Some(_) => {
                if let Some(rule) = self.binding_rule(key, version, owner) {
                    self.violation(rule);
                }
                true
            }
        }
    }

    /// The value of `read`, recording its failure as the run's first when it
    /// failed.
    fn settled<T>(&self, read: Result<T, Failure>) -> Option<T> {
        read.map_err(|failure| self.first.record(failure)).ok()
    }

    fn violation(&self, rule: RuleText) {
        self.first
            .record(Failure::Violation(Obligation::History, rule));
    }

    fn foreign(&self, rule: RuleText) {
        self.first
            .record(Failure::Violation(Obligation::Bytes, rule));
    }

    /// The stale-read plant's replacement for a complete read of `bytes`:
    /// the object of the newest publication of their key below their
    /// version, built for the owner `bytes` name. `None` unless `bytes` are
    /// exactly a recorded upload's object that its owner did not report as
    /// not published.
    fn older_publication(&self, bytes: &[u8]) -> Option<Vec<u8>> {
        let (key, owner, version) = decoded(bytes)?;
        let uploads = &self.keys.get(usize::from(key))?.uploads;
        uploads.get(&version).filter(|named| {
            !named.no_effect && named.owner == owner && named.len as usize == bytes.len()
        })?;
        let (&older, upload) = uploads
            .range(..version)
            .rev()
            .find(|(_, upload)| upload.published)?;
        Some(content(key, older, owner, upload.len))
    }

    /// Judges a decided GET, and keeps what it read exactly as `last` and,
    /// for a probe's read, the miss its own owner gave as `missed`.
    fn decided(&mut self, get: Judged, ended: impl Into<Ended>, bytes: &[u8]) {
        self.missed = None;
        self.last = self
            .judged(get, ended.into(), bytes)
            .zip(get.owner)
            .map(|(version, owner)| (owner, get.key, version));
    }

    /// Whether `bytes` are a prefix of one upload of `key` its owner did
    /// not report as unpublished.
    fn prefix_of_one(&self, key: u8, bytes: &[u8]) -> bool {
        self.prefixed(key, bytes).next().is_some()
    }

    /// The version and record of each upload of `key` whose object starts
    /// with `bytes`.
    fn starting<'b>(
        &'b self,
        key: u8,
        bytes: &'b [u8],
    ) -> impl Iterator<Item = (u32, &'b Upload)> + 'b {
        self.keys[usize::from(key)]
            .uploads
            .iter()
            .filter(move |(version, upload)| {
                bytes.len() <= upload.len as usize
                    && content(key, **version, upload.owner, upload.len)[..bytes.len()] == *bytes
            })
            .map(|(&version, upload)| (version, upload))
    }

    /// The version and owner of each upload of `key` whose object starts
    /// with `bytes`, among the uploads still reported as possibly published.
    fn prefixed<'b>(&'b self, key: u8, bytes: &'b [u8]) -> impl Iterator<Item = (u32, u8)> + 'b {
        self.starting(key, bytes)
            .filter(|(_, upload)| !upload.no_effect)
            .map(|(version, upload)| (version, upload.owner))
    }

    /// The version of each upload the GET could read complete that starts
    /// with `bytes`: one sent to the owner the GET is judged under, which
    /// the contract names, at or above the GET's floor, and not reported
    /// as not published. A GET judged under no owner could read none.
    fn readable<'b>(&'b self, get: Judged, bytes: &'b [u8]) -> impl Iterator<Item = u32> + 'b {
        let routed = get.owner == Some(self.route(get.key));
        routed
            .then(|| self.prefixed(get.key, bytes))
            .into_iter()
            .flatten()
            .filter(move |&(version, owner)| Some(owner) == get.owner && version >= get.floor)
            .map(|(version, _)| version)
    }

    /// The rule that the bytes of a GET that did not end complete break,
    /// whatever its ending earns: `None` for a complete GET, whose bytes
    /// [`judged`](Self::judged) holds to an upload, and for bytes that
    /// break none. The judgment of a GET records it, and so does the
    /// collection of a GET whose ending has no cause, which earns nothing
    /// and still fails for what its bytes show.
    fn unreadable(&self, get: Judged, ended: Ended, bytes: &[u8]) -> Option<Failure> {
        use Ended::{Driver, Engine, Unadmitted};
        let history = |rule| Some(Failure::Violation(Obligation::History, rule));
        let foreign = |rule| Some(Failure::Violation(Obligation::Bytes, rule));
        let key = get.key;
        match ended {
            Engine(Fetched::Complete) => None,
            Engine(Fetched::Incomplete(_)) if bytes.is_empty() => {
                foreign(rule!("an incomplete GET exposed no bytes"))
            }
            Driver if bytes.is_empty() => None,
            Engine(Fetched::Incomplete(_)) | Driver if !self.prefix_of_one(key, bytes) => {
                // The bytes are a prefix of an object of a version a window
                // cut retired, which the whole history reads as one the GET
                // could not read.
                let retired = decoded(bytes).is_some_and(|(named, _, version)| {
                    let state = &self.keys[usize::from(key)];
                    named == key
                        && version < state.retired_below
                        && !state.uploads.contains_key(&version)
                });
                if retired {
                    history(rule!(
                        "an incomplete GET exposed bytes of a version or owner it could not read"
                    ))
                } else if self.starting(key, bytes).next().is_some() {
                    history(rule!(
                        "a GET returned a version its owner reported as not published"
                    ))
                } else {
                    foreign(rule!(
                        "an incomplete GET exposed bytes no one upload of its key wrote"
                    ))
                }
            }
            Engine(Fetched::Incomplete(_)) | Driver
                if self.readable(get, bytes).next().is_none() =>
            {
                history(rule!(
                    "an incomplete GET exposed bytes of a version or owner it could not read"
                ))
            }
            Engine(Fetched::Incomplete(_)) | Driver => None,
            Engine(Fetched::Missing | Fetched::Pressure(_) | Fetched::Failed(_)) | Unadmitted
                if !bytes.is_empty() =>
            {
                foreign(rule!(
                    "a GET exposed bytes under an outcome that hands none out"
                ))
            }
            Engine(Fetched::Missing | Fetched::Pressure(_) | Fetched::Failed(_)) | Unadmitted => {
                None
            }
        }
    }

    /// The version a complete GET read when every check passes. A GET that
    /// passes raises its key's floor to the version it read, for GETs
    /// issued later. A GET an engine decided is held to the engine's own
    /// outcome: `Incomplete` exposed bytes, and `Missing`, `Pressure` and
    /// `Failed` exposed none. No outcome of an engine supplied the terminal
    /// of a GET its driver ended alone, and the bytes an engine handed it,
    /// if any, are held
    /// to what an incomplete GET's are. A GET that no endpoint admitted
    /// holds no byte: it counts as refused and learns no version, and a
    /// byte under it fails as under an engine's outcome that hands none
    /// out. A probe's read that ended with
    /// `Missing` is held to the contract's owner by the endpoint its
    /// terminal names: the contract's owner's miss is kept as `missed`,
    /// another endpoint's is the routing rule's violation, and a miss
    /// whose terminal names no endpoint is neither. A generated GET's miss
    /// is counted under whatever endpoint decided it.
    fn judged(&mut self, get: Judged, ended: Ended, bytes: &[u8]) -> Option<u32> {
        let Judged {
            client,
            owner,
            key,
            floor,
            probe,
            endpoint,
        } = get;
        use Ended::{Driver, Engine, Unadmitted};
        if let Some(failure) = self.unreadable(get, ended, bytes) {
            self.first.record(failure);
            return None;
        }
        match ended {
            Engine(Fetched::Complete) => {}
            Engine(Fetched::Incomplete(_)) | Driver => {
                self.reached.refused += u64::from(!probe);
                // When one upload the GET could read starts with the
                // prefix, as every prefix holding the object header does,
                // the owner served that upload's bytes, so it was bound.
                // A GET that holds no byte names none.
                let named = {
                    let mut readable = self.readable(get, bytes);
                    let first = readable.next().filter(|_| !bytes.is_empty());
                    first.filter(|_| readable.next().is_none())
                };
                if let Some(version) = named {
                    self.keys[usize::from(key)].learned(version);
                }
                return None;
            }
            Engine(Fetched::Missing) => {
                self.reached.misses += u64::from(!probe);
                if probe && endpoint.is_some() && self.routed(key, endpoint, Judgment::Miss) {
                    self.missed = Some((self.route(key), key));
                }
                return None;
            }
            Engine(Fetched::Pressure(_) | Fetched::Failed(_)) | Unadmitted => {
                self.reached.refused += u64::from(!probe);
                return None;
            }
        }
        if let Some((named, _, version)) = decoded(bytes) {
            let state = &self.keys[usize::from(key)];
            if named == key
                && !state.uploads.contains_key(&version)
                && version < state.retired_below
            {
                self.violation(rule!(
                    "a GET returned a version older than one collected or removed before it"
                ));
                return None;
            }
        }
        let Some(version) = self.recorded(key, bytes) else {
            self.foreign(rule!("a GET returned bytes no upload of its key wrote"));
            return None;
        };
        let upload = self.keys[usize::from(key)].uploads[&version];
        if upload.no_effect {
            self.violation(rule!(
                "a GET returned a version its owner reported as not published"
            ));
            return None;
        }
        // A complete read is held to the contract's owner twice: by the
        // owner its upload was sent to, and by the endpoint its terminal
        // names, unnarrowed, with no other owner in a missing one's place.
        // Where the driver's mark of its own takes names the endpoint
        // whose engine handed the read its bytes, that endpoint is held to
        // the same owner: the read is judged under no owner where the two
        // differ, and where no mark names one endpoint.
        if upload.owner != self.route(key) {
            self.unrouted(Comparison::Recorded, Judgment::Read);
            return None;
        }
        if endpoint != Some(u32::from(upload.owner)) || owner != Some(upload.owner) {
            self.unrouted(Comparison::Endpoint, Judgment::Read);
            return None;
        }
        if version < floor {
            self.violation(rule!(
                "a GET returned a version older than one collected or removed before it"
            ));
            return None;
        }
        self.keys[usize::from(key)].learned(version);
        if probe {
            return Some(version);
        }
        self.reached.hits += 1;
        let served = &mut self.served[client];
        served[usize::from(upload.owner)] = true;
        if served.iter().filter(|&&at| at).count() >= 2 {
            self.reached.cross += 1;
        }
        Some(version)
    }
}

/// How a GET ended, as the checker judges it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Ended {
    /// An engine decided the GET: the outcome the engine gave it, as its
    /// driver read it ahead of the driver's own terminal.
    Engine(Fetched),
    /// The driver alone ended the GET, at its deadline, by the caller's
    /// cancel, or by refusing for its manifest an object an engine
    /// completed: an engine may have admitted it before, and a step of it
    /// may have taken fragments. No engine gave the GET this ending, and
    /// the checker names no outcome of an engine for it.
    Driver,
    /// No endpoint of the GET's slot admitted it, and its driver ended it
    /// `OwnerUnavailable`: no engine held a request of it, so no step of
    /// it took a fragment and it holds no byte.
    Unadmitted,
}

impl From<Fetched> for Ended {
    fn from(outcome: Fetched) -> Self {
        Self::Engine(outcome)
    }
}

/// A decided GET as the checker judges it: the logical client that issued
/// it, the owner it is judged under, its key, the key's floor when it was
/// issued, whether it was a healthy phase's probe, which reaches no
/// coverage count, and the endpoint whose reply decided it, as its
/// terminal names it, at its full width: `None` where the terminal names
/// none. `owner` is the owner of the run that the terminal names, where
/// it names one; with none, the endpoint whose engine handed the GET
/// bytes or, with neither, the partition that tracks it. It is `None`
/// where the terminal names a number that no owner of the run has, and
/// where the terminal names another endpoint than the one whose engine
/// handed the GET its bytes, by the driver's mark of its own takes, and
/// for a complete read of an object that holds a byte where no mark
/// names the one endpoint that handed it its fragments: no
/// owner served such a GET as its terminal says.
#[derive(Clone, Copy, Debug)]
struct Judged {
    client: usize,
    owner: Option<u8>,
    key: u8,
    floor: u32,
    probe: bool,
    endpoint: Option<u32>,
}

/// One GET a logical client holds at a cell.
struct Get {
    id: Handle,
    key: u8,
    floor: u32,
    /// Window cuts before the GET was issued.
    window: u32,
    /// Entries of the partition's unremoved-plant acknowledgments taken
    /// before the GET was issued.
    acknowledged: usize,
    /// The GET's issue number at its partition, from 1.
    issue: u64,
    probe: bool,
    /// The generator cancelled the GET, which it does once.
    cancelled: bool,
    /// The deadline the GET was submitted with.
    deadline_us: u64,
}

/// Client 0's upload at a cell.
struct Put {
    id: Handle,
    key: u8,
    version: u32,
    outcome: Option<UploadOutcome>,
    /// The endpoint whose reply decided the upload, as its collected
    /// terminal names it.
    endpoint: Option<u32>,
    /// Whether this upload is a healthy phase's probe, whose upload stays
    /// until the cluster takes its outcome.
    probe: bool,
}

/// How the GET whose driver wrote `terminal` ended, `engine` being the
/// outcome an engine gave it, by the driver's record of what its step read
/// from the engine ahead of the terminal. A terminal that folds an
/// engine's outcome is judged under that outcome: `Complete` and `Missing`
/// under their own, `Pressure` under the engine's `Pressure` of its
/// status, and `Failed` under the engine's `Failed` or `Incomplete` of its
/// status, which the terminal does not tell apart. The driver alone ended
/// every other GET: one with the terminal `Expired` or `Cancelled`, which
/// no outcome of an engine supplied, and one an engine completed that the
/// driver failed for its manifest; and one with the terminal
/// `OwnerUnavailable`, which the driver writes for a GET that no endpoint
/// admitted, is held apart from those.
fn ended(terminal: &Terminal, engine: Option<Fetched>) -> Ended {
    match (terminal.outcome, terminal.status, engine) {
        (Outcome::Complete, None, Some(Fetched::Complete)) => Ended::Engine(Fetched::Complete),
        (Outcome::Missing, None, Some(Fetched::Missing)) => Ended::Engine(Fetched::Missing),
        (Outcome::Pressure, Some(status), Some(Fetched::Pressure(given))) if given == status => {
            Ended::Engine(Fetched::Pressure(given))
        }
        (
            Outcome::Failed,
            Some(status),
            Some(engine @ (Fetched::Failed(given) | Fetched::Incomplete(given))),
        ) if given == status => Ended::Engine(engine),
        (Outcome::Failed, Some(Status::IntegrityError), Some(Fetched::Complete))
        | (Outcome::Expired | Outcome::Cancelled, None, None) => Ended::Driver,
        (Outcome::OwnerUnavailable, None, None) => Ended::Unadmitted,
        // A driver ends a get in no other way: the rest are a put's and an invalidate's endings, the stop's, which a hosted handle writes, and a terminal that is no fold of the outcome its step read.
        (outcome, status, engine) => unreachable!(
            "a get ended {outcome:?} with status {status:?} under the engine's {engine:?}"
        ),
    }
}

/// The outcome a turn's observation names for a collected GET. For a GET
/// an engine decided it is the engine's own. The observation has no
/// variant for a GET its driver ended alone, and the record keeps the
/// layout its bundles hold for one: the engine's classifier over the
/// terminal's status, or, where the terminal carries none, over the status
/// the engine gives its wait, a cancel and a refused admission, `exposed`
/// being whether an engine handed the GET a fragment. The checker reads
/// nothing of that layout.
fn laid_out(terminal: &Terminal, ended: Ended, exposed: bool) -> Fetched {
    let status = match (ended, terminal.outcome, terminal.status) {
        (Ended::Engine(outcome), _, _) => return outcome,
        (Ended::Driver | Ended::Unadmitted, _, Some(status)) => status,
        (Ended::Driver, Outcome::Expired, None) => Status::TimedOut,
        (Ended::Driver, Outcome::Cancelled, None) => Status::Cancelled,
        (Ended::Driver | Ended::Unadmitted, _, None) => Status::OwnerUnavailable,
    };
    Fetched::of(status, exposed)
}

/// The outcome an upload's terminal reports, as the engine names it: a put
/// its deadline ended may be published, and one no endpoint of its slot
/// admitted left nothing. `None` for a terminal that reads `Published`
/// and is none that a driver writes for a publication: a driver ends a put
/// `Published` on the reply of the owner that an engine's admission sent
/// it to, so that terminal holds its admission and carries no status,
/// which a failed put's alone does. The endpoint it names is held to the
/// routing contract where the publication is judged.
fn uploaded(terminal: &Terminal) -> Option<UploadOutcome> {
    let admitted = terminal.admitted_us.is_some();
    Some(match (terminal.outcome, terminal.status) {
        (Outcome::Published, None) if admitted => UploadOutcome::Published,
        (Outcome::Published, _) => return None,
        (Outcome::Failed, Some(status)) => UploadOutcome::Failed(status),
        (Outcome::NotStarted | Outcome::OwnerUnavailable, _) => UploadOutcome::NotStarted,
        (Outcome::Unknown | Outcome::Expired, _) => UploadOutcome::Unknown,
        // A driver ends a put in no other way: the rest are a get's and an invalidate's endings, the stop's, and a failed put, which carries the owner's status.
        (outcome, status) => unreachable!("a put ended {outcome:?} with status {status:?}"),
    })
}

thread_local! {
    /// A case's planted fault: the links of this cell's owner lose every
    /// datagram in every phase, so the owner never answers a client; with
    /// a client named, that client's link of the cell alone, so the owner
    /// answers every other client.
    static SILENT: std::cell::Cell<Option<(u8, Option<usize>)>> =
        const { std::cell::Cell::new(None) };
}

/// The planted fault of [`silenced`] and of [`silenced_toward`], taken
/// out again where this drops.
struct Silenced;

impl Drop for Silenced {
    fn drop(&mut self) {
        SILENT.set(None);
    }
}

/// Plants, for the cluster worlds run on this thread while the returned
/// guard lives, an owner of cell `cell` that never answers.
fn silenced(cell: u8) -> Silenced {
    SILENT.set(Some((cell, None)));
    Silenced
}

/// Plants, for the partitions that take their faults on this thread while
/// the returned guard lives, a link between `client` and the owner of
/// cell `cell` that loses every datagram, with the cell's other links as
/// the faults it takes leave them.
fn silenced_toward(cell: u8, client: usize) -> Silenced {
    SILENT.set(Some((cell, Some(client))));
    Silenced
}

/// One owner's partition of the cluster: its stand, the operations the
/// logical clients hold at it, and the checks of its stopped boundaries.
struct Part<'s, 'm> {
    cell: u8,
    stand: Stand<'s, 'm>,
    /// The cluster's logical clients, which every partition shares.
    clients: Rc<RefCell<Clients<'m>>>,
    /// The key function the drivers of those clients were given, which
    /// the wrong-owner plant's mark reads.
    key_function: KeyFunction,
    owner_due: u64,
    service_due: u64,
    gets: [Vec<Get>; CLIENTS],
    put: Option<Put>,
    registry: Registry,
    lenses: Lenses,
    audited: [usize; 2],
    /// Slots a publication at this owner has bound, so a slot bound again
    /// counts as reuse.
    slots: Vec<usize>,
    /// Collected operations whose engine requests their drivers have yet
    /// to retire: a request keeps its receive promise or source slots
    /// until its driver retires it. A collected invalidate stands here
    /// too, whatever its outcome, until its entry left its driver's table.
    retiring: [Vec<Handle>; CLIENTS],
    /// The device's outcomes, absorbed after every event this partition
    /// applies, so its bounded event log drops none unread.
    device: Audit,
    /// Device events logged over its life that `device` has read.
    device_seen: u64,
    /// The number of GETs of this partition that a client's driver took, of
    /// every key and whether or not an engine has admitted each yet: the
    /// issue number of the latest, 0 before the first.
    accepted_gets: u64,
    /// At the partition's next collected upload the leak plant plants an
    /// upload at client 0's engine of this owner that nothing retires.
    leak: bool,
    /// The leaked-unit plant reserved its unit.
    leaked_unit: bool,
    /// A stopped boundary passed since the datagram accounts were last
    /// judged; [`Part::account`] judges them after the conservation rule.
    accounts_due: bool,
    /// The owner's polls and disk service rest until this time while the
    /// cluster rests; maintenance resumes there.
    resting: u64,
    /// Injected link faults read from the links' audits, over the run.
    injected: u64,
    /// The run's chooser, which decides each command's device fault.
    draws: Draws,
    /// The incarnation of the owner's storage key-pair actor, whose sites
    /// the device fault draws use.
    incarnation: u32,
    /// The coverage store's client under versioned sessions: the owner
    /// writes its coverage pages through it.
    store: Option<StoreClient<Shared, MemLog>>,
    /// The invalidates client 0's driver accepted whose terminal is yet to
    /// be collected, oldest first. Each leaves the list when its terminal
    /// is collected, acknowledged or not; [`Part::take_acknowledgments`]
    /// names the endings. A healthy phase holds its probes while the list
    /// holds one.
    invalidating: Vec<Invalidating>,
    /// Under the unremoved plant, the key and newest version of each
    /// invalidate client 0's driver ended acknowledged, in the order their
    /// terminals were collected.
    unremoved: Vec<(u8, u32)>,
    /// Under the unremoved plant, an upload's outcome collection or a
    /// stopped boundary found the index binding a version one of those
    /// acknowledgments named: an upload that published after the
    /// acknowledgment, or an object bound since before it. The entries and
    /// the binding are read here, apart from the checker's coverage marks,
    /// so a run that binds one and fails no check is a missed control.
    /// [`Cluster::planted`] reads it beside [`Checker::acted`].
    late: bool,
    /// The device faults in force.
    device_faults: DeviceFaults,
    /// The first device fault draw the chooser refused.
    draw_error: Option<ChoiceError>,
    /// The device faults this partition attached.
    applied: Applied,
    /// The most records one link audit held before passing ones retired.
    kept_peak: usize,
    /// What the turn's action collected at this partition.
    collected: Collected,
}

/// What the cluster asks of one owner's partition. The trait erases each
/// partition's stand lifetimes, so a world's partitions are of one type
/// whatever memory their stands borrow, and a test's stand-in for a
/// partition joins them.
trait Cell {
    fn runnable(&self, now: u64, out: &mut Vec<Candidate>);
    fn next_due(&self, now: u64) -> Option<u64>;
    fn advance(&mut self, now: u64, checker: &Checker);
    /// Runs the registry and media check on the partition's state, and
    /// fails an index binding that [`Checker::binding_rule`] refuses.
    fn check(&mut self, checker: &Checker);
    /// Judges the partition's storage tables with the conservation rule,
    /// recording a failure in `checker`; returns whether the rule ran. The
    /// default, for a partition that holds no storage, returns `false`.
    fn conserve(&mut self, _checker: &Checker) -> bool {
        false
    }
    /// Judges the owner's datagram accounts when a stopped boundary left
    /// them due, recording a failure in `checker`. The default, for a
    /// partition with no owner, judges nothing.
    fn account(&mut self, _checker: &Checker) {}
    fn apply(&mut self, event: &Candidate, now: u64, checker: &mut Checker, plant: Plant) -> u64;
    /// Reports to `checker` each invalidate of this partition that its
    /// driver has ended since the last call, as the turn of client 0's
    /// driver that ended it would: the cluster calls it behind every
    /// event, since a driver turns at its own candidate and behind every
    /// submit and cancel. The default, for a partition no driver serves,
    /// reports nothing.
    fn acknowledged(&mut self, _checker: &mut Checker, _plant: Plant) {}
    /// Issues a GET of `key` by `client`, recording the key's floor and the
    /// window cuts so far as `issued`; a `probe` GET is the healthy phase's
    /// own read.
    fn get(&mut self, client: usize, key: u8, issued: (u32, u32), probe: bool, now: u64) -> u64;
    fn put(&mut self, key: u8, version: u32, object: Vec<u8>, probe: bool, now: u64) -> u64;
    /// Invalidates `key`. Under versioned sessions the call submits client
    /// 0's invalidate to its driver, `APPLIED` when the driver accepted
    /// the submit, and the acknowledgment reaches `checker` behind the
    /// event in which client 0's driver ends the invalidate. Otherwise the
    /// call invalidates at the owner and reports the
    /// result to `checker`; `APPLIED` when the owner removed an object. A
    /// failed read of the index before the call, or a binding of bytes no
    /// upload of `key` wrote, refuses the invalidation.
    fn invalidate(&mut self, key: u8, now: u64, checker: &mut Checker, plant: Plant) -> u64;
    /// Whether `client` holds an undecided GET of `key`.
    fn cancellable(&self, client: usize, key: u8) -> bool;
    fn cancel(&mut self, client: usize, key: u8, now: u64) -> u64;
    fn set_faults(&mut self, links: Faults, device: DeviceFaults, release: TxRelease);
    /// A link holds a device reference of a datagram: one it has queued,
    /// or one it delivered whose reference the sender is yet to reclaim.
    fn returning(&self) -> bool;
    fn active(&self, client: usize) -> bool;
    fn pending(&self, client: usize) -> usize;
    fn uploading(&self) -> bool;
    /// No GET or upload is outstanding, no invalidate a driver accepted
    /// waits for the collection of its terminal, and the owner holds no
    /// active or draining request: a healthy phase probes a quiesced owner.
    fn idle(&self) -> bool;
    /// Drops each collected operation whose engine request its driver has
    /// retired, and each collected invalidate whose entry left its
    /// driver's table; whether none remains.
    fn retired(&mut self) -> bool;
    /// No collected operation waits for its driver to retire its engine
    /// request, no engine of a client at this owner holds a live request
    /// or a receive reservation, no source slot holds a piece and no
    /// upload is live.
    fn reclaimed(&self) -> bool;
    /// Takes a decided probe upload's outcome, with the endpoint whose
    /// reply decided it, as its terminal names it.
    fn take_probe(&mut self) -> Option<(UploadOutcome, Option<u32>)>;
    fn fills_stopped(&self) -> bool;
    /// Takes what the partition collected since the last call.
    fn take_collected(&mut self) -> Collected;
    fn audits(&mut self, out: &mut Vec<Event>);
    /// Reads the device events logged since the last call into the
    /// partition's device audit.
    fn absorb(&mut self);
    fn verdict(&self) -> Verdict;
    fn take_draw_errors(&mut self);
    fn defect(&self) -> Option<Defect>;
    fn set_clocks(&self, now: u64);
    /// Faults its links delivered: injected audit records.
    fn injected(&self) -> u64;
    /// Truncated datagrams the partition's links delivered toward its
    /// owner, and those its owner dropped as truncated; a partition with
    /// no links has neither.
    fn truncation(&self) -> Truncation {
        Truncation::default()
    }
    /// The device faults the partition attached, by kind.
    fn applied(&self) -> Applied;
    /// Whether an outcome collection or a stopped boundary of this
    /// partition observed the unremoved plant's effect, which the
    /// partition alone records.
    fn late(&self) -> bool {
        false
    }
    /// Rests the owner's polls and disk service until `until`.
    fn rest(&mut self, until: u64);
    /// Each outstanding GET's key and floor.
    fn outstanding(&self, out: &mut Vec<(u8, u32)>);
    /// The key and version of the partition's upload while it holds one,
    /// whose outcome a window cut keeps checkable.
    fn uploading_version(&self) -> Option<(u8, u32)>;
    /// Retires registry content of uploads `checker` retired; returns the
    /// entries that remain.
    fn compact(&mut self, checker: &Checker) -> usize;
    /// Audit records the links keep now, which the link audits bound.
    fn kept(&self) -> usize;
    /// The most registry entries the partition held at once, and the most
    /// records one of its link audits held at once before it retired the
    /// passing ones.
    fn peaks(&self) -> (usize, usize);
    /// Arms the leak plant: the partition's next collected upload plants an
    /// upload at client 0's engine of its owner that nothing retires.
    fn leak(&mut self);
    /// Changes a payload byte of a bound uploaded object; whether one was
    /// bound. The stopped boundary that follows detects it.
    fn corrupt(&mut self, keys: u8) -> bool;
}

impl<'s, 'm> Part<'s, 'm> {
    fn inbound(&self, side: usize, net: usize) -> bool {
        self.stand.nets[net].borrow().receivable(side) > 0
    }

    /// Draws the device fault of the command `event` names, ready entry
    /// `index` of `stage`, when this selection executes the command: an
    /// `Execute` selection, or a `Post` selection of a command still in
    /// the `Execute` ready set. The rates in force now decide, whenever the
    /// command was submitted, and two zero rates draw nothing. One draw
    /// below [`DRAW`] selects the kind through [`device_kind`]; a prefix hit
    /// draws again at the same site for its length, from one sector to the
    /// command's length. A torn write the device refuses as `Qualified`
    /// carries [`refused_tear`]'s fault instead; any other refusal is a harness
    /// defect and panics. A draw the chooser refuses latches as the
    /// partition's draw error and leaves the command sound.
    fn fault_command(&mut self, event: &Candidate, stage: Stage, index: usize) {
        let rates = self.device_faults;
        // A disk candidate's byte 10 names its operation: 0 a read, 1 a write.
        let (op, error, prefix) = match event.0[10] {
            0 => (Operation::Read, rates.read_error, rates.read_partial),
            _ => (Operation::Write, rates.write_error, rates.write_torn),
        };
        if error + prefix == 0 {
            return;
        }
        if stage == Stage::Post {
            let mut unmoved = *event;
            unmoved.0[1] = Stage::Execute as u8;
            if !self
                .stand
                .control
                .candidates(Stage::Execute)
                .contains(&unmoved)
            {
                return;
            }
        }
        // Bytes 11 and 12 give the command's length in 512-byte sectors.
        let length = u16::from_be_bytes([event.0[11], event.0[12]]);
        let site = device_site(actors(self.cell).0, op);
        let Some(drawn) = self.latched(site, DRAW) else {
            return;
        };
        let Some(kind) = device_kind(drawn, error, prefix) else {
            return;
        };
        let sectors = match kind {
            DeviceKind::Error => 0,
            DeviceKind::Prefix => {
                let Some(drawn) = self.latched(site, u64::from(length)) else {
                    return;
                };
                1 + drawn as u32
            }
        };
        let token = self.stand.control.ready(stage)[index];
        let len = u32::from(length) * SECTOR as u32;
        let fault = device_fault(op, kind, sectors);
        match self.attach(token, fault, len) {
            Ok(()) => {
                let applied = &mut self.applied;
                *match (op, kind) {
                    (Operation::Write, DeviceKind::Error) => &mut applied.write_error,
                    (Operation::Read, DeviceKind::Error) => &mut applied.read_error,
                    (Operation::Write, DeviceKind::Prefix) => &mut applied.write_torn,
                    (Operation::Read, DeviceKind::Prefix) => &mut applied.read_partial,
                } += 1;
                if let Fault::TornWrite { sectors } | Fault::PartialReadFailure { sectors } = fault
                    && (2..u32::from(length)).contains(&sectors)
                {
                    applied.interior += 1;
                }
            }
            Err(ScriptRefusal {
                reason: ScriptReason::Qualified(_),
                ..
            }) => {
                if let Err(refusal) = self.attach(token, refused_tear(op), len) {
                    panic!("{refusal:?}\n{}", self.stand.control.describe());
                }
                self.applied.torn_refused += 1;
            }
            Err(refusal) => panic!("{refusal:?}\n{}", self.stand.control.describe()),
        }
    }

    /// Draws below `bound` at `site` for the partition's incarnation; a
    /// draw the chooser refuses latches as the partition's first draw
    /// error and returns `None`.
    fn latched(&mut self, site: Site, bound: u64) -> Option<u64> {
        let drawn = self
            .draws
            .borrow_mut()
            .bounded(site, self.incarnation, bound);
        drawn
            .map_err(|error| self.draw_error.get_or_insert(error))
            .ok()
    }

    /// Attaches `fault` to the pending command `token` of `len` bytes, the
    /// one place the world attaches a device fault: a generated profile
    /// draws honest faults only, and a prefix covers at least one sector
    /// and at most the command, so an admitted prefix fault moves bytes.
    fn attach(&self, token: CommandToken, fault: Fault, len: u32) -> Result<(), ScriptRefusal> {
        assert_eq!(
            fault.report(len),
            Honesty::Honest,
            "a generated profile draws {fault:?}, a lying fault"
        );
        if let Fault::TornWrite { sectors } | Fault::PartialReadFailure { sectors } = fault {
            assert!(
                (1..=len / SECTOR as u32).contains(&sectors),
                "a prefix of {sectors} sectors on a command of {len} bytes"
            );
        }
        self.stand.control.try_fault(token, fault)
    }

    /// Submits client 0's invalidate of `key` over every version the key
    /// has taken and tracks it until its terminal; `REFUSED` when the key
    /// took no version or the driver refused the submit. Under the
    /// unremoved plant the invalidate names [`untaken`]'s key in place of
    /// `key`.
    fn request_invalidation(&mut self, key: u8, now: u64, checker: &Checker, plant: Plant) -> u64 {
        let Some(newest) = checker.taken(key) else {
            return REFUSED;
        };
        let named = match plant {
            Plant::Unremoved => untaken(key),
            _ => key_bytes(key),
        };
        let submit = Submit {
            key: named,
            request: Request::Invalidate {
                low: 1,
                high: cache_version(newest),
            },
            intended_us: now,
            attempted_us: now,
            deadline_us: now + WAIT_US,
            buffer: Box::default(),
        };
        let Ok(id) = self.clients.borrow_mut().submit(0, submit, now) else {
            return REFUSED;
        };
        self.invalidating.push(Invalidating { id, key, newest });
        APPLIED
    }

    /// Whether the wrong-owner plant acted in the decision of `key` whose
    /// terminal names `endpoint`: one predicate for a complete read, a
    /// probe's miss, a publication and an acknowledgment. The plant is the
    /// drivers' key function. It has an effect on a key where the slot it
    /// names is one of the run's owners and another than the slot
    /// [`key_number`] names, and it acted where that planted endpoint
    /// decided. A key function that names a number no owner has names no
    /// slot, so a terminal that names the same number shows no decision of
    /// a planted owner. A terminal that
    /// names no endpoint, the endpoint the contract names or a number no
    /// owner has shows no effect of the plant. The mark reads nothing of the
    /// checker, so a judgment that took such a decision would leave the
    /// run's end [`UNSEEN`], and not that of a plant with no effect.
    fn diverted(&self, plant: Plant, key: u8, endpoint: Option<u32>) -> bool {
        let owners = self.clients.borrow().owners();
        let key = key_bytes(key);
        let planted = (self.key_function)(&key, owners);
        let contract = key_number(&key, owners);
        plant == Plant::WrongOwner
            && planted < owners
            && planted != contract
            && endpoint == Some(planted)
    }

    /// Collects the terminal of each tracked invalidate that has one, and
    /// reports each acknowledged one to `checker` under the owner whose
    /// INVALIDATED decided it, the endpoint its terminal names. An
    /// acknowledgment counts only under a terminal that holds its
    /// admission, the turn in which a transport took the INVALIDATE: one
    /// with none, and an ending that a driver writes for no invalidate,
    /// earn nothing and end the run unsuccessful under [`UNSHOWN`]. An
    /// acknowledgment by another owner than the routing contract names for
    /// the key, or one whose terminal names no owner of the run, fails the
    /// routing rule there and ends the report. For the
    /// contract's owner the call fails
    /// this partition's index when [`Checker::binding_rule`] refuses the
    /// version it binds the key to, as it does a version that invalidate
    /// named while the checker carries its upload; an index read that
    /// fails is the run's failure. Under the unremoved plant it also
    /// records each one for the plant's own judgment. An invalidate that
    /// ended in any other way that a driver ends one is dropped: one its
    /// endpoint refused unsent,
    /// as an endpoint with no session or no route at the offer does, one
    /// its deadline ended, one its caller cancelled, and a sent one that
    /// its endpoint's next session
    /// ended or whose endpoint's session a withdrawn route withheld. It
    /// raises no floor and covers nothing. The key
    /// and version reported are the ones the invalidate was submitted
    /// with. Each collected invalidate's handle is kept for its owner's
    /// judgment of retired work, ahead of the branch on its outcome.
    /// Invalidates that one event ended reach the checker in the
    /// order of their submits to this partition, and the cluster calls its
    /// partitions in cell order, whatever order the INVALIDATED frames
    /// arrived in.
    fn take_acknowledgments(&mut self, checker: &mut Checker, plant: Plant) {
        let mut at = 0;
        while at < self.invalidating.len() {
            let id = self.invalidating[at].id;
            let Some(Decided { terminal, .. }) = self.clients.borrow_mut().collect(0, id) else {
                at += 1;
                continue;
            };
            let sent = self.invalidating.remove(at);
            self.retiring[0].push(id);
            match terminal.outcome {
                // A driver ends an invalidate acknowledged behind the turn
                // in which a transport took its INVALIDATE.
                Outcome::Acknowledged if terminal.admitted_us.is_some() => {}
                // An invalidate that ended unsent, at its deadline, with
                // its session or by a cancel earns nothing and fails
                // nothing.
                Outcome::OwnerUnavailable
                | Outcome::Expired
                | Outcome::Failed
                | Outcome::Cancelled => continue,
                // An acknowledgment of an invalidate that no transport
                // took, and an ending that a driver writes for no
                // invalidate, earn nothing, and the run cannot pass.
                _ => {
                    checker.first.record(Failure::Unsuccessful(UNSHOWN));
                    continue;
                }
            }
            // The wrong-owner plant's mark is its own, made ahead of the
            // judgment and apart from it.
            checker.acted |= self.diverted(plant, sent.key, terminal.endpoint);
            // An owner the contract does not name for the key acknowledged,
            // or the terminal names no owner: the routing rule fails here,
            // and the acknowledgment raises no floor, covers nothing and is
            // judged against no index.
            if !checker.acknowledged(sent.key, sent.newest, terminal.endpoint) {
                continue;
            }
            let owner = checker.route(sent.key);
            // The owner removed the key's object before it acknowledged,
            // so its index binds none of the versions the INVALIDATE
            // named. The binding is judged as a stopped boundary judges
            // it, for an upload the checker still carries.
            let bound = checker
                .settled(self.bound(sent.key, checker))
                .flatten()
                .and_then(|(_, version)| version);
            if plant == Plant::Unremoved {
                let acknowledged = (sent.key, sent.newest);
                checker.acted |=
                    bound.is_some_and(|version| names(&[acknowledged], sent.key, version));
                self.unremoved.push(acknowledged);
            }
            if let Some(rule) =
                bound.and_then(|version| checker.binding_rule(sent.key, version, owner))
            {
                checker.violation(rule);
            }
        }
    }

    /// Writes the coverage pages of the INVALIDATEs the owner holds, which
    /// queues the INVALIDATED of each one whose page write committed, and
    /// returns how many entries the writes acknowledged. A withdrawal ends
    /// the run unsuccessful.
    fn cover(&mut self, now: u64, checker: &Checker) -> u64 {
        let store = self.store.as_mut().expect("a versioned partition");
        let mut acknowledged = Vec::new();
        match self
            .stand
            .owner
            .cover_pending(store, &mut acknowledged, now)
        {
            Ok(()) => {
                if !acknowledged.is_empty() {
                    self.owner_due = now;
                }
                acknowledged.len() as u64
            }
            Err(_) => {
                checker.first.record(Failure::Unsuccessful(WITHDRAWN));
                REFUSED
            }
        }
    }

    /// The first `found` returns, over each record the index binds: its
    /// allocation, the key it binds and its bytes. A lens read that fails,
    /// or a binding whose record fails verification, is the error.
    fn find_bound<T>(
        &self,
        mut found: impl FnMut(AllocationId, [u8; 32], &[u8]) -> Option<T>,
    ) -> Result<Option<T>, Failure> {
        let media = self.stand.media();
        let storage = media.storage();
        let (mut bindings, mut facts, mut record) = (Vec::new(), Vec::new(), Vec::new());
        let unreadable = |_| Failure::Unsuccessful("the storage was no longer live");
        storage.bindings_into(&mut bindings).map_err(unreadable)?;
        storage.slot_facts_into(&mut facts).map_err(unreadable)?;
        for &binding in &bindings {
            let (bound, _, payload) = media.bound_record(binding, &facts, &mut record)?;
            let slot = binding.identity.slot as usize;
            // `bound_record` verified a resident fact at this slot.
            let allocation = AllocationId::new(SlotIndex(slot), facts[slot].incarnation);
            if let Some(found) = found(allocation, bound, payload) {
                return Ok(Some(found));
            }
        }
        Ok(None)
    }

    /// The allocation the index binds `key` to, and the version its bytes
    /// name when they are an object of `key`, when it binds one.
    fn bound(
        &self,
        key: u8,
        checker: &Checker,
    ) -> Result<Option<(AllocationId, Option<u32>)>, Failure> {
        self.find_bound(|allocation, bound, payload| {
            (bound == key_bytes(key)).then(|| (allocation, checker.recorded(key, payload)))
        })
    }

    /// Collects the terminal of GET `at` of `client` and judges it, under
    /// the outcome an engine gave it or as one its driver ended alone, as
    /// [`ended`] reads the terminal beside the driver's record of the
    /// engine's outcome. The checker reads a complete object from the
    /// terminal, and for a GET that did not complete the bytes an engine
    /// handed it, from the driver's record of its own takes. The driver's
    /// mark of a get whose step took a fragment, which stands whether or
    /// not the record of the bytes was armed, lays out the turn's
    /// observation of a GET its driver ended alone and enters one
    /// judgment: a GET that did not end complete, whose mark says a step
    /// took a fragment while the record holds no entry of it, or an entry
    /// with no byte, fails as an
    /// incomplete GET that exposed no bytes, and a GET that no endpoint
    /// admitted fails under such a mark as it does under a byte. The mark
    /// names no outcome and checks no prefix. It names the endpoint whose
    /// engine handed the fragments out, which is the handing endpoint the
    /// judgment reads, and bytes that the record holds under no mark fail
    /// as bytes do under an ending that hands none out.
    /// The buffer the terminal returns says nothing of the bytes handed: a
    /// driver lends an engine the buffer for the fragments that arrive, in
    /// any order, and clears what it lent where the get fails, though no
    /// step took a fragment. The owner that served the GET is the endpoint
    /// whose reply
    /// decided it, as the terminal names it; with none, the endpoint whose
    /// engine handed it bytes; and with neither, a GET that no reply
    /// decided and that exposed no byte, this partition's owner, which the
    /// drivers' key function names for its key. Such a terminal says that
    /// the driver observed no deciding reply, never that the owner sent
    /// none: a reply can have arrived and lost to what ended the GET, its
    /// deadline among them. The checker is handed the terminal's own
    /// endpoint beside that owner, and holds a complete read and a probe's
    /// miss to it.
    fn read(
        &mut self,
        client: usize,
        at: usize,
        now: u64,
        checker: &mut Checker,
        plant: Plant,
    ) -> u64 {
        let id = self.gets[client][at].id;
        let Some(decided) = self.clients.borrow_mut().collect(client, id) else {
            return REFUSED;
        };
        let Decided {
            terminal,
            handed,
            handing,
            exposed,
            engine,
            unallocated,
            taken_us,
        } = decided;
        let get = self.gets[client].remove(at);
        self.retiring[client].push(id);
        // The kept-slot plant acts once, at the first read collected behind
        // its arming, at the engine that served the read.
        if plant == Plant::KeptSlot
            && checker.planted
            && checker.leaked.is_none()
            && (self.clients.borrow_mut()).keep(client, self.cell, key_bytes(get.key), now)
        {
            checker.leaked = Some(self.cell);
        }
        // The armed plant acted at this get where the outcome its engine
        // gave it reads `Failed` while the driver's mark says a step of it
        // took a fragment: an engine hands a get it fails no byte, so the
        // pair is the plant's trace on this very get. The plant's own
        // count is of the thread, and says nothing of which get it
        // changed.
        checker.acted |= plant == Plant::FailedBehind
            && checker.planted
            && handed
            && matches!(engine, Some(Fetched::Failed(_)));
        let ended = ended(&terminal, engine);
        // An ending that the driver alone gave is held to its cause, which
        // the terminal's outcome does not prove. No reply of an owner
        // decided such an ending, so its terminal names no endpoint, and
        // its time is the time of the clients' turn that took the terminal,
        // which is the driver's turn that wrote it, and not the time the
        // terminal states. A get that no endpoint
        // admitted has no admission time, and its driver ended it in the
        // turn of the refusal, ahead of its deadline. A cancel is
        // the issuer's own, taken ahead of the deadline, where a driver
        // ends a get by the deadline alone, and a deadline is the one the
        // get was submitted
        // with. The driver fails a get that its engine completed for one
        // cause, a fragment's manifest that names allocation zero, which
        // its test record keeps beside the engine's outcome.
        let local = terminal.endpoint.is_none();
        let due = taken_us >= get.deadline_us;
        let caused = match (ended, terminal.outcome) {
            (Ended::Engine(_), _) => true,
            (Ended::Unadmitted, _) => terminal.admitted_us.is_none() && local && !due,
            (Ended::Driver, Outcome::Cancelled) => get.cancelled && local && !due,
            (Ended::Driver, Outcome::Expired) => local && due,
            (Ended::Driver, _) => unallocated,
        };
        // The owner the get is judged under, with each endpoint read at its
        // full width: the one the terminal names, where it names one; with
        // none, the one whose engine handed the get its fragments, by the
        // driver's mark of its own takes; with neither, this partition's. A
        // number that no owner of the run has names no owner, and a
        // terminal that names another endpoint than the one that handed
        // the get its bytes names none that served it. A complete read of
        // an object that holds a byte took a fragment, so its mark names
        // the endpoint that handed it out: where the mark is absent, or
        // its takes named two endpoints, no owner is shown to have served
        // the read, whatever its terminal names. The mark stands with or
        // without the record of the fragments' bytes.
        let named = terminal.endpoint;
        let complete = terminal.outcome == Outcome::Complete;
        let owners = self.clients.borrow().owners();
        let owner = match (named, handing) {
            (_, None) if complete && !terminal.bytes().is_empty() => None,
            (Some(named), Some(handing)) if named != handing => None,
            (Some(endpoint), _) | (None, Some(endpoint)) => {
                (u8::try_from(endpoint).ok()).filter(|&owner| u32::from(owner) < owners)
            }
            (None, None) => Some(self.cell),
        };
        // The kept-lease plant asks once, behind its arming, for the key of
        // a complete read its own owner served, at the engine that read it.
        if plant == Plant::KeptLease
            && checker.planted
            && checker.leaked.is_none()
            && complete
            && owner == Some(self.cell)
            && (self.clients.borrow_mut()).ask(client, self.cell, key_bytes(get.key), now)
        {
            checker.leaked = Some(self.cell);
        }
        // A get that did not end complete is judged on the bytes its steps
        // took, and the driver's mark of a take and its record of the
        // bytes have to agree on them. Where the mark says a step took a
        // fragment and the
        // record holds no entry of it, or an entry with no byte, the
        // evidence is lost, and the read
        // fails as an incomplete GET that exposed none does, whatever ended
        // it but one: the mark alone names no outcome and checks no prefix.
        // Under a get that no endpoint admitted the mark is itself the
        // failure, as a byte is, since such a get took nothing. Where the
        // record holds bytes and no mark says that a step took them, the
        // bytes are no evidence of what an engine handed out, and the read
        // fails as bytes do under an ending that hands none out.
        let recorded = (exposed.as_ref()).is_some_and(|exposed| !exposed.bytes.is_empty());
        let lost = !complete && handed && !recorded;
        let unmarked = !complete && !handed && recorded;
        let mut bytes = if complete {
            terminal.bytes().to_vec()
        } else {
            exposed.map_or_else(Vec::new, |exposed| exposed.bytes)
        };
        let logical = u16::try_from(client).expect("a client index");
        let observed = laid_out(&terminal, ended, handed);
        // The turn's record names the endpoint as the terminal gives it, at
        // the record's width, and puts no owner of the run in the place of
        // a number that none has. Where the terminal names none, a complete
        // get has no owner to name, and any other get keeps the endpoint
        // that handed it bytes or, with neither, this partition, which its
        // drivers sent it to.
        let recorded = match (named, handing) {
            (Some(endpoint), _) => u16::try_from(endpoint).unwrap_or(u16::MAX),
            (None, _) if complete => u16::MAX,
            (None, Some(endpoint)) => u16::try_from(endpoint).unwrap_or(u16::MAX),
            (None, None) => self.cell.into(),
        };
        self.collected
            .add(Collected::Get(logical, recorded, observed));
        let judged = Judged {
            client,
            owner,
            key: get.key,
            floor: get.floor,
            probe: get.probe,
            endpoint: terminal.endpoint,
        };
        let older = match plant {
            _ if !complete => None,
            Plant::StaleRead => checker.older_publication(&bytes),
            Plant::LateStale
                if checker.planted && get.window < checker.windows && get.floor > 0 =>
            {
                decoded(&bytes).map(|(key, owner, _)| {
                    let older = get.floor - 1;
                    let len = checker.keys[usize::from(key)]
                        .uploads
                        .get(&older)
                        .map_or(bytes.len() as u32, |upload| upload.len);
                    content(key, older, owner, len)
                })
            }
            _ => None,
        };
        if let Some(older) = older {
            checker.acted |= decoded(&older).is_some_and(|(_, _, version)| version < get.floor);
            bytes = older;
        }
        // The wrong-owner plant's mark stands at each decision of a read
        // that the routing rule judges: a complete read, and the miss of a
        // healthy phase's probe.
        let missed = get.probe && ended == Ended::Engine(Fetched::Missing);
        checker.acted |= (complete || missed) && self.diverted(plant, get.key, terminal.endpoint);
        // The plant acted once a GET issued after an acknowledgment of its
        // key completes with a version that acknowledgment named.
        checker.acted |= plant == Plant::Unremoved
            && complete
            && decoded(&bytes).is_some_and(|(key, _, version)| {
                names(&self.unremoved[..get.acknowledged], key, version)
            });
        // The plant decides on a copy, so the read it consults can borrow
        // the checker's uploads.
        let mut order = checker.order;
        let selected = order.decided(client, get.issue, get.key, || {
            checker.complete_read(complete, get.key, &bytes)
        });
        checker.order = order;
        if (selected || plant == Plant::Misread && complete) && misread(&mut bytes) {
            checker.acted = true;
        }
        if lost || unmarked {
            checker.foreign(if unmarked || ended == Ended::Unadmitted {
                rule!("a GET exposed bytes under an outcome that hands none out")
            } else {
                rule!("an incomplete GET exposed no bytes")
            });
            // The GET read nothing the checker can judge, and what the GET
            // before it read stands for no later one.
            (checker.last, checker.missed) = (None, None);
            return APPLIED;
        }
        // An ending with no cause is judged under no ending: the driver's
        // terminal contradicts its own record or what the get's issuer
        // knows, so the run cannot pass, and the get counts nowhere and
        // reads nothing. Its bytes are held to the rules all the same:
        // where they break a rule of the cache, the run fails for that
        // rule, and it ends under the text of an ending with no cause only
        // where they break none.
        if !caused {
            let broken = checker.unreadable(judged, ended, &bytes);
            let failure = broken.unwrap_or(Failure::Unsuccessful(UNCAUSED));
            checker.first.record(failure);
            (checker.last, checker.missed) = (None, None);
            return APPLIED;
        }
        checker.decided(judged, ended, &bytes);
        APPLIED
    }

    /// Collects the terminal of the partition's upload and reports its
    /// outcome to `checker`. The turn's record names the owner whose reply
    /// decided it, the endpoint its terminal names, or this partition's
    /// owner where no reply did. A publication is judged under the owner
    /// its upload was sent to and under the endpoint its terminal names,
    /// in that order: one whose upload records another owner than the
    /// routing contract names for the key, one that another owner than the
    /// contract's decided, or one whose terminal names
    /// no owner of the run, fails the routing rule here, raises no floor,
    /// earns no count and is judged against no index. A terminal that
    /// reads `Published` under a status or with no admission earns no
    /// publication either, is judged as an upload of which nothing is
    /// known, and ends the run unsuccessful under [`UNSHOWN`].
    /// Under the armed leak plant the collection also plants
    /// the leak at client 0's engine of this owner.
    fn collect_put(&mut self, now: u64, checker: &mut Checker, plant: Plant) -> u64 {
        let Some(put) = self.put.as_mut() else {
            return REFUSED;
        };
        let Some(Decided { terminal, .. }) = self.clients.borrow_mut().collect(0, put.id) else {
            return REFUSED;
        };
        // A terminal that reads `Published` and is none that a driver
        // writes for a publication earns none, and the run cannot pass:
        // nothing is known of what the upload left.
        let outcome = uploaded(&terminal).unwrap_or_else(|| {
            checker.first.record(Failure::Unsuccessful(UNSHOWN));
            UploadOutcome::Unknown
        });
        // The turn's record names the endpoint as the terminal gives it, at
        // the record's width. Where the terminal names none, a publication
        // has no owner to name, and any other ending, which no reply
        // decided, keeps this partition.
        let recorded = match terminal.endpoint {
            Some(endpoint) => u16::try_from(endpoint).unwrap_or(u16::MAX),
            None if outcome == UploadOutcome::Published => u16::MAX,
            None => self.cell.into(),
        };
        self.collected.add(Collected::Put(0, recorded, outcome));
        put.outcome = Some(outcome);
        put.endpoint = terminal.endpoint;
        self.retiring[0].push(put.id);
        let (key, version, probe) = (put.key, put.version, put.probe);
        if self.leak && self.clients.borrow_mut().leak(key_bytes(key), now) {
            self.leak = false;
            checker.leaked = Some(self.cell);
        }
        let published = outcome == UploadOutcome::Published;
        // The wrong-owner plant's mark is its own, made ahead of the
        // judgment and apart from it.
        checker.acted |= published && self.diverted(plant, key, terminal.endpoint);
        let routed = !published || checker.published_on_route(key, version, terminal.endpoint);
        match outcome {
            UploadOutcome::Published if !routed => {}
            UploadOutcome::Published => {
                checker.published(key, version, probe);
                checker.order.published(key, version, self.accepted_gets);
                let bound = checker.settled(self.bound(key, checker));
                if let Some(Some((_, Some(bound)))) = bound {
                    self.late |= names(&self.unremoved, key, bound);
                }
                if let Some(bound) = bound
                    && let Some((allocation, _)) = bound.filter(|&(_, named)| {
                        checker.collected(key, version, checker.route(key), Some(named))
                    })
                {
                    let slot = allocation.slot_index();
                    if self.slots.contains(&slot) {
                        checker.reached.reused += 1;
                    } else {
                        self.slots.push(slot);
                    }
                }
            }
            UploadOutcome::Failed(_) | UploadOutcome::NotStarted => {
                if let Some(bound) = checker.settled(self.bound(key, checker)) {
                    let bound = bound.and_then(|(_, version)| version);
                    self.late |= bound.is_some_and(|bound| names(&self.unremoved, key, bound));
                    checker.unpublished(key, version, bound);
                }
            }
            UploadOutcome::Unknown => {}
        }
        // A probe's upload stays until the cluster takes its outcome.
        if !probe {
            self.put = None;
        }
        upload_code(outcome)
    }
}

impl Cell for Part<'_, '_> {
    fn runnable(&self, now: u64, out: &mut Vec<Candidate>) {
        let cell = self.cell;
        let owner_inbound = (0..2)
            .any(|net| self.inbound(1, net) || self.stand.nets[net].borrow().reclaimable(1) > 0);
        if self.owner_due <= now || owner_inbound || self.stand.control.deliverable() > 0 {
            out.push(candidate(OWNER_POLL, cell, 0, 0, 0, 0));
        }
        let clients = self.clients.borrow();
        for (client, gets) in self.gets.iter().enumerate() {
            for (at, get) in gets.iter().enumerate() {
                if clients.decided(client, get.id) {
                    out.push(candidate(READ, cell, client, at as u32, 0, 0));
                }
            }
        }
        if self.service_due <= now {
            out.push(candidate(SERVICE, cell, 0, 0, 0, 0));
        }
        if self.store.is_some() && self.stand.owner.held_invalidations() > 0 {
            out.push(candidate(COVER, cell, 0, 0, 0, 0));
        }
        if let Some(put) = &self.put
            && put.outcome.is_none()
            && clients.decided(0, put.id)
        {
            out.push(candidate(OUTCOME, cell, 0, 0, put.key, 0));
        }
        // A disk candidate carries the partition in its ordinal's top byte,
        // which every ordinal below 2^56 leaves zero; `apply` clears it again
        // before matching the device's own candidate.
        for stage in STAGES {
            for mut disk in self.stand.control.candidates(stage) {
                assert_eq!(disk.0[2], 0, "a disk ordinal below 2^56");
                disk.0[2] = cell;
                out.push(disk);
            }
        }
    }

    fn next_due(&self, now: u64) -> Option<u64> {
        let arrivals = self
            .stand
            .nets
            .iter()
            .flat_map(|net| {
                let net = net.borrow();
                [net.next_arrival(), net.next_return()]
            })
            .flatten()
            .map(|turn| turn * LINK_TURN_US);
        [self.owner_due, self.service_due]
            .into_iter()
            .chain(arrivals)
            .filter(|&due| due > now)
            .min()
    }

    fn advance(&mut self, now: u64, checker: &Checker) {
        for net in &self.stand.nets {
            net.borrow_mut().advance(now / LINK_TURN_US);
        }
        self.check(checker);
    }

    fn check(&mut self, checker: &Checker) {
        let media = self.stand.media();
        if let Err(failure) = boundary(&media, &self.registry, &mut self.lenses) {
            checker.first.record(failure);
        }
        self.accounts_due = true;
        // The header names the upload, so only an object whose header
        // names a binding a rule refuses is rebuilt in full. The plant's
        // late effect is read from each header before the rule is, from
        // this partition's own acknowledgments. A refused binding ends the
        // walk, and the run then has a failure and reads no effect.
        let mut late = self.late;
        let refused = self.find_bound(|_, _, payload| {
            let (key, owner, version) = header(payload)?;
            late |= owner == self.cell && names(&self.unremoved, key, version);
            checker
                .binding_rule(key, version, owner)
                .filter(|_| decoded(payload).is_some())
        });
        self.late = late;
        if let Some(Some(rule)) = checker.settled(refused) {
            checker.violation(rule);
        }
    }

    fn late(&self) -> bool {
        self.late
    }

    fn account(&mut self, checker: &Checker) {
        if std::mem::take(&mut self.accounts_due)
            && let Err(failure) = self.stand.accounts()
        {
            checker.first.record(failure);
        }
    }

    fn conserve(&mut self, checker: &Checker) -> bool {
        let before = self.lenses.judgments();
        if let Err(failure) = conserved(self.stand.storage, &mut self.lenses) {
            checker.first.record(failure);
        }
        self.lenses.judgments() > before
    }

    fn apply(&mut self, event: &Candidate, now: u64, checker: &mut Checker, plant: Plant) -> u64 {
        let bytes = event.0;
        self.retired();
        if bytes[0] == Domain::Disk as u8 {
            let mut wanted = *event;
            wanted.0[2] = 0;
            let stage = STAGES
                .into_iter()
                .find(|stage| *stage as u8 == bytes[1])
                .expect("a disk stage");
            let index = self
                .stand
                .control
                .candidates(stage)
                .iter()
                .position(|known| *known == wanted)
                .expect("a selected disk event is ready");
            if stage != Stage::Admit {
                self.fault_command(&wanted, stage, index);
            }
            let selected = self
                .stand
                .control
                .select(stage, index)
                .expect("a ready entry");
            return selected.token.raw();
        }
        let client = usize::from(bytes[3]);
        let arg = u32::from_be_bytes(bytes[4..8].try_into().expect("four bytes"));
        match bytes[1] {
            OWNER_POLL => {
                if plant == Plant::LeakedUnit
                    && checker.planted
                    && self.cell == 0
                    && !self.leaked_unit
                {
                    self.leaked_unit = leak_unit(self.stand.storage);
                    checker.acted |= self.leaked_unit;
                }
                let uncounted = plant == Plant::Uncounted && checker.planted && self.cell == 0;
                if uncounted
                    && self.stand.owner.transport().swallow_unarmed()
                    && (0..2).any(|net| self.inbound(1, net))
                {
                    self.stand.owner.transport_mut().swallow_next();
                }
                let (before, report, due, outcome) = poll_owner(&mut self.stand.owner, now);
                checker.acted |= uncounted && self.stand.owner.transport().swallowed();
                check_turn_limits(
                    &self.stand.owner,
                    (&before, &report),
                    u64::from(OWNER.batch),
                    OWNER.follow.wake,
                );
                self.owner_due = due.max(self.resting);
                outcome
            }
            COVER => self.cover(now, checker),
            SERVICE => {
                let calls = self.stand.control.driver_calls();
                self.stand.owner.service_disk();
                self.service_due = (now + super::super::owner::MAINTAIN_REST_US).max(self.resting);
                (self.stand.control.driver_calls() - calls) as u64
            }
            READ => self.read(client, arg as usize, now, checker, plant),
            OUTCOME => self.collect_put(now, checker, plant),
            code => unreachable!("cell event code {code}"),
        }
    }

    fn acknowledged(&mut self, checker: &mut Checker, plant: Plant) {
        self.take_acknowledgments(checker, plant);
    }

    fn get(
        &mut self,
        client: usize,
        key: u8,
        (floor, window): (u32, u32),
        probe: bool,
        now: u64,
    ) -> u64 {
        let buffer = vec![0; BODY_CAP as usize].into_boxed_slice();
        let submit = Submit {
            key: key_bytes(key),
            request: Request::Get,
            intended_us: now,
            attempted_us: now,
            deadline_us: now + WAIT_US,
            buffer,
        };
        let Ok(id) = self.clients.borrow_mut().submit(client, submit, now) else {
            return REFUSED;
        };
        self.accepted_gets += 1;
        self.gets[client].push(Get {
            id,
            key,
            floor,
            window,
            acknowledged: self.unremoved.len(),
            issue: self.accepted_gets,
            probe,
            cancelled: false,
            deadline_us: now + WAIT_US,
        });
        APPLIED
    }

    fn put(&mut self, key: u8, version: u32, object: Vec<u8>, probe: bool, now: u64) -> u64 {
        let named = CacheVersion(match self.store {
            Some(_) => cache_version(version),
            None => 0,
        });
        let submit = Submit {
            key: key_bytes(key),
            request: Request::Put {
                version: named,
                metadata_len: 0,
                body_len: object.len() as u32,
                ttl_ms: TTL_MS,
            },
            intended_us: now,
            attempted_us: now,
            deadline_us: now + WAIT_US,
            buffer: object.clone().into_boxed_slice(),
        };
        let Ok(id) = self.clients.borrow_mut().submit(0, submit, now) else {
            return REFUSED;
        };
        self.registry
            .register(key_bytes(key), upload_label(key, version), 0, object);
        self.put = Some(Put {
            id,
            key,
            version,
            outcome: None,
            endpoint: None,
            probe,
        });
        APPLIED
    }

    fn invalidate(&mut self, key: u8, now: u64, checker: &mut Checker, plant: Plant) -> u64 {
        if self.store.is_some() {
            return self.request_invalidation(key, now, checker, plant);
        }
        let Some(before) = checker.settled(self.bound(key, checker)) else {
            return REFUSED;
        };
        if let Some((_, None)) = before {
            checker.foreign(rule!("an owner binds bytes no upload of its key wrote"));
            return REFUSED;
        }
        let mut budget = WorkBudget::new(1 << 20);
        let Ok(done) = self.stand.owner.invalidate(&key_bytes(key), 3, &mut budget) else {
            return REFUSED;
        };
        let Some((removed, _)) = done.removed else {
            checker.unremoved(before.is_some());
            return REFUSED;
        };
        checker.removal(before.map(|(allocation, _)| allocation), removed);
        self.owner_due = now;
        // With the index binding `key` to none, the removal ended another
        // key's mapping of the same fingerprint, so `key`'s versions, floor
        // and counts stay as they were.
        let Some((_, Some(version))) = before else {
            return APPLIED;
        };
        let after = checker
            .settled(self.bound(key, checker))
            .is_some_and(|after| after.is_some());
        checker.invalidated(key, version, after);
        APPLIED
    }

    fn cancellable(&self, client: usize, key: u8) -> bool {
        let clients = self.clients.borrow();
        self.gets[client]
            .iter()
            .any(|get| get.key == key && !get.cancelled && !clients.decided(client, get.id))
    }

    fn cancel(&mut self, client: usize, key: u8, now: u64) -> u64 {
        let mut clients = self.clients.borrow_mut();
        let Some(get) = self.gets[client]
            .iter_mut()
            .find(|get| get.key == key && !get.cancelled && !clients.decided(client, get.id))
        else {
            return REFUSED;
        };
        get.cancelled = clients.cancel(client, get.id, now);
        u64::from(get.cancelled)
    }

    fn set_faults(&mut self, links: Faults, device: DeviceFaults, release: TxRelease) {
        for (client, net) in self.stand.nets.iter().enumerate() {
            let silent = SILENT.get().is_some_and(|(cell, toward)| {
                cell == self.cell && toward.is_none_or(|toward| toward == client)
            });
            let links = match silent {
                true => Faults { loss: 100, ..links },
                false => links,
            };
            let mut net = net.borrow_mut();
            net.set_faults(0, links);
            net.set_faults(1, links);
            net.set_tx_release(release);
        }
        self.device_faults = device;
    }

    fn returning(&self) -> bool {
        self.stand
            .nets
            .iter()
            .any(|net| net.borrow().nic_held() > 0)
    }

    fn active(&self, client: usize) -> bool {
        self.clients.borrow().active(client, self.cell)
    }

    fn pending(&self, client: usize) -> usize {
        self.gets[client].len()
    }

    fn uploading(&self) -> bool {
        self.put.is_some()
    }

    fn idle(&self) -> bool {
        let census = self.stand.owner.census();
        self.gets.iter().all(Vec::is_empty)
            && self.put.is_none()
            && self.invalidating.is_empty()
            && census.active + census.draining == 0
    }

    fn retired(&mut self) -> bool {
        let clients = self.clients.borrow();
        for (client, retiring) in self.retiring.iter_mut().enumerate() {
            retiring.retain(|&id| !clients.retired(client, id));
        }
        self.retiring.iter().all(Vec::is_empty)
    }

    fn reclaimed(&self) -> bool {
        self.retiring.iter().all(Vec::is_empty) && self.clients.borrow().reclaimed(self.cell)
    }

    fn take_probe(&mut self) -> Option<(UploadOutcome, Option<u32>)> {
        let put = self.put.as_ref().filter(|put| put.probe)?;
        let decided = (put.outcome?, put.endpoint);
        self.put = None;
        Some(decided)
    }

    fn fills_stopped(&self) -> bool {
        self.stand.owner.storage().kept_units() != 0
    }

    fn take_collected(&mut self) -> Collected {
        std::mem::take(&mut self.collected)
    }

    /// Emits the audit records the links added since the last call, then
    /// retires the passing ones it read, so the link audits keep only
    /// failing records between calls.
    fn audits(&mut self, out: &mut Vec<Event>) {
        for net in 0..2 {
            let mut link = self.stand.nets[net].borrow_mut();
            let records = link.audit().records();
            for record in &records[self.audited[net].min(records.len())..] {
                // A cluster AUDIT event names partition `cell`'s link `net`
                // as `2 * cell + net`.
                out.push(super::bundle::audit_event(
                    2 * self.cell + net as u8,
                    record,
                ));
                self.injected += u64::from(record.class == Class::Injected);
            }
            self.kept_peak = self.kept_peak.max(records.len());
            let from = self.audited[net].min(records.len());
            self.audited[net] = link.retire_audit(from);
        }
    }

    fn absorb(&mut self) {
        self.device.absorb_since(
            &self.stand.control,
            u16::from(self.cell),
            &mut self.device_seen,
        );
    }

    fn verdict(&self) -> Verdict {
        self.stand.nets[0]
            .borrow()
            .verdict(&[])
            .then(self.stand.nets[1].borrow().verdict(&[]))
            .then(self.device.verdict(&[]))
    }

    fn take_draw_errors(&mut self) {
        for net in &self.stand.nets {
            net.borrow_mut().take_draw_error();
        }
        self.draw_error = None;
    }

    fn defect(&self) -> Option<Defect> {
        self.stand
            .nets
            .iter()
            .find_map(|net| net.borrow().draw_error())
            .or(self.draw_error)
            .map(Defect::Choice)
    }

    fn set_clocks(&self, now: u64) {
        set_clock(self.stand.storage, &[Some(ticks(now))]);
    }

    fn injected(&self) -> u64 {
        self.injected
    }

    fn truncation(&self) -> Truncation {
        Truncation {
            delivered: self
                .stand
                .nets
                .iter()
                .map(|net| net.borrow().report(1).truncated)
                .sum(),
            dropped: self.stand.owner.report().dropped_by
                [crate::net::DropReason::Truncated as usize],
        }
    }

    fn applied(&self) -> Applied {
        self.applied
    }

    fn rest(&mut self, until: u64) {
        self.resting = until;
        self.owner_due = self.owner_due.max(until);
        self.service_due = self.service_due.max(until);
    }

    fn outstanding(&self, out: &mut Vec<(u8, u32)>) {
        out.extend(self.gets.iter().flatten().map(|get| (get.key, get.floor)));
    }

    fn uploading_version(&self) -> Option<(u8, u32)> {
        self.put.as_ref().map(|put| (put.key, put.version))
    }

    fn compact(&mut self, checker: &Checker) -> usize {
        self.registry.retire(|_, label| match upload_of(label) {
            Some((key, version)) => checker
                .keys
                .get(usize::from(key))
                .is_none_or(|state| version >= state.retired_below),
            None => true,
        });
        self.registry.len()
    }

    fn kept(&self) -> usize {
        self.stand
            .nets
            .iter()
            .map(|net| net.borrow().audit().records().len())
            .sum()
    }

    fn peaks(&self) -> (usize, usize) {
        (self.registry.peak(), self.kept_peak)
    }

    fn leak(&mut self) {
        self.leak = true;
    }

    fn corrupt(&mut self, keys: u8) -> bool {
        let media = self.stand.media();
        (0..keys)
            .any(|key| super::bundle::change_published(&media, &self.stand.control, KEY_BASE + key))
    }
}

/// A healthy phase's probe of one owner.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Probe {
    /// The fresh upload is not yet issued.
    Start,
    /// The fresh upload of this version runs.
    Uploading(u32),
    /// The upload of this version published, or (`None`) the probed
    /// owner's reply refused it under storage pressure while the storage
    /// of the partition that holds the upload has stopped its fills; the
    /// read is not yet issued.
    Decided(Option<u32>),
    /// The read behind that upload runs.
    Reading(Option<u32>),
}

/// Where a run stands in its phases.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Phase {
    /// A fault phase with this many operations left to issue.
    Faulted(u32),
    /// A healthy phase waiting for every outstanding operation to decide.
    Draining,
    /// A healthy phase probing `owner` on attempt `attempt`.
    Probing {
        owner: u8,
        attempt: u32,
        probe: Probe,
    },
    /// The world rests idle until this time, then a fault phase begins.
    Resting(u64),
    Done,
}

/// The window event, recorded at every window cut. Its payload holds the
/// window's index as a little-endian `u32` in bytes 0 to 3; at byte
/// [`WINDOW_VERDICT`] 1 when the checks passed through the window's closing
/// action and every audit passed, and 0 otherwise: a recorded failure, a
/// failing audit or an inconclusive one; then from byte 5 nine
/// little-endian `u32`s, each saturating: the uploads the checker carries,
/// the registry entries every partition keeps after the cut retired
/// history, the outstanding GETs, the audit records the links keep, and the
/// publications, exact reads, delivered faults, reused slots and healed
/// phases reached so far. [`window_words`] reads the ten words in that
/// order, the index first.
pub(crate) const WINDOW: u8 = 14;

/// The byte of a [`WINDOW`] payload that holds its verdict.
pub(crate) const WINDOW_VERDICT: usize = 4;

/// The byte at which a [`WINDOW`] payload's word `n` starts: the index at
/// 0, then each later word after the verdict byte.
const fn window_word(n: usize) -> usize {
    if n == 0 {
        0
    } else {
        WINDOW_VERDICT + 1 + 4 * (n - 1)
    }
}

/// The ten words of a [`WINDOW`] payload in order: the index, carried,
/// registry, outstanding, kept, published, hits, faults, reused, healed.
pub(crate) fn window_words(payload: &[u8; crate::sim::trace::PAYLOAD]) -> [u32; 10] {
    std::array::from_fn(|n| {
        let at = window_word(n);
        u32::from_le_bytes(payload[at..at + 4].try_into().expect("four bytes"))
    })
}

const _: () = assert!(
    window_word(9) + 4 <= crate::sim::trace::PAYLOAD,
    "the window event holds every word"
);

/// What a window cut measured: the carried checker uploads, registry
/// entries, outstanding GETs and kept audit records.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct Marks {
    pub(crate) carried: u64,
    pub(crate) registry: u64,
    pub(crate) outstanding: u64,
    pub(crate) kept: u64,
}

impl Marks {
    /// Each mark the larger of `self`'s and `other`'s.
    fn max(self, other: Self) -> Self {
        Self {
            carried: self.carried.max(other.carried),
            registry: self.registry.max(other.registry),
            outstanding: self.outstanding.max(other.outstanding),
            kept: self.kept.max(other.kept),
        }
    }
}

/// The topology the root drew inside the profile's ranges.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Topology {
    pub(crate) owners: u8,
    pub(crate) keys: u8,
    /// The hot key's index, below `keys`; [`Shape::hot`] is the candidate
    /// slots its operations take.
    pub(crate) hot: u8,
}

impl Topology {
    /// The topology `bytes` select inside `shape`'s ranges.
    fn drawn(shape: &Shape, bytes: [u8; 16]) -> Self {
        let within = |(low, high): (u8, u8), byte: u8| low + byte % (high - low + 1);
        let owners = within(shape.owners, bytes[0]);
        let keys = within(shape.keys, bytes[1]).max(owners);
        Self {
            owners,
            keys,
            hot: bytes[2] % keys,
        }
    }
}

/// The reading client of a probe.
const READER: usize = CLIENTS - 1;

/// The cluster world over its partitions and its logical clients.
struct Cluster<'c> {
    shape: &'static Shape,
    topology: Topology,
    cells: Vec<Box<dyn Cell + 'c>>,
    /// The logical clients, whose drivers the controller turns.
    clients: Box<dyn Logical + 'c>,
    /// The key function the logical clients' drivers route by.
    key_function: KeyFunction,
    checker: Checker,
    phase: Phase,
    progress: u64,
    /// Actions executed since the last `emit`.
    acts: Vec<(ActionKind, u64)>,
    failure_emitted: bool,
    boundaries: u64,
    /// Conservation judgments each partition made from [`World::emit`].
    conserved: Vec<u64>,
    draw_refusal: Option<DrawRefusal>,
    puts: u64,
    /// A generated operation or probe step was refused; both wait for an
    /// event that is neither.
    stalled: bool,
    /// Each logical client's driver has held an active session with every
    /// owner at once. The drivers open their sessions in the run, and the
    /// first fault phase's operations wait for this, so the workload draws
    /// from every partition and both clients from its first operation.
    /// Nothing but those
    /// sessions sets it: while an owner never answers, its clients' drivers
    /// go on opening under their session policy, no operation is issued
    /// and no progress is made, so one of the controller's limits ends the
    /// run: its `no_progress` limit, `Inconclusive(NoProgress)`, or, where
    /// the run reaches that one first, its turn limit,
    /// `Inconclusive(Total)`, or its limit on the turns of one instant,
    /// `Inconclusive(SameTime)`; each counts as no pass.
    opened: bool,
    /// The time of the latest clock move or turn.
    now: u64,
    /// Window events not yet emitted.
    window_events: Vec<Event>,
    /// The largest of each window cut's measures.
    marks: Marks,
    /// The corrupt plant changed a byte.
    corrupted: bool,
    /// Virtual time the world spent resting between phases.
    rested_us: u64,
    /// Probe steps wait until this turn time.
    resume_at: u64,
    /// The time at which the resource judgment of the probed owner first
    /// found its links clear of device references with a decided request
    /// unretired, while a driver named a turn; `None` outside such a wait.
    clear_at: Option<u64>,
    /// The drivers' planted defect of [`Plant::FailedBehind`], once the
    /// plant is armed, taken out again where the world drops.
    failing: Option<crate::net::driver_tests::Planted>,
}

impl Cluster<'_> {
    /// Whether the control's plant did what a rule forbids: the checker
    /// recorded it, or a partition observed the unremoved plant's effect.
    fn planted(&self) -> bool {
        self.checker.acted || self.cells.iter().any(|cell| cell.late())
    }

    /// Moves the world's time to `now`, crediting the part of a rest the
    /// clock passed through.
    fn elapse(&mut self, now: u64) {
        if let Phase::Resting(until) = self.phase {
            let end = now.min(until);
            if end > self.now {
                self.rested_us += end - self.now;
            }
        }
        self.now = now;
    }

    /// Cuts a window with operations outstanding: when the profile
    /// compacts, no check failed and every audit passed, retires the
    /// history the carried frontier, outstanding GETs' floors and held
    /// uploads included, discharged, then records the window event and its
    /// marks, and arms a plant whose windows closed. The event's verdict
    /// byte holds whether the cut passed; `emit` clears it when the
    /// closing action then fails a check or audit. The cut keeps every
    /// pending operation and floor.
    fn cut(&mut self) {
        let mut outstanding = Vec::new();
        for cell in &self.cells {
            cell.outstanding(&mut outstanding);
        }
        let passing = self.passing();
        if self.shape.compact && passing {
            let mut frontier = outstanding.clone();
            frontier.extend(
                self.cells
                    .iter()
                    .filter_map(|cell| cell.uploading_version()),
            );
            self.checker.compact(&frontier);
        }
        // With the frontier unmoved, a partition's compaction retires
        // nothing.
        let registry: usize = self
            .cells
            .iter_mut()
            .map(|cell| cell.compact(&self.checker))
            .sum();
        let marks = Marks {
            carried: self.checker.carried_now() as u64,
            registry: registry as u64,
            outstanding: outstanding.len() as u64,
            kept: self.cells.iter().map(|cell| cell.kept() as u64).sum(),
        };
        self.marks = self.marks.max(marks);
        let reached = Reached {
            faults: self.cells.iter().map(|cell| cell.injected()).sum(),
            ..self.checker.reached
        };
        let index = self.checker.windows;
        self.checker.windows += 1;
        let mut payload = [0; crate::sim::trace::PAYLOAD];
        payload[WINDOW_VERDICT] = u8::from(passing);
        let words = [
            u64::from(index),
            marks.carried,
            marks.registry,
            marks.outstanding,
            marks.kept,
            reached.published,
            reached.hits,
            reached.faults,
            reached.reused,
            reached.healthy,
        ];
        for (n, word) in words.into_iter().enumerate() {
            let word = u32::try_from(word).unwrap_or(u32::MAX).to_le_bytes();
            let at = window_word(n);
            payload[at..at + 4].copy_from_slice(&word);
        }
        self.window_events.push(Event {
            kind: WINDOW,
            payload,
        });
        self.arm();
    }

    /// Whether no check failed and every partition's audit passed.
    fn passing(&self) -> bool {
        self.checker.first.get().is_none() && self.audit() == Verdict::Pass
    }

    /// The partitions' audit verdicts joined in partition order.
    fn audit(&self) -> Verdict {
        self.cells
            .iter()
            .fold(Verdict::Pass, |verdict, cell| verdict.then(cell.verdict()))
    }

    /// Arms the profile's plant once `plant_after` windows closed: under
    /// the leak plant, owner 0's next collected upload plants an upload at
    /// client 0's engine that nothing retires, and under the plant of an
    /// engine that fails behind a fragment, the drivers' steps read each
    /// engine's `Incomplete` as `Failed` from here on.
    fn arm(&mut self) {
        if !self.checker.planted && self.checker.windows >= self.shape.plant_after {
            self.checker.planted = true;
            if self.shape.plant == Plant::Leak {
                self.cells[0].leak();
            }
            if self.shape.plant == Plant::FailedBehind {
                self.failing = Some(crate::net::driver_tests::fail_behind());
            }
        }
    }

    /// The owner a key's operations go to: the one the drivers' key
    /// function names, which is the contract's or, under the wrong-owner
    /// plant, the next owner for key 0. The partition of that owner holds
    /// the key's operations.
    fn destination(&self, key: u8) -> u8 {
        let slot = (self.key_function)(&key_bytes(key), u32::from(self.topology.owners));
        u8::try_from(slot).expect("a slot below the owner count")
    }

    fn enter_faulted(&mut self) {
        let release = if self.shape.delayed_returns {
            TxRelease::Delayed(3)
        } else {
            TxRelease::AtDelivery
        };
        for cell in &mut self.cells {
            cell.set_faults(self.shape.faults, self.shape.device, release);
        }
        self.phase = Phase::Faulted(self.shape.phase_ops);
    }

    fn enter_healthy(&mut self) {
        for cell in &mut self.cells {
            cell.set_faults(Faults::default(), SOUND, TxRelease::AtDelivery);
        }
        self.phase = Phase::Draining;
    }

    /// The outcome of every GET and upload was collected: no partition
    /// holds one.
    fn decided(&self) -> bool {
        self.cells
            .iter()
            .all(|cell| !cell.uploading() && (0..CLIENTS).all(|client| cell.pending(client) == 0))
    }

    /// Generated operations valid now, the hot key's taking its weight in
    /// candidate slots.
    fn proposed(&self, out: &mut Vec<Candidate>) {
        if self.stalled || !self.opened || !matches!(self.phase, Phase::Faulted(left) if left > 0) {
            return;
        }
        let concurrency = usize::from(self.shape.concurrency);
        for key in 0..self.topology.keys {
            let owner = self.destination(key);
            let cell = &self.cells[usize::from(owner)];
            let slots = if key == self.topology.hot {
                self.shape.hot
            } else {
                1
            };
            let published = self.checker.keys[usize::from(key)].published;
            for slot in 0..slots {
                for client in 0..CLIENTS {
                    if cell.active(client) && cell.pending(client) < concurrency {
                        out.push(candidate(GET, owner, client, 0, key, slot));
                    }
                    if self.shape.cancel && cell.cancellable(client, key) {
                        out.push(candidate(CANCEL, owner, client, 0, key, slot));
                    }
                }
                if cell.active(0) && !cell.uploading() {
                    for size in 0..self.shape.sizes.len() {
                        out.push(candidate(PUT, owner, 0, size as u32, key, slot));
                    }
                }
                if self.shape.invalidate && published {
                    out.push(candidate(INVALIDATE, owner, 0, 0, key, slot));
                }
            }
        }
    }

    /// The probe step valid now, the healthy phase's own operation.
    fn probing(&self, now: u64, out: &mut Vec<Candidate>) {
        let Phase::Probing { owner, probe, .. } = self.phase else {
            return;
        };
        if now < self.resume_at {
            return;
        }
        // The probe's upload and read are held where every operation of
        // the owner's key is: at the partition the drivers route the key to.
        let cell = &self.cells[usize::from(self.destination(owner))];
        let ready = match probe {
            Probe::Start => cell.active(0) && !cell.uploading(),
            Probe::Decided(_) => cell.active(READER) && cell.pending(READER) == 0,
            Probe::Uploading(_) | Probe::Reading(_) => false,
        };
        if ready && !self.stalled {
            out.push(candidate(PROBE, owner, 0, 0, owner, 0));
        }
    }

    fn workload(
        &mut self,
        code: u8,
        owner: u8,
        (client, arg, key): (usize, u32, u8),
        now: u64,
    ) -> u64 {
        if let Phase::Faulted(left) = &mut self.phase {
            *left -= 1;
            let phase = self.checker.reached.healthy + 1;
            let window_ends = phase.is_multiple_of(u64::from(self.shape.window.max(1)))
                || phase == u64::from(self.shape.phases);
            if window_ends && *left == self.shape.phase_ops / 2 {
                self.cut();
            }
        }
        let cell = usize::from(owner);
        let (kind, outcome) = match code {
            GET => {
                let floor = (self.checker.floor(key), self.checker.windows);
                (
                    ActionKind::Get,
                    self.cells[cell].get(client, key, floor, false, now),
                )
            }
            PUT => match self.checker.next_version(key) {
                Some(_) => (
                    ActionKind::PutInvoke,
                    self.upload(owner, key, self.shape.sizes[arg as usize], false, now),
                ),
                None => {
                    self.refuse_ended();
                    (ActionKind::PutInvoke, REFUSED)
                }
            },
            INVALIDATE => (
                ActionKind::Invalidate,
                self.cells[cell].invalidate(key, now, &mut self.checker, self.shape.plant),
            ),
            CANCEL => {
                let outcome = self.cells[cell].cancel(client, key, now);
                self.checker.reached.cancelled += outcome;
                (ActionKind::Cancel, outcome)
            }
            code => unreachable!("workload code {code}"),
        };
        self.acted(kind, outcome)
    }

    /// Starts an upload of `key` of `len` bytes whose object names
    /// `owner`, at the partition the drivers route the key to; the checker
    /// records it and the run counts it only when the driver accepted it.
    fn upload(&mut self, owner: u8, key: u8, len: u32, probe: bool, now: u64) -> u64 {
        let Some(version) = self.checker.next_version(key) else {
            return REFUSED;
        };
        let object = content(key, version, owner, len);
        let home = usize::from(self.destination(key));
        let outcome = self.cells[home].put(key, version, object, probe, now);
        if outcome != REFUSED {
            self.checker.invoked(key, owner, len);
            self.puts += 1;
        }
        outcome
    }

    /// Records an executed action: progress when it was not refused, then
    /// its act for the bundle.
    fn acted(&mut self, kind: ActionKind, outcome: u64) -> u64 {
        if outcome != REFUSED {
            self.progress += 1;
        }
        self.acts.push((kind, outcome));
        outcome
    }

    /// Ends the run at an upload a key's ended version counter refuses.
    /// The refusal is the effect of the control that starts the counter at
    /// its end, so it counts that plant as acted.
    fn refuse_ended(&mut self) {
        self.checker.acted = true;
        self.checker.first.record(Failure::Unsuccessful(
            "a key's version counter reached its end",
        ));
        self.phase = Phase::Done;
    }

    /// Runs the probe step: publish a fresh version of the key the probed
    /// owner holds, then read it from the reading client.
    fn probe_step(&mut self, now: u64) -> u64 {
        let Phase::Probing {
            owner,
            attempt,
            probe,
        } = self.phase
        else {
            unreachable!("a probe outside its phase");
        };
        let (cell, key) = (usize::from(self.destination(owner)), owner);
        let (kind, outcome, next) = match probe {
            Probe::Start => {
                let Some(version) = self.checker.next_version(key) else {
                    self.refuse_ended();
                    return REFUSED;
                };
                // The probe's upload records the owner its operations are
                // sent to, as a generated upload does: the probed owner
                // under the contract's key function.
                let sent = self.destination(key);
                let outcome = self.upload(sent, key, self.shape.sizes[0], true, now);
                (ActionKind::PutInvoke, outcome, Probe::Uploading(version))
            }
            Probe::Decided(version) => {
                let floor = (self.checker.floor(key), self.checker.windows);
                let outcome = self.cells[cell].get(READER, key, floor, true, now);
                (ActionKind::Get, outcome, Probe::Reading(version))
            }
            Probe::Uploading(_) | Probe::Reading(_) => unreachable!("a probe step that waits"),
        };
        if outcome != REFUSED {
            self.phase = Phase::Probing {
                owner,
                attempt,
                probe: next,
            };
        }
        self.acted(kind, outcome)
    }

    /// Starts `owner`'s probe over, or ends the run unsuccessful once its
    /// attempts are spent.
    fn retry(&mut self, owner: u8, attempt: u32, now: u64) {
        if attempt + 1 >= PROBES {
            self.checker
                .first
                .record(Failure::Unsuccessful(PROBES_FAILED));
            self.phase = Phase::Done;
        } else {
            self.resume_at = now + RETRY_WAIT_US;
            self.phase = Phase::Probing {
                owner,
                attempt: attempt + 1,
                probe: Probe::Start,
            };
        }
    }

    /// Moves the phase on once its condition holds: a fault phase whose
    /// budget is spent heals, a sustained one once the outcomes of its GETs
    /// and uploads were also collected, a healthy phase whose GETs and
    /// uploads all decided, whose tracked invalidates all have their
    /// terminals collected, whose owners hold no request
    /// and whose links hold no device reference probes its first owner, a
    /// decided probe upload is read or retried, a decided probe read that
    /// credits its owner passes
    /// to the next owner once its owner's requests are retired and its
    /// work reclaimed, one that credits nothing starts the probe over,
    /// and the last owner's passes the world to rest, to
    /// the next fault phase or to its end; a rest whose time came begins
    /// the next fault phase. A probe read whose owner kept work waits while
    /// the owner's links hold
    /// a device reference. Behind the last returned reference an owner
    /// whose engines hold a request, a receive reservation, a source slot
    /// or an upload with every request retired ends the
    /// run unsuccessful at once: no turn of a driver frees what no request
    /// of its table holds. An owner with an unretired request waits,
    /// while a driver names a turn, for that driver to retire the request.
    /// Nothing schedules the wait's end, so the judgment falls at the first
    /// event of the run at or behind [`RETIRE_WAIT_US`] of the run's clock
    /// from that reference, and a request that stands unretired then ends
    /// the run unsuccessful. Where no driver
    /// names a turn nothing can retire the request, and the run ends so at
    /// once. The span of that second wait is counted on the run's clock and
    /// in no count of turns, and a limit of the run that falls inside it
    /// ends the run `inconclusive`, as it ends any wait.
    /// A reference the links never return keeps the healthy phase and
    /// the probe read waiting, and one of the run's limits then ends the
    /// run `inconclusive`.
    fn settle(&mut self, now: u64) {
        loop {
            match self.phase {
                Phase::Faulted(0) if !self.shape.sustained || self.decided() => {
                    self.enter_healthy();
                }
                Phase::Resting(until) if self.now >= until => self.enter_faulted(),
                Phase::Draining
                    if self
                        .cells
                        .iter()
                        .all(|cell| cell.idle() && !cell.returning()) =>
                {
                    self.phase = Phase::Probing {
                        owner: 0,
                        attempt: 0,
                        probe: Probe::Start,
                    };
                }
                Phase::Probing {
                    owner,
                    attempt,
                    probe: Probe::Uploading(version),
                } => {
                    let home = usize::from(self.destination(owner));
                    let cell = &mut self.cells[home];
                    let refused = UploadOutcome::Failed(Status::StoragePressure);
                    let decided = match cell.take_probe() {
                        Some((UploadOutcome::Published, _)) => Some(version),
                        // A refusal is the probed owner's answer where
                        // that owner's reply decided the upload.
                        Some((outcome, endpoint))
                            if outcome == refused
                                && endpoint == Some(u32::from(owner))
                                && cell.fills_stopped() =>
                        {
                            None
                        }
                        Some(_) => {
                            self.retry(owner, attempt, now);
                            continue;
                        }
                        None => return,
                    };
                    self.phase = Phase::Probing {
                        owner,
                        attempt,
                        probe: Probe::Decided(decided),
                    };
                }
                Phase::Probing {
                    owner,
                    attempt,
                    probe: Probe::Reading(version),
                } if self.cells[usize::from(self.destination(owner))].pending(READER) == 0 => {
                    let passed = match version {
                        Some(version) => self.checker.last == Some((owner, owner, version)),
                        // No fresh version stands: the probed owner's own
                        // miss, or a complete read of its key that passed
                        // every check at that owner.
                        None => {
                            let read = self.checker.last.map(|(by, key, _)| (by, key));
                            let answered = self.checker.missed.or(read);
                            answered == Some((owner, owner))
                        }
                    };
                    if !passed {
                        self.retry(owner, attempt, now);
                        continue;
                    }
                    // The kept-lease plant's own get is a request of the
                    // fixture, and no work of the owner, until the plant
                    // holds its lease or has retired a get that ended with
                    // no fragment. The owner's engines leave that one
                    // request out of what they read as kept, and the
                    // judgment reads everything else that the owner keeps
                    // while the plant asks, on the clocks below.
                    let asking = self.shape.plant == Plant::KeptLease && self.clients.asking(owner);
                    let mut turns = Vec::new();
                    self.clients.runnable(now, &mut turns);
                    let turning = !turns.is_empty() || self.clients.next_due(now).is_some();
                    let owned = &mut self.cells[usize::from(owner)];
                    let unretired = !owned.retired();
                    let kept = unretired || !owned.reclaimed();
                    // A client keeps an upload's source slot while the
                    // device holds a reference to it, so the judgment
                    // waits for the links to return every reference.
                    if kept && owned.returning() {
                        self.clear_at = None;
                        return;
                    }
                    // A driver retires an engine request in a turn of its
                    // own, so behind the last returned reference the
                    // judgment of an unretired request waits
                    // `RETIRE_WAIT_US` for the turns a driver names, and
                    // no longer. An engine's request or reservation, a
                    // source slot or an upload that stands with every
                    // request retired is held by no request of a driver's
                    // table, so no turn frees it and it waits for none.
                    if unretired && turning {
                        let clear = *self.clear_at.get_or_insert(now);
                        if now - clear < RETIRE_WAIT_US {
                            return;
                        }
                    }
                    self.clear_at = None;
                    // Where the owner keeps nothing else, the judgment
                    // waits for the plant alone: a judgment that fell while
                    // the plant's get stands would pass the probe on ahead
                    // of the lease it is there to find, so it waits as it
                    // waits for a link's reference, for as long as that get
                    // stands, and a limit of the run that falls inside the
                    // wait leaves the plant with no effect shown.
                    if asking && !kept {
                        return;
                    }
                    // The rule forbids a healed owner keeping finished
                    // work's resources, so a leaked request breaks it at
                    // this judgment of its owner, whatever the judgment
                    // finds. The kept-lease plant leaks where it holds its
                    // lease, behind a request that its engine retired; the
                    // judgment waited above while the plant's get was a
                    // request of its own, and a get that ended with no
                    // fragment left the plant with no lease and no effect.
                    let leaked = self.checker.leaked == Some(owner)
                        && (self.shape.plant != Plant::KeptLease
                            || self.clients.holds_lease(owner));
                    self.checker.acted |= leaked;
                    if kept {
                        self.checker
                            .first
                            .record(Failure::Unsuccessful(KEPT_RESOURCES));
                        self.phase = Phase::Done;
                        return;
                    }
                    if owner + 1 < self.topology.owners {
                        self.phase = Phase::Probing {
                            owner: owner + 1,
                            attempt: 0,
                            probe: Probe::Start,
                        };
                    } else {
                        self.checker.reached.healthy += 1;
                        if self.checker.reached.healthy >= u64::from(self.shape.phases) {
                            self.phase = Phase::Done;
                        } else if self.shape.gap_us > 0 {
                            let until = self.now.saturating_add(self.shape.gap_us);
                            for cell in &mut self.cells {
                                cell.rest(until);
                            }
                            // The armed corrupt plant changes a bound
                            // object while every owner rests, so no upload
                            // replaces it before the stopped boundary at
                            // the rest's end checks it; it tries each rest
                            // until one object was bound.
                            if self.checker.planted
                                && self.shape.plant == Plant::Corrupt
                                && !self.corrupted
                            {
                                self.corrupted = self.cells[0].corrupt(self.topology.keys);
                                self.checker.acted |= self.corrupted;
                            }
                            self.phase = Phase::Resting(until);
                        } else {
                            self.enter_faulted();
                        }
                    }
                }
                _ => return,
            }
        }
    }

    /// The topology and every profile field that shapes the run's actions,
    /// as the configuration record's bytes. The minima judge the finished
    /// run and stay out, as does the attach shape; the profile name and
    /// `GENERATOR` fix them.
    fn record(&self) -> Vec<u8> {
        let shape = self.shape;
        let mut out = vec![GENERATOR];
        out.extend(shape.name.as_bytes());
        out.push(0);
        out.extend([
            self.topology.owners,
            self.topology.keys,
            self.topology.hot,
            shape.owners.0,
            shape.owners.1,
            shape.keys.0,
            shape.keys.1,
            shape.hot,
            shape.concurrency,
            u8::from(shape.sustained),
            u8::from(shape.delayed_returns),
            u8::from(shape.invalidate),
            u8::from(shape.versioned),
            u8::from(shape.cancel),
            shape.plant as u8,
        ]);
        for value in [
            shape.phases,
            shape.phase_ops,
            shape.plant_after,
            shape.window,
            shape.first_version,
        ] {
            out.extend(value.to_le_bytes());
        }
        out.extend(shape.gap_us.to_le_bytes());
        out.push(u8::from(shape.compact));
        let Faults {
            loss,
            duplicate,
            reorder,
            delay,
            stale,
            truncate,
            would_block,
            error,
            burst,
            resend_loss,
        } = shape.faults;
        // The record carries neither shape, so a cluster run draws neither.
        assert_eq!(
            (burst, resend_loss),
            (0, 0),
            "a cluster shape draws no burst or resend loss"
        );
        let DeviceFaults {
            write_error,
            read_error,
            write_torn,
            read_partial,
        } = shape.device;
        for value in [
            loss,
            duplicate,
            reorder,
            delay,
            stale,
            truncate,
            would_block,
            error,
            write_error,
            read_error,
            write_torn,
            read_partial,
        ] {
            out.extend(value.to_le_bytes());
        }
        out.push(shape.sizes.len() as u8);
        for size in shape.sizes {
            out.extend(size.to_le_bytes());
        }
        out
    }
}

impl World for Cluster<'_> {
    fn config(&self) -> Vec<u8> {
        self.record()
    }

    /// A cluster's setup takes no turn: each driver opens its sessions in
    /// the run.
    fn start(&self) -> u64 {
        0
    }

    /// Moves every partition's link clocks and checks every partition's
    /// stopped boundary.
    fn advance(&mut self, now: u64) {
        self.elapse(now);
        for cell in &mut self.cells {
            cell.advance(now, &self.checker);
        }
        self.boundaries += 1;
    }

    fn runnable(&self, now: u64) -> Vec<Candidate> {
        let mut out = Vec::new();
        for cell in &self.cells {
            cell.runnable(now, &mut out);
        }
        self.clients.runnable(now, &mut out);
        self.proposed(&mut out);
        self.probing(now, &mut out);
        out.sort();
        out
    }

    fn next_due(&self, now: u64) -> Option<u64> {
        let resume = (self.resume_at > now).then_some(self.resume_at);
        self.cells
            .iter()
            .filter_map(|cell| cell.next_due(now))
            .chain(self.clients.next_due(now))
            .chain(resume)
            .min()
    }

    fn apply(&mut self, event: Candidate, now: u64) -> u64 {
        self.elapse(now);
        for cell in &self.cells {
            cell.set_clocks(now);
        }
        let bytes = event.0;
        let workload = bytes[0] == Domain::Workload as u8;
        let cell = bytes[2];
        let arg = u32::from_be_bytes(bytes[4..8].try_into().expect("four bytes"));
        let outcome = if workload && bytes[1] >= GET {
            let outcome =
                self.workload(bytes[1], cell, (usize::from(bytes[3]), arg, bytes[8]), now);
            self.stalled = outcome == REFUSED;
            outcome
        } else if workload && bytes[1] == PROBE {
            let outcome = self.probe_step(now);
            self.stalled = outcome == REFUSED;
            outcome
        } else if workload && bytes[1] == CLIENT_POLL {
            self.stalled = false;
            self.clients.turn(usize::from(bytes[3]), now)
        } else {
            self.stalled = false;
            let plant = self.shape.plant;
            let applied =
                self.cells[usize::from(cell)].apply(&event, now, &mut self.checker, plant);
            let kind = match bytes[1] {
                READ => Some(ActionKind::Read),
                OUTCOME => Some(ActionKind::PutOutcome),
                _ => None,
            };
            if let Some(kind) = kind.filter(|_| workload) {
                self.acted(kind, applied);
            }
            applied
        };
        // A driver turns at its own candidate and behind every submit and
        // cancel, so any event can have ended an invalidate.
        let plant = self.shape.plant;
        for cell in &mut self.cells {
            cell.acknowledged(&mut self.checker, plant);
            cell.absorb();
        }
        self.opened = self.opened
            || (self.cells.iter()).all(|cell| (0..CLIENTS).all(|client| cell.active(client)));
        self.settle(now);
        outcome
    }

    /// Every partition's collection during the turn, one at most to be
    /// attributed.
    fn observation(&mut self) -> [u8; crate::sim::trace::TURN_OBSERVATION] {
        let mut collected = Collected::Absent;
        for cell in &mut self.cells {
            collected.add(cell.take_collected());
        }
        collected.code()
    }

    fn progress(&self) -> u64 {
        self.progress
    }

    fn done(&self) -> bool {
        self.phase == Phase::Done
    }

    fn defect(&self) -> Option<Defect> {
        self.draw_refusal
            .map(Defect::Entropy)
            .or_else(|| self.cells.iter().find_map(|cell| cell.defect()))
    }

    /// Judges every partition's tables first, so a failure the turn or
    /// clock move produced fails any window that turn closes. Every
    /// partition's conservation rule runs before any partition's datagram
    /// accounts, so a run that breaks both records the conservation text.
    fn emit(&mut self, out: &mut Vec<Event>) {
        for (at, cell) in self.cells.iter_mut().enumerate() {
            self.conserved[at] += u64::from(cell.conserve(&self.checker));
        }
        for cell in &mut self.cells {
            cell.account(&self.checker);
        }
        for (kind, outcome) in self.acts.drain(..) {
            super::bundle::act_events(out, kind, outcome, outcome != REFUSED);
        }
        for cell in &mut self.cells {
            cell.audits(out);
        }
        // A window cuts during its closing action, and its event closes
        // the record of that action, so a failure the action recorded
        // after the cut makes the window non-passing.
        if !self.window_events.is_empty() && !self.passing() {
            for event in &mut self.window_events {
                event.payload[WINDOW_VERDICT] = 0;
            }
        }
        out.append(&mut self.window_events);
        if !self.failure_emitted
            && let Some(failure) = self.checker.first.get()
        {
            self.failure_emitted = true;
            out.push(super::bundle::failure_event(&failure));
        }
    }
}

/// What a cluster run leaves for its bundle: the report, the first
/// failure, the merged audit verdict, the topology, what it reached, the
/// stopped boundaries it checked, the uploads it started and the chooser.
/// The topology is present once the setup draw succeeds; a refused draw
/// runs the world on a placeholder, which the Config record names while
/// the coverage and stop events name a drawn topology only.
pub(crate) struct Ran {
    pub(crate) report: Report,
    pub(crate) failure: Option<Failure>,
    /// Which comparison of the routing rule raised `failure`, and at which
    /// judgment, where `failure` is that rule's violation.
    pub(crate) raised: Option<(Comparison, Judgment)>,
    /// Whether `failure` reached the stream as an event during the run. A
    /// failure the teardown check or the minimum check records after the
    /// controller returns did not.
    pub(crate) failure_emitted: bool,
    /// [`Checker::acted`] when the run ended.
    pub(crate) acted: bool,
    pub(crate) audit: Verdict,
    pub(crate) topology: Option<Topology>,
    pub(crate) reached: Reached,
    /// The device faults the run's partitions attached, by kind. They are
    /// kept apart from [`Reached`], whose fields alone build the coverage
    /// event and the summary line; `Reached::faults` counts link faults.
    pub(crate) applied: Applied,
    pub(crate) boundaries: u64,
    /// Conservation judgments each partition made from the world's
    /// emissions, in partition order.
    pub(crate) conserved: Vec<u64>,
    /// Truncated datagrams every partition's links delivered toward its
    /// owner, and those the owners dropped as truncated.
    pub(crate) truncated: Truncation,
    pub(crate) puts: u64,
    pub(crate) draws: Draws,
    /// The run's high-water marks: the most uploads the checker carried
    /// at once, the most registry entries one partition held at once, the
    /// most outstanding GETs at a window cut, and the most records one link
    /// audit held at once.
    pub(crate) marks: Marks,
    /// Window cuts the run made.
    pub(crate) windows: u32,
    /// Each key's state when the run ended, indexed by key.
    pub(crate) retained: Vec<KeyState>,
    /// Virtual time the world rested idle between phases, which the
    /// controller skips; the rest of `report.skipped_us`, the clock's whole
    /// advance from the world's start, is phase time.
    pub(crate) rested_us: u64,
    /// Whether the run ended in a healthy phase's drain: its links sound
    /// again and no probe issued.
    pub(crate) draining: bool,
    /// What the engine of the kept-lease plant held around the drop of the
    /// plant's lease, where the plant held the lease of a retired request
    /// when the run ended.
    pub(crate) kept: Option<Released>,
}

/// Truncated datagrams links delivered toward owners, and those the owners
/// dropped as truncated.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(crate) struct Truncation {
    pub(crate) delivered: u64,
    pub(crate) dropped: u64,
}

/// A hook that forwards every [`Hook`] callback to the hook it wraps and
/// streams the run whatever that hook answers: the report keeps no turn
/// and a recording chooser releases each choice once the hook saw it, so
/// every recorded cluster run holds a bounded record. A replaying chooser
/// keeps the tape it replays.
struct Streaming<'h, H>(&'h mut H);

impl<H: Hook> Hook for Streaming<'_, H> {
    fn begin(&mut self, record: &[u8], choices: &[u8]) {
        self.0.begin(record, choices);
    }

    fn enter(&mut self) {
        self.0.enter();
    }

    fn leave(&mut self) {
        self.0.leave();
    }

    fn clock(&mut self, choices: &[u8], now: u64, events: &[Event]) {
        self.0.clock(choices, now, events);
    }

    fn turn(&mut self, choices: &[u8], turn: &crate::sim::turn::Turn, events: &[Event]) {
        self.0.turn(choices, turn, events);
    }

    fn stopped(&mut self, chooser: &RefCell<Chooser>) {
        self.0.stopped(chooser);
    }

    fn select(&mut self, runnable: &[Candidate], chooser: &RefCell<Chooser>) {
        self.0.select(runnable, chooser);
    }

    fn end(&mut self, choices: &[u8]) {
        self.0.end(choices);
    }

    fn retains(&self) -> bool {
        false
    }

    fn halted(&self) -> bool {
        self.0.halted()
    }
}

/// One partition's setup: its owner's and two clients' boot nonces and its
/// index key pair, each drawn, and the attach shape its profile stands it
/// on.
struct Setup {
    nonces: [[u8; 16]; 3],
    hasher: crate::index::KeyHasher,
    /// The incarnation of the partition's storage key-pair actor.
    incarnation: u32,
    /// [`Shape::attach`] of the run's profile.
    attach: Option<AttachShape>,
}

/// Draws the topology inside `shape`'s ranges and every partition's setup
/// from `draws`.
fn drawn_setup(draws: &Draws, shape: &Shape) -> Result<(Topology, Vec<Setup>), DrawRefusal> {
    let mut chooser = draws.borrow_mut();
    let mut bytes = [0; 16];
    let incarnation = chooser.launch(TOPOLOGY);
    draw(&mut chooser, nonce_site(TOPOLOGY), incarnation, &mut bytes)?;
    let topology = Topology::drawn(shape, bytes);
    let mut setups = Vec::new();
    for cell in 0..topology.owners {
        let (index, nonce_actors, _) = actors(cell);
        let incarnation = chooser.launch(index);
        let hasher = key_pair(&mut chooser, key_pair_site(index), incarnation)?;
        let mut nonces = [[0; 16]; 3];
        for (actor, bytes) in nonce_actors.into_iter().zip(&mut nonces) {
            let incarnation = chooser.launch(actor);
            draw(&mut chooser, nonce_site(actor), incarnation, bytes)?;
        }
        setups.push(Setup {
            nonces,
            hasher,
            incarnation,
            attach: shape.attach,
        });
    }
    Ok((topology, setups))
}

/// The body of [`partitioned`], run over every partition and the logical
/// clients.
type Body<'b> = dyn FnMut(Vec<Box<dyn Cell + '_>>, Box<dyn Logical + '_>) + 'b;

/// Builds one partition for each of `setups` and the two logical clients
/// over them, and runs `body` over both. Every partition's storage is made
/// first, and every stand's memory and both drivers' live in one scope;
/// from there each owner is built whole, from its links' launch to its
/// start, before the next owner's links launch, and the drivers behind
/// the last. The drivers route by `key_function` over one slot for each
/// partition, declared under the shard [`shard_of`] gives its cell, which
/// its owner announces, and each opens its sessions at its first turn.
/// The thread's device unit must stay as it is from this call until
/// `body` runs.
fn partitioned(
    (setups, draws, versioned): (&[Setup], &Draws, bool),
    (registry, link): (usize, LinkLimits),
    key_function: KeyFunction,
    body: &mut Body<'_>,
) {
    let drawn = (setups.iter().enumerate())
        .map(|(cell, setup)| {
            let mut storage = match setup.attach {
                None => {
                    let (shape, chunk_len) = Geometry::Fixture.shape();
                    crate::storage::owner_fixture::storage_with_read_share(shape, chunk_len, 8, 3)
                }
                Some(attach) => crate::storage::owner_fixture::storage_of_extents(attach),
            };
            storage.install_hasher(setup.hasher.clone());
            let (_, _, links) = actors(cell as u8);
            let drawn = Drawn {
                nonces: setup.nonces,
                draws,
                links,
            };
            (storage, setup.attach, [shard_of(cell as u8); 2], drawn)
        })
        .collect();
    let routing = Routing {
        key_function,
        entries: ENTRIES,
        limits: super::super::driver::Limits {
            metadata_cap: 0,
            body_cap: BODY_CAP,
        },
        policy: POLICY,
    };
    // Partitions run under `FOUR_SLOTS`, on the fixture's storage and on an attach shape's alike: a session gives a driver's engine four wire slots at its owner, under a share of four requests a peer.
    let owner = (FOUR_SLOTS, &PRINCIPALS[..]);
    stands_drawn(drawn, owner, routing, |stands, drivers| {
        let nets = [0, 1].map(|client| -> Vec<_> {
            (stands.iter())
                .map(|stand| Rc::clone(&stand.nets[client]))
                .collect()
        });
        let clients = Rc::new(RefCell::new(Clients::new(drivers, nets)));
        let mut cells: Vec<Box<dyn Cell + '_>> = Vec::new();
        for ((cell, setup), mut stand) in setups.iter().enumerate().zip(stands) {
            // `install_coverage` accepts a fencing only before the owner's
            // first publication, so a versioned owner's fencing over a fresh
            // store is installed here.
            let store = versioned.then(|| {
                let seeded = seeded_under(stand.owner.tenure());
                let (fencing, client) = fenced_coverage(&seeded, stand.owner.tenure());
                let installed = stand.owner.install_coverage(fencing);
                assert!(installed.is_ok(), "an owner that published nothing");
                client
            });
            let mut known = Registry::new(registry);
            // The object every stand's owner publishes before the run.
            known.register(key(1), Label(1), 0, payload(1000, 1));
            for net in &stand.nets {
                net.borrow_mut().set_limits(link);
            }
            let part = Part {
                cell: cell as u8,
                stand,
                clients: Rc::clone(&clients),
                key_function,
                owner_due: 0,
                service_due: 0,
                gets: [Vec::new(), Vec::new()],
                put: None,
                registry: known,
                lenses: Lenses::default(),
                audited: [0; 2],
                slots: Vec::new(),
                retiring: [Vec::new(), Vec::new()],
                device: Audit::new(MANIFEST.records),
                device_seen: 0,
                leak: false,
                accepted_gets: 0,
                leaked_unit: false,
                accounts_due: false,
                injected: 0,
                draws: Rc::clone(draws),
                incarnation: setup.incarnation,
                store,
                invalidating: Vec::new(),
                unremoved: Vec::new(),
                late: false,
                device_faults: SOUND,
                draw_error: None,
                applied: Applied::default(),
                resting: 0,
                kept_peak: 0,
                collected: Collected::Absent,
            };
            cells.push(Box::new(part));
        }
        body(cells, Box::new(clients));
    });
}

/// Runs `shape` under `profile` from `chooser` within `limits`, each
/// partition's content registry bounded by `registry` and its links by
/// `link`, streaming into `hook`.
pub(crate) fn run(
    chooser: Chooser,
    profile: &Profile,
    shape: &'static Shape,
    (limits, registry, link): (Limits, usize, LinkLimits),
    hook: &mut impl Hook,
) -> Ran {
    let DeviceFaults {
        write_error,
        read_error,
        write_torn,
        read_partial,
    } = shape.device;
    for (error, prefix) in [(write_error, write_torn), (read_error, read_partial)] {
        assert!(
            error <= DRAW && prefix <= DRAW - error,
            "an operation's device rates {error} and {prefix} sum past {DRAW}"
        );
    }
    let draws: Draws = Rc::new(RefCell::new(chooser));
    let (topology, setups, draw_refusal) = match drawn_setup(&draws, shape) {
        Ok((topology, setups)) => (topology, setups, None),
        Err(refusal) => {
            let topology = Topology::drawn(shape, [0; 16]);
            let setups = (0..topology.owners)
                .map(|cell| Setup {
                    nonces: actors(cell).1.map(|actor| [actor as u8; 16]),
                    hasher: crate::index::KeyHasher::with_key_pair(0, 0),
                    incarnation: 0,
                    attach: shape.attach,
                })
                .collect();
            (topology, setups, Some(refusal))
        }
    };
    let first = FirstFailure::default();
    let mut ran = None;
    // Both drivers and the generator take the one key function: the
    // contract's, or the wrong-owner control's.
    let key_function: KeyFunction = match shape.plant {
        Plant::WrongOwner => next_owner_for_key_zero,
        _ => key_number,
    };
    partitioned(
        (&setups, &draws, shape.versioned),
        (registry, link),
        key_function,
        &mut |cells, clients| {
            let mut world = Cluster {
                shape,
                conserved: vec![0; cells.len()],
                topology,
                cells,
                clients,
                key_function,
                checker: Checker {
                    owners: topology.owners,
                    keys: vec![
                        KeyState {
                            next: Some(shape.first_version),
                            retired_below: shape.first_version,
                            floor: shape.first_version,
                            ..KeyState::default()
                        };
                        usize::from(topology.keys)
                    ],
                    served: [0; CLIENTS].map(|_| vec![false; usize::from(topology.owners)]),
                    reached: Reached::default(),
                    last: None,
                    missed: None,
                    first: first.clone(),
                    raised: std::cell::Cell::new(None),
                    carried: 0,
                    windows: 0,
                    planted: false,
                    leaked: None,
                    acted: false,
                    order: order::Order::new(shape.plant, topology.hot),
                },
                phase: Phase::Done,
                progress: 0,
                acts: Vec::new(),
                failure_emitted: false,
                boundaries: 0,
                draw_refusal,
                puts: 0,
                stalled: false,
                opened: false,
                now: 0,
                window_events: Vec::new(),
                marks: Marks::default(),
                corrupted: false,
                rested_us: 0,
                resume_at: 0,
                clear_at: None,
                failing: None,
            };
            world.arm();
            world.enter_faulted();
            let incarnation = draws.borrow_mut().launch(SITE.actor);
            let report = run_hooked(
                &mut world,
                profile,
                &draws,
                (SITE, incarnation),
                limits,
                &mut Streaming(&mut *hook),
            );
            if matches!(report.end, End::Defect(_)) {
                for cell in &mut world.cells {
                    cell.take_draw_errors();
                }
            }
            // The turns after the last clock move left state no stopped
            // boundary checked; judge it as the mixed world's teardown does,
            // every partition's check before any partition's accounts.
            for cell in &mut world.cells {
                cell.check(&world.checker);
            }
            for cell in &mut world.cells {
                cell.account(&world.checker);
            }
            let audit = world.audit();
            let mut reached = world.checker.reached;
            reached.faults = world.cells.iter().map(|cell| cell.injected()).sum();
            let short = (report.end == End::Done)
                .then(|| short_of(&shape.minima, &reached))
                .flatten();
            if let Some(rule) = short {
                first.record(Failure::Unsuccessful(rule));
            } else if shape.control()
                && first.get().is_none()
                && let Some(failure) = unmet(report.end, world.planted())
            {
                first.record(failure);
            }
            ran = Some(Ran {
                report,
                failure: first.get(),
                raised: world.checker.raised.get(),
                failure_emitted: world.failure_emitted,
                acted: world.checker.acted,
                audit,
                topology: draw_refusal.is_none().then_some(topology),
                reached,
                applied: world
                    .cells
                    .iter()
                    .fold(Applied::default(), |sum, cell| sum.plus(cell.applied())),
                boundaries: world.boundaries,
                conserved: world.conserved.clone(),
                truncated: world.cells.iter().map(|cell| cell.truncation()).fold(
                    Truncation::default(),
                    |sum, cell| Truncation {
                        delivered: sum.delivered + cell.delivered,
                        dropped: sum.dropped + cell.dropped,
                    },
                ),
                puts: world.puts,
                draws: Rc::clone(&draws),
                marks: Marks {
                    carried: world.checker.carried as u64,
                    registry: world
                        .cells
                        .iter()
                        .map(|cell| cell.peaks().0 as u64)
                        .max()
                        .unwrap_or(0),
                    kept: world
                        .cells
                        .iter()
                        .map(|cell| cell.peaks().1 as u64)
                        .max()
                        .unwrap_or(0),
                    ..world.marks
                },
                windows: world.checker.windows,
                retained: world.checker.keys.clone(),
                rested_us: world.rested_us,
                draining: matches!(world.phase, Phase::Draining),
                kept: world.clients.release_kept(),
            });
        },
    );
    ran.expect("the cluster ran")
}

impl Ran {
    /// The run's terminal as a cluster bundle judges it.
    pub(crate) fn judged(&self) -> crate::sim::trace::Terminal {
        super::bundle::judge(
            self.report.end,
            self.failure.as_ref(),
            self.audit,
            (true, self.puts),
            self.boundaries as usize,
        )
        .0
    }

    /// How the run stopped, as a summary names it.
    pub(crate) fn stop(&self) -> &'static str {
        let stop = super::bundle::stop_event(self.report.end, None);
        super::bundle::stop_name((stop.payload[0], stop.payload[1]))
    }
}

/// Runs the cluster profile the admitted manifest names as a session,
/// streaming into `hook`, under the manifest's limits and bounds; `None`
/// when the manifest names no cluster profile.
pub(crate) fn session(admitted: &super::bundle::Admitted<'_>, hook: &mut impl Hook) -> Option<Ran> {
    let shape = admitted.cluster()?;
    let (_, profile) = admitted.parts();
    Some(run(
        admitted.recorder(),
        profile,
        shape,
        (admitted.limits(), admitted.registry(), admitted.link()),
        hook,
    ))
}

/// The first of `minima` that `reached` falls short of, as the rule an
/// unsuccessful run names.
pub(crate) fn short_of(minima: &Minima, reached: &Reached) -> Option<&'static str> {
    [
        (
            reached.published < minima.published,
            "fewer publications than the profile requires",
        ),
        (
            reached.hits < minima.hits,
            "fewer exact reads than the profile requires",
        ),
        (
            reached.cross < minima.cross,
            "no logical client read from two owners",
        ),
        (
            reached.faults < minima.faults,
            "fewer delivered faults than the profile requires",
        ),
        (
            reached.healthy < minima.healthy,
            "fewer healed phases than the profile requires",
        ),
        (
            reached.reused < minima.reused,
            "fewer reused slots than the profile requires",
        ),
    ]
    .into_iter()
    .find_map(|(short, rule)| short.then_some(rule))
}

/// The scenario a cluster profile's name selects: its profile and a plan
/// naming its shape, which for the swarm family and its controls is the
/// member `root` selects. A cluster run ends at its last healthy phase.
pub(super) fn named(name: &str, root: u64) -> Option<super::bundle::Scenario> {
    let shape = shape_at(name, root)?;
    let profile = Profile {
        name: shape.name,
        declared: DECLARED.to_vec(),
        root,
    };
    let plan = super::Plan {
        world: WorldKind::Cluster(shape),
        ..super::QUIET
    };
    Some((profile, plan, |_| false))
}
