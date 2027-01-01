//! [`Gate`] admits planned restarts and transfers per `(host, shard)` and moves its zone between [`State`]s.
//!
//! - CAPS: every admission leaves the charged hosts and the transfers of the flight within both caps of [`Bounds`].
//!   A host in flight for its own roll alone is uncharged ([`Flight::rolls`]), inside the roll's longest time
//!   ([`Observation::roll_us`]). An exit in progress that no row of the gate admitted charges its host and one
//!   transfer. A move outside the gate is admitted only while every host in flight, charged or not, leaves it a place.
//! - APART: for each shard in the view, admission keeps at most one of the record's owner and standby hosts in
//!   flight, and keeps the target of an unreleased transfer from standing by for another owner in flight. For a
//!   shard the view omits, the gate refuses a restart or transfer whose host or transfer target holds a volume of
//!   that shard that may hold a role ([`Reason::Inventory`]), on either of two sources. The first is the host's own
//!   fresh report, which lists such a volume. The second is the survey's volume listing
//!   ([`Observation::volumes`]), read for each volume named under such a shard (NAMED). [`attached`] counts the
//!   volume as attached if the listing names the host's instance or the listing rows are unreadable. The gate
//!   skips the listing for a volume that the host's own fresh report lists with each entry retired or deleted.
//!   Beside a standing move outside the gate (OUTSIDE) the gate admits, retries and delivers an action only on a
//!   view that lists every shard record of the zone ([`Inputs::inventory`]). On any other view the gate refuses
//!   with [`Reason::Store`] an action that every other check admits: the move's host is in flight, and a shard
//!   record that the view omits can name that host and the action's host as its owner and standby.
//!   The gate admits an action beside a host in flight by an unreleased action when no report names the omitted shard.
//! - NAMED: a volume once named under a shard the view omits stays named until the view lists the shard or the
//!   volume ends. A held report names a volume ([`named`]), and the gate keeps each named `(shard, volume)` across
//!   ticks, so an entry that leaves the reports ends no naming. A tick releases a kept pair only when it judges
//!   the shard as it judges every listed shard, or a fresh report reads that shard's volume retired or deleted
//!   ([`released`]). A tick judges a shard that its view lists with the shard's record, unless the gate refuses
//!   the tick at the bound of its kept baselines (KEPT): a listing with no record, or on a refused tick, ends no
//!   naming. The gate keeps at most [`MAX_HOSTS`] pairs and evicts none:
//!   from the tick that reads a name the full set has no place for, it refuses every restart, transfer and
//!   removal (REMOVED) [`Reason::Inventory`] for its life. The pairs live in the gate alone: a gate built anew
//!   holds none and [`Gate::rebuild`] restores none, the kept baselines it takes included (KEPT), since a
//!   baseline holds no volume. A shard the view omits that no held report and no unreleased action makes known
//!   stays outside the rule, and the gate reads no listing for its volume.
//!   A tick takes its names once: its admission checks read [`Gate::named`] as the tick's [`Gate::name`] left it.
//!   Checks sharing a `OnceLock<Listed>` reuse the result of the first call to [`Names::listed`].
//! - SUPERSEDED: a fresh reading of a `(shard, volume)` retired or deleted ends the naming of that pair by every
//!   stale report and every retired host's report, on the tick of the reading and on each later tick until the
//!   view lists the shard. A volume record's state only advances, so a role entry of the pair in a stale or a
//!   retired host's report predates the reading. When a fresh report marks the volume retired or deleted
//!   ([`ended`]), [`Gate::name`] records the pair if [`Gate::superseded`] holds fewer than [`MAX_HOSTS`] pairs,
//!   and retains a recorded pair on every tick whose view omits the shard. While [`Gate::superseded`] retains the
//!   pair, [`named`] filters out the entries of that pair in a stale or a retired host's report, also when the
//!   report left the view for some ticks and returned, and [`released`] releases the pair as a kept name.
//!   [`Gate::name`] drops the recorded pair when the view lists its shard. A fresh entry of the pair that may
//!   hold a role names the pair on each tick that holds the entry, and that naming ends once the entry leaves or
//!   its report turns stale. When [`Gate::superseded`] already holds [`MAX_HOSTS`] pairs, [`named`] filters the
//!   stale and retired entries of an unrecorded pair only on ticks with a fresh retired or deleted reading of
//!   that pair. A name can only refuse, so the bound costs admissions alone.
//! - BOUND: an action carries the active volume of its shard's record at admission ([`Action::volume`]), through
//!   its retry and through the controller's log into a rebuilt gate. [`Gate::rebuild`] refuses a log that holds,
//!   at the first retry identity of an action with `retry == 0`, a row with `retry > 0` and a volume different
//!   from that action's ([`RebuildError::Volume`]). While an unreleased action stands on a shard the view omits
//!   and that exact `(shard, volume)` is not named, the gate refuses every restart and transfer
//!   [`Reason::Inventory`] ([`Gate::unnamed`]), until a held report names the pair, the view lists the shard, or
//!   the action ends. A name of another volume of the shard lifts nothing, a spare that a third host reports
//!   included: the listing is read for the named volumes alone, and the action's owner and standby hold the bound
//!   one.
//! - POSITIVE-RELEASE: the gate keeps an action in flight until a tick observes release evidence.
//!   An unreleased action leaves the flight when a tick reads its verified evidence.
//!   An `Abandon` ends its action, and the abandoned row stays in the flight until a tick reads [`spent`] for it.
//!   Under a wave that a `Rollback` installed, OUTLIVED in `gate/way_back.rs` lets one kind of row out ahead of that,
//!   on no more hosts at once than the host cap.
//! - PER-TICK: a tick admits one action per accepted `Handoff` command, then at most one wave action or one retry.
//!   The caller accounts for every element of [`TickOutcome::admitted`].
//! - KEPT: the gate holds one record of kept takeover baselines ([`Gate::kept`]), apart from the installed wave.
//!   A baseline is the owner and tenure the gate last read for a shard. The baseline of a shard the view omits
//!   enters the record on the first tick that omits the shard, and the tenure of a row a gate's first rebuild
//!   restores unverified enters it at that rebuild. A gate that has rebuilt keeps the owner it recorded for the
//!   shard of a row a later rebuild restores, and marks it kept. A kept baseline stands through every tick, idle
//!   ones included, through an install of
//!   any wave and through a latched halt. The gate clears a kept baseline when a tick's halt inputs compare the
//!   listed shard's read record with it ([`Gate::latch`]), when a transfer of the gate verifies on the shard, and
//!   when the gate accepts the shard's removal (REMOVED). A successor gate takes every recorded owner with its
//!   predecessor's record (HANDED): each kept baseline with its mark
//!   ([`Kept::marked`]), and the owner of each shard the last tick listed, unmarked. So the tick of the successor
//!   that first omits a shard marks the owner its predecessor read, and the tick that lists the shard again
//!   compares the listed owner with the marked one. A handed owner replaces the owner that this gate's own
//!   ticks read ahead of that rebuild and leaves a mark those
//!   ticks set, so a gate that ticked ahead of its first rebuild compares the handed owner at the listing behind
//!   its own omission. A gate that
//!   has rebuilt keeps its own record through each later rebuild. The gate holds the baselines of at most
//!   [`MAX_SLOTS`] omitted shards and at most [`MAX_KEPT`] baselines in all. If the view omits more than
//!   [`MAX_SLOTS`] shards with baselines, or its records would take the gate past [`MAX_KEPT`] baselines, the gate
//!   refuses the tick and reports [`State::Held`] with [`Reason::Inventory`], or the latched halt, or the rebuild
//!   wait. On a refused tick, the gate skips action verification, release and admission, and delivers zero
//!   requests ([`Gate::deliverable`]).
//!   It keeps each reading against the gate's baselines, members, names, moves and rows: it marks each baseline the
//!   view omits as kept, follows each member to the host of the wave's color that the view lists it under
//!   (COMPLETE), reads the tick's names (NAMED, SUPERSEDED), lapses a standing move on a reading against
//!   it and stamps none (OUTSIDE), keeps a resume in place and a transfer's refusal or takeover that the
//!   tick's reports show ([`Latched::against`]), and latches the first halt its view shows ([`Gate::passing`])
//!   by one rule: a refused tick latches every unhealthy grade of a watched action, a takeover's grade included.
//!   A refused tick compares each record's owner in the order of a fitting tick's scan ([`Gate::passing`]) and
//!   latches [`Reason::Takeover`] on a change outside the gate's transfers.
//!   The refused tick decides a `Removed` as any tick does and answers a copy of a
//!   command through [`Gate::replayed`]: a `Handoff` under an id the gate holds,
//!   a standing `HostMove`, an ended
//!   `HostMoved`, and an `Abandon` of an action that is no longer unverified. It refuses every other command
//!   with [`Reason::Inventory`]. [`Gate::deliverable`] reads both bounds on the view it is given, so a view past
//!   one that no tick read delivers nothing.
//!   [`Gate::parted`] marks the wave of a record lapsed, and the next install clears the mark.
//! - COMPLETE: a wave's install fixes the wave's membership ([`Gate::members_of`]). A shard is a member when its
//!   owner is a listed host of the wave's color. The install reads the owner from the tick's record of the shard,
//!   or from the shard's baseline when the tick holds no record of the shard. A renewed authorization of the
//!   installed wave keeps the membership.
//!   Each member has one host that owes its restart: the owner the install read, then the owner of each later
//!   tick that lists the member under a host of the wave's color ([`Gate::follow`]). A member is complete when
//!   that host holds a restart of the release with full evidence ([`Gate::restarted`]), or when it left the
//!   membership by an accepted removal. A restart on any other host completes no member, one of an earlier color
//!   included, and a member the view omits, or lists under a host of another color or under a host the view does
//!   not list, keeps the host recorded for it. The color reads [`State::Done`] when three conditions hold
//!   together. Every listed shard that a host of the color owns holds full evidence on that host and no action of
//!   the release stands unreleased. Every member is complete. The release's canary holds full evidence. When
//!   every listed shard of the color is done and every action of the release is released, the gate holds at
//!   [`Reason::Inventory`] for an incomplete member the view omits, at [`Reason::Moved`] for a listed one, and at
//!   the canary's reason for a canary short of full evidence. A successor gate takes the wave and its members
//!   with its predecessor's record (HANDED).
//! - HANDED: A successor takes its predecessor's record at its first successful rebuild ([`Gate::succeed`]).
//!   During that rebuild, each log row must repeat a row of the record. The gate returns
//!   [`RebuildError::Conflict`] for the first log row that fails this check.
//! - WAIT: a refused rebuild returns the gate to its rebuild wait. A seeded gate is one whose first rebuild
//!   succeeded. Admission and delivery require a successful rebuild. During the rebuild wait, the gate refuses
//!   each install with [`Reason::Rebuilding`].
//!   A seeded gate can latch a halt reason before the rebuild completes.
//!   A fitting tick of a seeded gate's rebuild wait reads each recorded owner as a fitting tick of a rebuilt gate
//!   does (KEPT): it compares the owner with the listed record, latches [`Reason::Takeover`] on a change outside
//!   the gate's transfers, and records the listed owner. A refused tick of the wait compares each recorded owner
//!   as a refused tick of a rebuilt gate does. After a successful rebuild, the gate checks unreleased
//!   actions for a second resume
//!   or an age past the progress bound without a resume ([`Gate::action_halt`]).
//!   A `Resume` of a standing halt during the rebuild wait reinstates the halt if an unreleased action still
//!   exceeds its progress bound.
//! - REMOVED: a [`Command::Removed`] ends the record of a shard that left the zone for good. It names the shard
//!   and the directory revision its author read. The gate accepts it when the tick's view carries that revision
//!   and omits the shard, no action of the gate stands unreleased on the shard, every zone host holds a fresh
//!   report, and the gate holds no name of the shard ([`Gate::named`], as the tick's [`Gate::name`] left it).
//!   The names are the one record of the volumes under an omitted shard that may hold a role, for the admission
//!   checks and for the removal. So a volume that a tick of this gate read named refuses the removal after its
//!   entry leaves the reports, until a fresh report reads it retired or deleted (NAMED). That fresh reading also
//!   ends the naming by a retired host's held report (SUPERSEDED). A gate whose names passed their bound refuses
//!   every removal, since the name it could not keep may be one of the shard's. The kept record holds owners and
//!   tenures and the names hold volumes: an accepted removal ends the shard's baseline and its membership in
//!   the installed wave, and keeps every name.
//!   For a shard with neither a baseline nor a membership, the gate applies the same removal checks.
//!   If they pass, the gate returns `Accepted` and preserves its state.
//! - RECEIPTS: the gate uses each retained handoff row to return the original action for a replayed `Handoff`, and
//!   holds at most [`MAX_HOSTS`] of them: at that bound a `Handoff` under a new id is refused
//!   ([`Reason::Receipts`]) and a replay still answers its first action.
//!   A rebuild preserves the gate's handoff receipt limit.
//! - LEFT: On each tick, [`Gate::shed`] removes eligible abandoned rows before the gate processes changes.
//! - SERIAL: the caps hold for one gate per zone. A second gate counts another gate's action only once a report
//!   shows its exit, so one controller per zone serializes admissions, and a successor gate rebuilds from its
//!   predecessor's record (HANDED), the complete action log and the controller's standing moves before it takes
//!   commands.
//! - OUTSIDE: the gate refuses a `Handoff` whose target is under a move outside the gate ([`Gate::host_moves`]),
//!   and accepts a [`Command::HostMove`] only for a host that owns no shard, on a view that lists every shard
//!   record of the zone ([`Inputs::inventory`]). A move stands under the [`MoveId`] of its `HostMove`, and only a
//!   `HostMoved` of that identity ends it. Until then the host counts in the flight and the gate admits, retries
//!   and delivers no action on it, whatever the ticks read of it meanwhile; a reading against the move lapses its
//!   evidence alone ([`Moving::read_us`]), on a tick the gate refuses at its bound too, and such a tick stamps no
//!   move. A move's evidence reads current only for the tick that read it ([`Moving::current`]): a tick sets the
//!   flag from its own observation, and a tick with an unread store, no inventory or the store client's alarm, a
//!   tick the gate refuses at its bound, and a tick with no observation, each clear it.
//! - ORDERED: [`Gate::ordered`] compares the order that `Command::order` returns with the gate's highest decided order.
//!   At the gate's highest decided order, [`Gate::ordered`] replays the recorded answer for a matching command.
//!   [`Gate::ordered`] returns [`Reason::Overtaken`] for every other command at or below the gate's highest decided order.
//! - DECIDED: the gate installs a wave, and admits a restart of an unsettled wave, only under a decision whose SHA-256
//!   the tick's fleet directory names for that kind of command ([`Observation::start_decision`],
//!   [`Observation::rollback_decision`]) and which names that zone, color and release. [`Gate::deliverable`] asks the
//!   same name of the view it is given, so a view without it delivers no restart, also ahead of that view's tick. A
//!   restart that a rebuild restored is delivered under the decision of the installed wave where that wave is of its
//!   release, also for a host of another color of that release.
//!   The gate installs at most one wave by one start decision. [`Gate::undecided`] is the last check of
//!   [`Gate::start_head`], and an install alone uses a decision, so a command that another check refuses, ahead of it or
//!   behind it, uses none. A start also needs the directory to name the rollback decision it states, unless it states
//!   none; behind the install its wave stands under the start's name alone.
//!   [`Gate::begin`] lapses an unsettled wave on each tick whose directory does not name the wave's decision, a
//!   refused tick included. From that tick on the gate admits, retries and delivers no restart of the wave until its
//!   command is given anew, also once the name is back, and it grades those already sent. Each such tick reads
//!   [`State::Held`] with [`Reason::Authorization`] where no other cause comes first: a halt, a zone hold, the bound of
//!   the kept baselines and a resumed row's retry each keep their own reading, and a color whose last restart that tick
//!   grades can read [`State::Done`]. A tick that read no directory ([`Gate::unobserved`]) lapses nothing and admits
//!   nothing. So does a version of the directory on which no tick acted: where the loop discards each survey that read
//!   a version without the name, nothing leaves, and the wave goes on once a later version names the decision.
//!   [`Gate::spent_s`] holds the time of issue of the newest start decision that the gate used. The gate refuses a
//!   start decision issued below it, and one issued at it that is not the installed wave's own. An install raises it to
//!   the decision's issue, and [`Gate::floor`] to the second of the loop's first open. The gate of a reopen keeps its
//!   predecessor's, and a successor takes the larger of its own and the record's (HANDED). So on a successor that took
//!   no record, and on one whose first open found its predecessor unread, no start installs under a decision issued
//!   below the second of the loop's first open, used or not. At that second no other does than the decision of a wave
//!   that the record handed over, which renews that wave and starts no second one.
//!   A rollback decision names one release for the whole zone and is not used up: while it is named and its end
//!   lies ahead, and no other check refuses the command, a second use goes on with the same return. Halt, abandon and
//!   stop take no decision.

use std::borrow::Cow;
use std::collections::{BTreeMap, BTreeSet};
use std::fmt;
use std::num::NonZeroU32;
use std::sync::OnceLock;

use sha2::{Digest, Sha256};

use crate::failover::attachments::InstanceId;
use crate::failover::records::{
    ATTEMPTS_MAX, Host, SHARD_VERSION, SINGLE_REACH_VERSION, ShardRecord, VolumeId, VolumeState,
};
use crate::failover::report::status::positions;
use crate::failover::report::{
    Ended, Exit, ExitOperation, ExitStatus, Gauge, Health, HostReport, Restart, VolumeEntry,
    WriterId,
};
use crate::failover::rollout::decision::{Authorization, Kind};
use crate::failover::rollout::formats::{Family, FormatRefusal, FormatSet, compatible};
use crate::failover::rollout::grade::{
    Grade, Lineage, Pairs, admitted_entries, at_tenure, covered, ended_exit, entry_of, exiting,
    exiting_entry, grade, graded, in_progress, owner_entry, owner_rolls, pairs_among, records,
    rolling, standby_of, target, tenure_at, transfer_entries, waiting, waits_by_role,
};
use crate::failover::standbys::{MAX_SLOTS, Zone};
use crate::failover::zone_loop::directory::{Color, MAX_HOSTS, Placement};
use crate::failover::zone_loop::sources::ListedVolume;
use crate::failover::zone_loop::status::{Blocker, ShardState};
use crate::net::ownership::{ActivatedEpoch, Shard, ShardGeneration};

mod reading;
mod spells;
mod way_back;

pub use reading::{ABANDONED_MAX, Abandoned, GateReading, Installed, published};
use spells::Spells;
use way_back::WayBack;

const ENDS_MAX: usize = 2;
const ANSWERED_MIN: u64 = 1_000;

/// One color of one zone.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Wave {
    pub zone: Zone,
    pub color: Color,
}

/// A release descriptor: the target artifact, its configuration and policy, the color order, and the format set of
/// the target and of each digest a zone host may still report. The color order names each color once. The last
/// color's evidence finishes the release. A release id names one target digest, and while a release is installed its
/// id names that whole descriptor: the color order and the format catalog that the wave's order and compatibility
/// checks read stay the ones its evidence was gathered under.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Release {
    pub id: u64,
    pub target: [u8; 32],
    pub configuration: [u8; 32],
    pub policy: u32,
    pub colors: Vec<Color>,
    pub formats: Vec<([u8; 32], FormatSet)>,
}

impl Release {
    fn formats(&self, digest: &[u8; 32]) -> Option<&FormatSet> {
        let mut sets = (self.formats.iter()).filter(|(listed, _)| listed == digest);
        let (_, first) = sets.next()?;
        sets.all(|(_, set)| set == first).then_some(first)
    }
}

/// What an action does. A restart names its release and that release's target digest, so a restart without its
/// build has no value:
///
/// ```compile_fail,E0063
/// use kestrike::failover::rollout::ActionKind;
/// let kind = ActionKind::Restart { release: 1 };
/// ```
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ActionKind {
    /// A restart of the shard's owner in place, toward `digest`, the target of release `release`.
    Restart { release: u64, digest: [u8; 32] },
    /// A transfer of the shard to `target`, the standby its record named at admission.
    Transfer { target: Host },
}

/// One admitted action on one shard of `host`. `shard` holds the shard and the `(g, E)` of its record at admission.
/// `volume` holds the active volume of that record at admission, which the action's owner and its standby hold; a
/// retry carries its parent's (BOUND).
/// `seen` holds the `(boot, sequence)` of the serving host's report at admission: the host itself for a restart, the
/// target for a transfer.
/// `saved` holds whether the record at admission named a checkpoint; a retry keeps its parent's `true`.
/// `Gate::handoff` sets `saved` true for every transfer.
/// `Gate::grade_all` sets a restart's `saved` true once `named_ahead` holds for it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Action {
    pub id: ExitOperation,
    pub host: Host,
    pub shard: (Shard, ShardGeneration, u32),
    pub volume: VolumeId,
    pub kind: ActionKind,
    pub seen: Option<([u8; 16], u64)>,
    pub admitted_us: u64,
    pub retry: u8,
    pub saved: bool,
}

impl Action {
    /// The release of a restart; a transfer belongs to none.
    pub fn release(&self) -> Option<u64> {
        match self.kind {
            ActionKind::Restart { release, .. } => Some(release),
            ActionKind::Transfer { .. } => None,
        }
    }

    /// Whether a transfer names a target other than its own host; every restart is well formed.
    fn well_formed(&self) -> bool {
        match self.kind {
            ActionKind::Restart { .. } => true,
            ActionKind::Transfer { target } => target != self.host,
        }
    }

    fn reported(&self) -> bool {
        (self.seen).is_none_or(|(boot, sequence)| boot != [0; 16] && sequence >= 1)
    }

    fn compared(&self, shard: Shard, running: Option<[u8; 32]>) -> [Option<End>; 2] {
        let own = (Some(self.host), running);
        match self.kind {
            ActionKind::Restart { digest, .. } => [Some(own), Some((None, Some(digest)))],
            ActionKind::Transfer { .. } if shard == self.shard.0 => [Some(own), None],
            ActionKind::Transfer { .. } => [None, None],
        }
    }
}

/// The identity of one move outside the gate. The controller mints one per move, above every identity it minted
/// for that host before, and names it in the move's [`Command::HostMove`] and [`Command::HostMoved`], so a copy of
/// either command acts on that move alone. Identities order as their bytes do, the first byte most significant,
/// and the gate compares the identities of one host alone.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub struct MoveId([u8; 16]);

impl MoveId {
    pub const MAX: Self = Self([u8::MAX; 16]);

    pub const fn new(bytes: [u8; 16]) -> Self {
        Self(bytes)
    }

    pub const fn bytes(self) -> [u8; 16] {
        self.0
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub struct Order {
    started_s: u32,
    counter: u32,
}

impl Order {
    pub const fn of(started_s: u32, counter: u32) -> Self {
        Self { started_s, counter }
    }

    pub const fn started_s(self) -> u32 {
        self.started_s
    }
}

#[cfg(test)]
impl Order {
    pub(crate) fn under(self, started_s: u32) -> Self {
        Self { started_s, ..self }
    }
}

/// A controller or operator command. A `Start` or `Rollback` of an earlier color of the installed release returns
/// `Accepted` and leaves the installed wave.
/// [`Gate::ordered`] compares the `order` of a `Start`, a `Rollback` and a `Resume` with the gate's highest decided order.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Command {
    Start {
        release: Release,
        authorization: Authorization,
        order: Order,
    },
    /// A forward wave whose target is a retained earlier artifact. Once the gate installs it, it also clears a
    /// latched halt.
    Rollback {
        release: Release,
        authorization: Authorization,
        order: Order,
    },
    /// A transfer of `shard` to its recorded standby, bound to the record's `(g, E)`.
    Handoff {
        id: ExitOperation,
        shard: Shard,
        generation: ShardGeneration,
        attempts: u32,
    },
    /// Clears a latched halt; the next admission checks every precondition again.
    Resume { order: Order },
    /// `Abandon` ends the action and withdraws any admission of that action from the same tick.
    /// The abandoned action stays in the flight until a tick reads [`spent`] for it or OUTLIVED
    /// (`gate/way_back.rs`) holds for it.
    /// An `Abandon` of an action its retry replaced abandons the retry. A request already delivered for it may still
    /// reach its owner. The wave proposes the abandoned shard again only once its record moves to a new tenure. Until
    /// then the shard holds its host's slot ([`Gate::flight`]), so a host of the installed color that holds a verified
    /// action of the release stays in flight while it owns the shard. An abandoned canary stays its release's canary,
    /// so the release admits no further action in the zone; a `Start` or `Rollback` of another release id proceeds.
    Abandon { id: ExitOperation },
    /// Records the controller's move of `host` outside the gate under the identity `id` ([`Gate::host_moves`]). A
    /// copy while that move stands returns `Accepted`. The gate returns [`Reason::Unknown`] when `id` is at or below
    /// the last identity a `HostMoved` ended for `host`, and the gate preserves the host's move state. While a move
    /// of `host` stands, the gate refuses a `HostMove` under another identity with [`Reason::HostMove`].
    HostMove { host: Host, id: MoveId },
    /// Ends the move of `host` that stands under `id` and returns `Accepted`, as does a copy while `host` stays
    /// idle. The gate answers any other identity with [`Reason::Unknown`] and preserves the host's move state.
    /// Before its first rebuild the gate answers an idle host's other identities with [`Reason::Rebuilding`]: the
    /// rebuild may restore the move `id` names.
    HostMoved { host: Host, id: MoveId },
    /// `directory` identifies the directory revision at which the author observed `shard`'s removal from the zone.
    Removed { shard: Shard, directory: u64 },
}

impl Command {
    pub fn order(&self) -> Option<Order> {
        match self {
            Self::Start { order, .. } | Self::Rollback { order, .. } | Self::Resume { order } => {
                Some(*order)
            }
            Self::Handoff { .. }
            | Self::Abandon { .. }
            | Self::HostMove { .. }
            | Self::HostMoved { .. }
            | Self::Removed { .. } => None,
        }
    }
}

/// A command's decision. While the gate holds the handoff's row as its receipt, a replayed `Handoff` returns
/// `Admitted` with the action recorded in that receipt. The gate refuses a
/// handoff under a new id once the gate holds [`MAX_HOSTS`] handoff receipts ([`Reason::Receipts`]). A gate's
/// first rebuild restores the controller's log and, as receipts, the abandoned and replaced handoffs of the
/// record it takes ([`Handover`]). The tick's outcome marks an answer from a receipt ([`Detail::Receipt`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Decision {
    Accepted,
    Admitted(Action),
    Refused(Reason),
}

/// What the gate read beside one decision of a tick ([`TickOutcome::details`]). A detail is a report alone: the
/// decision beside it and the gate's state are the ones the gate reaches without it.
///
/// A `Handoff` that the admission checks refuse [`Reason::Busy`] carries the first fact they matched, in the order
/// [`Gate::busy`] reads them: `Move`, then `Exit` or `Roll`, then `Unreleased`. Each names the host it stands on:
/// the handoff's owner host, or for `Unreleased` the owner host or the target. The gate refuses a `Handoff` whose
/// target stands under a move [`Reason::HostMove`] ahead of those checks, so a `Move` names the owner host.
/// A `Start` or `Rollback` carries its first format fault when the format checks return `Digest` or `Incompatible`,
/// and `Undecided` when its decision alone refuses it [`Reason::Authorization`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Detail {
    /// `host` stands under the move `id` outside the gate, until that move's `HostMoved`.
    Move {
        host: Host,
        id: MoveId,
    },
    /// The last accepted report of `host` shows `exit` in progress on its entry of `shard`. `fresh` is that
    /// report's [`HostFact::fresh`].
    Exit {
        host: Host,
        shard: Shard,
        exit: Exit,
        fresh: bool,
    },
    /// The last accepted report of `host` shows an active roll on its entry of `shard`. `fresh` is that report's
    /// [`HostFact::fresh`]. An entry that shows an exit in progress beside the roll reads `Exit`.
    Roll {
        host: Host,
        shard: Shard,
        fresh: bool,
    },
    /// The action `id` of [`Gate::in_flight`] has `host` as its host or as its transfer's target.
    Unreleased {
        host: Host,
        id: ExitOperation,
    },
    /// The unreleased action `id` and the refused handoff share `shard`.
    Predecessor {
        shard: Shard,
        id: ExitOperation,
    },
    /// The decision answers a `Handoff` from its receipt ([`Gate::replayed`]): its action is the row the gate
    /// holds under the command's id, with the time and the target of its admission, and the answer adds nothing
    /// to the tick's admissions. The rebuild sets each restored row's `action.admitted_us` to `now_us` and
    /// preserves the logged admission time in `logged_us`. The tick pairs each new admission with `None`.
    Receipt,
    /// `Digest` identifies the digest whose lookup in the release's format list failed.
    /// `Some(host)` identifies the host whose fresh report supplied the digest, and `None` marks the release's target.
    Digest {
        host: Option<Host>,
        digest: [u8; 32],
    },
    /// `Incompatible` names the `host` whose fresh report names `digest`, and the `refusal` that [`compatible`] gave.
    /// `refusal` identifies the first incompatible family and which build's read range the other build exceeds.
    /// For a `Handoff`, `host` identifies the transfer target. In `refusal`, the transfer target's build takes the
    /// present role and the owner host's build takes the target role.
    Incompatible {
        host: Host,
        digest: [u8; 32],
        refusal: FormatRefusal,
    },
    OwnReads {
        family: Family,
    },
    OwnWrites {
        family: Family,
        digest: [u8; 32],
    },
    Undecided(Undecided),
}

/// Why the decision of a `Start` or a `Rollback` installs no wave (DECIDED), in the order of the checks.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Undecided {
    /// The decision is for the other kind of command.
    Kind,
    /// The decision was made for another release: another id, target, configuration, policy, color order or format row.
    Release,
    /// The directory names no decision of the command's kind, or another one.
    Unnamed,
    /// The directory does not name the rollback decision that the start states.
    Rollback,
    /// The gate used this start decision or a later one, or started behind its issue.
    Spent,
}

impl fmt::Display for Undecided {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::Kind => "the decision is for the other kind of command",
            Self::Release => "the decision was made for another release",
            Self::Unnamed => "the zone directory does not name this decision",
            Self::Rollback => "the zone directory does not name the start's rollback decision",
            Self::Spent => {
                "the gate used this start decision or a later one, or started behind its issue"
            }
        })
    }
}

/// The zone's gate state.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum State {
    /// No wave is installed and no action is unreleased.
    Idle,
    /// The tick's wave step admitted a wave action or a retry. A `Handoff` command's admission leaves the state to
    /// the wave step; [`TickOutcome::admitted`] lists every admission.
    Admitting,
    /// Actions are unreleased, or the next candidate waits out a cap, the spacing, the canary or a busy host.
    Verifying,
    /// A hold input stands; the gate rechecks it each tick without a `Resume`. An expired authorization clears only
    /// when the controller supplies a current one.
    Held,
    /// A halt input latched; the state stays until `Resume` or a `Rollback` the gate installs.
    /// The gate returns `Accepted` and preserves the halt when a `Rollback` names an earlier color of the installed release.
    Halted,
    /// The tick that settled the installed color read full evidence on every host of it for each shard it owned. A later
    /// tick reads `Done` from that settle and the store hold alone, whatever its own view holds.
    Done,
}

impl State {
    pub const COUNT: usize = 6;
    pub const ALL: [Self; Self::COUNT] = [
        Self::Idle,
        Self::Admitting,
        Self::Verifying,
        Self::Held,
        Self::Halted,
        Self::Done,
    ];

    /// The state's place in [`State::ALL`]. The exhaustive match binds one of [`State::COUNT`] positions per
    /// variant, so a new state compiles only with a new position.
    pub const fn position(self) -> usize {
        let [idle, admitting, verifying, held, halted, done] = positions::<{ Self::COUNT }>();
        match self {
            Self::Idle => idle,
            Self::Admitting => admitting,
            Self::Verifying => verifying,
            Self::Held => held,
            Self::Halted => halted,
            Self::Done => done,
        }
    }
}

/// Why the gate refused, waits, holds or halts.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Reason {
    /// The gate has not rebuilt its accounting since its start, the loop is in its warm-up, or the loop has not yet
    /// accepted a report of every zone host since its start. For a `HostMoved`: before its first rebuild, the gate
    /// holds the host idle and the `HostMoved` identity differs from the identity of the host's last ended move; the
    /// rebuild may restore the reported move. For `Abandon`, the gate awaits rebuild after an empty action lookup
    /// by command id; the rebuild may restore that action.
    Rebuilding,
    /// No wave is installed.
    NoWave,
    /// The authorization names another wave or target or has expired, the release's color order lacks the wave's
    /// color or repeats a color, or the release id is already bound to another target or, for the installed release,
    /// to another descriptor.
    /// The gate also refuses an authorization whose end lies more than `authorization_us` above its clock, and one
    /// whose decision does not stand (DECIDED), with the cause in [`Detail::Undecided`].
    /// `Gate::advance` holds with reason `Authorization` while the installed wave's zone differs from
    /// `observation.zone`.
    Authorization,
    /// An earlier color of the release lacks full evidence, or the release is installed and that color awaits
    /// the tick that publishes `Done` for it.
    Order,
    /// Another release has actions in flight, or the host has an unverified action or reports an exit in progress, or
    /// a roll that the action does not pass ([`Gate::returns`]), or the host of a wave action, a retry or a delivery, or the target of its transfer, stands under a
    /// move outside the gate. Beside [`State::Held`] it is the refusal of a retry whose host, or whose transfer's
    /// target, another unreleased action of the gate holds ([`Gate::retry`]).
    Busy,
    /// The charged hosts of the flight (CAPS) meet or exceed the host cap, or the gate holds [`MAX_HOSTS`] unreleased
    /// actions.
    HostCap,
    /// The flight holds as many transfers as the handoff cap, or more.
    HandoffCap,
    /// The host's last admission or the gate's `seeded` timestamp falls within the spacing bound.
    Spacing,
    /// The release's canary, its first action in the zone or the retry that replaced it, lacks full evidence or was
    /// abandoned.
    Canary,
    /// For each shard the host owns, the gate requires a named standby, a survey row that reads protected or
    /// enrolling, and a record that a host can complete on ([`ShardFact::completable`]).
    NoStandby,
    /// A shard of the host has a standby enrollment in progress: no live enrolled pair of the named standby on the
    /// active volume, no standby entry in the standby's fresh report, or a designation the loop wrote this tick.
    Enrolling,
    /// A shard the host owns has its standby's host in flight, or names as standby the target of an unreleased
    /// transfer.
    StandbyInFlight,
    /// A standby's report holds no recovery headroom.
    Headroom,
    /// A standby shares the host's color or partition.
    Placement,
    /// A shard the host stands by for has its owner's host in flight, the flight already holds an owner and its
    /// standby together, or the transfer's target stands by for another owner in flight.
    OwnerInFlight,
    /// The owner of a shard the action touches has no serving entry at its recorded tenure. For a `HostMove`: the
    /// owner of a shard the host stands by for has none.
    OwnerNotServing,
    /// The owner of a shard the host stands by for reports a roll due or active, where the host is an action's or a
    /// `HostMove`'s. The gate reads the owner's report alone, so the refusal stands while that entry reads `roll_due`
    /// set, whether or not the owner's duties start the due roll: duties with no capture policy or no roll cap keep
    /// the flag set for the rest of their tenure.
    Roll,
    /// A needed report is missing or stale, or a zone host reports no build: a host with no unreleased restart, or
    /// the host of the restart a delivery names. For a `HostMove`: the owner of a shard the host stands by for has
    /// no fresh report.
    Stale,
    /// The survey's store reads failed, a shard with a census slot has no record, or the tick read no zone view
    /// because its directory or the directory's succession failed. For a restart or transfer beside a standing
    /// move outside the gate: every other check admits the action, and the view lacks the verified inventory of
    /// the zone's shard records ([`Inputs::inventory`]) that shows every owner and standby pair (APART).
    Store,
    /// The survey's instance or volume listing failed.
    ControlPlane,
    /// The zone host hold stands or a host suspects itself.
    Hosts,
    /// An action resumed in place and waits for its retry.
    Resumed,
    /// The shard record moved off the command's or the action's tenure, or the release's canary shard moved off the
    /// canary's host before full evidence, which holds the wave until a new release id starts. A canary whose shard
    /// has no record on a tick with whole store reads reads so too, until a tick holds the record again: the shard
    /// has left the view, or the view lists it with no record. A tick whose store reads are not whole holds
    /// `Store` ahead of every check ([`Gate::advance`]).
    Moved,
    /// The command names no action of the gate, or a `Handoff` reuses the id of an action of another kind or tenure.
    /// For a `HostMove`: the view omits the host, or the identity is at or below the last one a `HostMoved` ended
    /// for that host. For a `HostMoved`: the host's standing move has another identity, or the host is idle on a
    /// rebuilt gate and the identity differs from the last one ended.
    Unknown,
    /// A reported digest has no format set in the release.
    Digest,
    /// A reported build or the target fails to read a format version the other writes. An owned shard's stored
    /// record version falls outside the write range of the restart target or of the shard's named standby build.
    Incompatible,
    /// A shard of a watched action reports a refused or held restart, a hold or a retirement request. The planner's
    /// device hold and the grade read the final entry of a hold on a `collided` or `metadata-failed` load
    /// ([`VolumeEntry::held_unrefused_load`]) as no entry, so neither halts on it. The gate
    /// watches each unreleased action, and each restart of the installed release from its basic evidence to its full
    /// evidence while its host owns the shard.
    /// Before the first install the gate watches each restart it holds short of full evidence (HANDED).
    RestartRefused,
    /// A shard record changed owner with no transfer of the gate behind it, or a watched action's serving host, a
    /// restart's own host or a transfer's target, holds the shard by a takeover (`took_over` in `grade.rs`).
    Takeover,
    /// A host at the target digest reports a withdrawal other than the planned one.
    Withdrawal,
    /// A renewed tenure's warm load ended refused, or reports slot damage, a suffix whose first hole is damage, or
    /// omitted entries; or the tenure counts a read defect, or opened cold where the record named a checkpoint at
    /// the action's admission. The final entry of a hold on a `collided` or `metadata-failed` load
    /// ([`VolumeEntry::held_unrefused_load`]) grades none of these, whatever its account reports.
    LoadDamage,
    /// The reconciler's store client raised a regression alarm.
    StoreRegression,
    /// A shard's replacement receipt is held.
    ReplacementHeld,
    /// An action stayed unverified past the progress bound.
    ProgressUnverified,
    /// An action resumed in place on its retry.
    ResumedTwice,
    /// The gate is halted.
    /// [`Gate::presume`] preserves an existing halt reason and otherwise latches `Reason::Halted`.
    Halted,
    /// The gate holds [`MAX_HOSTS`] handoff receipts, its bound; a handoff under a new id waits for a new gate.
    /// The gate of a reopen over a latched halt holds the receipts of the gate it replaces ([`Gate::succeeding`]).
    /// The gate reports [`Reason::Receipts`] on a release's first restart when it holds canaries from
    /// [`MAX_HOSTS`] releases ([`releases_of`]).
    Receipts,
    /// A `Handoff`'s target is under a move outside the gate ([`Command::HostMove`]), or a `HostMove` names a host
    /// that stands under a move of another identity.
    HostMove,
    /// The host named in a `HostMove` owns a shard.
    Owns,
    /// A `HostMove` requires the view to hold a verified inventory of the zone's shard records
    /// ([`Inputs::inventory`]). For a restart or transfer, the view must include `entry.shard` for each entry in the
    /// host's report whose `volume_state` is `None`, `Provisioning`, `Fresh`, or `Active`, and for a transfer in the
    /// target's report too. The volume listing must also show each of those hosts detached from every volume
    /// named under a shard outside the view, the gate must hold every such name, and each shard of an unreleased
    /// action that the view omits must have a named volume (NAMED, [`Gate::check`]). The gate also holds a wave
    /// with this reason for a member the view omits (COMPLETE), answers a refused tick with it (KEPT), and
    /// refuses with it a `Removed` whose shard has a name (REMOVED).
    Inventory,
    /// The operator's zone hold stands ([`Inputs::operator`]).
    OperatorHold,
    /// The fresh report of a restart's host states the health bit `Unhealthy`. The refusal ends on the first tick
    /// whose fresh report of the host states another health; a transfer off the host passes this check.
    HostUnhealthy,
    OwnBuild,
    /// [`Gate::ordered`] returns `Overtaken` when a command's order is below the gate's highest decided order.
    Overtaken,
    OwnerEnded,
    HitsLost,
    HitsUnread,
}

impl Reason {
    pub const COUNT: usize = 46;
    pub const ALL: [Self; Self::COUNT] = [
        Self::Rebuilding,
        Self::NoWave,
        Self::Authorization,
        Self::Order,
        Self::Busy,
        Self::HostCap,
        Self::HandoffCap,
        Self::Spacing,
        Self::Canary,
        Self::NoStandby,
        Self::Enrolling,
        Self::StandbyInFlight,
        Self::Headroom,
        Self::Placement,
        Self::OwnerInFlight,
        Self::OwnerNotServing,
        Self::Roll,
        Self::Stale,
        Self::Store,
        Self::ControlPlane,
        Self::Hosts,
        Self::Resumed,
        Self::Moved,
        Self::Unknown,
        Self::Digest,
        Self::Incompatible,
        Self::RestartRefused,
        Self::Takeover,
        Self::Withdrawal,
        Self::LoadDamage,
        Self::StoreRegression,
        Self::ReplacementHeld,
        Self::ProgressUnverified,
        Self::ResumedTwice,
        Self::Halted,
        Self::Receipts,
        Self::HostMove,
        Self::Owns,
        Self::Inventory,
        Self::OperatorHold,
        Self::HostUnhealthy,
        Self::OwnBuild,
        Self::Overtaken,
        Self::OwnerEnded,
        Self::HitsLost,
        Self::HitsUnread,
    ];

    /// The reason's place in [`Reason::ALL`]. The exhaustive match binds one of [`Reason::COUNT`] positions per
    /// variant, so a new reason compiles only with a new position.
    pub const fn position(self) -> usize {
        let [
            rebuilding,
            no_wave,
            authorization,
            order,
            busy,
            host_cap,
            handoff_cap,
            spacing,
            canary,
            no_standby,
            enrolling,
            standby_in_flight,
            headroom,
            placement,
            owner_in_flight,
            owner_not_serving,
            roll,
            stale,
            store,
            control_plane,
            hosts,
            resumed,
            moved,
            unknown,
            digest,
            incompatible,
            restart_refused,
            takeover,
            withdrawal,
            load_damage,
            store_regression,
            replacement_held,
            progress_unverified,
            resumed_twice,
            halted,
            receipts,
            host_move,
            owns,
            inventory,
            operator_hold,
            host_unhealthy,
            own_build,
            overtaken,
            owner_ended,
            hits_lost,
            hits_unread,
        ] = positions::<{ Self::COUNT }>();
        match self {
            Self::Rebuilding => rebuilding,
            Self::NoWave => no_wave,
            Self::Authorization => authorization,
            Self::Order => order,
            Self::Busy => busy,
            Self::HostCap => host_cap,
            Self::HandoffCap => handoff_cap,
            Self::Spacing => spacing,
            Self::Canary => canary,
            Self::NoStandby => no_standby,
            Self::Enrolling => enrolling,
            Self::StandbyInFlight => standby_in_flight,
            Self::Headroom => headroom,
            Self::Placement => placement,
            Self::OwnerInFlight => owner_in_flight,
            Self::OwnerNotServing => owner_not_serving,
            Self::Roll => roll,
            Self::Stale => stale,
            Self::Store => store,
            Self::ControlPlane => control_plane,
            Self::Hosts => hosts,
            Self::Resumed => resumed,
            Self::Moved => moved,
            Self::Unknown => unknown,
            Self::Digest => digest,
            Self::Incompatible => incompatible,
            Self::RestartRefused => restart_refused,
            Self::Takeover => takeover,
            Self::Withdrawal => withdrawal,
            Self::LoadDamage => load_damage,
            Self::StoreRegression => store_regression,
            Self::ReplacementHeld => replacement_held,
            Self::ProgressUnverified => progress_unverified,
            Self::ResumedTwice => resumed_twice,
            Self::Halted => halted,
            Self::Receipts => receipts,
            Self::HostMove => host_move,
            Self::Owns => owns,
            Self::Inventory => inventory,
            Self::OperatorHold => operator_hold,
            Self::HostUnhealthy => host_unhealthy,
            Self::OwnBuild => own_build,
            Self::Overtaken => overtaken,
            Self::OwnerEnded => owner_ended,
            Self::HitsLost => hits_lost,
            Self::HitsUnread => hits_unread,
        }
    }

    /// When `waits()` returns `false`, the gate returns `State::Held` with the refusal reason.
    /// [`Gate::retry`] holds on a `Busy` for another unreleased action of the gate.
    fn waits(self) -> bool {
        matches!(
            self,
            Self::Busy | Self::HostCap | Self::HandoffCap | Self::Spacing | Self::Canary
        )
    }
}

const _: () = {
    assert!(Reason::COUNT < u8::MAX as usize);
    assert!(State::COUNT < u8::MAX as usize);
    let mut at = 0;
    while at < Reason::COUNT {
        assert!(Reason::ALL[at].position() == at);
        at += 1;
    }
    let mut at = 0;
    while at < State::COUNT {
        assert!(State::ALL[at].position() == at);
        at += 1;
    }
};

/// The validated bounds. Both caps and every time but `spacing_us` are nonzero, and `progress_us` exceeds
/// `window_us`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Bounds {
    hosts: NonZeroU32,
    handoffs: NonZeroU32,
    window_us: u64,
    progress_us: u64,
    hold_alarm_us: u64,
    retry_us: u64,
    spacing_us: u64,
    authorization_us: u64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BoundsError {
    Hosts,
    Handoffs,
    Window,
    /// `progress_us` is at most `window_us`.
    Progress,
    HoldAlarm,
    Retry,
    Authorization,
}

impl Bounds {
    /// The host cap, the handoff cap, the observation window, the progress bound, the hold-alarm bound, the retry
    /// backoff and the spacing, each time in microseconds.
    /// `authorization_us` is the longest life of an authorization, counted from the gate's clock to its end.
    ///
    /// # Errors
    ///
    /// The first refused bound in parameter order.
    #[expect(clippy::too_many_arguments)]
    pub fn new(
        hosts: u32,
        handoffs: u32,
        window_us: u64,
        progress_us: u64,
        hold_alarm_us: u64,
        retry_us: u64,
        spacing_us: u64,
        authorization_us: u64,
    ) -> Result<Self, BoundsError> {
        let hosts = NonZeroU32::new(hosts).ok_or(BoundsError::Hosts)?;
        let handoffs = NonZeroU32::new(handoffs).ok_or(BoundsError::Handoffs)?;
        let checks = [
            (window_us > 0, BoundsError::Window),
            (progress_us > window_us, BoundsError::Progress),
            (hold_alarm_us >= window_us, BoundsError::HoldAlarm),
            (retry_us > 0, BoundsError::Retry),
            (authorization_us > 0, BoundsError::Authorization),
        ];
        if let Some((_, error)) = checks.into_iter().find(|(holds, _)| !holds) {
            return Err(error);
        }
        Ok(Self {
            hosts,
            handoffs,
            window_us,
            progress_us,
            hold_alarm_us,
            retry_us,
            spacing_us,
            authorization_us,
        })
    }

    pub fn window_us(&self) -> u64 {
        self.window_us
    }

    /// The progress bound: an action unverified past it halts the gate.
    pub fn progress_us(&self) -> u64 {
        self.progress_us
    }

    pub fn authorization_us(&self) -> u64 {
        self.authorization_us
    }
}

/// One zone host as the tick's survey read it: its placement, the instance the directory names for it, and its
/// last accepted report, `fresh` when the report advanced within the loop's fresh window.
#[derive(Debug, Clone, Copy)]
pub struct HostFact<'a> {
    pub host: Host,
    pub instance: InstanceId,
    pub placement: Placement,
    pub report: Option<&'a HostReport>,
    pub fresh: bool,
}

/// One directory shard: its record, when read, the survey's state for it, and a blocker: the survey's blocker, or
/// ahead of it a hold the survey read, which is the shard's correlated hold on the tick it comes due and, on a
/// shard of [`Gate::watchable`] whose survey blocker is no correlated hold, a hold of the shard's owner. The caller
/// may name the owner's hold on every other such shard as well (PASS-SHARE in `zone_loop::deploy`); the gate reads
/// it on a watched action's shard alone.
/// `enrolled` holds when the active volume record shows a live attach of the record's named standby with an
/// enrolled pair.
/// `capped` holds when the survey's row reads `ShardState::Protected` and carries a bound in `closed`.
/// `completable` indicates whether the shard's record fits its active volume: the volume's layout holds the
/// checkpoint the record names, and the record's page cap holds an empty coverage page.
/// `fencing` holds when the owner's attach of the active volume has ended or the standby's report nominates the owner
/// for the takeover fence.
#[derive(Debug, Clone, Copy)]
pub struct ShardFact<'a> {
    pub shard: Shard,
    pub record: Option<&'a ShardRecord>,
    pub state: ShardState,
    pub blocker: Option<Blocker>,
    pub enrolled: bool,
    pub capped: bool,
    pub completable: Option<bool>,
    pub fencing: bool,
}

/// The survey's zone-wide hold and halt inputs.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Inputs {
    /// The survey read every store record it needs, and every shard with a census slot has a record.
    pub store: bool,
    /// The survey's instance and volume listings were whole.
    pub control_plane: bool,
    /// The zone host hold stands, or a host with a fresh report suspects itself.
    pub hosts: bool,
    /// The operator's zone hold stands.
    pub operator: bool,
    /// The reconciler's store client raised a regression alarm.
    pub store_alarm: bool,
    /// The loop is in its warm-up, or has not yet accepted a report of every zone host since its start.
    pub warming: bool,
    /// The loop wrote or attempted a standby designation this tick, so the tick's records may name an old standby.
    pub designating: bool,
    /// The survey holds a verified inventory of the zone's shard records and the view lists the shard of each.
    /// Without it the view lists the shards of the directory alone, and a shard record the directory omits can name
    /// any host owner unseen. The gate accepts a `HostMove` and stamps a standing move only with it.
    /// [`Reason::Inventory`] also names the restart and transfer refusal on an omitted shard's volume.
    pub inventory: bool,
}

/// One tick's view, with hosts and shards ascending by number.
#[derive(Debug, Clone)]
pub struct Observation<'a> {
    pub now_us: u64,
    /// The longest roll of the host's plan and one report period.
    pub roll_us: u64,
    pub zone: Zone,
    /// The revision of the fleet directory that lists the view's hosts and shards.
    pub directory: u64,
    /// The SHA-256 of the start decision and of the rollback decision that this directory names (DECIDED).
    pub start_decision: Option<[u8; 32]>,
    pub rollback_decision: Option<[u8; 32]>,
    pub hosts: Vec<HostFact<'a>>,
    pub shards: Vec<ShardFact<'a>>,
    /// `volumes` holds the zone listing from the tick's survey. `None` indicates a failed listing.
    pub volumes: Option<&'a [ListedVolume]>,
    /// The held reports of the zone hosts the directory retired, which name volumes as [`named`] states.
    pub retired: Vec<&'a HostReport>,
    /// The zone hosts whose directory entry reads retired, with or without a held report.
    pub retirees: Vec<Host>,
    pub terminated: Vec<Host>,
    pub inputs: Inputs,
}

impl<'a> Observation<'a> {
    pub(crate) fn host(&self, host: Host) -> Option<&HostFact<'a>> {
        let at = self.hosts.binary_search_by_key(&host, |fact| fact.host);
        at.ok().map(|at| &self.hosts[at])
    }

    /// The fresh report of `host`.
    pub fn report(&self, host: Host) -> Option<&'a HostReport> {
        self.host(host).filter(|fact| fact.fresh)?.report
    }

    pub fn shard(&self, shard: Shard) -> Option<&ShardFact<'a>> {
        let at = self.shards.binary_search_by_key(&shard, |fact| fact.shard);
        at.ok().map(|at| &self.shards[at])
    }

    fn keyed(&self) -> Cow<'_, Self> {
        let foreign =
            |fact: &ShardFact<'_>| (fact.record).is_some_and(|record| record.shard != fact.shard);
        if !self.shards.iter().any(foreign) {
            return Cow::Borrowed(self);
        }
        let mut view = self.clone();
        for fact in view.shards.iter_mut().filter(|fact| foreign(fact)) {
            fact.record = None;
        }
        Cow::Owned(view)
    }

    fn records(&self) -> impl Iterator<Item = &'a ShardRecord> + '_ {
        self.shards.iter().filter_map(|fact| fact.record)
    }

    /// Whether the tick's directory names the decision of `authorization` for its kind (DECIDED).
    fn names(&self, authorization: &Authorization) -> bool {
        let named = match authorization.kind() {
            Kind::Start => self.start_decision,
            Kind::Rollback => self.rollback_decision,
        };
        named == Some(authorization.digest())
    }

    fn owned(&self, host: Host) -> impl Iterator<Item = &'a ShardRecord> + '_ {
        self.records().filter(move |record| record.owner == host)
    }

    fn pairs(&self) -> Vec<(Host, Option<Host>)> {
        (self.records())
            .map(|record| (record.owner, record.standby))
            .collect()
    }
}

/// The times of one owner's roll at one tenure, on the gate's clock.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Roll {
    /// The end of the roll's longest time from the first report that shows it. A gap in the reports moves it not.
    until_us: u64,
    /// The same end from the first report behind the last gap: the owner can have resumed inside the gap and begun
    /// another roll.
    shown_us: u64,
    /// No report shows the owner.
    hidden: bool,
    /// The last report that shows the roll, and the tick that first read that report.
    read: (WriterId, u64),
    read_us: u64,
}

/// `transfers` counts the gate's own transfers in flight and each exit in progress ([`in_progress`]) outside its rows.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Flight {
    pub hosts: Vec<Host>,
    pub transfers: usize,
    /// The hosts of `hosts` that are in flight for their own roll alone.
    pub rolls: Vec<Host>,
}

/// Whether admitting `host` leaves the flight, its hosts and its transfer count, within both caps and every pair's
/// owner and standby hosts apart. `pairs` holds each shard record's `(owner, standby)`. The check reads the flight
/// with `host` added, so a flight already above a cap or already holding a pair together refuses every admission.
///
/// # Errors
///
/// [`Reason::HostCap`], then [`Reason::HandoffCap`], then for the first pair that fails
/// [`Reason::StandbyInFlight`] when the pair's owner is `host` and [`Reason::OwnerInFlight`] otherwise.
pub fn room(
    pairs: &[(Host, Option<Host>)],
    (flight, transfers): (&[Host], usize),
    host: Host,
    transfer: bool,
    (hosts, handoffs): (u32, u32),
) -> Result<(), Reason> {
    let joining = !flight.contains(&host);
    let hosted = flight.len().saturating_add(usize::from(joining));
    if hosted > hosts as usize {
        return Err(Reason::HostCap);
    }
    if transfers.saturating_add(usize::from(transfer)) > handoffs as usize {
        return Err(Reason::HandoffCap);
    }
    #[cfg(test)]
    if super::tests::replaces(super::tests::Plant::BothInFlight, || {
        room(
            pairs,
            (flight, transfers),
            host,
            transfer,
            (hosts, handoffs),
        )
        .is_err()
    }) {
        return Ok(());
    }
    let flying = |at: Host| at == host || flight.contains(&at);
    for &(owner, standby) in pairs {
        if flying(owner) && standby.is_some_and(flying) {
            return Err(if owner == host {
                Reason::StandbyInFlight
            } else {
                Reason::OwnerInFlight
            });
        }
    }
    Ok(())
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Progress {
    Unverified,
    /// Basic evidence was read; `full` once full evidence was read, which a later tick does not take back.
    Verified {
        full: bool,
    },
    /// Released by an `Abandon`. `past` once a `Start` or `Rollback` of another release id has followed the install
    /// the restart was abandoned under ([`Gate::forget`]): the row is then an action of no release. It stays the
    /// receipt a replayed `Abandon` answers from, and its identity is admitted no second time.
    Abandoned {
        past: bool,
        spent: bool,
    },
    /// Released because its retry replaced it; the retry takes its place, the canary's included.
    Replaced,
    /// A verified restart whose evidence ended at a `Start` or `Rollback` of another release id, kept while its
    /// spacing stands ([`Gate::forget`]). It is evidence of no release, and the canary rule and the candidates' host
    /// order read it as an action of none. The spacing reads its admission time, and its row keeps its release id
    /// bound to its digest.
    Superseded,
}

impl Progress {
    fn ended(self) -> bool {
        matches!(self, Self::Abandoned { .. } | Self::Replaced)
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct Admitted {
    action: Action,
    /// `logged_us` preserves the controller's logged admission time. It matches `action.admitted_us` for actions
    /// the gate admits. For restored rows, `action.admitted_us` records the restoring rebuild's `now_us`.
    logged_us: u64,
    progress: Progress,
    resumed_us: Option<u64>,
    /// When `begun_us` is `Some`, `stood` adds the time since that value to `stood_us` for the progress bound.
    begun_us: Option<u64>,
    stood_us: u64,
    /// What the ticks have read of a transfer beside its grade; a restart's row holds neither fact.
    latched: Latched,
    rebooted: bool,
    owes: bool,
    /// The admission on the clock that this gate's spells count in: a record carries both onto the successor's
    /// clock ([`Gate::parted`]). `None` for a row that a rebuild took from the log.
    own_us: Option<u64>,
    /// UNSENT: this gate admitted the restart and the phase has attempted no copy of it.
    unsent: bool,
    ended: Option<InstanceId>,
    tenure_read: Option<(ShardGeneration, u32)>,
    fell: bool,
    ahead: Option<Answered>,
}

/// - Taken: `read` sets it when the grade is `Grade::Unhealthy(Reason::Takeover)`, over any earlier value, and
///   keeps it on every later call.
/// - Refused: `read` sets it when `refused` holds for the action, over any earlier value but `Taken`, and keeps it
///   until a later call grades the transfer as `Grade::Unhealthy(Reason::Takeover)`.
/// - Displaced: `read` sets it over `Shown` and `Refused` when the target's entry reads a lineage recovery beside
///   the end label `takeover`, or the owner's report reads the action's exit as `overtaken`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Latched {
    Shown(Shown),
    Taken,
    Refused,
    Displaced,
}

/// - Handled: a fresh report of the transfer's outgoing owner showed an exit under the action's operation id as
///   withdrawn, waiting or exited on an entry of the shard whose withdrawal reads the planned cause. A withdrawal of
///   its tenure for another cause can yield the same labels on a pending request and is no such reading.
/// - Recovered: a tick read the target at the tenure of its own bump by a completed lineage recovery
///   ([`graded`]), so the target holds the shard by the transfer and by no takeover.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
struct Shown {
    handled: bool,
    ended: bool,
    recovered: bool,
    labeled: bool,
}

impl Default for Latched {
    fn default() -> Self {
        Self::Shown(Shown::default())
    }
}

impl Latched {
    /// Grades the transfer `action` and sets each fact the observation shows of it. The owner's report is read
    /// only until its fact is set, and the grade's own reading of the record and of the target's entry serves the
    /// other. Verification passes `open = true` when `ended` is true and the action has a target.
    fn read(
        &mut self,
        action: &Action,
        observation: &Observation<'_>,
        bounds: &Bounds,
        open: bool,
    ) -> Grade {
        let (grade, lineage) = graded(action, observation, bounds, open, &|_| false, false);
        if self.against(action, observation, (grade, lineage)) {
            return grade;
        }
        if let Self::Shown(shown) = self {
            shown.handled = shown.handled || handled(exits(action, observation));
            shown.ended = shown.ended || handled(ended_exits(action, observation));
            shown.recovered |= lineage == Lineage::Unlabeled;
            shown.labeled |= lineage == Lineage::Transfer;
        }
        grade
    }

    fn releases(self) -> bool {
        let Self::Shown(shown) = self else {
            return false;
        };
        (shown.handled && (shown.recovered || shown.labeled)) || (shown.ended && shown.labeled)
    }
}

impl Latched {
    /// Sets the fact against the transfer `action` that `grade` or `observation` shows, `Taken` over `Refused`,
    /// and returns whether one stands. A tick refused at the bound calls it alone, so such a tick keeps a reading
    /// against a transfer and sets no fact for one.
    fn against(
        &mut self,
        action: &Action,
        observation: &Observation<'_>,
        (grade, lineage): (Grade, Lineage),
    ) -> bool {
        let displaced = || lineage == Lineage::Takeover || overtaken(action, observation);
        #[cfg(test)]
        let displaced = || {
            !super::tests::replaces(super::tests::Plant::DisplacedUnread, displaced) && displaced()
        };
        if *self == Self::Taken || grade == Grade::Unhealthy(Reason::Takeover) {
            *self = Self::Taken;
        } else if *self == Self::Displaced {
        } else if displaced() {
            *self = Self::Displaced;
        } else if *self == Self::Refused || refused(action, observation) {
            *self = Self::Refused;
        }
        !matches!(self, Self::Shown(_))
    }
}

/// `Debt` holds the [`Reason::Takeover`] halt that the gate owes for one owner change: the change away from `from`,
/// the admitted tenure of a transfer that a tick read displaced ([`Latched::Displaced`]).
///
/// - [`Debt::owe`] writes the debt when a read turns a row `Displaced`, once for a shard.
/// - [`Gate::displaced`] reads a debt with `paid` unset as an owed `Takeover` halt, and [`Gate::latch`] sets `paid`
///   when it finds `Takeover` standing.
/// - [`Gate::covers`] reads the change from `from` to a record of the same generation with a higher attempt count
///   as the debt's own while `to` is unset, so the owner comparison raises no second halt for it.
/// - [`Gate::settle`] sets `to` to the first such record that a tick reads and records it as the shard's owner.
/// - [`Gate::settle`] removes a debt that is paid and settled, and an accepted removal of the shard removes its debt.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Debt {
    from: (Host, ShardGeneration, u32),
    to: Option<(Host, ShardGeneration, u32)>,
    paid: bool,
}

impl Debt {
    fn reaches(&self, record: &ShardRecord) -> bool {
        let (_, generation, attempts) = self.from;
        record.generation == generation && record.attempts > attempts
    }

    fn owe(debts: &mut BTreeMap<Shard, Self>, was: Latched, row: &Admitted) {
        if was != Latched::Displaced && row.latched == Latched::Displaced {
            let (shard, generation, attempts) = row.action.shard;
            debts.entry(shard).or_insert(Self {
                from: (row.action.host, generation, attempts),
                to: None,
                paid: false,
            });
        }
    }
}

impl Admitted {
    fn completes(&self, grade: Grade, observation: &Observation<'_>, backed: bool) -> bool {
        let (shard, _, attempts) = self.action.shard;
        let record = observation.shard(shard).and_then(|fact| fact.record);
        let bumped = |record: &ShardRecord| {
            (attempts.checked_add(2)).is_some_and(|floor| record.attempts >= floor)
        };
        let standby = |record: &ShardRecord| record.standby.is_none() || backed;
        self.latched.releases()
            && self.clean()
            && !resumed(&self.action, observation)
            && !matches!(grade, Grade::Unhealthy(_))
            && record.is_some_and(|read| bumped(read) && standby(read))
            && serving_target(&self.action, observation)
    }

    /// [`Gate::action_halt`] compares the total that `stood` returns with `bounds.progress_us` for an unverified row.
    /// `stood` returns `stood_us` alone while `begun_us` is `None`.
    fn stood(&self, now_us: u64) -> u64 {
        let here = (self.begun_us).map_or(0, |begun_us| now_us.saturating_sub(begun_us));
        here.saturating_add(self.stood_us)
    }

    /// Installing `release` ends an unsent, unverified row when `self.action.release()` differs from `Some(release)`.
    fn ends_unsent(&self, release: u64) -> bool {
        self.unsent
            && self.progress == Progress::Unverified
            && self.action.release() != Some(release)
    }

    fn reads_end(&mut self, target: [u8; 32], observation: &Observation<'_>) -> bool {
        let Some((record, entry, Some(build))) = owned(&self.action, observation) else {
            return false;
        };
        let (_, generation, attempts) = self.action.shard;
        let at = (record.generation, record.attempts);
        if at.0 != generation && self.progress != (Progress::Verified { full: true }) {
            return false;
        }
        let first = (generation, attempts.saturating_add(1));
        let before = self.tenure_read.unwrap_or(at).max(first);
        self.tenure_read = Some(before.max(at));
        build == target && unplanned(entry) && at.0 == before.0 && at > before
    }

    fn overdue(&self, now_us: u64, bounds: &Bounds) -> bool {
        let opens_us = self.action.admitted_us.saturating_add(bounds.window_us);
        self.stood(now_us) > bounds.progress_us && now_us >= opens_us
    }

    fn spend(&mut self, observation: &Observation<'_>) {
        if let Progress::Abandoned { past, spent: false } = self.progress {
            let spent = spent(&self.action, observation);
            self.progress = Progress::Abandoned { past, spent };
            self.ended = lost_instance(&self.action, observation).filter(|_| spent);
        }
    }

    fn clean(&self) -> bool {
        self.unlatched() && self.resumed_us.is_none()
    }

    /// A row in [`Latched::Shown`] remains eligible to record a takeover regardless of `resumed_us`.
    fn unlatched(&self) -> bool {
        matches!(self.latched, Latched::Shown(_))
    }

    fn countered(&self, before: &Self) -> bool {
        before.clean() && !self.clean()
    }

    fn against(&mut self, observation: &Observation<'_>, bounds: &Bounds) {
        match target(&self.action) {
            Some(_) => {
                let read = graded(&self.action, observation, bounds, false, &|_| false, false);
                (self.latched).against(&self.action, observation, read);
            }
            None => {
                let taken = Grade::Unhealthy(Reason::Takeover);
                if grade(&self.action, observation, bounds) == taken {
                    self.latched = Latched::Taken;
                }
            }
        }
        self.rebooted |= rebooted(&self.action, observation);
        if resumed(&self.action, observation) {
            self.resumed_us.get_or_insert(observation.now_us);
        }
    }

    /// Whether the row is an action of `release`: a restart of it that is neither superseded nor an abandoned
    /// restart of an earlier install.
    fn of(&self, release: u64) -> bool {
        let ended = matches!(
            self.progress,
            Progress::Superseded | Progress::Abandoned { past: true, .. }
        );
        !ended && self.action.release() == Some(release)
    }

    /// A healthy grade on `observation` verifies a restart, and verifies a transfer once both of its latched facts
    /// hold ([`Latched`]), whichever readings set them. A verified restart is graded until it reads full evidence,
    /// which it then keeps. Verification ends grading for a transfer, even when `full` is false. A row that stays
    /// unverified takes `observation.now_us` as its resume time when it holds none and the observation shows it
    /// resumed in place. `open` is true for a transfer that a rebuild ended, which is read with its observation
    /// window passed.
    fn read(
        &self,
        observation: &Observation<'_>,
        bounds: &Bounds,
        backed: bool,
        open: bool,
        back: Option<WayBack<'_>>,
    ) -> Self {
        let mut row = self.clone();
        row.spend(observation);
        let restart = target(&row.action).is_none();
        let settled = match row.progress {
            Progress::Unverified => false,
            Progress::Verified { full } => full || !restart,
            Progress::Abandoned { .. } | Progress::Replaced | Progress::Superseded => true,
        };
        if settled {
            return row;
        }
        row.rebooted |= rebooted(&row.action, observation);
        let graded = match restart {
            true => {
                let passed = |record: &ShardRecord| {
                    back.is_some_and(|back| back.passes(&row, record, observation))
                };
                let eased = back
                    .is_some_and(|back| back.eases(&row.action, observation, bounds.progress_us));
                graded(&row.action, observation, bounds, false, &passed, eased).0
            }
            false => (row.latched).read(&row.action, observation, bounds, open),
        };
        if restart && graded == Grade::Unhealthy(Reason::Takeover) {
            row.latched = Latched::Taken;
        }
        let verifies = match open {
            true => row.completes(graded, observation, backed),
            false => {
                matches!(graded, Grade::Healthy { .. })
                    && (restart || row.latched.releases())
                    && backed
            }
        };
        if verifies {
            let full = matches!(graded, Grade::Healthy { full: true });
            let kept = row.progress == Progress::Verified { full: true };
            row.progress = Progress::Verified { full: full || kept };
        }
        #[cfg(test)]
        if super::tests::planted(super::tests::Plant::TimeoutFreesSlot) {
            let age = row.stood(observation.now_us);
            if row.progress == Progress::Unverified && age > bounds.progress_us {
                row.progress = Progress::Abandoned {
                    past: false,
                    spent: true,
                };
            }
        }
        if row.progress == Progress::Unverified && resumed(&row.action, observation) {
            row.resumed_us.get_or_insert(observation.now_us);
        }
        row
    }
}

#[derive(Debug, Clone)]
struct Started {
    release: Release,
    authorization: Authorization,
    /// `rollback` is true when a `Rollback` installed the wave.
    rollback: bool,
    lapsed: bool,
    /// The colors of the release that read done on a tick with whole store reads, no halt and no unreleased action of
    /// the release, in the order they were recorded. A recorded color stays done whatever ownership later reads;
    /// a `Start` or `Rollback` of another release id starts an empty list.
    done: Vec<Color>,
    /// The hosts that read finished under the release ([`Gate::finish`]). A recorded host stays recorded whatever it
    /// owns later: a shard it gains holds its slot only from the admission of that shard's restart
    /// ([`Gate::owes`]). A `Start` or `Rollback` of another release id starts an empty set.
    finished_hosts: BTreeSet<Host>,
    left: BTreeSet<Host>,
    /// Each member with the host of the wave's color that owes its restart: the owner the install read, then the
    /// owner of each later tick that lists the member under a host of that color ([`Gate::follow`]).
    members: BTreeMap<Shard, Host>,
    ends: Ends,
    hits: Hits,
}

#[derive(Debug, Clone, Default)]
struct Ends {
    own: usize,
    beside: BTreeSet<Host>,
    read: BTreeMap<Shard, Neighbour>,
}

#[derive(Debug, Clone, Copy)]
struct Neighbour {
    tenure: (ShardGeneration, u32),
    /// The owner has been out on each tick that read it since the cursor was set.
    out: bool,
}

impl Neighbour {
    fn of(record: &ShardRecord, observation: &Observation<'_>) -> Self {
        Self {
            tenure: (record.generation, record.attempts),
            out: way_back::out(record, observation),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
enum Hits {
    #[default]
    Unread,
    Lost,
    Read,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Answered {
    served: u64,
    gets: u64,
}

impl Answered {
    fn of(entry: &VolumeEntry) -> Option<Self> {
        let served = entry.served?;
        let gets = served.saturating_add(entry.missed?);
        (gets >= ANSWERED_MIN).then_some(Self { served, gets })
    }

    fn lost_against(self, ahead: Self) -> bool {
        let now = u128::from(self.served) * u128::from(ahead.gets);
        let then = u128::from(ahead.served) * u128::from(self.gets);
        now < then.div_ceil(2)
    }
}

fn owner_of(observation: &Observation<'_>, shard: Shard, color: Color) -> Option<Host> {
    let owner = observation.shard(shard)?.record?.owner;
    let placed = observation.host(owner)?.placement.color == color;
    placed.then_some(owner)
}

/// `Gate::ordered` stores in `answered` the command it decides at `order` with the answer it returns.
/// `Gate::presume` stores `None` in `answered` for the floor it sets.
#[derive(Debug, Clone)]
struct Decided {
    order: Order,
    answered: Option<(Command, (Decision, Option<Detail>))>,
}

impl Decided {
    /// The higher order takes precedence. At equal orders, `self` takes precedence if it represents a presumed floor.
    fn over(&self, other: &Self) -> bool {
        self.order > other.order || (self.order == other.order && self.answered.is_none())
    }
}

impl Started {
    fn current(&self, now_us: u64) -> bool {
        !self.lapsed && now_us < self.authorization.until_us()
    }

    /// Whether the release's last color is recorded done.
    fn finished(&self) -> bool {
        (self.release.colors.last()).is_some_and(|last| self.done.contains(last))
    }

    fn owes_reading(&self) -> bool {
        !self.rollback && self.hits == Hits::Unread
    }

    /// Whether the installed color is recorded done.
    fn settled(&self) -> bool {
        self.done.contains(&self.authorization.wave().color)
    }
}

/// Why [`Gate::rebuild`] refused the controller's log. The gate stays unrebuilt and admits nothing.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RebuildError {
    Malformed(ExitOperation),
    /// Two rows carry one identity and differ, or the rebuild adds the first retry of a verified or abandoned
    /// parent ([`replaces`]). A rebuild that takes a record also returns `Conflict` for the first log row that
    /// repeats no row of the record.
    Conflict(ExitOperation),
    /// Two rows of one release name different target digests.
    Release(u64),
    /// Two unreleased rows of one shard name different predecessors: another owner host or another `(g, E)`.
    Predecessor(Shard),
    /// A row at the first retry identity of an action names another volume than that action (BOUND).
    Volume(ExitOperation),
    /// The log holds more than four times [`MAX_HOSTS`] rows, or the rebuild would leave the gate more than
    /// [`MAX_HOSTS`] unreleased and abandoned actions together, handoff receipts, or releases with a canary
    /// ([`releases_of`]). The listed moves may contain at most [`MAX_HOSTS`] entries. [`Gate::rebuild`] allows at
    /// most [`MAX_KEPT`] recorded owners.
    Length,
    /// The controller's moves name the host under two identities, or under another identity than the move of the
    /// host that stands in the gate.
    Move(Host),
    /// `Gate::rebuild` returns `Unfit` when the record holds a halt, an unreleased action or an installed color
    /// short of done, and the rebuilt gate's bounds lower a cap or lengthen the spacing ([`Gate::fits`]). The
    /// reason names the bound. During handover, the record supplies every action in the log.
    Unfit(Reason),
}

/// A staged rebuild: the accounting, and the shard of each row restored unverified with its admitted owner and
/// tenure.
type Restored = (Vec<Admitted>, Vec<(Shard, (Host, ShardGeneration, u32))>);

type Staged = (
    Restored,
    BTreeMap<Host, MoveId>,
    BTreeMap<Shard, (Host, ShardGeneration, u32)>,
);

fn load(actions: &[Admitted]) -> (usize, usize) {
    (actions.iter()).fold((0, 0), |(live, ended), admitted| match admitted.progress {
        Progress::Unverified => (live + 1, ended),
        Progress::Abandoned { .. } => (live, ended + 1),
        _ => (live, ended),
    })
}

fn find(actions: &[Admitted], id: ExitOperation) -> Option<usize> {
    actions.iter().position(|admitted| admitted.action.id == id)
}

fn retargeted(actions: &[Admitted], release: u64, digest: [u8; 32]) -> bool {
    (actions.iter()).any(|admitted| retargeted_by(&admitted.action, release, digest))
}

/// Whether `action` is a restart of `release` toward another digest than `digest`.
fn retargeted_by(action: &Action, release: u64, digest: [u8; 32]) -> bool {
    match action.kind {
        ActionKind::Restart {
            release: other,
            digest: built,
        } => other == release && built != digest,
        ActionKind::Transfer { .. } => false,
    }
}

/// Whether a logged row repeats the accounted `known` row: it is logged with the admission time `known` was logged
/// with, and every other field is equal.
fn repeats(known: &Admitted, logged: &Action, logged_us: u64) -> bool {
    known.logged_us == logged_us
        && known.action
            == Action {
                admitted_us: known.action.admitted_us,
                saved: known.action.saved || logged.saved,
                ..*logged
            }
}

/// One tick's result: the command decisions in order, one detail for each decision, the actions admitted this
/// tick, the zone's state and reason, and the tick's time.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TickOutcome {
    pub decisions: Vec<Decision>,
    /// `details` contains one entry per decision, in decision order.
    /// A `Handoff` has a [`Detail`] when admission checks return `Busy` or a receipt answers the command.
    /// A `Start` or `Rollback` has a [`Detail`] when the format-list checks return `Digest` or `Incompatible`, and when
    /// its decision refuses it (DECIDED).
    pub details: Vec<Option<Detail>>,
    pub admitted: Vec<Action>,
    pub state: State,
    pub reason: Option<Reason>,
    pub hold_alarm: bool,
    /// The snapshot includes actions whose progress is `Progress::Abandoned` with `spent: false`.
    pub abandoned: Vec<Action>,
    /// The time of the tick: [`Observation::now_us`] of the view it read, or the time [`Gate::unobserved`] was
    /// given. Two ticks can share a time.
    pub now_us: u64,
}

/// The gate of one zone.
///
/// A new gate requires a successful [`Gate::rebuild`] before admission. The rebuild uses the controller's action
/// log, its standing moves, and a [`Handover`], which holds the replaced gate's record or is empty.
#[derive(Debug, Clone)]
pub struct Gate {
    bounds: Bounds,
    rebuilt: bool,
    /// `parted` sets the successor's `seeded` timestamp to `now_us`; rebuilds preserve that timestamp. The first
    /// successful rebuild of a gate that holds none sets it to that rebuild's `now_us`.
    seeded: Option<u64>,
    refused: bool,
    surveyed: bool,
    wave: Option<Started>,
    decided: Option<Decided>,
    /// The time of issue of the newest start decision that the gate used, in seconds since 1970 (DECIDED).
    spent_s: u64,
    actions: Vec<Admitted>,
    halt: Option<Reason>,
    held_us: Option<u64>,
    still_us: Option<u64>,
    ticked_us: u64,
    owners: BTreeMap<Shard, (Host, ShardGeneration, u32)>,
    kept: BTreeMap<Shard, Option<Host>>,
    debts: BTreeMap<Shard, Debt>,
    began: Began,
    dispatched: BTreeSet<[u8; 16]>,
    /// `presumed` tracks transfer IDs that [`Gate::presume_sent`] treats as sent.
    /// [`Gate::sent`] moves a matching unreleased transfer's ID to `dispatched`.
    presumed: BTreeSet<[u8; 16]>,
    /// The standing move of each host under a move outside the gate.
    moves: BTreeMap<Host, Move>,
    ended: BTreeMap<Host, MoveId>,
    /// Each `(shard, volume)` that a tick of this gate read named under a shard its view omitted ([`named`]), kept
    /// until a tick releases it ([`released`]): at most [`MAX_HOSTS`] of them (NAMED).
    named: BTreeSet<(Shard, VolumeId)>,
    /// Each tick updates this set of `(shard, volume)` pairs under the module's SUPERSEDED rule.
    superseded: BTreeSet<(Shard, VolumeId)>,
    spells: Spells,
    /// A tick read a name that the full set had no place for. Such a name can leave the reports unseen, so the
    /// gate refuses every restart, transfer and removal [`Reason::Inventory`] from that tick on.
    unkept: bool,
    /// [`Gate::succeeding`] sets it, and the next successful rebuild clears it and abandons each unverified row
    /// that its log leaves out ([`Gate::staged`]).
    unsupplied: bool,
    omitted: BTreeSet<[u8; 16]>,
    /// A tick refused at the bound graded a takeover on a row of `omitted`. The first fitting tick latches
    /// [`Reason::Takeover`] for it and clears the flag.
    ended_taken: bool,
    outran: BTreeSet<Shard>,
    toward: BTreeMap<Shard, [u8; 32]>,
    /// Each shard that a release restarted which a `Rollback` left before the gate read it as kept. Its owner
    /// opens over what that release left, so its counts are no measure until a restart under a `Start` is sent.
    thinned: BTreeSet<Shard>,
    restored: BTreeSet<[u8; 32]>,
    last_read: BTreeMap<Shard, Host>,
    /// Each roll that the reports show, or showed ahead of a gap, by its owner's shard and tenure.
    rolls: BTreeMap<(Shard, Option<(ShardGeneration, ActivatedEpoch)>), Roll>,
    /// `changed` marks a takeover detected by [`Gate::note`] during a halt for another reason. After `Resume`,
    /// [`Gate::latch`] raises `Takeover` and clears `changed`. A `Rollback` that installs clears `changed`.
    /// A `Start` that installs preserves `changed` when `renewed` is true and clears it otherwise.
    changed: bool,
}

/// What [`Gate::start_head`] reads of a `Start` or a `Rollback`: the decision of a command that installs nothing,
/// which is `Accepted` for an earlier color of the installed release, or
/// a refusal; or the color's position in the release's order, for the install to go on from.
enum Head {
    Decided(Decision),
    /// The decision alone refuses the command (DECIDED).
    Undecided(Undecided),
    Install(usize),
}

/// [`Gate::begin`] snapshots the gate's engagement and the identity of each watched row before grading. The halt
/// check counts a snapshot row while it stands unverified or verified ([`Gate::acted`]), so it reads blockers and
/// owner changes against a row that grading completes.
#[derive(Debug, Clone, Default)]
struct Began {
    engaged: bool,
    watched: Vec<ExitOperation>,
    taken: Option<BTreeSet<Shard>>,
    ended: BTreeSet<[u8; 16]>,
    against: bool,
    stepped: bool,
    listed: OnceLock<Listed>,
}

/// `Listed` maps a named volume to the attachments that `ListedVolume::attachments_of` returns for its listing rows.
/// A volume has an entry only where that call returns `Some`.
type Listed = BTreeMap<VolumeId, Vec<String>>;

/// `Names` pairs the names of one view with the [`Listed`] attachments of their volumes for the admission checks.
#[derive(Clone, Copy)]
struct Names<'a> {
    pairs: &'a BTreeSet<(Shard, VolumeId)>,
    volumes: Option<&'a [ListedVolume]>,
    listed: &'a OnceLock<Listed>,
}

impl Names<'_> {
    fn listed(&self) -> &Listed {
        (self.listed).get_or_init(|| listed(self.volumes, self.pairs))
    }
}

/// A `Move` represents a standing move outside the gate.
#[derive(Debug, Clone, Copy)]
struct Move {
    id: MoveId,
    evidence: Evidence,
}

/// [`Gate::host_moves`] exposes `Evidence` through [`Moving::read_us`], [`Moving::current`] and
/// [`Moving::refusal`].
#[derive(Debug, Clone, Copy)]
enum Evidence {
    /// `Lapsed` marks ended evidence. The move stands until its `HostMoved`.
    Lapsed,
    /// `Earlier` stores the time of the last whole reading from a prior tick.
    Earlier(u64),
    /// `Current` stores the time of the latest tick's whole reading. `refusal` stores the first refusal of
    /// [`Gate::open`] and [`Gate::joins`] on that tick's view ([`Gate::read_starts`]).
    Current { us: u64, refusal: Option<Reason> },
}

impl Move {
    /// `lapsed` constructs a move whose evidence has ended.
    const fn lapsed(id: MoveId) -> Self {
        Self {
            id,
            evidence: Evidence::Lapsed,
        }
    }

    /// `lapse` ends the evidence while the move remains standing.
    fn lapse(&mut self) {
        self.evidence = Evidence::Lapsed;
    }
}

/// One standing move outside the gate as [`Gate::host_moves`] lists it: the host and the identity its `HostMoved`
/// must name.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Moving {
    pub host: Host,
    pub id: MoveId,
    /// A tick sets a move's `read_us` to the tick time when `read_us` is `Some` and every shard record in
    /// [`Inputs::inventory`] names an owner other than the move's host.
    /// The stamping tick also has whole store reads and a clear store alarm ([`Gate::read_moves`]).
    /// Ticks can share `now_us`. Use `current` to test whether the move's evidence applies to the latest tick.
    pub read_us: Option<u64>,
    /// Whether the move's evidence applies to the gate's latest tick. [`Gate::read_moves`] sets `current` on a
    /// tick that stamps `read_us` and clears it on every other tick. [`Gate::unobserved`] clears `current` too,
    /// so an earlier tick's stamp never reads as the latest tick's evidence.
    /// [`Gate::host_move`] sets `current` and `read_us` on the tick that records the move. A repeated `HostMove`
    /// that returns `Accepted` preserves `current` and `read_us`.
    pub current: bool,
    /// The first refusal that a first `HostMove` of `host` would get from `Gate::open` and `Gate::joins` on the
    /// latest tick's view (`Gate::read_starts`). `None` when that reading admits, and always while `current` is
    /// false.
    pub refusal: Option<Reason>,
}

/// [`Gate::kept`] returns each recorded owner. `marked` is true for a kept baseline, which
/// stands until a tick compares it, and false for the owner of a shard the gate's last tick listed.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Kept {
    pub shard: Shard,
    pub owner: Host,
    pub generation: ShardGeneration,
    pub attempts: u32,
    pub marked: bool,
    pub taken: Option<Host>,
}

pub const MAX_KEPT: usize = 2 * MAX_SLOTS;

/// One member of a wave: the shard, the host of the wave's color that owes its restart, and whether the member
/// is complete on that host.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Member {
    pub shard: Shard,
    pub owner: Host,
    pub complete: bool,
}

/// A release's canary that is verified short of full evidence, or that an `Abandon` ended.
/// A rebuild preserves the canary row when the logged action matches it under [`repeats`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Canary {
    pub action: Action,
    pub abandoned: bool,
}

/// `target` is the target digest the release ran under on the gate that returned the record. A member is
/// complete by a restart toward that digest, so the record counts for the release id under that digest alone.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Members {
    pub release: u64,
    pub target: [u8; 32],
    pub colors: Vec<(Color, Vec<Member>)>,
    pub canary: Option<Canary>,
}

#[derive(Debug, Clone, Default)]
pub struct Handover(Option<Box<Gate>>);

impl Handover {
    pub fn is_empty(&self) -> bool {
        let Self(gate) = self;
        gate.is_none()
    }
}

#[cfg(test)]
impl From<Option<Handover>> for Handover {
    fn from(handed: Option<Handover>) -> Self {
        handed.unwrap_or_default()
    }
}

#[cfg(test)]
impl Handover {
    pub(crate) fn abandoned(&self) -> Vec<Action> {
        let Self(gate) = self;
        (gate.iter())
            .flat_map(|gate| gate.ended(|progress| matches!(progress, Progress::Abandoned { .. })))
            .collect()
    }

    pub(crate) fn replaced(&self) -> Vec<Action> {
        let Self(gate) = self;
        (gate.iter())
            .flat_map(|gate| gate.ended(|progress| progress == Progress::Replaced))
            .collect()
    }

    pub(crate) fn owning(kept: impl IntoIterator<Item = Kept>) -> Self {
        let bounds = Bounds::new(1, 1, 1, 2, 2, 1, 0, u64::MAX).expect("the bounds are valid");
        let mut gate = Gate::new(bounds);
        gate.seeded = Some(0);
        for row in kept {
            let tenure = (row.owner, row.generation, row.attempts);
            gate.owners.insert(row.shard, tenure);
            if row.marked {
                gate.kept.insert(row.shard, row.taken);
            }
        }
        Self(Some(Box::new(gate)))
    }
}

impl Gate {
    pub fn new(bounds: Bounds) -> Self {
        Self {
            bounds,
            rebuilt: false,
            seeded: None,
            refused: false,
            surveyed: false,
            wave: None,
            decided: None,
            spent_s: 0,
            actions: Vec::new(),
            halt: None,
            held_us: None,
            still_us: None,
            ticked_us: 0,
            owners: BTreeMap::new(),
            kept: BTreeMap::new(),
            debts: BTreeMap::new(),
            began: Began::default(),
            dispatched: BTreeSet::new(),
            presumed: BTreeSet::new(),
            moves: BTreeMap::new(),
            ended: BTreeMap::new(),
            named: BTreeSet::new(),
            superseded: BTreeSet::new(),
            spells: Spells::default(),
            unkept: false,
            unsupplied: false,
            omitted: BTreeSet::new(),
            ended_taken: false,
            outran: BTreeSet::new(),
            toward: BTreeMap::new(),
            thinned: BTreeSet::new(),
            restored: BTreeSet::new(),
            last_read: BTreeMap::new(),
            rolls: BTreeMap::new(),
            changed: false,
        }
    }

    /// The gate of a reopened deploy phase. Over a gate with no halt it is a new gate. Over a latched halt it is
    /// `earlier` under `bounds` in its rebuild wait (WAIT): it keeps the halt, the wave, every row, the recorded
    /// owners, the members, the names and each move with lapsed evidence, and it takes no record of owners or
    /// members from a rebuild. Its next successful rebuild abandons each unverified row that the log leaves out,
    /// as an `Abandon` of that row does (POSITIVE-RELEASE): the row stays, with its identity, its admission time
    /// and, for a handoff, its receipt. The caller reopens under bounds that `earlier` fits ([`Gate::fits`]).
    /// When `earlier` is unseeded, `succeeding` creates a new gate and preserves `earlier.halt`.
    /// `succeeding` preserves `earlier.decided` and `earlier.spent_s` across reopening.
    pub fn succeeding(bounds: Bounds, earlier: &Gate) -> Self {
        if earlier.halt.is_none() || earlier.seeded.is_none() {
            let mut gate = Self::new(bounds);
            gate.halt = earlier.halt;
            gate.decided.clone_from(&earlier.decided);
            gate.spent_s = earlier.spent_s;
            return gate;
        }
        let mut gate = earlier.clone();
        gate.bounds = bounds;
        gate.rebuilt = false;
        gate.unsupplied = true;
        gate.held_us = None;
        gate.still_us = None;
        gate.began = Began::default();
        gate.moves.values_mut().for_each(Move::lapse);
        gate
    }

    /// `Command::Resume` clears the halt, and so does a `Command::Rollback` that installs.
    pub fn presume(&mut self, floor: Order) {
        self.halt.get_or_insert(Reason::Halted);
        self.floor(floor);
    }

    /// `Gate::floor` installs `floor` when `decided` is `None` or the held order is at or below `floor`.
    /// When `Gate::floor` installs `floor`, `Gate::ordered` refuses commands at or below `floor` with `Reason::Overtaken`.
    /// `Gate::floor` also raises `spent_s` to the start time of `floor`.
    pub fn floor(&mut self, floor: Order) {
        self.spent_s = self.spent_s.max(u64::from(floor.started_s()));
        let floor = Decided {
            order: floor,
            answered: None,
        };
        if (self.decided.as_ref()).is_none_or(|held| floor.over(held)) {
            self.decided = Some(floor);
        }
    }

    /// Whether the state that a reopen over this gate's latched halt keeps fits `bounds`. A gate with no halt
    /// fits any bounds, since a reopen over it gives a new gate.
    /// An unseeded gate fits any bounds: `succeeding` creates a new gate over it.
    pub fn fits(&self, bounds: &Bounds) -> Result<(), Reason> {
        if self.halt.is_none() || self.seeded.is_none() {
            return Ok(());
        }
        self.within(bounds)
    }

    fn within(&self, bounds: &Bounds) -> Result<(), Reason> {
        if bounds.hosts < self.bounds.hosts {
            return Err(Reason::HostCap);
        }
        if bounds.handoffs < self.bounds.handoffs {
            return Err(Reason::HandoffCap);
        }
        match bounds.spacing_us > self.bounds.spacing_us {
            true => Err(Reason::Spacing),
            false => Ok(()),
        }
    }

    pub fn rebuild(
        &mut self,
        log: impl IntoIterator<Item = Action>,
        moves: impl IntoIterator<Item = (Host, MoveId)>,
        handed: impl Into<Handover>,
        now_us: u64,
    ) -> Result<(), RebuildError> {
        let Handover(earlier) = handed.into();
        let earlier = earlier.filter(|_| self.seeded.is_none());
        let unfit = (earlier.as_deref().filter(|gate| !gate.settled()))
            .and_then(|gate| gate.within(&self.bounds).err());
        if let Some(reason) = unfit {
            self.rebuilt = false;
            return Err(RebuildError::Unfit(reason));
        }
        let unreported = (earlier.as_deref())
            .and_then(|gate| gate.actions.iter().find(|row| !row.action.reported()))
            .map(|row| row.action.id);
        if let Some(id) = unreported {
            self.rebuilt = false;
            return Err(RebuildError::Malformed(id));
        }
        let taken = earlier.map(|earlier| self.succeed(*earlier, now_us));
        let handed = taken.is_some();
        let staged = (taken.as_ref().unwrap_or(&*self)).stage(log, moves, now_us, handed);
        let staged = staged.and_then(|staged| match &taken {
            Some(next) if self.outgrows(next) => Err(RebuildError::Length),
            _ => Ok(staged),
        });
        match staged {
            Ok(((actions, restored), moves, kept)) => {
                let presumes = self.seeded.is_none() && self.halt == Some(Reason::Halted);
                let own = taken.map(|taken| std::mem::replace(self, taken));
                if !restored.is_empty() || !moves.is_empty() {
                    self.moves.values_mut().for_each(Move::lapse);
                }
                for (shard, before) in kept {
                    self.owners.insert(shard, before);
                    let read = self.kept.entry(shard).or_insert(None);
                    if self.seeded.is_none() {
                        *read = None;
                    }
                }
                for (host, id) in moves {
                    self.moves.insert(host, Move::lapsed(id));
                }
                for admitted in &actions[self.actions.len()..] {
                    if let ActionKind::Restart { digest, .. } = admitted.action.kind {
                        self.restored.insert(digest);
                    }
                    if target(&admitted.action).is_some() {
                        let id = admitted.action.id.bytes();
                        match presumes {
                            true => self.presumed.insert(id),
                            false => self.dispatched.insert(id),
                        };
                    }
                }
                let abandoned = |(held, staged): (&Admitted, &Admitted)| {
                    held.progress == Progress::Unverified
                        && matches!(staged.progress, Progress::Abandoned { .. })
                };
                let ended = (self.actions.iter().zip(&actions))
                    .filter(|&rows| abandoned(rows))
                    .map(|(held, _)| held.action.id.bytes());
                self.omitted.extend(ended);
                self.actions = actions;
                if own
                    .as_ref()
                    .is_some_and(|own| own.halt == Some(Reason::Halted))
                {
                    self.presume_sent();
                }
                self.unsupplied = false;
                self.rebuilt = true;
                self.seeded.get_or_insert(now_us);
                if let Some(own) = own {
                    self.keep(own);
                }
                Ok(())
            }
            Err(error) => {
                self.rebuilt = false;
                Err(error)
            }
        }
    }

    /// The successor takes its predecessor's record at the first successful rebuild, using
    /// `earlier.parted(now_us)` as the base gate.
    fn succeed(&self, earlier: Gate, now_us: u64) -> Gate {
        let mut earlier = earlier;
        let handed = earlier.decided.take();
        let own = (self.decided.as_ref())
            .filter(|own| handed.as_ref().is_none_or(|handed| own.over(handed)));
        let decided = own.cloned().or(handed);
        Gate {
            bounds: self.bounds,
            refused: self.refused,
            surveyed: self.surveyed,
            held_us: self.held_us,
            still_us: self.still_us,
            began: self.began.clone(),
            named: self.named.clone(),
            superseded: self.superseded.clone(),
            unkept: self.unkept,
            moves: self.moves.clone(),
            ended: self.ended.clone(),
            halt: earlier.halt.or(self.halt),
            decided,
            spent_s: self.spent_s.max(earlier.spent_s),
            ..earlier.parted(now_us)
        }
    }

    /// [`Gate::succeed`] uses `earlier.parted(now_us)` as the base for the successor gate.
    pub(super) fn parted(mut self, now_us: u64) -> Self {
        let left: BTreeMap<[u8; 16], Action> = (self.actions.iter())
            .filter(|row| matches!(row.progress, Progress::Verified { .. }))
            .filter(|row| target(&row.action).is_some())
            .map(|row| (row.action.id.bytes(), row.action))
            .collect();
        self.leave(&left);
        let ticked_us = self.ticked_us;
        let moved = |at_us: u64| match ticked_us.checked_sub(at_us) {
            Some(ago_us) => now_us.checked_sub(ago_us),
            None => now_us.checked_add(at_us.saturating_sub(ticked_us)),
        };
        self.spells.carry(&moved);
        for roll in self.rolls.values_mut() {
            for at_us in [&mut roll.until_us, &mut roll.shown_us, &mut roll.read_us] {
                *at_us = moved(*at_us).unwrap_or_default();
            }
        }
        for admitted in &mut self.actions {
            if admitted.progress == Progress::Unverified {
                admitted.stood_us = admitted.stood(self.ticked_us);
            }
            admitted.begun_us = admitted.begun_us.map(|_| now_us);
            admitted.action.admitted_us = now_us;
            admitted.resumed_us = admitted.resumed_us.map(|_| now_us);
            admitted.unsent = false;
            admitted.own_us = admitted.own_us.and_then(moved);
        }
        if let Some(started) = self.wave.as_mut() {
            started.lapsed = true;
        }
        Self {
            rebuilt: false,
            seeded: Some(now_us),
            refused: false,
            surveyed: false,
            held_us: None,
            still_us: None,
            ticked_us: now_us,
            began: Began::default(),
            named: BTreeSet::new(),
            superseded: BTreeSet::new(),
            unkept: false,
            moves: BTreeMap::new(),
            ended: BTreeMap::new(),
            ..self
        }
    }

    fn leave(&mut self, left: &BTreeMap<[u8; 16], Action>) {
        let (dispatched, presumed) = (&mut self.dispatched, &mut self.presumed);
        self.actions.retain(|row| {
            let id = row.action.id;
            let replaced = || {
                let retry = left.get(&retry_identity(id, 1).bytes());
                retry.is_some_and(|retry| replaces(&row.action, retry))
            };
            let gone = left.contains_key(&id.bytes())
                || (row.progress == Progress::Replaced && replaced());
            if gone {
                dispatched.remove(&id.bytes());
                presumed.remove(&id.bytes());
            }
            !gone
        });
    }

    fn slot(&self, row: &Admitted, record: &ShardRecord) -> bool {
        let installed = self.wave.as_ref().map(|started| started.release.id);
        let (_, generation, _) = row.action.shard;
        let read = |release: u64| row.of(release) && installed.is_none_or(|id| id == release);
        row.action.release().is_some_and(read)
            && record.owner == row.action.host
            && record.generation == generation
    }

    fn shown(&self, row: &Admitted, observation: &Observation<'_>) -> bool {
        let (host, id) = (row.action.host, row.action.id);
        let (shard, generation, attempts) = row.action.shard;
        let report = observation.host(host).and_then(|fact| fact.report);
        let own = |exit: Exit| exit.operation == id || exit.operation == cancel_identity(id);
        report.is_some_and(|report| {
            (report.entries.iter())
                .filter(|entry| entry.shard == shard && at_tenure(entry, generation, attempts))
                .filter_map(|entry| in_progress(entry, host, records(observation)))
                .any(own)
        })
    }

    fn parent_of(&self, retry: &Action) -> Option<&Admitted> {
        (self.actions.iter()).find(|row| {
            row.progress == Progress::Replaced
                && replaces(&row.action, retry)
                && retry_identity(row.action.id, 1) == retry.id
        })
    }

    fn shed(&mut self, observation: &Observation<'_>) {
        let spacing_us = self.bounds.spacing_us;
        let spaced = |row: &Admitted| {
            row.action.admitted_us.saturating_add(spacing_us) <= observation.now_us
        };
        let over = |row: &Admitted| {
            let (shard, generation, attempts) = row.action.shard;
            let past = |record: &ShardRecord| {
                (record.generation, record.attempts) > (generation, attempts)
                    && !self.slot(row, record)
            };
            match observation.shard(shard) {
                Some(fact) => fact.record.is_some_and(past),
                None => !self.owners.contains_key(&shard),
            }
        };
        let pending = |row: &Admitted| {
            let id = row.action.id.bytes();
            self.omitted.contains(&id) || self.began.ended.contains(&id)
        };
        let canary = |row: &Admitted| {
            let release = row.action.release().filter(|&release| row.of(release));
            let held = release.and_then(|release| self.canary(release, None));
            held.is_some_and(|held| held.action.id == row.action.id)
        };
        let left: BTreeMap<[u8; 16], Action> = (self.actions.iter())
            .filter(|row| matches!(row.progress, Progress::Abandoned { spent: true, .. }))
            .filter(|row| !pending(row) && spaced(row) && over(row))
            .filter(|row| self.parent_of(&row.action).is_none_or(spaced))
            .filter(|row| !self.shown(row, observation) && !canary(row))
            .map(|row| (row.action.id.bytes(), row.action))
            .collect();
        if !left.is_empty() {
            self.leave(&left);
        }
    }

    fn settled(&self) -> bool {
        let done = |started: &Started| started.done.contains(&started.authorization.wave().color);
        self.halt.is_none()
            && self.unreleased().next().is_none()
            && self.wave.as_ref().is_none_or(done)
    }

    fn outgrows(&self, next: &Gate) -> bool {
        let own = (self.owners.keys()).filter(|shard| !next.owners.contains_key(shard));
        next.owners.len().saturating_add(own.count()) > MAX_KEPT
    }

    fn keep(&mut self, own: Gate) {
        for (shard, taken) in own.kept {
            let handed = self.owners.contains_key(&shard);
            (self.kept.entry(shard)).or_insert(taken.filter(|_| !handed));
        }
        for (shard, tenure) in own.owners {
            self.owners.entry(shard).or_insert(tenure);
        }
    }

    fn stage(
        &self,
        log: impl IntoIterator<Item = Action>,
        moves: impl IntoIterator<Item = (Host, MoveId)>,
        now_us: u64,
        handed: bool,
    ) -> Result<Staged, RebuildError> {
        let rows = self.staged(log, now_us, handed)?;
        let moves = self.staged_moves(moves)?;
        let kept = self.staged_kept(&rows.1)?;
        Ok((rows, moves, kept))
    }

    /// The gate records new listed moves as lapsed. The gate skips a listed move that repeats the standing move of
    /// its host or an earlier listed one, and one at or below the host's last ended identity.
    fn staged_moves(
        &self,
        moves: impl IntoIterator<Item = (Host, MoveId)>,
    ) -> Result<BTreeMap<Host, MoveId>, RebuildError> {
        let mut listed = BTreeMap::new();
        for (row, (host, id)) in moves.into_iter().enumerate() {
            if row >= MAX_HOSTS {
                return Err(RebuildError::Length);
            }
            let named = (self.moves.get(&host).map(|held| held.id)).or(listed.get(&host).copied());
            if named.is_some_and(|held| held != id) {
                return Err(RebuildError::Move(host));
            }
            listed.insert(host, id);
        }
        listed.retain(|host, id| {
            !self.moves.contains_key(host) && self.ended.get(host).is_none_or(|last| *id > *last)
        });
        let added = (listed.keys())
            .filter(|host| !self.ended.contains_key(host))
            .count();
        if added > MAX_HOSTS.saturating_sub(self.moved()) {
            return Err(RebuildError::Length);
        }
        Ok(listed)
    }

    fn staged_kept(
        &self,
        restored: &[(Shard, (Host, ShardGeneration, u32))],
    ) -> Result<BTreeMap<Shard, (Host, ShardGeneration, u32)>, RebuildError> {
        let mut listed = BTreeMap::new();
        for &(shard, before) in restored {
            let held = (self.owners.get(&shard).copied()).filter(|_| self.seeded.is_some());
            listed.entry(shard).or_insert(held.unwrap_or(before));
        }
        let added = (listed.keys())
            .filter(|shard| !self.owners.contains_key(shard))
            .count();
        if self.owners.len().saturating_add(added) > MAX_KEPT {
            return Err(RebuildError::Length);
        }
        Ok(listed)
    }

    fn staged(
        &self,
        log: impl IntoIterator<Item = Action>,
        now_us: u64,
        handed: bool,
    ) -> Result<Restored, RebuildError> {
        let mut actions = self.actions.clone();
        // The first rebuild behind a reopen reads its log ahead of the checks below, up to one row past four times
        // `MAX_HOSTS`, the row at which the loop returns `Length`. Every other rebuild reads its log row by row.
        let mut log = log.into_iter().fuse();
        let mut ahead = Vec::new();
        if self.unsupplied {
            ahead.extend(log.by_ref().take(4 * MAX_HOSTS + 1));
            // The log supplies a row by that row's identity, a retry also by the identity of the row it replaced,
            // and a row also by the identity of its retry, which the loop below then stands in its place. A row it
            // leaves out ends ahead of the checks below, which read the rows that stay in flight.
            let by_id: BTreeMap<[u8; 16], &Action> = (ahead.iter())
                .map(|action| (action.id.bytes(), action))
                .collect();
            let by_retry: BTreeMap<[u8; 16], &Action> = (ahead.iter())
                .filter(|action| action.retry == 0)
                .map(|action| (retry_identity(action.id, 1).bytes(), action))
                .collect();
            let supplied: BTreeSet<[u8; 16]> = (actions.iter())
                .map(|admitted| &admitted.action)
                .filter(|held| {
                    (by_retry.get(&held.id.bytes())).is_some_and(|parent| replaces(parent, held))
                })
                .map(|held| held.id.bytes())
                .chain(by_id.keys().copied())
                .collect();
            for admitted in &mut actions {
                if admitted.progress != Progress::Unverified {
                    continue;
                }
                let retry = by_id.get(&retry_identity(admitted.action.id, 1).bytes());
                let retried = retry.is_some_and(|row| replaces(&admitted.action, row));
                let omitted = !supplied.contains(&admitted.action.id.bytes()) && !retried;
                if omitted {
                    admitted.progress = Progress::Abandoned {
                        past: false,
                        spent: false,
                    };
                }
            }
        }
        let mut index: BTreeMap<[u8; 16], usize> = (actions.iter().enumerate())
            .map(|(at, admitted)| (admitted.action.id.bytes(), at))
            .collect();
        let mut added = Vec::new();
        for (row, mut action) in ahead.into_iter().chain(log).enumerate() {
            if row >= 4 * MAX_HOSTS {
                return Err(RebuildError::Length);
            }
            let (_, _, attempts) = action.shard;
            if !action.well_formed() || action.seen.is_none() || attempts > ATTEMPTS_MAX {
                return Err(RebuildError::Malformed(action.id));
            }
            if !action.reported() {
                return Err(RebuildError::Malformed(action.id));
            }
            let logged_us = action.admitted_us;
            action.admitted_us = now_us;
            let held = index.get(&action.id.bytes());
            if held.is_some_and(|&at| repeats(&actions[at], &action, logged_us)) {
                continue;
            }
            if held.is_some() || handed {
                return Err(RebuildError::Conflict(action.id));
            }
            self.one_digest(&actions, &action)?;
            index.insert(action.id.bytes(), actions.len());
            added.push(actions.len());
            actions.push(Admitted {
                action,
                logged_us,
                progress: Progress::Unverified,
                resumed_us: None,
                begun_us: Some(now_us),
                stood_us: 0,
                latched: Latched::default(),
                rebooted: false,
                owes: self.seeded.is_some(),
                own_us: None,
                unsent: false,
                ended: None,
                tenure_read: None,
                fell: false,
                ahead: None,
            });
        }
        if actions.iter().any(|admitted| admitted.action.retry > 0) {
            for at in 0..actions.len() {
                let parent = &actions[at];
                if parent.action.retry > 0 {
                    continue;
                }
                let retry = retry_identity(parent.action.id, 1);
                let Some(&by) = index.get(&retry.bytes()) else {
                    continue;
                };
                let row = &actions[by].action;
                if row.retry > 0 && row.volume != parent.action.volume {
                    return Err(RebuildError::Volume(row.id));
                }
                if !replaces(&parent.action, row) {
                    continue;
                }
                if parent.action.saved && !row.saved {
                    return Err(RebuildError::Conflict(row.id));
                }
                // A newly added first retry conflicts with a verified or abandoned parent.
                let settled = matches!(
                    parent.progress,
                    Progress::Verified { .. } | Progress::Abandoned { .. }
                );
                if settled && by >= self.actions.len() {
                    return Err(RebuildError::Conflict(row.id));
                }
                if parent.progress == Progress::Unverified {
                    actions[at].progress = Progress::Replaced;
                }
            }
        }
        let held = self.actions.len();
        if actions[held..]
            .iter()
            .any(|row| target(&row.action).is_none())
        {
            let marked = |rows: &[Admitted]| -> Vec<Action> {
                let marked = (rows.iter())
                    .filter(|row| row.progress == Progress::Unverified && row.rebooted);
                marked.map(|row| row.action).collect()
            };
            let returned: BTreeSet<Host> =
                (marked(&actions[..held]).iter().map(|action| action.host)).collect();
            let booted: BTreeSet<(Host, [u8; 16])> = (marked(&self.actions).iter())
                .filter_map(|action| Some((action.host, action.seen?.0)))
                .collect();
            for row in &mut actions[held..] {
                let host = row.action.host;
                let boot = row
                    .action
                    .seen
                    .is_some_and(|(boot, _)| booted.contains(&(host, boot)));
                row.rebooted |= target(&row.action).is_none() && (returned.contains(&host) || boot);
            }
        }
        if receipts_of(&actions) > MAX_HOSTS {
            return Err(RebuildError::Length);
        }
        let (live, ended) = load(&actions);
        if live.saturating_add(ended) > MAX_HOSTS || releases_of(&actions) > MAX_HOSTS {
            return Err(RebuildError::Length);
        }
        let flying = |admitted: &&Admitted| admitted.progress == Progress::Unverified;
        if added.iter().any(|&at| flying(&&actions[at])) {
            let mut before = BTreeMap::new();
            for admitted in actions.iter().filter(flying) {
                let (shard, generation, attempts) = admitted.action.shard;
                let tenure = (admitted.action.host, generation, attempts);
                if before
                    .insert(shard, tenure)
                    .is_some_and(|held| held != tenure)
                {
                    return Err(RebuildError::Predecessor(shard));
                }
            }
        }
        // A row that its retry replaced is released and sets no baseline: its shard keeps the baseline the retry's
        // restore or the gate's last tick gave it.
        let restored = (actions[self.actions.len()..].iter())
            .filter(|admitted| admitted.progress == Progress::Unverified)
            .map(|admitted| {
                let (shard, generation, attempts) = admitted.action.shard;
                (shard, (admitted.action.host, generation, attempts))
            })
            .collect();
        Ok((actions, restored))
    }

    fn one_digest(&self, actions: &[Admitted], action: &Action) -> Result<(), RebuildError> {
        let ActionKind::Restart { release, digest } = action.kind else {
            return Ok(());
        };
        let refused = retargeted(actions, release, digest) || self.rebinds(release, digest);
        match refused {
            true => Err(RebuildError::Release(release)),
            false => Ok(()),
        }
    }

    /// The installed release, whose id this gate holds to one descriptor.
    fn bound(&self) -> Option<&Release> {
        self.wave.as_ref().map(|started| &started.release)
    }

    fn commanded(&self) -> Option<(&Release, bool)> {
        (self.wave.as_ref()).map(|started| (&started.release, started.rollback))
    }

    fn rebinds(&self, release: u64, digest: [u8; 32]) -> bool {
        (self.bound()).is_some_and(|held| held.id == release && held.target != digest)
    }

    pub fn unwritten(&self, action: &Action, observation: &Observation<'_>) -> Option<Shard> {
        let observation = &*observation.keyed();
        let ActionKind::Restart { release, digest } = action.kind else {
            return None;
        };
        let held = self.bound().filter(|held| held.id == release);
        let host = action.host;
        let running = (observation.report(host)).and_then(|report| report.host.build.digest);
        let parked = |record: &&ShardRecord| match record.owner == host {
            true => !writes(held, Some(digest), record),
            false => {
                record.standby == Some(host)
                    && takes(held, running, record, observation)
                    && !takes(held, Some(digest), record, observation)
            }
        };
        let parked = observation.records().find(parked)?;
        Some(parked.shard)
    }

    /// The unreleased actions, oldest first.
    pub fn unreleased(&self) -> impl Iterator<Item = &Action> {
        (self.actions.iter())
            .filter(|admitted| admitted.progress == Progress::Unverified)
            .map(|admitted| &admitted.action)
    }

    pub fn abandoned(&self) -> impl Iterator<Item = &Action> {
        (self.actions.iter())
            .filter(|admitted| {
                matches!(admitted.progress, Progress::Abandoned { spent: false, .. })
            })
            .map(|admitted| &admitted.action)
    }

    fn in_flight(&self) -> impl Iterator<Item = &Action> {
        self.unreleased().chain(self.abandoned())
    }

    /// The hosts with a restart in the flight, whose build the gate has not verified on them.
    pub fn unproven(&self) -> impl Iterator<Item = Host> + '_ {
        let restarts = |action: &&Action| action.release().is_some();
        self.in_flight().filter(restarts).map(|action| action.host)
    }

    fn cancels(&self, operation: ExitOperation, host: Host, entry: &VolumeEntry) -> bool {
        (self.actions.iter()).any(|admitted| {
            let (shard, generation, attempts) = admitted.action.shard;
            matches!(admitted.progress, Progress::Abandoned { .. })
                && (admitted.action.host, shard) == (host, entry.shard)
                && at_tenure(entry, generation, attempts)
                && cancel_identity(admitted.action.id) == operation
        })
    }

    /// The shard of each action a tick of this gate can read as watched: an unreleased action, and a restart that
    /// holds basic evidence without full evidence. [`Gate::watched`] narrows the restarts by the installed release
    /// and the shard's record. Before a tick's last [`Gate::latch`], the set gains rows only through the transfer of
    /// a `Handoff` the tick admits: grading and the commands only take rows out of it, a `Start` installs a
    /// release, and [`Gate::advance`] admits after that latch. The iterator's upper size bound is the
    /// number of rows the gate holds, which the deploy phase reads as the most shards the set can hold (PASS-SHARE
    /// in `zone_loop::deploy`).
    pub fn watchable(&self) -> impl Iterator<Item = Shard> + '_ {
        (self.actions.iter())
            .filter(|admitted| match admitted.progress {
                Progress::Unverified => true,
                Progress::Verified { full: false } => admitted.action.release().is_some(),
                _ => false,
            })
            .map(|admitted| admitted.action.shard.0)
    }

    /// The latched halt reason.
    pub fn halt(&self) -> Option<Reason> {
        self.halt
    }

    pub fn rebuilt(&self) -> bool {
        self.rebuilt
    }

    pub fn seeded(&self) -> bool {
        self.seeded.is_some()
    }

    /// The standing moves outside the gate, ascending by host.
    pub fn host_moves(&self) -> impl Iterator<Item = Moving> + '_ {
        (self.moves.iter()).map(|(&host, held)| {
            let (read_us, current, refusal) = match held.evidence {
                Evidence::Current { us, refusal } if self.rebuilt => (Some(us), true, refusal),
                Evidence::Earlier(us) if self.rebuilt => (Some(us), false, None),
                _ => (None, false, None),
            };
            Moving {
                host,
                id: held.id,
                read_us,
                current,
                refusal,
            }
        })
    }

    /// Grades the actions, latches a halt input, takes `commands` in order, latches again when it took any (a halt
    /// input that a `Resume` left standing, or one a `Start` made active), then admits at most one wave action or
    /// retry.
    pub fn tick(&mut self, observation: &Observation<'_>, commands: Vec<Command>) -> TickOutcome {
        let observation = &*observation.keyed();
        self.ticked_us = observation.now_us;
        self.refused = self.overfull(observation);
        self.name(observation);
        self.time_rolls(observation);
        self.read_moves(observation);
        self.spells.hear(observation);
        self.begin(observation);
        if self.refused {
            let outcome = self.refuse(observation, commands);
            self.surveyed |= self.rebuilt;
            return outcome;
        }
        let mut admitted = Vec::new();
        self.grade_all(observation);
        self.end_outrun(observation);
        self.read_ends(observation);
        self.read_hits(observation);
        self.shed(observation);
        let taken = self.changes(observation);
        let mut raised = self.latch(observation, &taken, self.rebuilt);
        self.note(observation, &taken);
        self.began.taken = Some(taken);
        let commanded = !commands.is_empty();
        let halted = self.halt.is_some();
        let (decisions, details) = (commands.into_iter())
            .map(|command| self.decide(command, observation, &mut admitted))
            .unzip();
        if commanded && self.halt.is_none() {
            let taken = self.began.taken.take().unwrap_or_default();
            raised = self.latch(observation, &taken, self.rebuilt || halted);
            self.note(observation, &taken);
            self.began.taken = Some(taken);
        }
        self.follow(observation);
        let (state, reason) = self.advance(observation, &mut admitted);
        self.await_ends(observation);
        for action in admitted.iter().filter(|action| action.release().is_some()) {
            self.began.stepped |= !self.outran.remove(&action.shard.0);
        }
        if self.rebuilt && self.halt.is_none() && self.hold(observation).is_none() {
            let earlier = |row: &&mut Admitted| {
                row.progress == Progress::Unverified
                    && row.begun_us.is_none()
                    && admitted.iter().all(|action| action.id != row.action.id)
            };
            for row in self.actions.iter_mut().filter(earlier) {
                row.begun_us.get_or_insert(observation.now_us);
            }
        }
        self.read_starts(observation);
        if let Some(shard) = raised {
            self.consume(shard);
        }
        self.settle(observation);
        self.remember(observation);
        self.surveyed |= self.rebuilt;
        self.began.taken = None;
        self.began.ended.clear();
        self.began.listed.take();
        let hold_alarm = self.alarm(state, observation.now_us);
        TickOutcome {
            decisions,
            details,
            admitted,
            state,
            reason,
            hold_alarm,
            abandoned: self.abandoned().copied().collect(),
            now_us: observation.now_us,
        }
    }

    /// The outcome of a tick that formed no observation (the zone view or a store read it needs failed): no decision,
    /// so no detail, and no admission, the latched halt, else the rebuild wait, else a hold on the store input. A
    /// hold runs the hold-alarm timer as a tick's hold does, so an outage longer than the hold-alarm bound raises
    /// the alarm.
    /// The tick read no ownership, so it clears `current` on each standing move and keeps each `read_us`.
    pub fn unobserved(&mut self, now_us: u64) -> TickOutcome {
        self.ticked_us = now_us;
        self.spells.unheard();
        let (state, reason) = match (self.halt, self.rebuilt) {
            (Some(reason), _) => (State::Halted, Some(reason)),
            (None, false) => (State::Held, Some(Reason::Rebuilding)),
            (None, true) => (State::Held, Some(Reason::Store)),
        };
        for held in self.moves.values_mut() {
            if let Evidence::Current { us, .. } = held.evidence {
                held.evidence = Evidence::Earlier(us);
            }
        }
        let hold_alarm = self.alarm(state, now_us);
        TickOutcome {
            decisions: Vec::new(),
            details: Vec::new(),
            admitted: Vec::new(),
            state,
            reason,
            hold_alarm,
            abandoned: self.abandoned().copied().collect(),
            now_us,
        }
    }

    fn alarm(&mut self, state: State, now_us: u64) -> bool {
        let unfinished = (self.wave.as_ref()).is_some_and(|started| !started.settled());
        let waits = matches!(state, State::Held | State::Verifying | State::Admitting);
        let stepped = std::mem::take(&mut self.began.stepped);
        self.held_us = (state == State::Held).then(|| self.held_us.unwrap_or(now_us));
        self.still_us =
            (waits && unfinished).then(|| self.still_us.filter(|_| !stepped).unwrap_or(now_us));
        let due = |since: u64| now_us.saturating_sub(since) >= self.bounds.hold_alarm_us;
        self.held_us.is_some_and(due) || self.still_us.is_some_and(due)
    }

    /// Lapses the move of each host that the view reads as a shard's owner or does not list, and leaves the move
    /// standing. `read_moves` marks a surviving move `current` and refreshes `read_us` only when the gate is
    /// rebuilt, the tick fits the bound of the kept baselines (KEPT), `store` and `inventory` are set, and
    /// `store_alarm` is clear. Every other tick clears `current` and keeps the surviving move's earlier `read_us`:
    /// `store_alarm` disqualifies the tick's store reads as fresh evidence, and a tick the gate refuses at the
    /// bound stamps no move.
    fn read_moves(&mut self, observation: &Observation<'_>) {
        if self.moves.is_empty() {
            return;
        }
        for record in observation.records() {
            if let Some(held) = self.moves.get_mut(&record.owner) {
                held.lapse();
            }
        }
        let inputs = observation.inputs;
        let whole = !self.refused
            && self.rebuilt
            && inputs.store
            && inputs.inventory
            && !inputs.store_alarm;
        for (&host, held) in &mut self.moves {
            if observation.host(host).is_none() {
                held.lapse();
            }
            held.evidence = match held.evidence {
                Evidence::Lapsed => Evidence::Lapsed,
                Evidence::Earlier(_) | Evidence::Current { .. } if whole => Evidence::Current {
                    us: observation.now_us,
                    refusal: None,
                },
                Evidence::Earlier(us) | Evidence::Current { us, .. } => Evidence::Earlier(us),
            };
        }
    }

    /// Whether `entry` shows an owner's roll that has outlasted its bound.
    fn outlasted(&self, entry: &VolumeEntry, now_us: u64) -> bool {
        let roll = self.rolls.get(&(entry.shard, entry.tenure));
        owner_rolls(entry) && roll.is_some_and(|roll| now_us > roll.until_us)
    }

    /// Whether the reports show `entry`'s roll without a gap for longer than its bound, the last of them first read
    /// past that bound.
    fn overran(&self, entry: &VolumeEntry) -> bool {
        let roll = self.rolls.get(&(entry.shard, entry.tenure));
        owner_rolls(entry) && roll.is_some_and(|roll| roll.read_us > roll.shown_us)
    }

    /// Whether `action` is a restart of the release that a `Rollback` installed.
    fn returns(&self, action: &Action) -> bool {
        (self.way_back()).is_some_and(|back| action.release() == Some(back.release))
    }

    fn time_rolls(&mut self, observation: &Observation<'_>) {
        let now_us = observation.now_us;
        let until_us = now_us.saturating_add(observation.roll_us);
        let mut earlier = std::mem::take(&mut self.rolls);
        for report in observation.hosts.iter().filter_map(|fact| fact.report) {
            let read = (report.writer, report.sequence);
            for entry in report.entries.iter().filter(|entry| !waits_by_role(entry)) {
                let at = (entry.shard, entry.tenure);
                let known = (earlier.remove(&at)).or_else(|| self.rolls.get(&at).copied());
                if !rolling(entry) {
                    continue;
                }
                let mut roll = known.unwrap_or(Roll {
                    until_us,
                    shown_us: until_us,
                    hidden: false,
                    read,
                    read_us: now_us,
                });
                if std::mem::take(&mut roll.hidden) {
                    roll.shown_us = until_us;
                }
                if roll.read != read {
                    (roll.read, roll.read_us) = (read, now_us);
                }
                self.rolls.insert(at, roll);
            }
        }
        for (at, mut roll) in earlier {
            let Some(fact) = observation.shard(at.0) else {
                continue;
            };
            let moved = |record: &ShardRecord| !tenure_at(at.1, record.generation, record.attempts);
            if fact.record.is_some_and(moved) {
                continue;
            }
            roll.hidden = true;
            self.rolls.insert(at, roll);
        }
    }

    fn read_starts(&mut self, observation: &Observation<'_>) {
        let current = |held: &Move| matches!(held.evidence, Evidence::Current { .. });
        if !self.moves.values().any(current) {
            return;
        }
        let zone = self.open(observation);
        let flight = self.flight(observation);
        let pairs = observation.pairs();
        let read: Vec<(Host, Option<Reason>)> = (self.moves.iter())
            .filter(|(_, held)| current(held))
            .map(|(&host, _)| {
                let answer = zone.and_then(|()| self.joins(host, observation, &flight, &pairs));
                (host, answer.err())
            })
            .collect();
        for (host, refusal) in read {
            if let Some(held) = self.moves.get_mut(&host)
                && let Evidence::Current { us, .. } = held.evidence
            {
                held.evidence = Evidence::Current { us, refusal };
            }
        }
    }

    /// Each tick updates [`Gate::superseded`] under the module's SUPERSEDED rule and [`Gate::named`] under its
    /// NAMED rule.
    fn name(&mut self, observation: &Observation<'_>) {
        let ended = ended(observation);
        (self.superseded).retain(|&(shard, _)| observation.shard(shard).is_none());
        for &pair in (ended.iter()).filter(|(shard, _)| observation.shard(*shard).is_none()) {
            if self.superseded.len() < MAX_HOSTS {
                self.superseded.insert(pair);
            }
        }
        let refused = self.refused;
        (self.named)
            .retain(|&name| !released(observation, &self.superseded, &ended, name, refused));
        for name in named(observation, &self.superseded, &ended) {
            if self.named.len() < MAX_HOSTS {
                self.named.insert(name);
            } else if !self.named.contains(&name) {
                self.unkept = true;
            }
        }
    }

    /// The names the admission checks read on `observation`, ascending and without repeats: each kept name that
    /// `observation` does not release, and each name its reports give, a superseded pair's old entries left out
    /// (SUPERSEDED). [`Gate::deliverable`] may read a view that no tick of the gate read, so the names of that
    /// view's reports count beside the kept ones.
    fn names(&self, observation: &Observation<'_>) -> BTreeSet<(Shard, VolumeId)> {
        let ended = ended(observation);
        let kept = (self.named.iter().copied())
            .filter(|&name| !released(observation, &self.superseded, &ended, name, self.refused));
        kept.chain(named(observation, &self.superseded, &ended))
            .collect()
    }

    /// Whether an unreleased action stands on a shard that the view omits while `names`, ascending, lacks the
    /// action's own `(shard, volume)` (BOUND). The listing is read for the named volumes alone, so until that pair
    /// is named it cannot show which hosts hold the action's volume.
    fn unnamed(&self, observation: &Observation<'_>, names: &BTreeSet<(Shard, VolumeId)>) -> bool {
        (self.unreleased()).any(|action| {
            let (shard, ..) = action.shard;
            let bound = names.contains(&(shard, action.volume));
            observation.shard(shard).is_none() && !bound
        })
    }

    /// Marks the recorded owner of each shard the view omits as a kept baseline.
    fn mark(&mut self, observation: &Observation<'_>) {
        for shard in self.owners.keys() {
            if observation.shard(*shard).is_none() {
                self.kept.entry(*shard).or_insert(None);
            }
        }
    }

    fn remember(&mut self, observation: &Observation<'_>) {
        self.mark(observation);
        let taken = self.began.taken.as_ref();
        for fact in &observation.shards {
            let Some(record) = fact.record else {
                continue;
            };
            let tenure = (record.owner, record.generation, record.attempts);
            let taken = taken.map(|taken| taken.contains(&fact.shard));
            match (self.kept.get_mut(&fact.shard), taken) {
                (Some(read), Some(true)) => *read = Some(record.owner),
                (Some(_), None) => {}
                (Some(read), Some(false)) => {
                    *read = None;
                    self.owners.insert(fact.shard, tenure);
                }
                (None, _) => {
                    self.owners.insert(fact.shard, tenure);
                }
            }
        }
    }

    fn overfull(&self, observation: &Observation<'_>) -> bool {
        if self.owners.len() <= MAX_SLOTS && observation.shards.len() <= MAX_SLOTS {
            return false;
        }
        let (mut listed, mut new) = (0_usize, 0_usize);
        for fact in &observation.shards {
            match self.owners.contains_key(&fact.shard) {
                true => listed += 1,
                false => new += usize::from(fact.record.is_some()),
            }
        }
        self.owners.len() - listed > MAX_SLOTS || self.owners.len().saturating_add(new) > MAX_KEPT
    }

    fn refuse(&mut self, observation: &Observation<'_>, commands: Vec<Command>) -> TickOutcome {
        let (decisions, details) = (commands.into_iter())
            .map(|command| match command {
                Command::Removed { shard, directory } => {
                    (self.removed(shard, directory, observation), None)
                }
                command => self.ordered(command, |gate, command| {
                    match gate.replayed(&command, observation) {
                        Some(decision) => (decision, receipt(&command, decision)),
                        _ => (Decision::Refused(Reason::Inventory), None),
                    }
                }),
            })
            .unzip();
        self.mark(observation);
        self.follow(observation);
        let owned: Vec<bool> = (self.actions.iter())
            .map(|admitted| self.sent_to_owner(&admitted.action))
            .collect();
        let mut against = false;
        for (admitted, owned) in self.actions.iter_mut().zip(owned) {
            if admitted.progress == Progress::Unverified {
                let before = admitted.clone();
                admitted.against(observation, &self.bounds);
                Debt::owe(&mut self.debts, before.latched, admitted);
                against |= owned && admitted.countered(&before);
            }
        }
        if against {
            self.refute();
        }
        let (bounds, omitted) = (&self.bounds, &self.omitted);
        for admitted in &mut self.actions {
            let pending = omitted.contains(&admitted.action.id.bytes());
            let taken = Grade::Unhealthy(Reason::Takeover);
            let open = match target(&admitted.action) {
                Some(_) => admitted.clean(),
                None => admitted.unlatched(),
            };
            if pending && open && grade(&admitted.action, observation, bounds) == taken {
                admitted.latched = Latched::Taken;
                self.ended_taken = true;
            }
        }
        let awaited: Vec<(Shard, Host, bool)> = (observation.shards.iter())
            .filter(|fact| self.awaited(fact.shard))
            .filter_map(|fact| {
                let (record, &before) = (fact.record).zip(self.owners.get(&fact.shard))?;
                let kept = match self.last_read.get(&fact.shard) {
                    Some(&last) => last == record.owner,
                    None if before.0 == record.owner => return None,
                    None => self.stepped(fact.shard, before, record),
                };
                Some((fact.shard, record.owner, kept))
            })
            .collect();
        for (shard, owner, kept) in awaited {
            self.ended_taken |= !kept;
            self.last_read.insert(shard, owner);
        }
        self.read_ends(observation);
        self.read_hits(observation);
        let taken = self.changes(observation);
        if self.seeded.is_some() && self.halt.is_none() {
            self.halt = self.passing(observation);
            let told = self.halt.is_none_or(|reason| reason == Reason::Takeover);
            if told && std::mem::take(&mut self.changed) {
                self.halt = Some(Reason::Takeover);
            }
        }
        // A refused tick records a watched row's reported takeover so resume can act on it.
        self.note(observation, &taken);
        for fact in &observation.shards {
            let Some(record) = fact.record else { continue };
            let read = (record.owner, record.generation, record.attempts);
            let later = |&(owner, generation, attempts): &(Host, ShardGeneration, u32)| {
                owner == read.0 && (generation, attempts) < (read.1, read.2)
            };
            if self.owners.get(&fact.shard).is_some_and(later) && !self.awaited(fact.shard) {
                self.owners.insert(fact.shard, read);
            }
        }
        self.settle(observation);
        let (state, reason) = match (self.halt, self.rebuilt) {
            (Some(reason), _) => (State::Halted, Some(reason)),
            (None, false) => (State::Held, Some(Reason::Rebuilding)),
            (None, true) => (State::Held, Some(Reason::Inventory)),
        };
        let hold_alarm = self.alarm(state, observation.now_us);
        TickOutcome {
            decisions,
            details,
            admitted: Vec::new(),
            state,
            reason,
            hold_alarm,
            abandoned: self.abandoned().copied().collect(),
            now_us: observation.now_us,
        }
    }

    /// The decision of a command that repeats one the gate holds, and changes no state: one rule for every tick,
    /// which [`Gate::command`] asks first and a refused tick asks alone (KEPT). `None` for a command that would
    /// change the gate. Each of the two marks a `Handoff` answered `Admitted` here a receipt ([`receipt`]).
    fn replayed(&self, command: &Command, observation: &Observation<'_>) -> Option<Decision> {
        match command {
            Command::Start { .. } | Command::Rollback { .. } => {
                let head = self.head_of(command, observation);
                matches!(head, Some(Head::Decided(Decision::Accepted)))
                    .then_some(Decision::Accepted)
            }
            Command::Handoff {
                id,
                shard,
                generation,
                attempts,
            } => {
                let named = self.find(*id);
                let retried = || {
                    let at = self.find(retry_identity(*id, 1))?;
                    (self.actions[at].action.retry > 0).then_some(at)
                };
                let held = self.actions[named.or_else(retried)?].action;
                let counted = named.is_some() || held.retry == 1;
                let same = counted
                    && target(&held).is_some()
                    && held.shard == (*shard, *generation, *attempts);
                Some(match same {
                    true => Decision::Admitted(held),
                    false => Decision::Refused(Reason::Unknown),
                })
            }
            Command::HostMove { host, id } => {
                let standing = self.moves.get(host).is_some_and(|held| held.id == *id);
                standing.then_some(Decision::Accepted)
            }
            Command::HostMoved { host, id } => {
                let ended = !self.moves.contains_key(host) && self.ended.get(host) == Some(id);
                ended.then_some(Decision::Accepted)
            }
            Command::Abandon { id } => {
                let settled = self.actions[self.abandon_target(*id)?].progress;
                (settled != Progress::Unverified).then_some(Decision::Accepted)
            }
            Command::Resume { .. } | Command::Removed { .. } => None,
        }
    }

    /// At the gate's highest decided order, `ordered` replays the recorded answer for a matching command.
    /// `ordered` returns `Overtaken` for every other command at or below the gate's highest decided order.
    fn ordered(
        &mut self,
        command: Command,
        decide: impl FnOnce(&mut Self, Command) -> (Decision, Option<Detail>),
    ) -> (Decision, Option<Detail>) {
        let Some(order) = command.order() else {
            return decide(self, command);
        };
        let overtaken = (Decision::Refused(Reason::Overtaken), None);
        match &self.decided {
            Some(held) if order < held.order => overtaken,
            Some(held) if order == held.order => match &held.answered {
                Some((first, answer)) if *first == command => *answer,
                _ => overtaken,
            },
            _ if self.seeded.is_none() => (Decision::Refused(Reason::Rebuilding), None),
            _ => {
                let answer = decide(self, command.clone());
                self.decided = Some(Decided {
                    order,
                    answered: Some((command, answer)),
                });
                answer
            }
        }
    }

    /// The row an `Abandon` of `id` acts on: the action's own, or its retry's where the retry replaced it.
    fn abandon_target(&self, id: ExitOperation) -> Option<usize> {
        let named = |row: &Action| match row.kind {
            ActionKind::Restart { release, .. } => identity(release, row.host, row.shard) == id,
            ActionKind::Transfer { .. } => true,
        };
        let at = self.row(id, named)?;
        let retry = (self.actions[at].progress == Progress::Replaced)
            .then(|| retry_of(&self.actions, &self.actions[at].action, |id| self.find(id)))
            .flatten();
        Some(retry.unwrap_or(at))
    }

    pub fn members(&self) -> Option<Members> {
        let unsettled = self.wave.as_ref().filter(|started| !started.settled());
        let (release, target) = (unsettled.map(|started| &started.release))
            .map(|release| (release.id, release.target))
            .or_else(|| self.standing())?;
        let restarted = self.restarted(release);
        let colors = (unsettled.into_iter())
            .map(|started| {
                let members = (started.members.iter())
                    .map(|(&shard, &owner)| Member {
                        shard,
                        owner,
                        complete: restarted.contains(&(owner, shard)),
                    })
                    .collect();
                (started.authorization.wave().color, members)
            })
            .collect();
        let canary = self.short(release);
        let owes = unsettled.is_some() || canary.is_some();
        owes.then_some(Members {
            release,
            target,
            colors,
            canary,
        })
    }

    /// `standing` selects the first release in action order whose canary has `Progress::Verified { full: false }`
    /// or `Progress::Abandoned { past: false }`, considering only rows for which `admitted.of(release)` holds,
    /// and returns it with the digest that canary restarts toward.
    fn standing(&self) -> Option<(u64, [u8; 32])> {
        let first = self.canaries().next()?;
        match first.action.kind {
            ActionKind::Restart { release, digest } => Some((release, digest)),
            ActionKind::Transfer { .. } => None,
        }
    }

    fn short(&self, release: u64) -> Option<Canary> {
        let row = self.canary(release, None)?;
        let abandoned = match row.progress {
            Progress::Verified { full: false } => false,
            Progress::Abandoned { past: false, .. } => true,
            _ => return None,
        };
        let action = Action {
            admitted_us: row.logged_us,
            ..row.action
        };
        Some(Canary { action, abandoned })
    }

    /// `releases` yields each release once, in the order of its first matching row ([`Admitted::of`]).
    fn releases(&self) -> impl Iterator<Item = u64> + '_ {
        let mut read = BTreeSet::new();
        (self.actions.iter())
            .filter_map(|admitted| admitted.action.release().filter(|id| admitted.of(*id)))
            .filter(move |release| read.insert(*release))
    }

    fn canaries(&self) -> impl Iterator<Item = Canary> + '_ {
        (self.releases()).filter_map(|release| self.short(release))
    }

    pub fn handover(&self) -> Handover {
        Handover(self.seeded.map(|_| Box::new(self.clone())))
    }

    pub fn logged(&self) -> Vec<Action> {
        (self.actions.iter())
            .filter(|admitted| admitted.progress == Progress::Unverified)
            .map(|admitted| Action {
                admitted_us: admitted.logged_us,
                ..admitted.action
            })
            .collect()
    }

    #[cfg(test)]
    fn ended(&self, of: impl Fn(Progress) -> bool) -> Vec<Action> {
        (self.actions.iter())
            .filter(|admitted| of(admitted.progress))
            .map(|admitted| Action {
                admitted_us: admitted.logged_us,
                ..admitted.action
            })
            .collect()
    }

    #[cfg(test)]
    pub(crate) fn installed(&self) -> Option<(&Release, &Authorization)> {
        let started = self.wave.as_ref()?;
        Some((&started.release, &started.authorization))
    }

    pub fn kept(&self) -> impl Iterator<Item = Kept> + '_ {
        (self.owners.iter()).map(|(&shard, &(owner, generation, attempts))| Kept {
            shard,
            owner,
            generation,
            attempts,
            marked: self.kept.contains_key(&shard),
            taken: self.kept.get(&shard).copied().flatten(),
        })
    }

    pub fn sent(&mut self, id: ExitOperation) {
        let transfer =
            (self.unreleased()).any(|action| action.id == id && target(action).is_some());
        if transfer {
            self.dispatched.insert(id.bytes());
            self.presumed.remove(&id.bytes());
        }
        if let Some(row) = self.actions.iter_mut().find(|row| row.action.id == id) {
            row.unsent = false;
            if let ActionKind::Restart { digest, .. } = row.action.kind {
                self.toward.insert(row.action.shard.0, digest);
                if self.wave.as_ref().is_some_and(|started| !started.rollback) {
                    self.thinned.remove(&row.action.shard.0);
                }
            }
        }
    }

    pub(super) fn presume_sent(&mut self) {
        let sent = (self.actions.iter())
            .filter(|row| row.progress == Progress::Unverified && target(&row.action).is_some())
            .map(|row| row.action.id.bytes())
            .filter(|id| !self.dispatched.contains(id));
        self.presumed.extend(sent);
    }

    fn counted_sent(&self, id: ExitOperation) -> bool {
        self.dispatched.contains(&id.bytes()) || self.presumed.contains(&id.bytes())
    }

    pub fn overdue_at(&self, id: ExitOperation, at_us: u64) -> bool {
        (self.actions.iter()).any(|admitted| {
            admitted.action.id == id
                && admitted.progress == Progress::Unverified
                && admitted.resumed_us.is_none()
                && admitted.begun_us.is_some()
                && admitted.overdue(at_us, &self.bounds)
        })
    }

    /// `resumed` reports whether an unverified row for `id` has a recorded resume ([`Reading::resumed`]).
    pub fn resumed(&self, id: ExitOperation) -> bool {
        (self.actions.iter()).any(|admitted| {
            admitted.action.id == id
                && admitted.progress == Progress::Unverified
                && admitted.resumed_us.is_some()
        })
    }

    fn find(&self, id: ExitOperation) -> Option<usize> {
        find(&self.actions, id)
    }

    fn row(&self, id: ExitOperation, follows: impl Fn(&Action) -> bool) -> Option<usize> {
        let retry = || {
            let at = self.find(retry_identity(id, 1))?;
            let row = &self.actions[at].action;
            (row.retry == 1 && follows(row)).then_some(at)
        };
        self.find(id).or_else(retry)
    }

    /// Marks each action that is not ended verified on a healthy grade, keeping full evidence once read, and notes
    /// the first tick an unverified action reads resumed in place. A verified restart is graded until it reads full
    /// evidence, which the canary and color rules wait for. For a watched restart, [`Gate::action_halt`] returns the
    /// reason from an unhealthy grade. A transfer's grading ends at basic evidence: those rules read the full
    /// evidence of restarts alone. A transfer verifies on a healthy grade only once both of its latched facts hold
    /// ([`Latched`]), whichever ticks read them.
    fn grade_all(&mut self, observation: &Observation<'_>) {
        let backed: Vec<bool> = (self.actions.iter())
            .map(|admitted| self.backs(admitted, observation))
            .collect();
        let owned: Vec<bool> = (self.actions.iter())
            .map(|admitted| self.sent_to_owner(&admitted.action))
            .collect();
        let sent: Vec<bool> = (self.actions.iter())
            .map(|admitted| self.counted_sent(admitted.action.id))
            .collect();
        let mut verified = Vec::new();
        let mut against = false;
        let back = WayBack::of(self.wave.as_ref(), &self.spells);
        let rows = self.actions.iter_mut().zip(backed).zip(owned).zip(sent);
        for (((admitted, backed), owned), sent) in rows {
            if !admitted.action.saved && named_ahead(&admitted.action, observation) {
                admitted.action.saved = true;
            }
            admitted.spend(observation);
            let transfer = target(&admitted.action).is_some();
            let dropped = self.began.ended.contains(&admitted.action.id.bytes());
            if dropped && !transfer {
                let read = grade(&admitted.action, observation, &self.bounds);
                against |= read == Grade::Unhealthy(Reason::Takeover) && admitted.unlatched();
                continue;
            }
            let ended = transfer && dropped;
            let unverified = ended || admitted.progress == Progress::Unverified;
            let read = match ended {
                true => Admitted {
                    progress: Progress::Unverified,
                    ..admitted.clone()
                }
                .read(observation, &self.bounds, backed, true, back),
                false => admitted.read(observation, &self.bounds, backed, false, back),
            };
            let released = unverified && matches!(read.progress, Progress::Verified { .. });
            if released && transfer {
                verified.push(read.action);
            }
            if ended && !released {
                let shown = grade(&admitted.action, observation, &self.bounds);
                let by_lineage = matches!(read.latched, Latched::Shown(shown) if shown.recovered || shown.labeled);
                let waits = by_lineage
                    && shown == Grade::Inconclusive
                    && read.clean()
                    && sent
                    && parked_target(&admitted.action, observation);
                if waits {
                    admitted.latched = read.latched;
                    self.omitted.insert(admitted.action.id.bytes());
                } else {
                    against |= owned && admitted.clean();
                }
                continue;
            }
            against |= owned && unverified && !ended && read.countered(admitted);
            self.began.stepped |= !transfer && read.progress != admitted.progress;
            Debt::owe(&mut self.debts, admitted.latched, &read);
            *admitted = read;
        }
        against |= std::mem::take(&mut self.ended_taken);
        against |= self.strayed(observation);
        if against {
            self.refute();
        }
        for action in verified {
            let (shard, generation, attempts) = action.shard;
            let Some(record) = observation.shard(shard).and_then(|fact| fact.record) else {
                continue;
            };
            let source = (action.host, generation, attempts);
            let known = (self.owners.get(&shard))
                .is_none_or(|&before| before.0 == record.owner || before == source);
            if known {
                self.consume(shard);
                let tenure = (record.owner, record.generation, record.attempts);
                self.owners.insert(shard, tenure);
            }
        }
    }

    /// Latches the tick's first halt reason while the gate holds an unfinished wave or an unreleased action. With
    /// every wave finished and every action released, the scan compares only the shards in `kept`
    /// ([`Gate::returned`]). A seeded gate latches by this rule in its rebuild wait too (WAIT). Within the
    /// consumed prefix, `latch` removes shards from `kept` only when they have
    /// a record, and writes the record's `(owner, generation, attempts)` into `owners`. When
    /// `reason == Some(Reason::Takeover)` and `compared > 0`, the consumed prefix has `compared - 1` entries.
    /// `latch` returns the shard at that index if present. A latch that finds no halt, or `Takeover`, also takes
    /// a noted owner change ([`Gate::note`]) as `Takeover` and clears the note, so every change noted under an
    /// earlier halt latches once, ahead of the tick's admission.
    fn latch(
        &mut self,
        observation: &Observation<'_>,
        taken: &BTreeSet<Shard>,
        bounded: bool,
    ) -> Option<Shard> {
        if self.halt == Some(Reason::Takeover) {
            for debt in self.debts.values_mut() {
                debt.paid = true;
            }
        }
        if self.halt.is_some() || self.seeded.is_none() {
            return None;
        }
        let (compared, reason) = match (self.displaced(), self.engaged()) {
            (Some(reason), _) => (0, Some(reason)),
            (None, true) => match self.action_halt(observation, bounded) {
                Some(reason) => (0, Some(reason)),
                None => self.halt_input(observation, Some(taken)),
            },
            (None, false) => self.returned(observation, taken),
        };
        let told = reason.is_none_or(|reason| reason == Reason::Takeover);
        let noted = told && std::mem::take(&mut self.changed);
        self.halt = reason.or(noted.then_some(Reason::Takeover));
        let taken = compared > 0 && reason == Some(Reason::Takeover);
        let consumed = compared.saturating_sub(usize::from(taken));
        for fact in &observation.shards[..consumed] {
            if let Some(record) = fact.record
                && self.consume(fact.shard)
            {
                let tenure = (record.owner, record.generation, record.attempts);
                self.owners.insert(fact.shard, tenure);
            }
        }
        let raised = observation.shards.get(consumed).filter(|_| taken);
        let graded = || {
            let taken_over = |admitted: &&Admitted| {
                let read = grade(&admitted.action, observation, &self.bounds);
                read == Grade::Unhealthy(Reason::Takeover)
            };
            let row = self.watched(observation).find(taken_over)?;
            Some(row.action.shard.0)
        };
        match (compared, reason) {
            (0, Some(Reason::Takeover)) => {
                let shard = graded();
                self.began.against |= shard.is_some();
                shard
            }
            _ => raised.map(|fact| fact.shard),
        }
    }

    fn read_ends(&mut self, observation: &Observation<'_>) {
        let canary = (self.bound())
            .and_then(|release| self.canary(release.id, None))
            .map(|row| row.action.id);
        let left = |back: WayBack<'_>| {
            let uncounted = |record: &&ShardRecord| !back.counts(record, observation);
            let records = observation.records().filter(uncounted);
            records.map(|record| record.shard).collect()
        };
        let left: BTreeSet<Shard> = self.way_back().map(left).unwrap_or_default();
        let Some(started) = self.wave.as_mut().filter(|started| !started.finished()) else {
            return;
        };
        let (release, target) = (started.release.id, started.release.target);
        let restarted = restarted_hosts(&self.actions, release);
        let mut ended = BTreeSet::new();
        for row in self.actions.iter_mut().filter(|row| row.of(release)) {
            let counted = match row.progress {
                Progress::Verified { .. } => true,
                Progress::Unverified => canary == Some(row.action.id),
                _ => false,
            };
            let at = row.action.shard.0;
            if counted && row.reads_end(target, observation) && !left.contains(&at) {
                ended.insert(at);
            }
        }
        started.ends.own += ended.len();
        let ours: BTreeSet<Shard> = (self.actions.iter().filter(|row| row.of(release)))
            .map(|row| row.action.shard.0)
            .collect();
        let beside =
            |record: &&ShardRecord| paired(record, &restarted) && !ours.contains(&record.shard);
        for record in observation.records().filter(beside) {
            let report = observation.report(record.owner);
            let Some(entry) = report.and_then(|report| owner_entry(report, record)) else {
                continue;
            };
            let now = Neighbour::of(record, observation);
            let read = started.ends.read.entry(record.shard).or_insert(now);
            let (at, before) = (now.tenure, read.tenure);
            let ended = at.0 == before.0 && at > before && !read.out;
            read.tenure = at.max(before);
            read.out &= now.out;
            if ended && unplanned(entry) && !left.contains(&record.shard) {
                started.ends.beside.insert(record.owner);
            }
        }
    }

    /// While every restart of the release on a host is unsent, `await_ends` sets the tenure cursor of each shard
    /// that names the host standby to the tick's tenure. [`Gate::read_ends`] then counts from the last tenure read
    /// before the request.
    fn await_ends(&mut self, observation: &Observation<'_>) {
        let Some(started) = self.wave.as_mut().filter(|started| !started.finished()) else {
            return;
        };
        let release = started.release.id;
        let restarted = restarted_hosts(&self.actions, release);
        let unsent =
            |row: &&Admitted| row.of(release) && row.unsent && row.progress == Progress::Unverified;
        let awaited: BTreeSet<Host> = (self.actions.iter().filter(unsent))
            .map(|row| row.action.host)
            .filter(|host| !restarted.contains(host))
            .collect();
        for record in observation.records() {
            if paired(record, &awaited) {
                let now = Neighbour::of(record, observation);
                started.ends.read.insert(record.shard, now);
            }
        }
    }

    fn end_outrun(&mut self, observation: &Observation<'_>) {
        let bounds = self.bounds;
        for row in &mut self.actions {
            let ends = row.progress == Progress::Unverified && outrun(row, observation);
            if ends
                && !matches!(
                    grade(&row.action, observation, &bounds),
                    Grade::Unhealthy(_)
                )
            {
                row.progress = Progress::Abandoned {
                    past: true,
                    spent: true,
                };
                self.outran.insert(row.action.shard.0);
            }
        }
    }

    fn ends_halt(&self) -> Option<Reason> {
        let Started { ends, hits, .. } = self.wave.as_ref()?;
        let ended = ends.own.max(ends.beside.len()) >= ENDS_MAX;
        let lost = (*hits == Hits::Lost).then_some(Reason::HitsLost);
        ended.then_some(Reason::OwnerEnded).or(lost)
    }

    fn read_hits(&mut self, observation: &Observation<'_>) {
        let Some(started) = self.wave.as_mut() else {
            return;
        };
        let target = started.release.target;
        if !started.owes_reading() || started.finished() || self.restored.contains(&target) {
            return;
        }
        let read = made(&self.actions, started.release.id).find_map(|row| {
            let (record, entry, build) = owned(&row.action, observation)?;
            let (_, generation, attempts) = row.action.shard;
            let first = record.generation == generation
                && Some(record.attempts) == attempts.checked_add(1)
                && build == Some(target)
                && entry.retention.is_some()
                && usable(entry);
            let now = Answered::of(entry).filter(|_| first)?;
            let lost = now.lost_against(row.ahead?);
            Some(if lost { Hits::Lost } else { Hits::Read })
        });
        started.hits = read.unwrap_or_default();
    }

    fn displaced(&self) -> Option<Reason> {
        let owed = self.debts.values().any(|debt| !debt.paid);
        owed.then_some(Reason::Takeover)
    }

    fn covers(
        &self,
        shard: Shard,
        before: (Host, ShardGeneration, u32),
        record: &ShardRecord,
    ) -> bool {
        (self.debts.get(&shard))
            .is_some_and(|debt| debt.to.is_none() && debt.from == before && debt.reaches(record))
    }

    fn settle(&mut self, observation: &Observation<'_>) {
        for fact in &observation.shards {
            let Some(record) = fact.record else { continue };
            let open = |debt: &&mut Debt| debt.to.is_none() && debt.reaches(record);
            let Some(debt) = self.debts.get_mut(&fact.shard).filter(open) else {
                continue;
            };
            let tenure = (record.owner, record.generation, record.attempts);
            debt.to = Some(tenure);
            if let Some(owner) = self.owners.get_mut(&fact.shard) {
                *owner = tenure;
                self.kept.remove(&fact.shard);
            }
        }
        self.debts.retain(|_, debt| !debt.paid || debt.to.is_none());
    }

    fn consume(&mut self, shard: Shard) -> bool {
        self.kept.remove(&shard).is_some()
    }

    /// `Gate::note` sets `changed` on the first qualifying takeover reading during a halt for a reason other than
    /// `Takeover`.
    fn note(&mut self, observation: &Observation<'_>, taken: &BTreeSet<Shard>) {
        if self.seeded.is_none() {
            return;
        }
        let halted = (self.halt).is_some_and(|reason| reason != Reason::Takeover);
        if self.changed || !halted {
            return;
        }
        let graded = |admitted: &Admitted| {
            let read = grade(&admitted.action, observation, &self.bounds);
            matches!(read, Grade::Unhealthy(Reason::Takeover))
        };
        self.changed = match self.engaged() {
            true => {
                let shown = self.watched(observation).any(graded);
                !taken.is_empty() || shown
            }
            false => taken.iter().any(|shard| self.kept.contains_key(shard)),
        };
    }

    fn changes(&self, observation: &Observation<'_>) -> BTreeSet<Shard> {
        let taken = (observation.shards.iter()).filter(|fact| self.taken(fact));
        taken.map(|fact| fact.shard).collect()
    }

    fn returned(
        &self,
        observation: &Observation<'_>,
        taken: &BTreeSet<Shard>,
    ) -> (usize, Option<Reason>) {
        let marked = |fact: &ShardFact<'_>| self.kept.contains_key(&fact.shard);
        let taken = (observation.shards.iter())
            .position(|fact| marked(fact) && taken.contains(&fact.shard));
        match taken {
            Some(at) => (at + 1, Some(Reason::Takeover)),
            None => (observation.shards.len(), None),
        }
    }

    fn taken(&self, fact: &ShardFact<'_>) -> bool {
        if self.awaited(fact.shard) {
            return false;
        }
        let read = (fact.record).zip(self.owners.get(&fact.shard));
        read.is_some_and(|(record, &before)| {
            before.0 != record.owner
                && !self.explains(fact.shard, before, record)
                && !self.covers(fact.shard, before, record)
        })
    }

    /// A handoff of `shard` that a rebuild ended waits for the first tick that fits the bound of the kept baselines.
    /// Through each refused tick the gate keeps the owner it recorded ahead of the handoff, and the fitting tick
    /// judges the handoff against that owner. [`Gate::grade_all`] keeps the handoff's ID in `omitted` on a fitting
    /// tick that finds the handoff's target parked, so the handoff stays awaited until a fitting tick verifies it
    /// or reads a takeover.
    fn awaited(&self, shard: Shard) -> bool {
        (self.actions.iter()).any(|admitted| {
            let action = &admitted.action;
            action.shard.0 == shard
                && target(action).is_some()
                && self.omitted.contains(&action.id.bytes())
        })
    }

    fn sent_to_owner(&self, action: &Action) -> bool {
        let (shard, generation, attempts) = action.shard;
        self.counted_sent(action.id)
            && (self.owners.get(&shard)).is_some_and(|&(owner, at, count)| {
                Some(owner) == target(action) && at == generation && count > attempts
            })
    }

    fn refute(&mut self) {
        self.began.against = true;
        self.changed |= self.halt != Some(Reason::Takeover);
    }

    fn engaged(&self) -> bool {
        let unfinished = (self.wave.as_ref()).is_some_and(|started| !started.finished());
        self.began.engaged || unfinished || self.unreleased().next().is_some() || self.handed()
    }

    fn begin(&mut self, observation: &Observation<'_>) {
        if let Some(started) = self.wave.as_mut().filter(|started| !started.settled()) {
            started.lapsed |= !observation.names(&started.authorization);
        }
        self.began = Began::default();
        let ended = match self.refused {
            true => BTreeSet::new(),
            false => std::mem::take(&mut self.omitted),
        };

        let engaged = self.engaged() || !ended.is_empty() || !self.omitted.is_empty();
        let watched = (self.watched(observation))
            .map(|admitted| admitted.action.id)
            .collect();
        self.began = Began {
            engaged,
            watched,
            taken: None,
            ended,
            against: false,
            stepped: false,
            listed: OnceLock::new(),
        };
    }

    fn tick_names<'a>(&'a self, observation: &Observation<'a>) -> Names<'a> {
        Names {
            pairs: &self.named,
            volumes: observation.volumes,
            listed: &self.began.listed,
        }
    }

    /// Whether the tick watches a row on `shard`, before its grading or after it.
    fn acted(&self, observation: &Observation<'_>, shard: Shard) -> bool {
        let on = |admitted: &Admitted| admitted.action.shard.0 == shard;
        let began = |admitted: &Admitted| {
            matches!(
                admitted.progress,
                Progress::Unverified | Progress::Verified { .. }
            ) && self.began.watched.contains(&admitted.action.id)
        };
        (self.actions.iter()).any(|admitted| on(admitted) && began(admitted))
            || self.watched(observation).any(on)
    }

    /// When `wave` is `None`, an admitted action with a release and `Progress::Verified { full: false }` keeps
    /// the gate engaged.
    fn handed(&self) -> bool {
        let short = |admitted: &Admitted| {
            admitted.action.release().is_some()
                && admitted.progress == Progress::Verified { full: false }
        };
        self.wave.is_none() && self.actions.iter().any(short)
    }

    /// The actions whose faults halt the gate: each unreleased action, and each restart that holds basic evidence
    /// without full evidence while the shard's record names its host as owner and stands at the generation stored
    /// in `action.shard`. Under an installed wave the restart is one of the installed release, and before the
    /// first install it is any restart the gate holds (HANDED). Basic evidence frees the restart's slot; the
    /// canary and color rules still wait on the restart, so its fault stops further admissions.
    fn watched<'a>(
        &'a self,
        observation: &'a Observation<'_>,
    ) -> impl Iterator<Item = &'a Admitted> {
        let installed = self.wave.as_ref().map(|started| started.release.id);
        (self.actions.iter()).filter(move |admitted| {
            let action = &admitted.action;
            match admitted.progress {
                Progress::Unverified => true,
                Progress::Verified { full: false } => {
                    let (shard, generation, _) = action.shard;
                    let record = observation.shard(shard).and_then(|fact| fact.record);
                    let of = |id: u64| installed.is_none_or(|held| held == id);
                    (action.release()).is_some_and(of)
                        && record.is_some_and(|record| {
                            record.owner == action.host && record.generation == generation
                        })
                }
                _ => false,
            }
        })
    }

    fn ungraded(&self, row: &Admitted) -> bool {
        let Some(started) = self
            .wave
            .as_ref()
            .filter(|started| row.of(started.release.id))
        else {
            return false;
        };
        #[cfg(test)]
        {
            use super::tests::{Plant, planted};
            if planted(Plant::OwnBuildUnread) || planted(Plant::OwnRowOut(Family::WaveGrade)) {
                return false;
            }
        }
        let (_, compared) = own(Family::WaveGrade, started.rollback);
        let target = started.release.formats(&started.release.target);
        let current = FormatSet::current();
        compared && target.is_some_and(|target| !target.reads(&current, Family::WaveGrade))
    }

    fn backs(&self, row: &Admitted, observation: &Observation<'_>) -> bool {
        let eased = self.eases(&row.action, observation);
        !self.ungraded(row) && standby_writes(&row.action, observation, self.bound(), eased)
    }

    /// The first halt reason a watched action shows: an unhealthy grade, or on a rebuilt gate, for an unreleased
    /// action, a second resume or an age past the progress bound without a resume. During its rebuild wait (WAIT)
    /// the gate reads the grades alone.
    fn action_halt(&self, observation: &Observation<'_>, bounded: bool) -> Option<Reason> {
        for admitted in self.watched(observation) {
            let action = &admitted.action;
            if let Grade::Unhealthy(reason) = grade(action, observation, &self.bounds) {
                // The rule halts for this refusal, and the planted branch reads on to the next action.
                #[cfg(test)]
                if reason == Reason::RestartRefused
                    && super::tests::replaces(super::tests::Plant::RefusalUnread, || true)
                {
                    continue;
                }
                return Some(reason);
            }
            if admitted.progress != Progress::Unverified || !bounded {
                continue;
            }
            match admitted.resumed_us {
                Some(_) if action.retry > 0 => return Some(Reason::ResumedTwice),
                Some(_) => {}
                None => {
                    let overdue = admitted.overdue(observation.now_us, &self.bounds);
                    if overdue && !self.ungraded(admitted) {
                        return Some(Reason::ProgressUnverified);
                    }
                }
            }
        }
        self.ends_halt()
    }

    /// The first zone-wide halt input of the tick: a held replacement, an owner change no transfer of the gate
    /// explains, a held restart, a hold or a retirement request on a shard of a watched action, the store client's
    /// alarm, a withdrawal other than the planned one at the target digest, or a reported digest the release lacks or
    /// finds incompatible. The observation's blocker is the one reading of the owner's held restart for a transfer,
    /// whose grade reads its target's report, and for a restart whose host's report is stale, so the caller names
    /// the owner's hold there ahead of every label of the shard but the correlated hold, on each shard of
    /// [`Gate::watchable`]. The count gives the number of shard records the scan compared.
    fn halt_input(
        &self,
        observation: &Observation<'_>,
        taken: Option<&BTreeSet<Shard>>,
    ) -> (usize, Option<Reason>) {
        let acted = |shard: Shard| self.acted(observation, shard);
        let mut compared = 0;
        for fact in &observation.shards {
            if let Some(reason) = shard_halt(fact, &acted) {
                return (compared, Some(reason));
            }
            compared += 1;
            let changed = match taken {
                Some(read) => read.contains(&fact.shard),
                None => self.taken(fact),
            };
            if changed {
                return (compared, Some(Reason::Takeover));
            }
        }
        (compared, self.host_halt(observation))
    }

    /// `passing` returns the first halt reason that a refused tick's view shows. It records the tenure of each
    /// record that [`Gate::scan`] compared, for a shard whose owner the gate holds.
    fn passing(&mut self, observation: &Observation<'_>) -> Option<Reason> {
        let engaged = self.engaged();
        let (compared, reason) = match self.displaced() {
            Some(reason) => (0, Some(reason)),
            None => self.scan(observation),
        };
        for fact in &observation.shards[..compared] {
            let Some(record) = fact.record else { continue };
            let read = engaged || self.kept.contains_key(&fact.shard);
            if read && self.owners.contains_key(&fact.shard) && !self.awaited(fact.shard) {
                self.consume(fact.shard);
                let tenure = (record.owner, record.generation, record.attempts);
                self.owners.insert(fact.shard, tenure);
            }
        }
        reason
    }

    /// The count measures shard records compared, as in [`Gate::halt_input`].
    fn scan(&self, observation: &Observation<'_>) -> (usize, Option<Reason>) {
        if !self.engaged() {
            return self.returned(observation, &self.changes(observation));
        }
        let unhealthy =
            |admitted: &Admitted| match grade(&admitted.action, observation, &self.bounds) {
                Grade::Unhealthy(reason) => Some(reason),
                _ => None,
            };
        match (self.watched(observation).find_map(unhealthy)).or(self.ends_halt()) {
            Some(reason) => (0, Some(reason)),
            None => self.halt_input(observation, None),
        }
    }

    fn host_halt(&self, observation: &Observation<'_>) -> Option<Reason> {
        if observation.inputs.store_alarm {
            return Some(Reason::StoreRegression);
        }
        let started = self.wave.as_ref()?;
        // The planted reading: a finished release's build inputs are unread.
        #[cfg(test)]
        if started.finished() && super::tests::planted(super::tests::Plant::FinishedBuildsUnread) {
            return None;
        }
        let mut passed = Passed::default();
        for fact in &observation.hosts {
            let Some(report) = fact.report.filter(|_| fact.fresh) else {
                continue;
            };
            let Some(digest) = report.host.build.digest else {
                continue;
            };
            if digest == started.release.target {
                let withdrawn = report.entries.iter().any(|entry| {
                    (entry.withdrawal)
                        .is_some_and(|cause| cause != crate::failover::report::Withdrawal::Planned)
                });
                if withdrawn {
                    return Some(Reason::Withdrawal);
                }
            }
            if let Err(reason) = passed.check(&started.release, &digest, started.rollback) {
                return Some(reason);
            }
        }
        let live = |row: &&Admitted| {
            row.of(started.release.id)
                && matches!(
                    row.progress,
                    Progress::Unverified | Progress::Verified { .. }
                )
        };
        let restarted: BTreeSet<Host> = (self.actions.iter().filter(live))
            .map(|row| row.action.host)
            .collect();
        let beside = pairs_among(&|host| restarted.contains(&host), &|_| false, observation);
        matches!(beside, Pairs::Withdrawn(_)).then_some(Reason::Withdrawal)
    }

    fn way_back(&self) -> Option<WayBack<'_>> {
        WayBack::of(self.wave.as_ref(), &self.spells)
    }

    fn pair_hold(&self, observation: &Observation<'_>) -> Option<Reason> {
        let started = self.wave.as_ref().filter(|started| !started.finished())?;
        #[cfg(test)]
        {
            use super::tests::{Plant, replaces};
            let held = || self.pair_hold(observation).is_some();
            if replaces(Plant::PairsUnread, held) || replaces(Plant::PairHoldUnread, held) {
                return None;
            }
        }
        let made: Vec<&Admitted> = made(&self.actions, started.release.id).collect();
        let restarted = restarted_hosts(&self.actions, started.release.id);
        if restarted.is_empty() {
            return None;
        }
        let flying: BTreeSet<Host> = (self.in_flight())
            .flat_map(|action| [Some(action.host), target(action)])
            .flatten()
            .collect();
        let back = self.way_back();
        let passed = |record: &ShardRecord| {
            back.is_some_and(|back| {
                (made.iter())
                    .filter(|row| record.standby == Some(row.action.host))
                    .all(|row| back.passes(row, record, observation))
            })
        };
        let counted = |record: &&ShardRecord| {
            paired(record, &restarted) && !flying.contains(&record.owner) && !passed(record)
        };
        let pairs = || observation.records().filter(counted);
        let landed = |record: &&ShardRecord| {
            let stands = |host: Host| !flying.contains(&host) && observation.host(host).is_some();
            record.standby.is_some_and(stands)
        };
        let window_us = self.bounds.window_us;
        let out = |record: &ShardRecord| {
            let short = owner_serving(record, observation).err();
            short.filter(|reason| {
                *reason == Reason::Stale || self.spells.owner_outlasts(record, window_us)
            })
        };
        let away = |record: &ShardRecord| {
            let short = standby_waiting(record, observation).err();
            short.filter(|reason| {
                *reason == Reason::Stale || self.spells.standby_outlasts(record, window_us)
            })
        };
        (pairs().find_map(out)).or_else(|| pairs().filter(landed).find_map(away))
    }

    /// Whether an unverified transfer of the gate moves `shard` from the owner and tenure of `before` to `record`'s
    /// owner before a grading tick observes a takeover by the transfer target ([`Latched::Taken`]). The admission
    /// tenure limits each transfer to explaining one owner change. `record` must match the admission generation.
    fn explains(
        &self,
        shard: Shard,
        before: (Host, ShardGeneration, u32),
        record: &ShardRecord,
    ) -> bool {
        (self.actions.iter()).any(|admitted| {
            admitted.progress == Progress::Unverified
                && admitted.clean()
                && self.step(&admitted.action, shard, before, record)
        })
    }

    /// The admission tenure limits each transfer to explaining one owner change.
    fn step(
        &self,
        action: &Action,
        shard: Shard,
        (from, generation, attempts): (Host, ShardGeneration, u32),
        record: &ShardRecord,
    ) -> bool {
        action.host == from
            && action.shard == (shard, generation, attempts)
            && record.generation == generation
            && record.attempts > attempts
            && target(action) == Some(record.owner)
            && self.counted_sent(action.id)
    }

    fn stepped(
        &self,
        shard: Shard,
        before: (Host, ShardGeneration, u32),
        record: &ShardRecord,
    ) -> bool {
        (self.actions.iter()).any(|admitted| {
            let action = &admitted.action;
            self.omitted.contains(&action.id.bytes()) && self.step(action, shard, before, record)
        })
    }

    fn strayed(&mut self, observation: &Observation<'_>) -> bool {
        let mut strayed = false;
        self.last_read.retain(|&shard, last| {
            let record = observation.shard(shard).and_then(|fact| fact.record);
            strayed |= record.is_some_and(|record| record.owner != *last);
            record.is_none()
        });
        strayed
    }

    /// The first zone hold input that stands determines the reason the gate reports.
    fn hold(&self, observation: &Observation<'_>) -> Option<Reason> {
        let inputs = observation.inputs;
        let unread = (self.wave.as_ref())
            .is_some_and(|started| own_build(&started.release, started.rollback).is_err());
        let holds = [
            (unread, Reason::OwnBuild),
            (inputs.warming, Reason::Rebuilding),
            (!inputs.store, Reason::Store),
            (!inputs.control_plane, Reason::ControlPlane),
            (inputs.operator, Reason::OperatorHold),
            (inputs.hosts, Reason::Hosts),
            (inputs.designating, Reason::Enrolling),
        ];
        let first = holds.into_iter().find(|(holds, _)| *holds);
        (first.map(|(_, reason)| reason)).or_else(|| self.pair_hold(observation))
    }

    fn decide(
        &mut self,
        command: Command,
        observation: &Observation<'_>,
        out: &mut Vec<Action>,
    ) -> (Decision, Option<Detail>) {
        self.ordered(command, |gate, command| {
            gate.command(command, observation, out)
        })
    }

    /// Takes one command and returns its decision with the detail the tick's outcome carries beside it
    /// ([`Detail`]).
    fn command(
        &mut self,
        command: Command,
        observation: &Observation<'_>,
        out: &mut Vec<Action>,
    ) -> (Decision, Option<Detail>) {
        if let Some(decision) = self.replayed(&command, observation) {
            return (decision, receipt(&command, decision));
        }
        let fault = format_fault(&command, observation, self.commanded());
        let head = self.head_of(&command, observation);
        // UNSENT: a `Resume` that the gate accepts over a latched halt renews the bound of each unsent restart.
        let renews = matches!(command, Command::Resume { .. }) && self.halt.is_some();
        let decision = match command {
            Command::Start {
                release,
                authorization,
                ..
            } => self.start(release, authorization, observation, false),
            Command::Rollback {
                release,
                authorization,
                ..
            } => self.start(release, authorization, observation, true),
            Command::Handoff {
                id,
                shard,
                generation,
                attempts,
            } => {
                if self.receipts() >= MAX_HOSTS {
                    return (Decision::Refused(Reason::Receipts), None);
                }
                match self.handoff(id, (shard, generation, attempts), observation) {
                    Ok(action) => {
                        self.admit(action, None, observation, out);
                        Decision::Admitted(action)
                    }
                    Err((reason, fact)) => return (Decision::Refused(reason), fact),
                }
            }
            Command::Resume { .. } => {
                if self.unsurveyed() {
                    return (Decision::Refused(Reason::Rebuilding), None);
                }
                let told = self.halt.take() == Some(Reason::HitsLost);
                self.changed |= self.began.against;
                if let Some(started) = self.wave.as_mut() {
                    started.ends.own = 0;
                    started.ends.beside.clear();
                    if told {
                        started.hits = Hits::Read;
                    }
                }
                Decision::Accepted
            }
            Command::Abandon { id } => {
                let Some(at) = self.abandon_target(id) else {
                    let reason = match self.rebuilt {
                        true => Reason::Unknown,
                        false => Reason::Rebuilding,
                    };
                    return (Decision::Refused(reason), None);
                };
                let owned = self.sent_to_owner(&self.actions[at].action);
                let admitted = &mut self.actions[at];
                if admitted.progress == Progress::Unverified {
                    let ended = admitted.action.id;
                    // The first copy of an admitted action leaves on a later tick (LOGGED-FIRST in `zone_loop::deploy`).
                    let unsent = out.iter().any(|action| action.id == ended);
                    let spent = unsent || spent(&admitted.action, observation);
                    admitted.progress = Progress::Abandoned { past: false, spent };
                    admitted.ended = lost_instance(&admitted.action, observation);
                    out.retain(|action| action.id != ended);
                    let action = admitted.action;
                    let unproven = admitted.clean() && !admitted.latched.releases();
                    let (shard, generation, attempts) = action.shard;
                    let record = observation.shard(shard).and_then(|fact| fact.record);
                    let moved = record.is_some_and(|record| {
                        target(&action) == Some(record.owner)
                            && record.generation == generation
                            && record.attempts > attempts
                    });
                    let presumed = self.presumed.remove(&ended.bytes());
                    if presumed && unproven {
                        if moved || owned {
                            self.changed = true;
                        } else if record.is_none() && self.owners.contains_key(&shard) {
                            self.kept.entry(shard).or_insert(None);
                        }
                    }
                }
                Decision::Accepted
            }
            Command::HostMove { host, id } => self.host_move(host, id, observation),
            Command::HostMoved { host, id } => self.host_moved(host, id),
            Command::Removed { shard, directory } => self.removed(shard, directory, observation),
        };
        if renews && decision == Decision::Accepted {
            self.renew();
        }
        let detail = match (decision, head) {
            (Decision::Refused(Reason::Digest | Reason::Incompatible), _) => fault,
            (Decision::Refused(Reason::Authorization), Some(Head::Undecided(cause))) => {
                Some(Detail::Undecided(cause))
            }
            _ => None,
        };
        (decision, detail)
    }

    /// UNSENT: starts anew the progress bound of each unverified restart that this gate admitted and of which the
    /// phase attempted no copy. The first tick that can deliver its copy (`Gate::deliverable`) starts the bound,
    /// and the row's evidence window stands.
    fn renew(&mut self) {
        let unsent = |row: &&mut Admitted| row.unsent && row.progress == Progress::Unverified;
        for row in self.actions.iter_mut().filter(unsent) {
            (row.begun_us, row.stood_us) = (None, 0);
        }
    }

    fn removed(&mut self, shard: Shard, directory: u64, observation: &Observation<'_>) -> Decision {
        if !self.rebuilt || !self.surveyed {
            return Decision::Refused(Reason::Rebuilding);
        }
        let listed = observation.shard(shard).is_some();
        if listed && self.in_flight().any(|action| action.shard.0 == shard) {
            return Decision::Refused(Reason::Busy);
        }
        if observation.directory != directory || listed {
            return Decision::Refused(Reason::Unknown);
        }
        if self.unreleased().any(|action| action.shard.0 == shard) {
            return Decision::Refused(Reason::Busy);
        }
        let unread = |fact: &HostFact<'_>| !fact.fresh || fact.report.is_none();
        if observation.hosts.iter().any(unread) {
            return Decision::Refused(Reason::Stale);
        }
        if self.unkept || self.named.iter().any(|&(of, _)| of == shard) {
            return Decision::Refused(Reason::Inventory);
        }
        self.owners.remove(&shard);
        self.toward.remove(&shard);
        self.thinned.remove(&shard);
        self.kept.remove(&shard);
        self.debts.remove(&shard);
        self.last_read.remove(&shard);
        if let Some(started) = self.wave.as_mut() {
            started.members.remove(&shard);
        }
        Decision::Accepted
    }

    fn follow(&mut self, observation: &Observation<'_>) {
        if let Some(started) = self.wave.as_mut() {
            let color = started.authorization.wave().color;
            for (shard, host) in &mut started.members {
                if let Some(owner) = owner_of(observation, *shard, color) {
                    *host = owner;
                }
            }
        }
    }

    /// Each `(host, shard)` for which the host holds a restart of `release` with full evidence, in one pass of
    /// the actions. [`Gate::owed`] and [`Gate::members`] use this set to determine member completeness.
    /// A member is complete when the set holds its shard under the host
    /// that owes its restart.
    fn restarted(&self, release: u64) -> BTreeSet<(Host, Shard)> {
        let counts = |progress: Progress| progress == Progress::Verified { full: true };
        // The planted reading: a restart with basic evidence completes its member.
        #[cfg(test)]
        let counts = |progress: Progress| {
            let basic = super::tests::planted(super::tests::Plant::ColorOnBasic)
                && matches!(progress, Progress::Verified { .. });
            basic || counts(progress)
        };
        (self.actions.iter())
            .filter(|admitted| {
                admitted.action.release() == Some(release) && counts(admitted.progress)
            })
            .map(|admitted| (admitted.action.host, admitted.action.shard.0))
            .collect()
    }

    fn unsettled(
        &self,
        release: &Release,
        color: Color,
        members: &BTreeMap<Shard, Host>,
        observation: &Observation<'_>,
    ) -> Option<Reason> {
        // The planted reading: every color after the release's first is done.
        if release.colors.first() != Some(&color) && planted_later_color_done() {
            return None;
        }
        (self.owed(release.id, members, observation))
            .or_else(|| self.canary_owed(release.id, observation))
    }

    fn owed(
        &self,
        release: u64,
        members: &BTreeMap<Shard, Host>,
        observation: &Observation<'_>,
    ) -> Option<Reason> {
        let omitted = |shard: &Shard| observation.shard(*shard).is_none();
        let restarted = self.restarted(release);
        let mut owed = (members.iter())
            .filter(|&(&shard, &host)| !restarted.contains(&(host, shard)))
            .map(|(shard, _)| shard);
        let first = owed.next()?;
        match omitted(first) || owed.any(omitted) {
            true => Some(Reason::Inventory),
            false => Some(Reason::Moved),
        }
    }

    fn canary_owed(&self, release: u64, observation: &Observation<'_>) -> Option<Reason> {
        let canary = self.canary(release, None)?;
        if canary.progress == (Progress::Verified { full: true }) {
            return None;
        }
        let (shard, generation, _) = canary.action.shard;
        let serving = target(&canary.action).unwrap_or(canary.action.host);
        let record = observation.shard(shard).and_then(|fact| fact.record);
        let moved =
            |record: &ShardRecord| record.owner != serving || record.generation != generation;
        match record.is_none_or(moved) {
            true => Some(Reason::Moved),
            false => Some(Reason::Canary),
        }
    }

    fn members_of(
        &self,
        release: u64,
        color: Color,
        observation: &Observation<'_>,
    ) -> BTreeMap<Shard, Host> {
        let installed = (self.wave.as_ref()).filter(|started| {
            started.release.id == release && started.authorization.wave().color == color
        });
        if let Some(started) = installed {
            return started.members.clone();
        }
        let of = |owner: Host| {
            (observation.host(owner)).is_some_and(|fact| fact.placement.color == color)
        };
        let read =
            |shard: &Shard| (observation.shard(*shard)).is_some_and(|fact| fact.record.is_some());
        let held = |(&shard, &(owner, ..)): (&Shard, &(Host, ShardGeneration, u32))| {
            let taken = self.kept.get(&shard).copied().flatten();
            (shard, taken.unwrap_or(owner))
        };
        let mut members: BTreeMap<Shard, Host> = (self.owners.iter().map(held))
            .filter(|(shard, owner)| of(*owner) && !read(shard))
            .collect();
        for record in observation.records().filter(|record| of(record.owner)) {
            members.insert(record.shard, record.owner);
        }
        members
    }

    /// Ends the move of `host` that stands under `id` and keeps `id` as the host's receipt. [`Gate::replayed`]
    /// answers a copy that names the receipt of an idle host `Accepted` ahead of this. Any other identity is
    /// refused and leaves the standing move as it is, so a later move outlasts a copy of an earlier move's
    /// `HostMoved`. For any other `id` of an idle host, a gate ahead of its first rebuild returns `Rebuilding`,
    /// because the rebuild may restore the move.
    fn host_moved(&mut self, host: Host, id: MoveId) -> Decision {
        let standing = self.moves.get(&host).map(|held| held.id);
        match standing {
            Some(held) if held == id => {
                self.moves.remove(&host);
                self.ended.insert(host, id);
                Decision::Accepted
            }
            None if !self.rebuilt => Decision::Refused(Reason::Rebuilding),
            _ => Decision::Refused(Reason::Unknown),
        }
    }

    /// [`Gate::replayed`] answers a repeat under the identity of the host's standing move `Accepted` ahead of
    /// this and of `open`, so a halt or a hold that began after the move was recorded leaves the repeat's answer
    /// equal to the first. The gate refuses
    /// a `HostMove` when the host has a standing move under another identity, or the command's identity is at or
    /// below the host's last ended identity, so the host's move state survives a late copy of an ended move's
    /// `HostMove`.
    fn host_move(&mut self, host: Host, id: MoveId, observation: &Observation<'_>) -> Decision {
        if self.moves.contains_key(&host) {
            return Decision::Refused(Reason::HostMove);
        }
        if self.ended.get(&host) == Some(&MoveId::MAX) {
            return Decision::Refused(Reason::Receipts);
        }
        if self.ended.get(&host).is_some_and(|last| id <= *last) {
            return Decision::Refused(Reason::Unknown);
        }
        if !self.ended.contains_key(&host) && self.moved() >= MAX_HOSTS {
            return Decision::Refused(Reason::Receipts);
        }
        if let Err(reason) = self.open(observation) {
            return Decision::Refused(reason);
        }
        let flight = self.flight(observation);
        if let Err(reason) = self.joins(host, observation, &flight, &observation.pairs()) {
            return Decision::Refused(reason);
        }
        let evidence = Evidence::Current {
            us: observation.now_us,
            refusal: None,
        };
        self.moves.insert(host, Move { id, evidence });
        Decision::Accepted
    }

    fn joins(
        &self,
        host: Host,
        observation: &Observation<'_>,
        flight: &Flight,
        pairs: &[(Host, Option<Host>)],
    ) -> Result<(), Reason> {
        let fact = observation.host(host).ok_or(Reason::Unknown)?;
        if observation.owned(host).next().is_some() {
            return Err(Reason::Owns);
        }
        if !observation.inputs.inventory {
            return Err(Reason::Inventory);
        }
        let occupied =
            (self.in_flight()).any(|action| action.host == host || target(action) == Some(host));
        let exits = |report| exiting(report, host, records(observation));
        if occupied || fact.report.is_some_and(exits) {
            return Err(Reason::Busy);
        }
        let caps = (self.bounds.hosts.get(), self.bounds.handoffs.get());
        room(pairs, (&flight.hosts, flight.transfers), host, false, caps)?;
        // The move takes the host down as a restart of the gate does, so each owner the host stands by for passes
        // the check that restart's admission runs for it.
        let guarded = (observation.records()).filter(|record| record.standby == Some(host));
        let held = self.bound();
        let running = fact.report.and_then(|report| report.host.build.digest);
        for record in guarded {
            owner_ready(record, observation)?;
            let leaves = held.is_some_and(|held| {
                takes(Some(held), running, record, observation)
                    && !takes(Some(held), Some(held.target), record, observation)
            });
            if leaves {
                return Err(Reason::Incompatible);
            }
        }
        Ok(())
    }

    /// `moved` counts hosts with a standing move or a move receipt.
    fn moved(&self) -> usize {
        let standing = (self.moves.keys()).filter(|host| !self.ended.contains_key(host));
        self.ended.len() + standing.count()
    }

    fn open(&self, observation: &Observation<'_>) -> Result<(), Reason> {
        if !self.rebuilt {
            return Err(Reason::Rebuilding);
        }
        if self.halt.is_some() {
            return Err(Reason::Halted);
        }
        if self.changed {
            return Err(Reason::Takeover);
        }
        if let Some(reason) = self.hold(observation) {
            return Err(reason);
        }
        if self.foreign(observation) {
            return Err(Reason::Authorization);
        }
        self.standing_halt(observation).map_or(Ok(()), Err)
    }

    fn standing_halt(&self, observation: &Observation<'_>) -> Option<Reason> {
        self.displaced()
            .or_else(|| self.action_halt(observation, self.rebuilt))
            .or_else(|| self.halt_input(observation, self.began.taken.as_ref()).1)
            .or_else(|| self.changed.then_some(Reason::Takeover))
    }

    /// [`Gate::start_head`] of a `Start` or a `Rollback`, and `None` for another command.
    fn head_of(&self, command: &Command, observation: &Observation<'_>) -> Option<Head> {
        let (release, authorization, rollback) = match command {
            Command::Start {
                release,
                authorization,
                ..
            } => (release, authorization, false),
            Command::Rollback {
                release,
                authorization,
                ..
            } => (release, authorization, true),
            _ => return None,
        };
        Some(self.start_head(release, authorization, observation, rollback))
    }

    /// The part of a `Start` or `Rollback` decision that changes no state, shared by [`Gate::start`] and
    /// [`Gate::replayed`].
    fn start_head(
        &self,
        release: &Release,
        authorization: &Authorization,
        observation: &Observation<'_>,
        rollback: bool,
    ) -> Head {
        if !self.rebuilt || (rollback && self.unsurveyed()) {
            return Head::Decided(Decision::Refused(Reason::Rebuilding));
        }
        if self.halt.is_some() && !rollback {
            return Head::Decided(Decision::Refused(Reason::Halted));
        }
        let wave = authorization.wave();
        let held = (self.wave.as_ref())
            .is_none_or(|started| started.authorization.wave().zone == wave.zone);
        let life = (authorization.until_us()).saturating_sub(observation.now_us);
        let current = held
            && wave.zone == observation.zone
            && *authorization.target() == release.target
            && (1..=self.bounds.authorization_us).contains(&life);
        let colors = &release.colors;
        let repeated = (1..colors.len()).any(|at| colors[..at].contains(&colors[at]));
        let Some(order) = colors.iter().position(|&color| color == wave.color) else {
            return Head::Decided(Decision::Refused(Reason::Authorization));
        };
        if !current || repeated || colors.len() > MAX_HOSTS {
            return Head::Decided(Decision::Refused(Reason::Authorization));
        }
        let rebound = retargeted(&self.actions, release.id, release.target)
            || (self.bound()).is_some_and(|held| held.id == release.id && held != release);
        if rebound {
            return Head::Decided(Decision::Refused(Reason::Authorization));
        }
        let installed = (self.wave.as_ref())
            .filter(|started| started.release.id == release.id)
            .and_then(|started| {
                let color = started.authorization.wave().color;
                started.release.colors.iter().position(|&at| at == color)
            });
        if installed.is_some_and(|at| order < at) {
            return Head::Decided(Decision::Accepted);
        }
        match self.undecided(release, authorization, observation, rollback) {
            Some(cause) => Head::Undecided(cause),
            None => Head::Install(order),
        }
    }

    /// Why the decision behind `authorization` lets this command install no wave (DECIDED).
    fn undecided(
        &self,
        release: &Release,
        authorization: &Authorization,
        observation: &Observation<'_>,
        rollback: bool,
    ) -> Option<Undecided> {
        if (authorization.kind() == Kind::Rollback) != rollback {
            return Some(Undecided::Kind);
        }
        if !authorization.describes(release) {
            return Some(Undecided::Release);
        }
        if !observation.names(authorization) {
            return Some(Undecided::Unnamed);
        }
        if rollback {
            return None;
        }
        let back = authorization.rollback();
        if back.is_some() && back != observation.rollback_decision {
            return Some(Undecided::Rollback);
        }
        let own = || {
            let held = self.wave.as_ref().map(|started| &started.authorization);
            held.is_some_and(|held| held.digest() == authorization.digest())
        };
        let issued_s = authorization.issued_s();
        let spent = issued_s < self.spent_s || (issued_s == self.spent_s && !own());
        spent.then_some(Undecided::Spent)
    }

    fn start(
        &mut self,
        release: Release,
        authorization: Authorization,
        observation: &Observation<'_>,
        rollback: bool,
    ) -> Decision {
        let order = match self.start_head(&release, &authorization, observation, rollback) {
            Head::Install(order) => order,
            Head::Decided(decision) => return decision,
            Head::Undecided(_) => return Decision::Refused(Reason::Authorization),
        };
        let wave = authorization.wave();
        let compared = rolls_back(self.commanded(), &release, rollback);
        if let Err((reason, _)) = own_build(&release, rollback && compared) {
            return Decision::Refused(reason);
        }
        let own = FormatSet::current();
        let mut passed = Passed::default();
        for fact in &observation.hosts {
            let report = observation.report(fact.host);
            let Some(digest) = report.and_then(|report| report.host.build.digest) else {
                continue;
            };
            if let Err(reason) = passed.check(&release, &digest, compared) {
                return Decision::Refused(reason);
            }
            let stalled = compared && stalls(&release, &digest, observation.owned(fact.host));
            if stalled || !requests_read(&release, &digest, &own) {
                return Decision::Refused(Reason::Incompatible);
            }
        }
        let renewed = (self.wave.as_ref()).is_some_and(|started| {
            (started.release.id, started.authorization.wave()) == (release.id, wave)
        });
        let renewal = renewed && !rollback && self.wave.as_ref().is_some_and(|held| held.lapsed);
        let other = (self.actions.iter())
            .filter(|row| row.progress == Progress::Unverified && !row.ends_unsent(release.id))
            .any(|row| match row.action.release() {
                Some(id) => id != release.id,
                None => !renewal,
            });
        if other {
            return Decision::Refused(Reason::Busy);
        }
        let unknown = || {
            (observation.shards.iter())
                .any(|fact| fact.record.is_none() && !self.owners.contains_key(&fact.shard))
        };
        if !observation.inputs.store && (order > 0 || (!renewed && unknown())) {
            return Decision::Refused(Reason::Store);
        }
        let mut done: Vec<Color> = (self.wave.as_ref())
            .filter(|started| started.release.id == release.id)
            .map(|started| started.done.clone())
            .unwrap_or_default();
        // An install that changes the release id on a gate that holds a wave ends every verified restart's evidence
        // ([`Gate::forget`]), so an earlier color reads done only where its hosts own no shard.
        let ended = (self.wave.as_ref()).is_some_and(|started| started.release.id != release.id);
        let idle = |color: Color| {
            (observation.hosts.iter())
                .filter(|fact| fact.placement.color == color)
                .all(|fact| observation.owned(fact.host).next().is_none())
        };
        let installed =
            (self.wave.as_ref()).is_some_and(|started| started.release.id == release.id);
        for &color in &release.colors[..order] {
            if done.contains(&color) {
                continue;
            }
            // Under the installed release, an earlier color is done once a tick published `Done` for it.
            if installed {
                return Decision::Refused(Reason::Order);
            }
            let members = self.members_of(release.id, color, observation);
            let owed = match ended {
                true => !members.is_empty(),
                false => (self.unsettled(&release, color, &members, observation)).is_some(),
            };
            let settled = (!ended || idle(color))
                && self.color_done(observation, &release, color)
                && !owed
                && (self.unreleased()).all(|action| action.release() != Some(release.id));
            if !settled {
                return Decision::Refused(Reason::Order);
            }
            done.push(color);
        }
        let members = self.members_of(release.id, wave.color, observation);
        let (ends, hits) = (self.wave.as_ref())
            .filter(|_| installed)
            .map(|started| (started.ends.clone(), started.hits))
            .unwrap_or_default();
        if rollback {
            self.halt = None;
        }
        if rollback || !renewed {
            self.changed = false;
            self.began.against = false;
        }
        self.began.stepped |= !renewed;
        for row in &mut self.actions {
            if row.ends_unsent(release.id) {
                row.progress = Progress::Abandoned {
                    past: false,
                    spent: true,
                };
            }
        }
        if (self.wave.as_ref()).is_none_or(|started| started.release.id != release.id) {
            self.forget(release.id, observation.now_us);
        }
        let left = (self.wave.as_ref())
            .filter(|left| compared && left.release.id != release.id)
            .filter(|left| !left.rollback && left.hits != Hits::Read)
            .map(|left| left.release.target);
        let ran = (self.toward.iter()).filter(|&(_, digest)| Some(*digest) == left);
        self.thinned.extend(ran.map(|(&shard, _)| shard));
        let (finished_hosts, left) = (self.wave.as_ref())
            .filter(|started| started.release.id == release.id)
            .map(|started| (started.finished_hosts.clone(), started.left.clone()))
            .unwrap_or_default();
        if authorization.kind() == Kind::Start {
            self.spent_s = self.spent_s.max(authorization.issued_s());
        }
        self.wave = Some(Started {
            release,
            authorization,
            rollback: compared,
            lapsed: false,
            done,
            finished_hosts,
            left,
            members,
            ends,
            hits,
        });
        Decision::Accepted
    }

    /// The handoffs the gate holds a receipt for: each transfer a `Handoff` command admitted, whatever its progress.
    /// A retry is its command's second row and counts for none, so the gate holds at most [`MAX_HOSTS`] such
    /// commands and twice as many transfer rows.
    fn receipts(&self) -> usize {
        receipts_of(&self.actions)
    }

    /// Ends the evidence of each verified restart that the install of `release` follows under another release id,
    /// since the release between the two may have restarted the shard again, and ends each abandoned restart of
    /// such an install as an action of its release. [`Gate::start`] calls it, before it replaces the wave, for an
    /// install that changes the installed release id, and reads its earlier colors by the evidence this leaves. On a
    /// gate that holds a wave it ends every verified and every abandoned restart, those of `release` included.
    /// Before the gate's first install, `release` retains the restarts the gate holds as evidence.
    /// A row whose evidence ended stays `Superseded` until its spacing has passed; the gate then drops the row.
    /// `forget` retains an abandoned row with the row's release affiliation unset ([`Admitted::of`]):
    /// it is no canary of its release installed again, and a replaced row whose retry it is stands for nothing
    /// ([`Gate::canary`]). So the accounting holds the unreleased and ended actions, every handoff as the receipt a
    /// replayed command answers from, the evidence of the installed release and the admissions the spacing still
    /// reads. The gate holds at most [`MAX_HOSTS`] handoff receipts ([`Reason::Receipts`]).
    fn forget(&mut self, release: u64, now_us: u64) {
        let spacing_us = self.bounds.spacing_us;
        let own = self.wave.is_none().then_some(release);
        self.actions.retain_mut(|admitted| {
            let action = &admitted.action;
            if action.release().is_none_or(|id| Some(id) == own) {
                return true;
            }
            match admitted.progress {
                Progress::Verified { .. } | Progress::Superseded => {
                    admitted.progress = Progress::Superseded;
                    now_us < action.admitted_us.saturating_add(spacing_us)
                }
                Progress::Abandoned { spent, .. } => {
                    admitted.progress = Progress::Abandoned { past: true, spent };
                    true
                }
                Progress::Unverified | Progress::Replaced => true,
            }
        });
    }

    /// The transfer a `Handoff` of the tenure admits.
    ///
    /// # Errors
    ///
    /// The refusal, and beside a [`Reason::Busy`] of the admission checks the first fact behind it
    /// ([`Gate::busy`]), read on the gate and the view the checks read.
    fn handoff(
        &self,
        id: ExitOperation,
        (shard, generation, attempts): (Shard, ShardGeneration, u32),
        observation: &Observation<'_>,
    ) -> Result<Action, (Reason, Option<Detail>)> {
        let plain = |reason: Reason| (reason, None);
        self.open(observation).map_err(plain)?;
        let record = observation.shard(shard).and_then(|fact| fact.record);
        let Some(record) =
            record.filter(|record| record.generation == generation && record.attempts == attempts)
        else {
            return Err(plain(Reason::Moved));
        };
        let Some(target) = record.standby else {
            return Err(plain(Reason::NoStandby));
        };
        if self.moves.contains_key(&target) {
            return Err(plain(Reason::HostMove));
        }
        let action = Action {
            id,
            host: record.owner,
            shard: (shard, generation, attempts),
            volume: record.active,
            kind: ActionKind::Transfer { target },
            seen: seen(observation, target),
            admitted_us: observation.now_us,
            retry: 0,
            saved: true,
        };
        let flight = self.flight(observation);
        let pairs = observation.pairs();
        let names = self.tick_names(observation);
        match self.check(&action, observation, &flight, &pairs, names) {
            Ok(()) => Ok(action),
            Err(reason @ Reason::Busy) => {
                let owner = observation.host(action.host);
                let fact = owner.and_then(|fact| self.busy(&action, fact, observation));
                Err((reason, fact))
            }
            Err(reason @ (Reason::Digest | Reason::Incompatible)) => {
                let fault = self.ends_fault(&action, observation);
                let detail = fault.and_then(|(of, detail)| detail.filter(|_| of == reason));
                Err((reason, detail))
            }
            Err(reason) => Err(plain(reason)),
        }
    }

    fn ends_fault(
        &self,
        action: &Action,
        observation: &Observation<'_>,
    ) -> Option<(Reason, Option<Detail>)> {
        let to = target(action)?;
        let build = |host: Host| {
            let report = observation.report(host)?;
            report.host.build.digest
        };
        let owner = (Some(action.host), build(action.host));
        ends_read(self.commanded(), (to, build(to)), owner).err()
    }

    /// Whether the unreleased action `id` may be delivered on this tick: the gate is rebuilt, not halted, within
    /// both bounds of its kept baselines on the last tick and on `observation` (KEPT), not held
    /// by a zone input, the record still stands at the admitted tenure (a transfer's still naming its target as
    /// standby), a restart's release is installed under a current authorization whose decision `observation` names
    /// (DECIDED), with the restart's own host and every nonexempt zone host ([`Gate::unknown_build`]) reporting its
    /// build, and the admission checks pass against the flight and the gate's other actions. The action's own slot
    /// counts for none of these checks, so its host reports its build as it did at the admission. The deploy phase
    /// sends a first copy, a resend and a rebuilt row only while this holds, so a request reaches its owner under the
    /// evidence a fresh admission needs; a copy already in transit stays outside the gate's reach. The authorization
    /// binds the release and its expiry; its color selects the wave's new candidates only. A rebuilt gate starts with
    /// every restored row unverified, so
    /// it accepts a `Start` of a later color only after the earlier colors read done again; a restored restart of a
    /// later color is deliverable under the release's earlier color, where the release's first restored row stands as
    /// the canary ahead of every new candidate.
    ///
    /// A standing halt input on the graded rows ([`Gate::graded`]) blocks delivery. Where the grading of
    /// `observation` changes a row, the halt inputs are read against the watch the gate holds on `observation`
    /// ahead of that grading, as a tick reads them ([`Gate::begin`]). The gate retains its halt state.
    /// `deliverable` sets an unset `begun_us` of the action to the later of `observation.now_us` and the action's
    /// `admitted_us` once the checks ahead of `delivers` pass.
    ///
    /// # Errors
    ///
    /// [`Reason::Unknown`] when `id` names no unreleased action, then [`Reason::Rebuilding`], then
    /// [`Reason::Halted`], then [`Reason::Inventory`] past a bound of the kept baselines (KEPT). A zone hold takes
    /// precedence over a standing halt input when both block delivery, and both take precedence over
    /// [`Reason::Moved`] and the refusals behind it.
    pub fn deliverable(
        &mut self,
        id: ExitOperation,
        observation: &Observation<'_>,
    ) -> Result<(), Reason> {
        let observation = &*observation.keyed();
        let at = (self.actions.iter())
            .position(|row| row.progress == Progress::Unverified && row.action.id == id)
            .ok_or(Reason::Unknown)?;
        let action = self.actions[at].action;
        if !self.rebuilt {
            return Err(Reason::Rebuilding);
        }
        if self.halt.is_some() {
            return Err(Reason::Halted);
        }
        if self.refused || self.overfull(observation) {
            return Err(Reason::Inventory);
        }
        if let Some(reason) = self.hold(observation) {
            return Err(reason);
        }
        if let Some(reason) = self.graded(observation).standing_halt(observation) {
            return Err(reason);
        }
        let begun_us = observation.now_us.max(action.admitted_us);
        self.actions[at].begun_us.get_or_insert(begun_us);
        let pairs = self.names(observation);
        let listed = OnceLock::new();
        let names = Names {
            pairs: &pairs,
            volumes: observation.volumes,
            listed: &listed,
        };
        self.delivers(&action, observation, names)
    }

    fn graded(&self, observation: &Observation<'_>) -> Cow<'_, Self> {
        let read = |row: &Admitted| {
            let backed = self.backs(row, observation);
            row.read(observation, &self.bounds, backed, false, self.way_back()) == *row
        };
        if self.omitted.is_empty() && self.actions.iter().all(read) {
            return Cow::Borrowed(self);
        }
        let mut gate = self.clone();
        gate.begin(observation);
        gate.grade_all(observation);
        Cow::Owned(gate)
    }

    fn unsurveyed(&self) -> bool {
        let presumed = self.halt == Some(Reason::Halted);
        self.halt.is_some() && (self.seeded.is_none() || (presumed && !self.surveyed))
    }

    fn foreign(&self, observation: &Observation<'_>) -> bool {
        let other = |started: &Started| started.authorization.wave().zone != observation.zone;
        self.wave.as_ref().is_some_and(other)
    }

    fn delivers(
        &self,
        action: &Action,
        observation: &Observation<'_>,
        names: Names<'_>,
    ) -> Result<(), Reason> {
        if self.foreign(observation) {
            return Err(Reason::Authorization);
        }
        let (shard, generation, attempts) = action.shard;
        let record = observation.shard(shard).and_then(|fact| fact.record);
        let standing = record.is_some_and(|record| {
            record.owner == action.host
                && record.generation == generation
                && record.attempts == attempts
                && target(action).is_none_or(|to| record.standby == Some(to))
        });
        if !standing {
            return Err(Reason::Moved);
        }
        if let Some(release) = action.release() {
            let authorized = (self.wave.as_ref()).is_some_and(|started| {
                started.release.id == release
                    && started.current(observation.now_us)
                    && observation.names(&started.authorization)
            });
            if !authorized {
                return Err(Reason::Authorization);
            }
            if let Some(reason) = self.unknown_build(observation, Some(action.id)) {
                return Err(reason);
            }
        }
        let flight = self.flight_without(observation, Some(action.id));
        self.check(action, observation, &flight, &observation.pairs(), names)
    }

    /// [`Reason::Stale`] when a zone host's build is unknown: the host has no fresh report that names a build and
    /// holds no unreleased restart other than `except`. [`Gate::advance`] and [`Gate::retry`] pass no `except`;
    /// [`Gate::deliverable`] passes the restart it delivers.
    ///
    /// A host that holds an unreleased restart is exempt until a report of the restarted process names a build.
    /// The exemption covers a missing report and a fresh report that names no build.
    /// The restart replaces the process that the earlier report describes, and the wave goes on beside the host.
    ///
    /// - A restart's request reaches a host only while that host's fresh report names a build. A retry replaces its
    ///   parent before this check and a delivery passes its own restart as `except`, so neither is exempt by its
    ///   own action. Another unreleased restart of the host does exempt it: for a wave candidate the one restart a
    ///   live gate leaves the host, since [`Gate::candidates`] yields the next shard of a host under restart, and
    ///   for a retry or a delivery a second restart, which only a rebuilt log can leave. The own-host clause of
    ///   [`Gate::check`] then refuses each `Busy`, where the canary rule has not refused it first. A transfer's
    ///   request stands outside this rule: no step of a transfer reads this function.
    /// - An exempt host is in flight ([`Gate::flight`]), and every admission and delivery beside it stays within
    ///   the host cap ([`room`]).
    /// - The exemption ends with the restart. A restart whose host names no build cannot verify, so past the
    ///   progress bound it halts the gate `ProgressUnverified` ([`Gate::action_halt`]). A restart that resumed in
    ///   place stands outside that bound and waits for its retry, which reads its own host's build as the first
    ///   rule states: the gate holds `Stale`, with the hold alarm running, until a report of the host names one.
    ///   An abandoned restart exempts its host no longer.
    /// - The exemption ends at a report of another boot than [`Action::seen`] that names a build.
    ///   Once the exemption ends, a stale report from the restarted process holds the wave `Stale`.
    ///   Once set, `Admitted::rebooted` keeps the exemption ended even if a later report omits the build.
    ///
    /// An unreleased transfer exempts neither its outgoing owner nor its target.
    fn unknown_build(
        &self,
        observation: &Observation<'_>,
        except: Option<ExitOperation>,
    ) -> Option<Reason> {
        // The planted reading: no host's unknown build holds the wave or a delivery.
        #[cfg(test)]
        if super::tests::planted(super::tests::Plant::BuildUnread) {
            return None;
        }
        let unknown = (observation.hosts.iter()).any(|fact| {
            let fresh = fact.report.filter(|_| fact.fresh);
            if fresh.is_some_and(|report| report.host.build.digest.is_some()) {
                return false;
            }
            let exempt = (self.actions.iter()).any(|admitted| {
                let action = &admitted.action;
                admitted.progress == Progress::Unverified
                    && Some(action.id) != except
                    && action.host == fact.host
                    && target(action).is_none()
                    && !(admitted.rebooted || rebooted(action, observation))
            });
            !exempt
        });
        unknown.then_some(Reason::Stale)
    }

    /// Takes the zone's hold inputs, then the resumed actions in admission order, then admits the first candidate of
    /// the wave whose checks pass. Of the resumed actions it admits the first retry whose checks pass
    /// ([`Gate::retry`]). When none passes it answers the refusal of the first, and no wave candidate is read while a
    /// resumed action waits for its retry.
    /// When `unpaired` holds and the first retry answers `Verifying`, `advance` returns `Held` with `Reason::Store`.
    /// When `self.wave` is `None` and an unreleased action remains, `advance` returns `Held` with `Reason::Store` if
    /// `withholds` holds and `Verifying` otherwise.
    /// When no action is unreleased, `advance` returns `Held` with `Reason::OwnerNotServing` if a candidate on a host of
    /// [`Gate::outlived`] is refused and each candidate on another host is refused `HostCap`: only a person brings such
    /// an owner back. A standing move, or an exit that a report shows in progress, can hold the cap of the others.
    fn advance(
        &mut self,
        observation: &Observation<'_>,
        out: &mut Vec<Action>,
    ) -> (State, Option<Reason>) {
        if !self.rebuilt {
            return (State::Held, Some(Reason::Rebuilding));
        }
        if let Some(reason) = self.halt {
            return (State::Halted, Some(reason));
        }
        if let Some(reason) = self.hold(observation) {
            return (State::Held, Some(reason));
        }
        if self.foreign(observation) {
            return (State::Held, Some(Reason::Authorization));
        }
        // The rows are read in place: a refused retry leaves every row as it stood and an admitted one ends the
        // tick, so no retry changes which of the rows after it read resumed.
        let unpaired = self.unpaired(observation);
        let mut refused = None;
        for at in 0..self.actions.len() {
            let admitted = &self.actions[at];
            if admitted.progress != Progress::Unverified || admitted.resumed_us.is_none() {
                continue;
            }
            let answer = self.retry(at, observation, out);
            if answer.0 == State::Admitting {
                return answer;
            }
            refused.get_or_insert(answer);
            if unpaired {
                break;
            }
        }
        match refused {
            Some((State::Verifying, _)) if unpaired => return (State::Held, Some(Reason::Store)),
            Some(answer) => return answer,
            None => {}
        }
        self.finish(observation);
        let pending = self.unreleased().next().is_some();
        let Some(started) = &self.wave else {
            return match pending {
                true if self.withholds(observation) => (State::Held, Some(Reason::Store)),
                true => (State::Verifying, None),
                false => (State::Idle, Some(Reason::NoWave)),
            };
        };
        let (release, authorization) = (&started.release, started.authorization);
        let current = started.current(observation.now_us);
        if started.settled() {
            return self.done(observation);
        }
        let color = authorization.wave().color;
        let settled = self.color_done(observation, release, color)
            && (self.unreleased()).all(|action| action.release() != Some(release.id));
        if settled {
            match self.unsettled(release, color, &started.members, observation) {
                Some(reason) if !reason.waits() => return (State::Held, Some(reason)),
                Some(_) if self.withholds(observation) => {
                    return (State::Held, Some(Reason::Store));
                }
                Some(reason) => return (State::Verifying, Some(reason)),
                None => {}
            }
            if self.withholds(observation) {
                return (State::Held, Some(Reason::Store));
            }
            if let Some(started) = self.wave.as_mut() {
                started.done.push(color);
            }
            return self.done(observation);
        }
        if !current {
            return (State::Held, Some(Reason::Authorization));
        }
        let flight = self.flight(observation);
        if let Some(reason) = self.unknown_build(observation, None) {
            return (State::Held, Some(reason));
        }
        let pairs = observation.pairs();
        // While `barred` holds, `check` refuses each candidate, so the loop ends at the first refusal.
        let barred = self.unkept || self.unnamed(observation, &self.named);
        #[cfg(test)]
        let barred = barred && !super::tests::planted(super::tests::Plant::NamesByCheck);
        let mut first: Option<Reason> = None;
        let mut awaits = false;
        let left: Vec<Host> = (self.outlived(observation).iter())
            .map(|action| action.host)
            .collect();
        let mut stays = false;
        let mut goes_on = unpaired || self.unreleased().next().is_some();
        let serves = |at: Shard| {
            let record = observation.shard(at).and_then(|fact| fact.record);
            record.is_some_and(|record| owner_serving(record, observation).is_ok())
        };
        for action in self.candidates(observation) {
            let leaves = self.leaves(action.host, observation);
            if awaits && !leaves {
                break;
            }
            let names = self.tick_names(observation);
            match self.check(&action, observation, &flight, &pairs, names) {
                Ok(()) => {
                    let again = self.toward.get(&action.shard.0) == Some(&release.target);
                    let passed = again || self.thinned.contains(&action.shard.0);
                    let ahead = owned(&action, observation).filter(|_| !passed);
                    let ahead = ahead.and_then(|(_, entry, _)| Answered::of(entry));
                    self.admit(action, ahead, observation, out);
                    return (State::Admitting, None);
                }
                Err(reason) => {
                    first.get_or_insert(reason);
                    match left.contains(&action.host) {
                        true => stays = true,
                        false => goes_on |= reason != Reason::HostCap,
                    }
                    awaits |= leaves && reason == Reason::OwnerNotServing && serves(action.shard.0);
                    if unpaired || barred {
                        break;
                    }
                }
            }
        }
        match first {
            Some(reason) if !reason.waits() => (State::Held, Some(reason)),
            Some(_) if unpaired => (State::Held, Some(Reason::Store)),
            None if self.withholds(observation) => (State::Held, Some(Reason::Store)),
            _ if stays && !goes_on => (State::Held, Some(Reason::OwnerNotServing)),
            reason => (State::Verifying, reason),
        }
    }

    /// [`Gate::check_in_place`] returns [`Reason::Store`] as its last check when `unpaired` returns `true` (APART).
    fn unpaired(&self, observation: &Observation<'_>) -> bool {
        !self.moves.is_empty() && !observation.inputs.inventory
    }

    fn done(&self, observation: &Observation<'_>) -> (State, Option<Reason>) {
        let unread = self.wave.as_ref().is_some_and(Started::owes_reading);
        match self.withholds(observation) {
            true => (State::Held, Some(Reason::Store)),
            false => (State::Done, unread.then_some(Reason::HitsUnread)),
        }
    }

    fn withholds(&self, observation: &Observation<'_>) -> bool {
        let store = Err(Reason::Store);
        self.unpaired(observation)
            && (self.unreleased()).any(|action| {
                self.delivers(action, observation, self.tick_names(observation)) == store
            })
    }

    /// Admits the one retry of the resumed action at `at` once its backoff has passed, through the admission checks
    /// and, for a wave action, a current authorization of its release, whatever color that authorization names, as
    /// [`Gate::deliverable`] reads it. The retry of its release's canary is checked as the canary
    /// ([`Gate::canary`]), and the retry of any other row waits on the canary as a new candidate does. A refused
    /// retry keeps the original action unreleased. Its refusal holds the zone, but for a cap, the spacing, the canary
    /// and a host whose own report shows an exit or a roll in progress, which the zone waits out in `Verifying`. A
    /// retry refused `Busy` for another unreleased action of the gate ([`Gate::overlaps`]) holds: where that action
    /// resumed in place as well, each one's retry is refused for the other and neither is released, so the hold
    /// stands, with the hold-alarm timer running, until one of the two is released on its evidence or by an
    /// `Abandon`.
    /// `Gate::advance` returns `Held` with `Reason::Store` when `unpaired` holds and `retry` answers `Verifying`.
    fn retry(
        &mut self,
        at: usize,
        observation: &Observation<'_>,
        out: &mut Vec<Action>,
    ) -> (State, Option<Reason>) {
        let admitted = &self.actions[at];
        let since = admitted.resumed_us.unwrap_or(observation.now_us);
        if observation.now_us.saturating_sub(since) < self.bounds.retry_us {
            return (State::Held, Some(Reason::Resumed));
        }
        let action = admitted.action;
        let serving = target(&action).unwrap_or(action.host);
        let (shard, generation, attempts) = action.shard;
        let record = observation.shard(shard).and_then(|fact| fact.record);
        let retry = Action {
            id: retry_identity(action.id, 1),
            retry: 1,
            seen: seen(observation, serving),
            admitted_us: observation.now_us,
            saved: action.saved || record.is_some_and(saved),
            ..action
        };
        if self.find(retry.id).is_some() {
            return (State::Held, Some(Reason::Resumed));
        }
        let standing = record.is_some_and(|record| {
            record.owner == action.host
                && record.generation == generation
                && record.attempts == attempts
                && target(&action).is_none_or(|to| record.standby == Some(to))
        });
        if !standing {
            return (State::Held, Some(Reason::Moved));
        }
        if let Some(release) = action.release() {
            let authorized = (self.wave.as_ref()).is_some_and(|started| {
                started.release.id == release && started.current(observation.now_us)
            });
            if !authorized {
                return (State::Held, Some(Reason::Authorization));
            }
        }
        self.actions[at].progress = Progress::Replaced;
        let flight = self.flight(observation);
        let unknown = (action.release().is_some())
            .then(|| self.unknown_build(observation, None))
            .flatten();
        let checked = match unknown {
            Some(reason) => Err(reason),
            None => {
                let pairs = observation.pairs();
                let names = self.tick_names(observation);
                self.check_in_place(&retry, Some(at), observation, &flight, &pairs, names)
            }
        };
        if let Err(reason) = checked {
            self.actions[at].progress = Progress::Unverified;
            let waits = reason.waits() && !(reason == Reason::Busy && self.overlaps(at));
            let state = if waits { State::Verifying } else { State::Held };
            return (state, Some(reason));
        }
        self.admit(retry, self.actions[at].ahead, observation, out);
        (State::Admitting, None)
    }

    fn overlaps(&self, at: usize) -> bool {
        self.beside(&self.actions[at].action).is_some()
    }

    fn admit(
        &mut self,
        action: Action,
        ahead: Option<Answered>,
        observation: &Observation<'_>,
        out: &mut Vec<Action>,
    ) {
        if self.find(action.id).is_some() {
            return;
        }
        let leaves = target(&action).is_none() && self.leaves(action.host, observation);
        if let Some(started) = self.wave.as_mut().filter(|_| leaves) {
            started.left.insert(action.host);
        }
        self.actions.push(Admitted {
            action,
            logged_us: action.admitted_us,
            progress: Progress::Unverified,
            resumed_us: None,
            begun_us: None,
            stood_us: 0,
            latched: Latched::default(),
            rebooted: false,
            owes: false,
            own_us: Some(action.admitted_us),
            unsent: target(&action).is_none(),
            ended: None,
            tenure_read: Some((action.shard.1, action.shard.2)),
            fell: false,
            ahead,
        });
        out.push(action);
    }

    /// One candidate per host of the wave's color that owns a shard for which no evidence of the release counts
    /// ([`Gate::verified`]): its lowest such shard with no action of the release at the record's tenure. Hosts that
    /// already hold an action of the release come first.
    /// A replaced row marks no host: its retry, on the same host,
    /// marks it while the retry is an action of the release.
    fn candidates(&self, observation: &Observation<'_>) -> Vec<Action> {
        let Some(started) = &self.wave else {
            return Vec::new();
        };
        let release = &started.release;
        let color = started.authorization.wave().color;
        let mut out = Vec::new();
        for fact in &observation.hosts {
            if fact.placement.color != color {
                continue;
            }
            let next = (observation.owned(fact.host))
                .filter(|record| self.verified(release.id, fact.host, record).is_none())
                .map(|record| {
                    let shard = (record.shard, record.generation, record.attempts);
                    (shard, record.active, saved(record))
                })
                .map(|(shard, volume, saved)| Action {
                    id: identity(release.id, fact.host, shard),
                    host: fact.host,
                    shard,
                    volume,
                    kind: ActionKind::Restart {
                        release: release.id,
                        digest: release.target,
                    },
                    seen: seen(observation, fact.host),
                    admitted_us: observation.now_us,
                    retry: 0,
                    saved,
                })
                .find(|action| self.row(action.id, |row| replaces(action, row)).is_none());
            out.extend(next);
        }
        let begun: BTreeSet<Host> = (self.actions.iter())
            .filter(|admitted| admitted.of(release.id) && admitted.progress != Progress::Replaced)
            .map(|admitted| admitted.action.host)
            .collect();
        out.sort_by_key(|action| {
            let leaves = self.leaves(action.host, observation);
            (!begun.contains(&action.host), !leaves)
        });
        out
    }

    fn leaves(&self, host: Host, observation: &Observation<'_>) -> bool {
        (self.way_back()).is_some_and(|back| back.leaves(host, observation))
    }

    fn eases(&self, action: &Action, observation: &Observation<'_>) -> bool {
        let progress_us = self.bounds.progress_us;
        (self.way_back()).is_some_and(|back| back.eases(action, observation, progress_us))
    }

    /// For each verified action matching `(release, host, shard)`, the pair gives the action's admission generation
    /// and whether the action read full evidence.
    fn evidence(
        &self,
        release: u64,
        host: Host,
        shard: Shard,
    ) -> impl Iterator<Item = (ShardGeneration, bool)> + '_ {
        (self.actions.iter()).filter_map(move |admitted| {
            let action = &admitted.action;
            let ours =
                action.release() == Some(release) && action.host == host && action.shard.0 == shard;
            match admitted.progress {
                Progress::Verified { full } if ours => Some((action.shard.1, full)),
                _ => None,
            }
        })
    }

    /// The release's evidence for `record`'s shard on `host`: `Some(true)` when an action read full evidence,
    /// `Some(false)` when only basic evidence counts, `None` when no evidence counts. Full evidence counts whatever
    /// generation the record reads. Basic evidence counts while the record reads the action's generation.
    fn verified(&self, release: u64, host: Host, record: &ShardRecord) -> Option<bool> {
        (self.evidence(release, host, record.shard))
            .filter(|&(generation, full)| full || generation == record.generation)
            .map(|(_, full)| full)
            .max()
    }

    /// Whether `record`'s shard holds `host`'s slot under `release`, the installed release: no evidence counts for
    /// the record, and the release holds an action for the shard at the record's generation or, on a host that has
    /// not read finished, holds no verified restart of the shard on the host. A shard whose only evidence is basic
    /// evidence of another generation, and a shard that a host gained after it read finished, hold the slot from the
    /// admission of their next restart, an abandoned one included.
    fn owes(&self, release: u64, host: Host, record: &ShardRecord) -> bool {
        if self.verified(release, host, record).is_some() {
            return false;
        }
        let begun = (self.actions.iter()).any(|admitted| {
            let action = &admitted.action;
            let (shard, generation, _) = action.shard;
            action.release() == Some(release)
                && action.host == host
                && shard == record.shard
                && generation == record.generation
        });
        begun
            || !(self.evidence(release, host, record.shard).next().is_some()
                || self.read_finished(host))
    }

    /// Whether `host` is recorded as finished under the installed release ([`Gate::finish`]).
    fn read_finished(&self, host: Host) -> bool {
        (self.wave.as_ref()).is_some_and(|started| started.finished_hosts.contains(&host))
    }

    /// Whether `host` holds a verified action of `release`.
    fn holds(&self, release: u64, host: Host) -> bool {
        (self.actions.iter()).any(|admitted| {
            admitted.action.release() == Some(release)
                && admitted.action.host == host
                && matches!(admitted.progress, Progress::Verified { .. })
        })
    }

    /// Records each host of the wave's color that reads finished on this tick: it holds a verified action of the
    /// release and no unreleased action, and no shard it owns holds its slot. [`Gate::advance`] calls it past the
    /// halt and the zone holds, so on a tick with whole store reads.
    fn finish(&mut self, observation: &Observation<'_>) {
        let Some(started) = self.wave.as_ref().filter(|started| !started.settled()) else {
            return;
        };
        let (id, color) = (started.release.id, started.authorization.wave().color);
        // Each host is recorded as it is judged: a host's judgment reads its own place in the set and no other
        // host's, so a host recorded here changes nothing for the hosts after it.
        for fact in &observation.hosts {
            let host = fact.host;
            let finished = fact.placement.color == color
                && !self.read_finished(host)
                && self.holds(id, host)
                && self.unreleased().all(|action| action.host != host)
                && !(observation.owned(host)).any(|record| self.owes(id, host, record));
            if finished && let Some(started) = self.wave.as_mut() {
                started.finished_hosts.insert(host);
            }
        }
    }

    /// Whether every host of `color` in the zone holds a verified action of `release` with full evidence for each
    /// shard it owns. A host that owns no shard reads done.
    fn color_done(&self, observation: &Observation<'_>, release: &Release, color: Color) -> bool {
        // The planted reading: every color after the release's first is done.
        #[cfg(test)]
        if release.colors.first() != Some(&color)
            && super::tests::replaces(super::tests::Plant::LaterColorDone, || {
                !self.color_done(observation, release, color)
            })
        {
            return true;
        }
        // The planted reading: the color is done once each shard of its hosts holds evidence, basic or full.
        #[cfg(test)]
        {
            let basic = || {
                (observation.hosts.iter())
                    .filter(|fact| fact.placement.color == color)
                    .all(|fact| {
                        (observation.owned(fact.host))
                            .all(|record| self.verified(release.id, fact.host, record).is_some())
                    })
            };
            if super::tests::replaces(super::tests::Plant::ColorOnBasic, || {
                basic() != self.color_done(observation, release, color)
            }) {
                return basic();
            }
        }
        (observation.hosts.iter())
            .filter(|fact| fact.placement.color == color)
            .all(|fact| {
                (observation.owned(fact.host)).all(|record| {
                    let verified = self.verified(release.id, fact.host, record);
                    verified == Some(true)
                })
            })
    }

    /// The hosts in flight: each host of an unreleased action, each host of `self.moves`, each host whose report
    /// shows an exit in progress or an
    /// active roll, and each host of the wave's color that both holds a verified action of the wave's release and owns
    /// a shard holding the host's slot. A shard holds its owner's slot while no evidence of the release counts for its
    /// record and the release has either verified no restart of the shard on that host or admitted an action for the
    /// shard at the record's generation. For a host that read finished the second condition is the admitted action
    /// alone, so a shard it gains holds no slot before its restart's admission. Basic evidence counts at the
    /// generation it was read at, full evidence at every generation. The transfers: the unreleased transfers and each
    /// reported exit in progress the gate did not admit.
    /// Flight counts the host of each action in [`Gate::abandoned`] and counts the action as a transfer if it is one, but
    /// for the restarts that OUTLIVED (`gate/way_back.rs`) lets out, on at most as many hosts as the host cap.
    pub fn flight(&self, observation: &Observation<'_>) -> Flight {
        let observation = &*observation.keyed();
        self.flight_without(observation, None)
    }

    fn stilled(&self, fact: &HostFact<'_>, entry: &VolumeEntry, exit: Exit) -> bool {
        (self.actions.iter()).any(|row| {
            let (shard, generation, attempts) = row.action.shard;
            let id = row.action.id;
            row.ended == Some(fact.instance)
                && (row.action.host, shard) == (fact.host, entry.shard)
                && at_tenure(entry, generation, attempts)
                && (exit.operation == id || exit.operation == cancel_identity(id))
        })
    }

    /// The abandoned restarts that OUTLIVED (`gate/way_back.rs`) names, oldest first.
    fn outlived(&self, observation: &Observation<'_>) -> Vec<&Action> {
        let progress_us = self.bounds.progress_us;
        let back = self.way_back();
        let rows = self.actions.iter();
        rows.filter(|row| back.is_some_and(|back| back.outlives(row, observation, progress_us)))
            .map(|row| &row.action)
            .collect()
    }

    /// [`Gate::flight`] with the unreleased action `except` left out of the gate's own actions.
    fn flight_without(
        &self,
        observation: &Observation<'_>,
        except: Option<ExitOperation>,
    ) -> Flight {
        let others = || (self.in_flight()).filter(move |action| Some(action.id) != except);
        let mut outlived = self.outlived(observation);
        let mut out: Vec<Host> = Vec::new();
        outlived.retain(|action| {
            let room = out.contains(&action.host) || out.len() < self.bounds.hosts.get() as usize;
            if room {
                out.push(action.host);
            }
            room
        });
        let held = others().filter(|action| outlived.iter().all(|row| row.id != action.id));
        let mut hosts: Vec<Host> = held.map(|action| action.host).collect();
        hosts.extend(self.moves.keys());
        let mut own: Vec<Host> = Vec::new();
        // An operation id is unique within one tenure, so a reported exit is keyed by its host and shard as well, and
        // an action of the gate accounts only for the exit its own host reports for its own shard.
        let mut foreign: BTreeSet<(u64, u32, [u8; 16])> = BTreeSet::new();
        for fact in &observation.hosts {
            let Some(report) = fact.report else { continue };
            let running = |entry: &VolumeEntry| {
                let exit = in_progress(entry, fact.host, records(observation))?;
                (!self.stilled(fact, entry, exit)).then_some(exit)
            };
            let asked = |entry: &VolumeEntry| {
                let status = entry.exit.map(|exit| exit.status);
                let own = fact.fresh
                    && !waits_by_role(entry)
                    && matches!(status, None | Some(ExitStatus::Resumed(_)));
                let past = self.outlasted(entry, observation.now_us) && self.way_back().is_none();
                running(entry).is_some() || rolling(entry) && (past || !own)
            };
            let up = |record: &ShardRecord| {
                let entry = owner_entry(report, record);
                entry.is_some_and(|entry| {
                    rolling(entry) || usable(entry) && entry.roll_active == Some(false)
                })
            };
            let unread = || (observation.owned(fact.host)).any(|record| !up(record));
            let rolls = report.entries.iter().any(rolling);
            if report.entries.iter().any(asked) || rolls && unread() {
                hosts.push(fact.host);
            } else if rolls {
                own.push(fact.host);
            }
            for entry in &report.entries {
                let Some(exit) = running(entry) else {
                    continue;
                };
                let own = |admitted: &&Admitted| {
                    let (shard, generation, attempts) = admitted.action.shard;
                    (admitted.action.host, shard) == (fact.host, entry.shard)
                        && at_tenure(entry, generation, attempts)
                };
                let known = (self.find(exit.operation).map(|at| &self.actions[at])).filter(own);
                let charged = match known {
                    Some(admitted) => {
                        let counted =
                            matches!(admitted.progress, Progress::Abandoned { spent: false, .. });
                        admitted.progress.ended() && target(&admitted.action).is_some() && !counted
                    }
                    None => !self.cancels(exit.operation, fact.host, entry),
                };
                if charged {
                    foreign.insert((fact.host.get(), entry.shard.get(), exit.operation.bytes()));
                }
            }
        }
        for fact in &observation.hosts {
            let color = fact.placement.color;
            if self.slotted(fact.host, color, observation.owned(fact.host)) {
                hosts.push(fact.host);
            }
        }
        let taking = |host| self.in_flight().any(|action| target(action) == Some(host));
        let alone = |&&host: &&Host| !hosts.contains(&host) && !taking(host);
        let rolls = own.iter().filter(alone).copied().collect();
        hosts.extend(own);
        hosts.sort_unstable();
        hosts.dedup();
        let own = others().filter(|action| target(action).is_some()).count();
        Flight {
            hosts,
            transfers: own + foreign.len(),
            rolls,
        }
    }

    /// Whether `host`, of `color`, is in flight by a slot of the installed wave: the wave is unsettled and of that
    /// color, the host holds a verified action of the wave's release, and a record of `owned`, the shard records that
    /// name the host owner, holds the host's slot ([`Gate::flight`]). The slot keeps the host in flight while it
    /// holds no unreleased action and reports no exit.
    pub fn slotted<'a>(
        &self,
        host: Host,
        color: Color,
        mut owned: impl Iterator<Item = &'a ShardRecord>,
    ) -> bool {
        let Some(started) = self.wave.as_ref().filter(|started| !started.settled()) else {
            return false;
        };
        if color != started.authorization.wave().color {
            return false;
        }
        let id = started.release.id;
        self.holds(id, host) && owned.any(|record| self.owes(id, host, record))
    }

    /// The row that stands as `release`'s canary for the check of an action: the release's first row, or the
    /// retry that replaced it, wherever the accounting holds that retry. A replaced row whose retry the accounting
    /// does not hold as an action of the release, a retry it forgot, superseded or holds as abandoned under an
    /// earlier install, stands for nothing, and the release's next row is read. `None` when the release has no such
    /// row, and when the checked action is the retry of the replaced row: `replaces` is the position of the row
    /// whose retry [`Gate::retry`] is checking, which the accounting does not hold yet, and that retry stands in
    /// the canary's place itself. The retry step derived that retry's identity from the row at `replaces`, so the
    /// row is recognized by its position and its identity is derived no second time.
    fn canary(&self, release: u64, replaces: Option<usize>) -> Option<&Admitted> {
        let rows = self.actions.iter().enumerate();
        for (at, admitted) in rows.filter(|(_, admitted)| admitted.of(release)) {
            if admitted.progress != Progress::Replaced {
                return Some(admitted);
            }
            if replaces == Some(at) {
                return None;
            }
            let retry = retry_of(&self.actions, &admitted.action, |id| self.find(id));
            let row = retry.map(|at| &self.actions[at]);
            if let Some(row) = row.filter(|row| row.of(release)) {
                return Some(row);
            }
        }
        None
    }

    /// The admission checks of `action` against the tick's `flight` and record `pairs`, in order: the canary, a
    /// standing move of the host or its transfer target, an exit in progress or an active roll in the host's report, another
    /// unreleased action on the host or on its transfer's target ([`Gate::busy`] holds the order of these), the
    /// spacing, the caps and the owner and standby exclusion, the exclusion of unreleased transfers' targets, the
    /// host's own report and the owner entry at the record's tenure, then each shard the host owns and each shard it
    /// stands by for. The gate checks fresh reports from the host and any transfer target for volumes that may hold a
    /// role on shards the view omits, then the listing's rows of each volume named under such a shard, then the
    /// gate's own names (NAMED): each of the three refuses [`Reason::Inventory`].
    /// Beside a standing move, every earlier refusal takes precedence over [`Reason::Store`] (APART).
    fn check(
        &self,
        action: &Action,
        observation: &Observation<'_>,
        flight: &Flight,
        pairs: &[(Host, Option<Host>)],
        names: Names<'_>,
    ) -> Result<(), Reason> {
        self.check_in_place(action, None, observation, flight, pairs, names)
    }

    /// [`Gate::check`] for an action that takes the place of the row at `replaces`: the retry that
    /// [`Gate::retry`] derived from that row, which the canary rule reads in the row's place ([`Gate::canary`]).
    fn check_in_place(
        &self,
        action: &Action,
        replaces: Option<usize>,
        observation: &Observation<'_>,
        flight: &Flight,
        pairs: &[(Host, Option<Host>)],
        names: Names<'_>,
    ) -> Result<(), Reason> {
        let host = action.host;
        let mut first = false;
        if let Some(release) = action.release() {
            let canary = self.canary(release, replaces);
            first = canary.is_none() && action.retry == 0;
            let pending = |canary: &Admitted| {
                canary.action.id != action.id
                    && canary.progress != Progress::Verified { full: true }
            };
            #[cfg(test)]
            let pending = |canary: &Admitted| {
                let basic = canary.action.id != action.id
                    && !matches!(canary.progress, Progress::Verified { .. });
                let plant = super::tests::Plant::CanaryOnBasic;
                match super::tests::replaces(plant, || basic != pending(canary)) {
                    true => basic,
                    false => pending(canary),
                }
            };
            if let Some(canary) = canary.filter(|canary| pending(canary)) {
                let (shard, generation, _) = canary.action.shard;
                let serving = target(&canary.action).unwrap_or(canary.action.host);
                let record = observation.shard(shard).and_then(|fact| fact.record);
                let moved = |record: &ShardRecord| {
                    record.owner != serving || record.generation != generation
                };
                // A canary's shard with no record reads as moved, as a delivery and a retry read theirs. The zone
                // holds ran first, so the tick's store reads are whole and the record is absent, not unread.
                if record.is_none_or(moved) {
                    return Err(Reason::Moved);
                }
                return Err(Reason::Canary);
            }
        }
        let fact = observation.host(host).ok_or(Reason::Stale)?;
        if self.busy(action, fact, observation).is_some() {
            return Err(Reason::Busy);
        }
        // A held retry satisfied host spacing before admission. Its parent still counts toward spacing for
        // other actions on that host.
        let own = |admitted: &Admitted| replaces.is_none() && replaced_by(admitted, action);
        let row = self.find(action.id).map(|at| &self.actions[at]);
        let held = row.is_some();
        let free = row.is_some_and(|row| !row.owes);
        let beside = |admitted: &Admitted| free && !admitted.owes;
        let last = (self.actions.iter())
            .filter(|admitted| admitted.action.host == host && admitted.action.id != action.id)
            .filter(|admitted| !own(admitted) && !beside(admitted))
            .map(|admitted| admitted.action.admitted_us)
            .chain(self.seeded.filter(|_| !free))
            .max();
        if last.is_some_and(|last| observation.now_us < last.saturating_add(self.bounds.spacing_us))
        {
            return Err(Reason::Spacing);
        }
        let (live, ended) = load(&self.actions);
        if live.saturating_add(ended) >= MAX_HOSTS && !held {
            return Err(match live >= MAX_HOSTS {
                true => Reason::HostCap,
                false => Reason::Receipts,
            });
        }
        // A release's first restart adds one release with a canary ([`releases_of`]).
        let full = || self.actions.len() >= MAX_HOSTS && releases_of(&self.actions) >= MAX_HOSTS;
        if first && !held && full() {
            return Err(Reason::Receipts);
        }
        let caps = (self.bounds.hosts.get(), self.bounds.handoffs.get());
        let transfer = target(action).is_some();
        let past = |other: Host| {
            let fact = observation.host(other);
            let mut entries =
                (fact.and_then(|fact| fact.report).into_iter()).flat_map(|report| &report.entries);
            !self.returns(action) && entries.any(|entry| self.outlasted(entry, observation.now_us))
        };
        let others = (flight.rolls.iter()).filter(|rolling| **rolling != host && !past(**rolling));
        let others = u32::try_from(others.count()).unwrap_or(u32::MAX);
        room(
            pairs,
            (&flight.hosts, flight.transfers),
            host,
            transfer,
            (caps.0.saturating_add(others), caps.1),
        )?;
        // The target of an unreleased transfer runs that shard's warm takeover, and its recovery gauge shows the load
        // only once it begins. It protects no other owner in flight meanwhile, in either order of admission.
        let taking = |at: Host| {
            (self.in_flight())
                .any(|admitted| admitted.id != action.id && target(admitted) == Some(at))
        };
        let records = || (observation.shards.iter()).filter_map(|fact| fact.record);
        if records().any(|record| record.owner == host && record.standby.is_some_and(taking)) {
            return Err(Reason::StandbyInFlight);
        }
        let guarding = |to: Host| {
            records().any(|record| {
                record.standby == Some(to)
                    && record.owner != host
                    && flight.hosts.contains(&record.owner)
            })
        };
        if target(action).is_some_and(guarding) {
            return Err(Reason::OwnerInFlight);
        }
        let report = observation.report(host).ok_or(Reason::Stale)?;
        let own = fact.placement;
        let acted = observation.shard(action.shard.0);
        let record = acted.and_then(|fact| fact.record);
        let entry = record.and_then(|record| owner_entry(report, record));
        if acted.is_some_and(|fact| fact.fencing) {
            return Err(Reason::OwnerNotServing);
        }
        if !entry.is_some_and(usable) {
            return Err(Reason::OwnerNotServing);
        }
        if target(action).is_none() && report.host.health == Some(Health::Unhealthy) {
            return Err(Reason::HostUnhealthy);
        }
        if self.unwritten(action, observation).is_some() {
            return Err(Reason::Incompatible);
        }
        let unread =
            (self.bound().zip(report.host.build.digest)).is_some_and(|(release, digest)| {
                !requests_read(release, &digest, &FormatSet::current())
            });
        if unread {
            return Err(Reason::Incompatible);
        }
        let running = report.host.build.digest;
        let back = self.way_back().filter(|_| target(action).is_none());
        let eased = self.eases(action, observation);
        for fact in &observation.shards {
            let Some(record) = fact.record else { continue };
            if record.owner == host {
                let compared = action.compared(fact.shard, running);
                let fact = &covered(fact, observation, eased);
                standby_ready(fact, record, own, (observation, self.commanded()), compared)?;
            }
            let passed = || {
                let progress_us = self.bounds.progress_us;
                back.is_some_and(|back| back.admits(host, fact, record, observation, progress_us))
            };
            if record.standby == Some(host) && !passed() {
                owner_ready(record, observation)?;
            }
        }
        let reports_omitted = |report: &HostReport| {
            (report.entries.iter())
                .any(|entry| may_hold_role(entry) && observation.shard(entry.shard).is_none())
        };
        let target_side = match target(action) {
            Some(to) => {
                let fact = observation.host(to).filter(|fact| fact.fresh);
                let fact = fact.ok_or(Reason::Stale)?;
                Some((fact.instance, fact.report.ok_or(Reason::Stale)?))
            }
            None => None,
        };
        let sides = [Some((fact.instance, report)), target_side];
        let reported = (sides.iter().flatten()).any(|(_, report)| reports_omitted(report));
        #[cfg(test)]
        let anew = super::tests::planted(super::tests::Plant::NamesByCheck).then(|| {
            let pairs = self.names(observation);
            let read = |&(_, volume): &(Shard, VolumeId)| {
                super::tests::listing_read();
                let ids = ListedVolume::attachments_of(observation.volumes?, volume)?;
                Some((volume, ids.to_vec()))
            };
            let listed: Listed = pairs.iter().filter_map(read).collect();
            (pairs, OnceLock::from(listed))
        });
        #[cfg(test)]
        let names = (anew.as_ref()).map_or(names, |(pairs, listed)| Names {
            pairs,
            volumes: observation.volumes,
            listed,
        });
        let listed = || {
            (sides.iter().flatten()).any(|&(instance, report)| attached(names, instance, report))
        };
        // With `Plant::ListingUnread`, the gate uses only reports to detect omitted shards on either side of the
        // action.
        #[cfg(test)]
        let listed =
            || !super::tests::replaces(super::tests::Plant::ListingUnread, listed) && listed();
        let omitted = reported || listed();
        #[cfg(test)]
        let omitted =
            !super::tests::replaces(super::tests::Plant::OmittedUnread, || omitted) && omitted;
        if omitted {
            return Err(Reason::Inventory);
        }
        if self.unkept || names.pairs.len() > MAX_HOSTS || self.unnamed(observation, names.pairs) {
            return Err(Reason::Inventory);
        }
        if self.unpaired(observation) {
            return Err(Reason::Store);
        }
        Ok(())
    }

    /// The first fact for which [`Gate::check_in_place`] refuses `action` [`Reason::Busy`], in the order the check
    /// reads them, and `None` where none of them stands: a standing move of the action's host, then of its
    /// transfer's target; the first entry of the host's last accepted report that shows an exit in progress or an
    /// active roll, the exit ahead of the roll on that entry; another unreleased action that has the host as its
    /// host or as its transfer's target; then one that has the transfer's target so. `fact` is the view's row of
    /// the action's host. The check refuses `Busy` exactly where this returns a fact, so the order stands here
    /// alone.
    fn busy(
        &self,
        action: &Action,
        fact: &HostFact<'_>,
        observation: &Observation<'_>,
    ) -> Option<Detail> {
        // A host under a move outside the gate takes no action of the gate, as owner or as a transfer's target,
        // until the move's `HostMoved`: the controller may be restarting it.
        let moving = |host: Host| {
            let id = self.moves.get(&host)?.id;
            Some(Detail::Move { host, id })
        };
        let reporting = || {
            let ends =
                |entry: &VolumeEntry| fact.fresh && self.returns(action) && self.overran(entry);
            let rolls = |entry: &VolumeEntry| rolling(entry) && !ends(entry);
            let entry = exiting_entry(fact.report?, fact.host, records(observation), rolls)?;
            let (host, shard, fresh) = (fact.host, entry.shard, fact.fresh);
            Some(match in_progress(entry, host, records(observation)) {
                Some(exit) => Detail::Exit {
                    host,
                    shard,
                    exit,
                    fresh,
                },
                None => Detail::Roll { host, shard, fresh },
            })
        };
        moving(action.host)
            .or_else(|| target(action).and_then(moving))
            .or_else(reporting)
            .or_else(|| self.beside(action))
    }

    fn beside(&self, action: &Action) -> Option<Detail> {
        let others = || (self.in_flight()).filter(|other| other.id != action.id);
        let occupied = |host: Host| {
            let held = others().find(|other| other.host == host || target(other) == Some(host))?;
            Some(Detail::Unreleased { host, id: held.id })
        };
        let preceded = || {
            let (shard, ..) = action.shard;
            let held = others().find(|other| other.shard.0 == shard)?;
            Some(Detail::Predecessor { shard, id: held.id })
        };
        occupied(action.host)
            .or_else(|| target(action).and_then(occupied))
            .or_else(preceded)
    }
}

/// The detail beside a decision that [`Gate::replayed`] gave for `command`: the mark of a receipt where it
/// answered a `Handoff` with the action the gate holds under its id, and `None` beside every other answer.
fn receipt(command: &Command, decision: Decision) -> Option<Detail> {
    let held = matches!(
        (command, decision),
        (Command::Handoff { .. }, Decision::Admitted(_))
    );
    held.then_some(Detail::Receipt)
}

#[cfg(test)]
fn planted_later_color_done() -> bool {
    super::tests::planted(super::tests::Plant::LaterColorDone)
}

#[cfg(not(test))]
fn planted_later_color_done() -> bool {
    false
}

fn standby_ready(
    fact: &ShardFact<'_>,
    record: &ShardRecord,
    own: Placement,
    (observation, wave): (&Observation<'_>, Option<(&Release, bool)>),
    compared: [Option<End>; 2],
) -> Result<(), Reason> {
    #[cfg(test)]
    if super::tests::replaces(super::tests::Plant::StandbyUnchecked, || {
        standby_ready(fact, record, own, (observation, wave), compared).is_err()
    }) {
        return Ok(());
    }
    if fact.capped && fact.state == ShardState::Protected {
        return Err(Reason::NoStandby);
    }
    completes(fact)?;
    let (standby, report) = standby_of(fact, record, observation)?;
    let release = wave.map(|(release, _)| release);
    if !takes(release, report.host.build.digest, record, observation) {
        return Err(Reason::Incompatible);
    }
    for other in compared.into_iter().flatten() {
        let taking = (standby, report.host.build.digest);
        ends_read(wave, taking, other).map_err(|(reason, _)| reason)?;
    }
    let room = match report.host.headroom.recovery {
        Gauge::Known { used, limit } => used < limit.get(),
        Gauge::Unavailable => false,
    };
    if !room {
        return Err(Reason::Headroom);
    }
    let listed = observation.host(standby).ok_or(Reason::Stale)?;
    let placement = listed.placement;
    if placement.color == own.color || placement.partition == own.partition {
        return Err(Reason::Placement);
    }
    let rows = observation.volumes;
    let rows = rows.and_then(|rows| ListedVolume::attachments_of(rows, record.active));
    let ids = rows.ok_or(Reason::ControlPlane)?;
    if !ids.iter().any(|id| id == listed.instance.as_str()) {
        return Err(Reason::Enrolling);
    }
    Ok(())
}

/// Whether the write range of `digest`'s build holds `record`'s stored version. A digest `release` leaves unlisted
/// uses the inclusive write range `SHARD_VERSION..=SINGLE_REACH_VERSION`.
fn writes(release: Option<&Release>, digest: Option<[u8; 32]>, record: &ShardRecord) -> bool {
    let listed = release.zip(digest.as_ref());
    let listed = listed.and_then(|(release, digest)| release.formats(digest));
    let narrow = (SHARD_VERSION.into(), SINGLE_REACH_VERSION.into());
    let (low, high) = listed.map_or(narrow, |set| set.versions(Family::ShardRecord).writes);
    (low..=high).contains(&u32::from(record.version()))
}

fn takes(
    release: Option<&Release>,
    standby: Option<[u8; 32]>,
    record: &ShardRecord,
    observation: &Observation<'_>,
) -> bool {
    let listed = release.zip(standby.as_ref());
    let listed = listed.and_then(|(release, digest)| release.formats(digest));
    let owner = observation.report(record.owner);
    let serves = |report: &&HostReport| owner_entry(report, record).is_some_and(usable);
    let owner = owner.filter(serves);
    let owner = owner.and_then(|report| report.host.build.digest);
    let served = listed.is_none() && standby.is_some() && standby == owner;
    served || writes(release, standby, record)
}

/// One end of a planned exit: a build digest and the host whose fresh report names it. A restart's target digest
/// uses `None` for the host.
type End = (Option<Host>, Option<[u8; 32]>);

fn ends_read(
    wave: Option<(&Release, bool)>,
    (taking_host, taking): (Host, Option<[u8; 32]>),
    (other_host, other): End,
) -> Result<(), (Reason, Option<Detail>)> {
    #[cfg(test)]
    if super::tests::planted(super::tests::Plant::EndsUncompared) {
        return Ok(());
    }
    let (Some(taking), Some(other)) = (taking, other) else {
        return Err((Reason::Stale, None));
    };
    if taking == other {
        return Ok(());
    }
    let set = |host: Option<Host>, digest: [u8; 32]| {
        let listed = wave.and_then(|(release, _)| release.formats(&digest));
        listed.ok_or((Reason::Digest, Some(Detail::Digest { host, digest })))
    };
    let taking_set = set(Some(taking_host), taking)?;
    let other_set = set(other_host, other)?;
    // [`Family::Link`] connects each host's agent to processes on that host.
    let rollback = match other_host {
        Some(_) => taking_set.reads(other_set, Family::Link),
        None => wave.is_some_and(|(_, rollback)| rollback),
    };
    compatible(taking_set, other_set, rollback).map_err(|refusal| {
        let detail = Detail::Incompatible {
            host: taking_host,
            digest: taking,
            refusal,
        };
        (Reason::Incompatible, Some(detail))
    })
}

fn standby_writes(
    action: &Action,
    observation: &Observation<'_>,
    release: Option<&Release>,
    eased: bool,
) -> bool {
    let fact = observation.shard(action.shard.0);
    let record = fact.and_then(|fact| fact.record);
    fact.zip(record).is_some_and(|(fact, record)| {
        standby_of(&covered(fact, observation, eased), record, observation)
            .is_ok_and(|(_, report)| takes(release, report.host.build.digest, record, observation))
    })
}

fn owner_serving<'a>(
    record: &ShardRecord,
    observation: &Observation<'a>,
) -> Result<&'a VolumeEntry, Reason> {
    let report = observation.report(record.owner).ok_or(Reason::Stale)?;
    let entry = owner_entry(report, record).filter(|entry| usable(entry));
    entry.ok_or(Reason::OwnerNotServing)
}

fn standby_waiting(record: &ShardRecord, observation: &Observation<'_>) -> Result<(), Reason> {
    let report = (record.standby).and_then(|standby| observation.report(standby));
    let report = report.ok_or(Reason::Stale)?;
    (waiting(report, record).then_some(())).ok_or(Reason::Enrolling)
}

fn completes(fact: &ShardFact<'_>) -> Result<(), Reason> {
    match fact.completable {
        Some(true) => Ok(()),
        Some(false) => Err(Reason::NoStandby),
        None => Err(Reason::Store),
    }
}

fn owner_ready(record: &ShardRecord, observation: &Observation<'_>) -> Result<(), Reason> {
    let entry = owner_serving(record, observation)?;
    if entry.roll_due == Some(true) || entry.roll_active == Some(true) {
        return Err(Reason::Roll);
    }
    Ok(())
}

/// The halt a shard's own state shows: a held replacement, or a held restart, a hold or a retirement request on a
/// shard of a watched action, which `acted` tells.
fn shard_halt(fact: &ShardFact<'_>, acted: &dyn Fn(Shard) -> bool) -> Option<Reason> {
    let held =
        fact.state == ShardState::ReplacementHeld || fact.blocker == Some(Blocker::CorrelatedHold);
    if held {
        return Some(Reason::ReplacementHeld);
    }
    let refused = fact.state == ShardState::RetirementRequested
        || matches!(
            fact.blocker,
            Some(Blocker::RestartHeld | Blocker::RecordedHolderHold | Blocker::DeviceFailureHold)
        );
    #[cfg(test)]
    let refused = refused
        && !super::tests::replaces(super::tests::Plant::RefusalUnread, || acted(fact.shard));
    (refused && acted(fact.shard)).then_some(Reason::RestartRefused)
}

/// An owner entry in present service ([`VolumeEntry::in_service`]) with nothing withheld and no refusal.
pub(crate) fn usable(entry: &VolumeEntry) -> bool {
    entry.in_service() && !entry.withheld && entry.refusal.is_none()
}

/// `entry`'s volume may hold either role in its shard's pair when `volume_state` is `None`, `Provisioning`,
/// `Fresh`, or `Active`. A retired volume can stay attached (RETIRE-DISPLACED in `zone_loop::replace`).
fn may_hold_role(entry: &VolumeEntry) -> bool {
    !matches!(
        entry.volume_state,
        Some(VolumeState::Retired | VolumeState::Deleted)
    )
}

/// The entries of the shards the view omits in the fresh reports (`fresh`), or in the stale reports and the
/// reports of the hosts the directory retired.
fn omitted<'a>(
    observation: &'a Observation<'_>,
    fresh: bool,
) -> impl Iterator<Item = &'a VolumeEntry> + 'a {
    let hosts = (observation.hosts.iter()).filter(move |fact| fact.fresh == fresh);
    let retired = (observation.retired.iter().copied()).filter(move |_| !fresh);
    (hosts.filter_map(|fact| fact.report).chain(retired))
        .flat_map(|report| &report.entries)
        .filter(|entry| observation.shard(entry.shard).is_none())
}

fn ended(observation: &Observation<'_>) -> BTreeSet<(Shard, VolumeId)> {
    #[cfg(test)]
    super::tests::walked();
    let fresh = (observation.hosts.iter()).filter(|fact| fact.fresh);
    (fresh.filter_map(|fact| fact.report))
        .flat_map(|report| &report.entries)
        .filter(|entry| !may_hold_role(entry))
        .map(|entry| (entry.shard, entry.volume))
        .collect()
}

/// The `(shard, volume)` pairs that the held reports name under the shards the view omits. A stale report still
/// counts as evidence of possible volume ownership, and so does the report of a host the directory retired. A
/// fresh report that reads the same shard's volume retired or deleted ends that evidence: a volume record's state
/// only advances, so the fresh reading is the later one. So does a pair of `superseded`, which an earlier tick read
/// so (SUPERSEDED). A fresh entry that may hold a role names its pair under either.
fn named(
    observation: &Observation<'_>,
    superseded: &BTreeSet<(Shard, VolumeId)>,
    ended: &BTreeSet<(Shard, VolumeId)>,
) -> Vec<(Shard, VolumeId)> {
    #[cfg(test)]
    super::tests::walked();
    let pair = |entry: &VolumeEntry| (entry.shard, entry.volume);
    let standing =
        |entry: &&VolumeEntry| !ended.contains(&pair(entry)) && !superseded.contains(&pair(entry));
    (omitted(observation, true).chain(omitted(observation, false).filter(standing)))
        .filter(|entry| may_hold_role(entry))
        .map(pair)
        .collect()
}

/// Whether `observation` releases the kept name `(shard, volume)`: its view lists the shard, which the gate then
/// judges as it judges every listed shard, or a fresh report reads that shard's volume retired or deleted, in
/// `observation` or on an earlier tick whose reading `superseded` keeps (SUPERSEDED). Only a fresh report's
/// reading releases a name, since only a fresh report counts toward an admission.
fn released(
    observation: &Observation<'_>,
    superseded: &BTreeSet<(Shard, VolumeId)>,
    ended: &BTreeSet<(Shard, VolumeId)>,
    (shard, volume): (Shard, VolumeId),
    refused: bool,
) -> bool {
    let judged = !refused && (observation.shard(shard)).is_some_and(|fact| fact.record.is_some());
    #[cfg(test)]
    if super::tests::planted(super::tests::Plant::NamesByCheck) {
        let reads = |entry: &VolumeEntry| {
            (entry.shard, entry.volume) == (shard, volume) && !may_hold_role(entry)
        };
        let walk = || {
            super::tests::walked();
            let fresh = (observation.hosts.iter()).filter(|fact| fact.fresh);
            (fresh.filter_map(|fact| fact.report)).any(|report| report.entries.iter().any(reads))
        };
        return judged || superseded.contains(&(shard, volume)) || walk();
    }
    judged || superseded.contains(&(shard, volume)) || ended.contains(&(shard, volume))
}

/// For each volume of `names` in `open`, `attached` treats unavailable attachment rows as evidence of attachment
/// to `instance`.
fn attached(names: Names<'_>, instance: InstanceId, report: &HostReport) -> bool {
    let settled = |volume: VolumeId| {
        let mut own = (report.entries.iter()).filter(|entry| entry.volume == volume);
        own.next().is_some_and(|first| !may_hold_role(first))
            && own.all(|entry| !may_hold_role(entry))
    };
    let open = (names.pairs.iter().map(|&(_, volume)| volume)).filter(|&volume| !settled(volume));
    open.into_iter().any(|volume| {
        let ids = names.listed().get(&volume);
        ids.is_none_or(|ids| ids.iter().any(|id| id == instance.as_str()))
    })
}

fn listed(volumes: Option<&[ListedVolume]>, names: &BTreeSet<(Shard, VolumeId)>) -> Listed {
    #[cfg(test)]
    super::tests::listing_read();
    let named: BTreeSet<VolumeId> = names.iter().map(|&(_, volume)| volume).collect();
    let mut rows: BTreeMap<VolumeId, Vec<ListedVolume>> = BTreeMap::new();
    let listed = volumes.into_iter().flatten();
    for row in listed.filter(|row| named.contains(&row.volume)) {
        rows.entry(row.volume).or_default().push(row.clone());
    }
    let read = |(volume, rows): (VolumeId, Vec<ListedVolume>)| {
        let ids = ListedVolume::attachments_of(&rows, volume)?;
        Some((volume, ids.to_vec()))
    };
    rows.into_iter().filter_map(read).collect()
}

/// For each family, the first flag requires the running build to read every version the target writes, and the
/// second requires the target to read every version the running build writes. A new family compiles only with
/// its two flags. The gate checks [`Family::WaveGrade`] only when `rollback` is false.
///
/// The zone loop both writes and reads [`Family::Census`].
pub(super) const fn own(family: Family, rollback: bool) -> (bool, bool) {
    match family {
        Family::ShardRecord | Family::VolumeRecord => (true, true),
        Family::CoveragePage | Family::Report | Family::AttachmentEra => (true, false),
        Family::Request | Family::TakeoverFence => (false, true),
        Family::WaveGrade => (false, !rollback),
        Family::Census
        | Family::Receipt
        | Family::HostRecord
        | Family::Activation
        | Family::RecordHeader
        | Family::RecoveryBlock
        | Family::CheckpointUnit
        | Family::Watermark
        | Family::Assignment
        | Family::Frame
        | Family::ClockContract
        | Family::Mappings
        | Family::Link
        | Family::Heartbeat
        | Family::Probe
        | Family::SuffixRun
        | Family::SuffixBound
        | Family::GenerationWait => (false, false),
    }
}

/// Starting a wave requires the build that runs the gate ([`FormatSet::current`]) and the release's target to pass
/// each family in the directions that [`own`] marks. The gate reports the first incompatible family in
/// [`Family::ALL`].
fn own_build(release: &Release, rollback: bool) -> Result<(), (Reason, Option<Detail>)> {
    let digest = release.target;
    let target = release.formats(&digest).ok_or((Reason::Digest, None))?;
    #[cfg(test)]
    if super::tests::planted(super::tests::Plant::OwnBuildUnread) {
        return Ok(());
    }
    let current = FormatSet::current();
    let unread = |detail: Detail| Err((Reason::Incompatible, Some(detail)));
    for family in Family::ALL {
        let (reads, writes) = own(family, rollback);
        #[cfg(test)]
        if super::tests::planted(super::tests::Plant::OwnRowOut(family)) {
            continue;
        }
        if reads && !current.reads(target, family) {
            return unread(Detail::OwnReads { family });
        }
        if writes && !target.reads(&current, family) {
            return unread(Detail::OwnWrites { family, digest });
        }
    }
    Ok(())
}

fn rolls_back(held: Option<(&Release, bool)>, release: &Release, rollback: bool) -> bool {
    let installed = held.filter(|(held, _)| held.id == release.id);
    installed.map_or(rollback, |(_, mark)| mark)
}

fn requests_read(release: &Release, digest: &[u8; 32], own: &FormatSet) -> bool {
    (release.formats(digest)).is_none_or(|listed| listed.reads(own, Family::Request))
}

fn formats(release: &Release, digest: &[u8; 32], rollback: bool) -> Result<(), Reason> {
    #[cfg(test)]
    if super::tests::planted(super::tests::Plant::ColdOnMismatch) {
        return Ok(());
    }
    let target = release.formats(&release.target).ok_or(Reason::Digest)?;
    let present = release.formats(digest).ok_or(Reason::Digest)?;
    compatible(present, target, rollback).map_err(|_| Reason::Incompatible)
}

/// `stalls` returns true when the build of `digest` writes a [`Family::Link`] version outside the target's
/// readable set and `owned` yields at least two records.
fn stalls<'a>(
    release: &Release,
    digest: &[u8; 32],
    mut owned: impl Iterator<Item = &'a ShardRecord>,
) -> bool {
    let sets = release
        .formats(&release.target)
        .zip(release.formats(digest));
    sets.is_some_and(|(target, present)| !target.reads(present, Family::Link))
        && owned.nth(1).is_some()
}

/// `format_fault` returns the first format fault for `Start` or `Rollback`.
/// `format_fault` reads the target's set first and then the digest of each fresh report in host order.
fn format_fault(
    command: &Command,
    observation: &Observation<'_>,
    held: Option<(&Release, bool)>,
) -> Option<Detail> {
    let (Command::Start { release, .. } | Command::Rollback { release, .. }) = command else {
        return None;
    };
    let commanded = matches!(command, Command::Rollback { .. });
    let rollback = rolls_back(held, release, commanded);
    let Some(target) = release.formats(&release.target) else {
        let digest = release.target;
        return Some(Detail::Digest { host: None, digest });
    };
    if let Err((_, Some(unread))) = own_build(release, commanded && rollback) {
        return Some(unread);
    }
    let own = FormatSet::current();
    let mut passed = Passed::default();
    (observation.hosts.iter()).find_map(|fact| {
        let host = fact.host;
        let digest = observation.report(host)?.host.build.digest?;
        let family = Family::Request;
        let unread = || {
            let read = requests_read(release, &digest, &own);
            (!read).then_some(Detail::OwnWrites { family, digest })
        };
        let stalled = || {
            let stalled = rollback && stalls(release, &digest, observation.owned(host));
            let refusal = compatible(release.formats(&digest)?, target, false).err()?;
            stalled.then_some(Detail::Incompatible {
                host,
                digest,
                refusal,
            })
        };
        let mut listed = || {
            passed.check(release, &digest, rollback).err()?;
            let refusal = (release.formats(&digest))
                .and_then(|present| compatible(present, target, rollback).err());
            Some(match refusal {
                Some(refusal) => Detail::Incompatible {
                    host,
                    digest,
                    refusal,
                },
                None => Detail::Digest {
                    host: Some(host),
                    digest,
                },
            })
        };
        listed().or_else(stalled).or_else(unread)
    })
}

/// The build digests whose [`formats`] check passed in one pass over the zone's hosts. The check reads the release
/// and the digest alone, so a digest that passed needs no second check in the pass. A zone in a wave runs the
/// present build and the target, so two places serve; a third digest takes the place of the older one, which is
/// then checked again where a later host reports it.
#[derive(Default)]
struct Passed([Option<[u8; 32]>; 2]);

impl Passed {
    /// The answer of [`formats`] for `digest`, read from the pass where the digest already passed.
    fn check(
        &mut self,
        release: &Release,
        digest: &[u8; 32],
        rollback: bool,
    ) -> Result<(), Reason> {
        if self.0.contains(&Some(*digest)) {
            return Ok(());
        }
        formats(release, digest, rollback)?;
        self.0 = [Some(*digest), self.0[0]];
        Ok(())
    }
}

type ShownExit = (Exit, Option<crate::failover::report::Withdrawal>);

/// `rebooted` tests whether the supplied observation ends the restart exemption.
fn rebooted(action: &Action, observation: &Observation<'_>) -> bool {
    let report = observation.host(action.host).and_then(|fact| fact.report);
    let named = report.filter(|report| report.host.build.digest.is_some());
    let restart = target(action).is_none();
    restart
        && (action.seen.zip(named)).is_some_and(|((read, _), report)| read != report.writer.boot)
}

fn seen(observation: &Observation<'_>, host: Host) -> Option<([u8; 16], u64)> {
    let report = observation.host(host)?.report?;
    Some((report.writer.boot, report.sequence))
}

fn saved(record: &ShardRecord) -> bool {
    #[cfg(test)]
    if super::tests::planted(super::tests::Plant::SavedUnread) {
        return false;
    }
    record.checkpoint.is_some()
}

fn named_ahead(action: &Action, observation: &Observation<'_>) -> bool {
    let (shard, generation, attempts) = action.shard;
    let record = observation.shard(shard).and_then(|fact| fact.record);
    let named = record.is_some_and(|record| {
        (record.generation, record.attempts) == (generation, attempts) && saved(record)
    });
    named || handled(exits(action, observation)) || handled(ended_exits(action, observation))
}

/// Whether the action host's fresh report holds, on one entry of the action's shard, the action's exit as
/// withdrawn, waiting or exited and the planned cause as that entry's withdrawal.
fn handled(mut exits: impl Iterator<Item = ShownExit>) -> bool {
    let planned = Some(crate::failover::report::Withdrawal::Planned);
    exits.any(|(exit, cause)| {
        cause == planned
            && matches!(
                exit.status,
                ExitStatus::Withdrawn | ExitStatus::Waiting | ExitStatus::Exited
            )
    })
}

fn target_entry<'a>(action: &Action, observation: &'a Observation<'_>) -> Option<&'a VolumeEntry> {
    let (shard, generation, _) = action.shard;
    let to = target(action)?;
    let named = |record: &&ShardRecord| record.owner == to && record.generation == generation;
    let record = observation.shard(shard)?.record.filter(named)?;
    entry_of(observation.report(to)?, record)
}

fn parked_target(action: &Action, observation: &Observation<'_>) -> bool {
    target_entry(action, observation).is_some_and(|entry| !entry.in_service())
}

fn serving_target(action: &Action, observation: &Observation<'_>) -> bool {
    target_entry(action, observation).is_some_and(|entry| entry.in_service())
}

fn refused(action: &Action, observation: &Observation<'_>) -> bool {
    let refused = ExitStatus::Restarting(Restart::TransferRefused);
    let mut exits = exits(action, observation).chain(ended_exits(action, observation));
    exits.any(|(exit, _)| exit.status == refused)
}

fn overtaken(action: &Action, observation: &Observation<'_>) -> bool {
    let mut exits = exits(action, observation).chain(ended_exits(action, observation));
    exits.any(|(exit, _)| exit.status == ExitStatus::Overtaken)
}

fn exits<'a>(
    action: &'a Action,
    observation: &'a Observation<'_>,
) -> impl Iterator<Item = ShownExit> + 'a {
    (observation.report(action.host).into_iter())
        .flat_map(move |report| admitted_entries(report, action))
        .filter_map(|entry| entry.exit.map(|exit| (exit, entry.withdrawal)))
        .filter(|(exit, _)| exit.operation == action.id)
}

fn ended_exits<'a>(
    action: &'a Action,
    observation: &'a Observation<'_>,
) -> impl Iterator<Item = ShownExit> + 'a {
    (shard_entries(action, observation))
        .filter_map(|entry| ended_exit(entry, action))
        .map(|kept| (kept.exit, kept.withdrawal))
        .filter(|(exit, _)| exit.operation == action.id)
}

fn shard_entries<'a>(
    action: &'a Action,
    observation: &'a Observation<'_>,
) -> impl Iterator<Item = &'a VolumeEntry> + 'a {
    (observation.report(action.host).into_iter())
        .flat_map(|report| report.entries.iter())
        .filter(|entry| entry.shard == action.shard.0)
}

/// Whether the serving host's entry for the action's shard reads the action's exit resumed in place.
fn resumed(action: &Action, observation: &Observation<'_>) -> bool {
    let record = observation
        .shard(action.shard.0)
        .and_then(|fact| fact.record);
    let Some(report) = observation.report(action.host) else {
        return false;
    };
    let reads = |entry: &VolumeEntry| {
        entry.exit.is_some_and(|exit| {
            exit.operation == action.id && matches!(exit.status, ExitStatus::Resumed(_))
        })
    };
    let (_, generation, attempts) = action.shard;
    match (target(action), record) {
        (Some(_), record) => {
            transfer_entries(report, action, record.map(|record| record.active)).any(reads)
        }
        (None, Some(record)) => entry_of(report, record)
            .filter(|entry| at_tenure(entry, generation, attempts))
            .is_some_and(reads),
        (None, None) => admitted_entries(report, action)
            .filter(|entry| entry.volume == action.volume)
            .any(reads),
    }
}

fn lost_instance(action: &Action, observation: &Observation<'_>) -> Option<InstanceId> {
    let (shard, ..) = action.shard;
    let lost = observation.shard(shard).is_none() && observation.terminated.contains(&action.host);
    (observation.host(action.host).filter(|_| lost)).map(|fact| fact.instance)
}

fn spent(action: &Action, observation: &Observation<'_>) -> bool {
    let (shard, generation, attempts) = action.shard;
    if observation.retirees.contains(&action.host) {
        return true;
    }
    let fact = observation.shard(shard);
    if lost_instance(action, observation).is_some() {
        return true;
    }
    let report = observation.report(action.host);
    let record = fact.and_then(|fact| fact.record);
    let past =
        record.filter(|record| (record.generation, record.attempts) > (generation, attempts));
    let serves =
        |record| (report.and_then(|report| owner_entry(report, record))).is_some_and(usable);
    if past.is_some_and(|record| record.owner != action.host || serves(record)) {
        return true;
    }
    let Some(report) = report else {
        return false;
    };
    let mut resumed = admitted_entries(report, action)
        .filter_map(|entry| entry.exit)
        .filter(|exit| matches!(exit.status, ExitStatus::Resumed(_)))
        .map(|exit| exit.operation);
    resumed.any(|operation| operation == action.id || operation == cancel_identity(action.id))
}

fn made(actions: &[Admitted], release: u64) -> impl Iterator<Item = &Admitted> {
    actions.iter().filter(move |row| {
        row.of(release)
            && match row.progress {
                Progress::Unverified => !row.unsent,
                Progress::Verified { .. } => true,
                _ => false,
            }
    })
}

fn restarted_hosts(actions: &[Admitted], release: u64) -> BTreeSet<Host> {
    made(actions, release).map(|row| row.action.host).collect()
}

fn unplanned(entry: &VolumeEntry) -> bool {
    entry.ended == Some(Ended::Fault)
}

fn paired(record: &ShardRecord, restarted: &BTreeSet<Host>) -> bool {
    let stands = |standby: Host| standby != record.owner && restarted.contains(&standby);
    record.standby.is_some_and(stands)
}

fn owned<'a>(
    action: &Action,
    observation: &Observation<'a>,
) -> Option<(&'a ShardRecord, &'a VolumeEntry, Option<[u8; 32]>)> {
    let record = observation.shard(action.shard.0)?.record?;
    let report = observation.report(action.host)?;
    let entry = owner_entry(report, record)?;
    (record.owner == action.host).then_some((record, entry, report.host.build.digest))
}

fn outrun(row: &mut Admitted, observation: &Observation<'_>) -> bool {
    let ActionKind::Restart { digest, .. } = row.action.kind else {
        return false;
    };
    let (_, generation, attempts) = row.action.shard;
    let Some((record, entry, Some(build))) = owned(&row.action, observation) else {
        return false;
    };
    if build == digest || record.generation != generation || record.attempts <= attempts {
        return false;
    }
    row.fell |=
        Some(record.attempts) == attempts.checked_add(1) && entry.ended == Some(Ended::Fault);
    usable(entry) && (row.unsent || row.fell)
}

/// The identity of a wave action: a digest of its release, host, shard and `(g, E)`, so a restarted gate derives the
/// identity an earlier instance gave the same action.
fn identity(
    release: u64,
    host: Host,
    (shard, generation, attempts): (Shard, ShardGeneration, u32),
) -> ExitOperation {
    let mut hash = Sha256::new();
    hash.update(b"ebs-deploy-act01");
    hash.update(release.to_be_bytes());
    hash.update(host.get().to_be_bytes());
    hash.update(shard.get().to_be_bytes());
    hash.update(generation.get().to_be_bytes());
    hash.update(attempts.to_be_bytes());
    hash.update([0]);
    nonzero(hash)
}

/// The identity of retry `retry` of the action `parent`, in a hash domain of its own, so retries of distinct actions
/// differ and no retry equals a wave action's identity.
pub(super) fn retry_identity(parent: ExitOperation, retry: u8) -> ExitOperation {
    let mut hash = Sha256::new();
    hash.update(b"ebs-deploy-rty01");
    hash.update(parent.bytes());
    hash.update([retry]);
    nonzero(hash)
}

pub fn cancel_identity(abandoned: ExitOperation) -> ExitOperation {
    let mut hash = Sha256::new();
    hash.update(b"ebs-deploy-cnl01");
    hash.update(abandoned.bytes());
    nonzero(hash)
}

fn receipts_of(rows: &[Admitted]) -> usize {
    let transfers = || {
        let actions = rows.iter().map(|admitted| &admitted.action);
        actions.filter(|action| target(action).is_some())
    };
    if transfers().all(|action| action.retry == 0) {
        return transfers().count();
    }
    let parents: BTreeMap<[u8; 16], &Action> = (transfers())
        .filter(|action| action.retry == 0)
        .map(|action| (retry_identity(action.id, 1).bytes(), action))
        .collect();
    let second = |row: &&Action| {
        let parent = parents.get(&row.id.bytes());
        row.retry > 0 && parent.is_some_and(|parent| replaces(parent, row))
    };
    transfers().filter(|row| !second(row)).count()
}

fn follows(parent: &Action, row: &Action) -> bool {
    row.host == parent.host && row.shard == parent.shard && row.kind == parent.kind
}

fn replaces(parent: &Action, row: &Action) -> bool {
    parent.retry == 0 && row.retry == 1 && follows(parent, row) && row.volume == parent.volume
}

/// `retry_of` returns the position `find` gives for the first retry identity of `parent` when that row is the
/// parent's retry ([`replaces`]).
fn retry_of(
    rows: &[Admitted],
    parent: &Action,
    find: impl FnOnce(ExitOperation) -> Option<usize>,
) -> Option<usize> {
    let at = find(retry_identity(parent.id, 1))?;
    replaces(parent, &rows[at].action).then_some(at)
}

fn replaced_by(parent: &Admitted, retry: &Action) -> bool {
    parent.progress == Progress::Replaced
        && replaces(&parent.action, retry)
        && retry_identity(parent.action.id, 1) == retry.id
}

/// `releases_of` counts the releases that have a canary in `rows` ([`Gate::canary`]). [`Gate::staged`] and
/// [`Gate::check_in_place`] hold this count to [`MAX_HOSTS`].
fn releases_of(rows: &[Admitted]) -> usize {
    let of = |admitted: &Admitted| admitted.action.release().filter(|id| admitted.of(*id));
    let retries: BTreeMap<[u8; 16], usize> = (rows.iter().enumerate())
        .filter(|(_, admitted)| admitted.action.retry > 0 && of(admitted).is_some())
        .map(|(at, admitted)| (admitted.action.id.bytes(), at))
        .collect();
    let stands = |admitted: &Admitted| {
        let found = |id: ExitOperation| retries.get(&id.bytes()).copied();
        admitted.progress != Progress::Replaced || retry_of(rows, &admitted.action, found).is_some()
    };
    let held: BTreeSet<u64> = (rows.iter())
        .filter_map(|admitted| of(admitted).filter(|_| stands(admitted)))
        .collect();
    held.len()
}

fn nonzero(hash: Sha256) -> ExitOperation {
    let digest = hash.finalize();
    let mut bytes = [0; 16];
    bytes.copy_from_slice(&digest[..16]);
    bytes[15] |= 1;
    ExitOperation::new(bytes).expect("the low bit makes the identity nonzero")
}
