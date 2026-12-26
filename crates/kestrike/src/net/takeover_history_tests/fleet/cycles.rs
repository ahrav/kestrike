//! The drawn fault rounds of `Scenario::Cycles` on the `large` layout: each root draws [`ROUNDS`] rounds of legal
//! fault kinds, [`SPAN_ROUNDS`] apart from [`FIRST_ROUND`], against a slot ledger that keeps every drawn episode
//! within the hosts' tenure slots. A crash round draws an offset into its span ([`OFFSETS`]), and each span runs a
//! background workload of a GET, a FILL and an INVALIDATE on its serving tenures ([`Fleet::background`]), so a crash
//! can drop an owner while it holds a GET or an INVALIDATE. Before each round and after the last the fleet samples
//! every serving tenure's transient counts and storage tables (the boundary ledger), and the crash-window census
//! reads which required sites the crash windows reached, from the production owners the crash dropped. A drawn round
//! is the earliest round its episodes fire at. The fleet samples a boundary once every episode of the rounds before
//! it fired and the fleet is at rest ([`Fleet::boundary`], [`Fleet::rested`]), and a round's episodes and its span's
//! workload wait for the boundary before the round ([`Fleet::bounded`]): an episode fires at its drawn round or,
//! where its boundary is sampled later, right after the boundary, and a crash drawn after the workload as many rounds
//! after the workload as it drew. Replaying a run reproduces its sequence of fault rounds.

use std::collections::{BTreeMap, BTreeSet};

use crate::sim::cut::{Class, Site};

use super::super::cycles::Verdict;
use super::super::cycles::census::{Descriptor, Refused, Status, census_of};
use super::catalog::{Entry, Required};
use super::draws::{self, Draws, Refusal, Tag};
use super::faults::{Action, Episode, Reach, Trigger};
use super::hosts::{BRIEF_ROUNDS, PAUSE_ROUNDS, Scenario};
use super::topology::{Placing, Topology};
use super::{Config, Fleet, Live, Purpose, Report, Stopped, replay, run};
use crate::net::observe::{Lenses, Tables, tables};

pub(crate) const ROUNDS: usize = 16;
pub(crate) const FIRST_ROUND: u64 = 100;
pub(crate) const SPAN_ROUNDS: u64 = 400;
pub(crate) const LOSS_ROUNDS: u64 = 120;
pub(crate) const SLOTS_PER_HOST: usize = 10;
pub(crate) const RERUN_SLOTS: usize = 2;
/// The rounds a drawn window of device errors lasts.
pub(crate) const ERROR_ROUNDS: u64 = 8;
/// The rounds a drawn link drop or delay lasts.
pub(crate) const LINK_ROUNDS: u64 = 40;
/// The round of each span, after its first, at which the background workload runs ([`Fleet::background`]).
pub(crate) const WORK_ROUND: u64 = 2;
/// Each cell publishes a background FILL in one span of every `FILL_SPANS`, at the span its index names.
pub(crate) const FILL_SPANS: usize = 8;
/// The rounds after its span's first at which a crash kind's round fires, one drawn a round: before the span's
/// background workload ([`WORK_ROUND`]), two and three rounds after it, when the dropped owners can still hold its GET
/// and its INVALIDATE, and once the workload has settled.
pub(crate) const OFFSETS: [u64; 4] = [0, WORK_ROUND + 2, WORK_ROUND + 3, 64];

/// The first object of the background workload's FILLs: the workload's FILL and fresh INVALIDATE keys take the
/// `2 * ROUNDS` object numbers from here, below `u8::MAX`, above the checkpoint objects and the FILL of each return
/// of a shard (`Fleet::restart_returned`), which counts up from `objects + 2`.
const BACKGROUND_OBJECTS: u8 = u8::MAX - 2 * ROUNDS as u8;

/// The objects of drawn span `span`'s background workload: the FILL's and the fresh INVALIDATE's.
pub(crate) fn background_objects(span: usize) -> (u8, u8) {
    let fill = BACKGROUND_OBJECTS + span as u8;
    (fill, fill + ROUNDS as u8)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) enum Kind {
    Restart,
    Loss,
    Pause,
    Isolation,
    Stall,
    ReconcilerOutage,
    ReconcilerLatency,
    DutyOutage,
    DutyLatency,
    PlaneOutage,
    ZoneLoss,
    /// A host's restart beside a store outage of the restarting host's owner processes.
    RestartOutage,
    /// `RestartUnknown` pairs a host restart with an unknown reply to the shard-record write of the first shard the
    /// host restarts.
    RestartUnknown,
    /// `LossUnknown` pairs a host loss with an unknown reply to the standby taking over the lost host's first shard.
    LossUnknown,
    /// A zone's reconciler crashes and restarts under a new loop incarnation.
    ReconcilerCrash,
    /// The links between a host and the next host of its zone drop for [`LINK_ROUNDS`].
    LinkDrop,
    /// The links between a host and every other host are delayed by one round.
    LinkDelay,
    /// The zone double lists a shard's volume impaired, and lists it `ok` again at the heal.
    VolumeImpair,
    /// A shard's volume is lost while a volume beside it in its zone reads impaired, and the operator releases the
    /// held replacement receipt.
    VolumeLoss,
    /// The commands on a shard's volume complete with an I/O error for [`ERROR_ROUNDS`].
    DeviceError,
}

impl Kind {
    pub(crate) const ALL: [Self; 20] = [
        Self::Restart,
        Self::Loss,
        Self::Pause,
        Self::Isolation,
        Self::Stall,
        Self::ReconcilerOutage,
        Self::ReconcilerLatency,
        Self::DutyOutage,
        Self::DutyLatency,
        Self::PlaneOutage,
        Self::ZoneLoss,
        Self::RestartOutage,
        Self::RestartUnknown,
        Self::LossUnknown,
        Self::ReconcilerCrash,
        Self::LinkDrop,
        Self::LinkDelay,
        Self::VolumeImpair,
        Self::VolumeLoss,
        Self::DeviceError,
    ];

    pub(crate) fn name(self) -> &'static str {
        match self {
            Self::Restart => "host-restart",
            Self::Loss => "host-loss",
            Self::Pause => "host-pause",
            Self::Isolation => "host-isolation",
            Self::Stall => "device-stall",
            Self::ReconcilerOutage => "reconciler-store-outage",
            Self::ReconcilerLatency => "reconciler-store-latency",
            Self::DutyOutage => "duty-store-outage",
            Self::DutyLatency => "duty-store-latency",
            Self::PlaneOutage => "control-plane-outage",
            Self::ZoneLoss => "zone-loss",
            Self::RestartOutage => "host-restart-store-outage",
            Self::RestartUnknown => "host-restart-unknown-reply",
            Self::LossUnknown => "host-loss-unknown-takeover",
            Self::ReconcilerCrash => "reconciler-crash",
            Self::LinkDrop => "link-drop",
            Self::LinkDelay => "link-delay",
            Self::VolumeImpair => "volume-impaired",
            Self::VolumeLoss => "volume-loss-released",
            Self::DeviceError => "device-error",
        }
    }

    /// Whether a drawn round of the kind crashes hosts, and so draws its crash offset ([`OFFSETS`]).
    pub(crate) fn crashes(self) -> bool {
        self.crashed(1) > 0
    }

    /// The hosts a drawn round of the kind crashes in a fleet of `zone` hosts a zone: the one host a restart or a
    /// loss targets, every host of the zone a zone's loss targets, and none for every other kind.
    pub(crate) fn crashed(self, zone: usize) -> usize {
        match self {
            Self::Restart
            | Self::Loss
            | Self::RestartOutage
            | Self::RestartUnknown
            | Self::LossUnknown => 1,
            Self::ZoneLoss => zone,
            Self::Pause
            | Self::Isolation
            | Self::Stall
            | Self::ReconcilerOutage
            | Self::ReconcilerLatency
            | Self::DutyOutage
            | Self::DutyLatency
            | Self::PlaneOutage
            | Self::ReconcilerCrash
            | Self::LinkDrop
            | Self::LinkDelay
            | Self::VolumeImpair
            | Self::VolumeLoss
            | Self::DeviceError => 0,
        }
    }

    /// The episodes a drawn round of the kind fires: two for a composed kind, the crash and its store fault, and three
    /// for a volume loss, the impairment beside it, the loss and the operator's release.
    pub(crate) fn episodes(self) -> usize {
        match self {
            Self::RestartOutage | Self::RestartUnknown | Self::LossUnknown => 2,
            Self::VolumeLoss => 3,
            _ => 1,
        }
    }

    const fn code(self) -> u64 {
        match self {
            Self::Restart => 1,
            Self::Loss => 2,
            Self::Pause => 3,
            Self::Isolation => 4,
            Self::Stall => 5,
            Self::ReconcilerOutage => 6,
            Self::ReconcilerLatency => 7,
            Self::DutyOutage => 8,
            Self::DutyLatency => 9,
            Self::PlaneOutage => 10,
            Self::ZoneLoss => 11,
            Self::RestartOutage => 12,
            Self::RestartUnknown => 13,
            Self::LossUnknown => 14,
            Self::ReconcilerCrash => 15,
            Self::LinkDrop => 16,
            Self::LinkDelay => 17,
            Self::VolumeImpair => 18,
            Self::VolumeLoss => 19,
            Self::DeviceError => 20,
        }
    }
}

/// The kinds the drawn cycles may draw, a set over [`Kind::code`]. [`Kinds::DRAWN`] holds the eleven kinds of
/// [`Kinds::ELEVEN`], the link drop, the timed impairment, the released volume loss, the reconciler crash and the
/// restart with an unknown bump reply; the composed kinds `RestartOutage` and `LossUnknown` lie outside it. The link
/// delay ([`delayed_discovery`]) and the window of device errors ([`errored_discovery`]) each run in a set of their
/// own, since each moves the rounds of the requests the untouched-shards check needs. A case pinned to a root names an
/// explicit set of its own, so a kind that joins `DRAWN` leaves its tape as it is. A set also says how [`draw`] takes
/// its kinds: with return, each round among every legal kind, or spread ([`Kinds::spread`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Kinds(u32);

impl Kinds {
    pub(crate) const DRAWN: Self = Self::ELEVEN
        .with(Kind::LinkDrop)
        .with(Kind::VolumeImpair)
        .with(Kind::VolumeLoss)
        .with(Kind::ReconcilerCrash)
        .with(Kind::RestartUnknown);
    /// The kinds of codes 1 to 11, the set the pinned cases of a restart held on an unknown bump reply draw from with
    /// that kind.
    pub(crate) const ELEVEN: Self = Self(0b0111_1111_1111);
    /// The bit of a spread set, above the bit of every [`Kind::code`].
    const SPREAD: u32 = 1 << 31;

    /// The set with `kind` added.
    pub(crate) const fn with(self, kind: Kind) -> Self {
        Self(self.0 | 1 << (kind.code() - 1))
    }

    /// The set with `kind` removed.
    pub(crate) const fn without(self, kind: Kind) -> Self {
        Self(self.0 & !(1 << (kind.code() - 1)))
    }

    /// The set drawn spread: a round of [`draw`] takes a legal kind its run has not taken since the last round that
    /// found every legal kind taken, so a run takes each kind that stays legal once before it takes any kind again,
    /// as a crossover trial gives each subject every treatment once. The set's bits hold the choice, so
    /// `Config::identity` tells a spread run from a run of the same kinds drawn with return.
    pub(crate) const fn spread(self) -> Self {
        Self(self.0 | Self::SPREAD)
    }

    const fn spreads(self) -> bool {
        self.0 & Self::SPREAD != 0
    }

    pub(crate) const fn contains(self, kind: Kind) -> bool {
        self.0 & 1 << (kind.code() - 1) != 0
    }

    pub(crate) const fn bits(self) -> u32 {
        self.0
    }
}

/// A drawn round's kind and the member, cell or zone it targets.
pub(crate) type Drawn = (Kind, u64);

/// The fewest objects a shard of a cycles shape holds: object 1 for the boot tenure's INVALIDATE, one object for
/// each return the slot ledger admits one shard of the `large` layout, and one object outside them for the next
/// recovery's sweep or a GET. A restart debits a host one slot for each shard it holds, so a shard returns on its
/// boot owner once for each whole batch of the owner's boot shards that the owner's free slots hold. A shard
/// changes hosts once, together with every shard its owner hands the same standby, and returns there once for each
/// whole batch of the standby's boot shards and the taken ones that the slots left after the takeover hold.
pub(crate) fn objects() -> u8 {
    let layout = Placing::LARGE;
    let free = SLOTS_PER_HOST - RERUN_SLOTS;
    let owned = |host: usize| layout.iter().filter(|placed| placed.0 == host).count();
    let returns = layout.iter().map(|&(owner, standby)| {
        let handed = (layout.iter())
            .filter(|&&placed| placed == (owner, standby))
            .count();
        let held = owned(standby) + handed;
        (free - owned(owner)) / owned(owner) + free.saturating_sub(held) / held
    });
    let most = returns.max().expect("a placed shard");
    u8::try_from(1 + most + 1).expect("an object count of the fixture")
}

/// The draw's model of each host's free tenure slots after boot, with [`RERUN_SLOTS`] per host held out of the draw
/// for reruns: a restart or a zone's return charges each shard the host holds, a loss, pause or isolation charges
/// each taking standby, and a brief stall charges the shard's modeled owner. A restart whose bump reply is unknown
/// charges both of its outcomes: the host's restart, and a takeover of each shard the host holds by that shard's
/// standby, since a held restart reads the whole host unhealthy to its standbys. The model names each such shard's
/// standby its owner and keeps the restarted host as a possible one (`shadow`): a later restart of that host charges
/// the shard too, and later restarts beside a store outage, losses, pauses, isolations and stalls go to other hosts
/// and shards. `lose`, `restart` and the stall debit take a target that `targets` admitted. The ledger and the draw
/// order are part of what `IDENTITY_TAG` stands for.
struct Ledger {
    owner: Vec<usize>,
    standby: Vec<Option<usize>>,
    slots: Vec<usize>,
    /// The shards of each host whose owner the model moved to their standby on an unknown restart reply, by host.
    shadow: Vec<usize>,
    /// The shards whose owner an unknown restart reply left uncertain.
    uncertain: Vec<bool>,
    /// The hosts that took a shard over in the model of an unknown restart reply.
    takers: BTreeSet<usize>,
    /// Whether the script holds a zone loss: a run draws at most one.
    zone_lost: bool,
    /// The zones whose control-plane outage the script holds: a run draws at most one a zone, the count
    /// `Faults::admit_planes` admits.
    planes: BTreeSet<u64>,
    volume_lost: bool,
    /// The cells whose boot tenure a drawn round ended: a restart or a zone's loss of their host, a loss, pause or
    /// isolation that a standby took over, a stall, or a window of device errors. A volume loss needs a cell whose boot tenure serves, since the
    /// history's judgment of a lost volume needs every tenure that read before the loss to have read every object.
    moved: BTreeSet<usize>,
    /// The zone of a drawn volume loss. No later round targets a host of the zone or a volume in it: the zone loop
    /// places the replacement on a host of the zone the ledger does not model, a restart or takeover of the shard over
    /// its fresh replacement is no warm restart the fleet models, and a timed impairment's heal would list the lost
    /// volume or the impaired one beside it `ok` again.
    volume_zone: Option<u16>,
    /// The reconcilers of each zone.
    reconcilers: u64,
}

impl Ledger {
    fn new(topology: &Topology) -> Self {
        let owner: Vec<usize> = topology.placements.iter().map(|p| p.owner).collect();
        let standby = topology
            .placements
            .iter()
            .map(|p| Some(p.standby))
            .collect();
        let mut slots = vec![SLOTS_PER_HOST - RERUN_SLOTS; topology.members.len()];
        for &member in &owner {
            slots[member] -= 1;
        }
        let (hosts, shards) = (slots.len(), owner.len());
        Self {
            owner,
            standby,
            slots,
            shadow: vec![0; hosts],
            uncertain: vec![false; shards],
            takers: BTreeSet::new(),
            zone_lost: false,
            planes: BTreeSet::new(),
            volume_lost: false,
            moved: BTreeSet::new(),
            volume_zone: None,
            reconcilers: 1,
        }
    }

    /// Marks every cell whose modeled owner is `member` as moved.
    fn move_held(&mut self, member: usize) {
        let held = (0..self.owner.len()).filter(|&at| self.owner[at] == member);
        self.moved.extend(held.collect::<Vec<_>>());
    }

    fn held(&self, member: usize) -> usize {
        self.owner.iter().filter(|&&of| of == member).count()
    }

    /// The shards a restart of `member` may hold: those the model names it owner of and its shadow shards.
    fn restarted(&self, member: usize) -> usize {
        self.held(member) + self.shadow[member]
    }

    /// Whether an unknown restart reply left `member`'s shards, or shards it took, of uncertain owner.
    fn uncertain_host(&self, member: usize) -> bool {
        self.shadow[member] > 0 || self.takers.contains(&member)
    }

    fn restartable(&self, member: usize) -> bool {
        self.slots[member] >= self.restarted(member)
    }

    /// Whether each shard `member` owns has a standby on another host, with a free slot for every shard it takes.
    fn hands_over(&self, member: usize) -> bool {
        if self.uncertain_host(member) {
            return false;
        }
        let mut takers: BTreeMap<usize, usize> = BTreeMap::new();
        for (at, &owner) in self.owner.iter().enumerate() {
            if owner != member {
                continue;
            }
            match self.standby[at] {
                Some(standby) if standby != member => *takers.entry(standby).or_insert(0) += 1,
                _ => return false,
            }
        }
        (takers.iter()).all(|(&taker, &count)| self.slots[taker] >= count)
    }

    fn lose(&mut self, member: usize) {
        self.move_held(member);
        for at in 0..self.owner.len() {
            if self.standby[at] == Some(member) {
                self.standby[at] = None;
            }
            if self.owner[at] == member {
                let taker = self.standby[at].take().expect("a known standby");
                self.owner[at] = taker;
                self.slots[taker] -= 1;
            }
        }
    }

    fn restart(&mut self, member: usize) {
        self.move_held(member);
        self.slots[member] -= self.restarted(member);
    }

    /// The takeover of each shard `member` holds by its standby after `member`'s restart held on an unknown bump
    /// reply: the standby takes a slot and the model's owner, and `member` keeps the shard as a shadow.
    fn hand_over_held(&mut self, member: usize) {
        for at in 0..self.owner.len() {
            if self.owner[at] != member {
                continue;
            }
            let taker = self.standby[at].take().expect("a known standby");
            self.owner[at] = taker;
            self.slots[taker] -= 1;
            self.shadow[member] += 1;
            self.uncertain[at] = true;
            self.takers.insert(taker);
        }
    }

    /// The standby that takes `member`'s first owned shard over, the host a [`Kind::LossUnknown`] arms.
    fn taker(&self, member: usize) -> Option<usize> {
        let at = self.owner.iter().position(|&of| of == member)?;
        self.standby[at]
    }
}

fn targets(kind: Kind, topology: &Topology, (ledger, drawn): (&Ledger, Kinds)) -> Vec<u64> {
    let Some(zone) = ledger.volume_zone else {
        return open_targets(kind, topology, (ledger, drawn));
    };
    let outside = |target: &u64| match kind {
        Kind::Restart
        | Kind::Loss
        | Kind::Pause
        | Kind::Isolation
        | Kind::RestartOutage
        | Kind::RestartUnknown
        | Kind::LossUnknown
        | Kind::LinkDrop
        | Kind::LinkDelay => topology.members[*target as usize].zone.0 != zone,
        Kind::Stall | Kind::VolumeImpair | Kind::VolumeLoss | Kind::DeviceError => {
            topology.placements[*target as usize].zone.0 != zone
        }
        Kind::ZoneLoss => *target != u64::from(zone),
        Kind::ReconcilerOutage
        | Kind::ReconcilerLatency
        | Kind::DutyOutage
        | Kind::DutyLatency
        | Kind::PlaneOutage
        | Kind::ReconcilerCrash => true,
    };
    let mut open = open_targets(kind, topology, (ledger, drawn));
    open.retain(outside);
    open
}

/// The targets the slot ledger admits for `kind`, before a volume loss's zone is left out ([`targets`]).
fn open_targets(kind: Kind, topology: &Topology, (ledger, drawn): (&Ledger, Kinds)) -> Vec<u64> {
    if !drawn.contains(kind) {
        return Vec::new();
    }
    let members = 0..topology.members.len();
    let zones = 1..=topology
        .members
        .iter()
        .map(|of| of.zone.0)
        .max()
        .unwrap_or(1);
    match kind {
        Kind::Restart => members
            .filter(|&m| ledger.restartable(m))
            .map(|m| m as u64)
            .collect(),
        // The outage reaches the host's owner processes, so the host owns a shard and its owner is known.
        Kind::RestartOutage => members
            .filter(|&m| ledger.held(m) > 0 && !ledger.uncertain_host(m) && ledger.restartable(m))
            .map(|m| m as u64)
            .collect(),
        // An unknown bump reply holds the restart, and the held host's standbys may take its shards over.
        Kind::RestartUnknown => members
            .filter(|&m| ledger.held(m) > 0 && ledger.hands_over(m) && ledger.restartable(m))
            .map(|m| m as u64)
            .collect(),
        // An unknown takeover reply may leave the lost host the owner, so its return restarts its shards.
        Kind::LossUnknown => (members)
            .filter(|&m| ledger.held(m) > 0 && ledger.hands_over(m) && ledger.restartable(m))
            .map(|m| m as u64)
            .collect(),
        Kind::Loss | Kind::Pause | Kind::Isolation => (members)
            .filter(|&m| ledger.held(m) > 0 && ledger.hands_over(m))
            .map(|m| m as u64)
            .collect(),
        Kind::Stall | Kind::DeviceError => (0..ledger.owner.len())
            .filter(|&at| !ledger.uncertain[at] && ledger.slots[ledger.owner[at]] >= 1)
            .map(|at| at as u64)
            .collect(),
        Kind::ZoneLoss if ledger.zone_lost => Vec::new(),
        Kind::ZoneLoss => zones
            .filter(|&zone| {
                let mut of_zone = members
                    .clone()
                    .filter(|&m| topology.members[m].zone.0 == zone);
                of_zone.all(|m| ledger.restartable(m))
            })
            .map(u64::from)
            .collect(),
        Kind::PlaneOutage => (zones.map(u64::from))
            .filter(|zone| !ledger.planes.contains(zone))
            .collect(),
        Kind::DutyOutage | Kind::DutyLatency => zones.map(u64::from).collect(),
        // A reconciler kind names one reconciler by its number from 1, zone by zone, as `Fleet::start_hosts` numbers
        // them: with one reconciler a zone, the number is the zone's.
        Kind::ReconcilerOutage | Kind::ReconcilerLatency | Kind::ReconcilerCrash => {
            let reconcilers = u64::from(*zones.end()) * ledger.reconcilers;
            (1..=reconcilers).collect()
        }
        Kind::LinkDrop | Kind::LinkDelay => members.map(|m| m as u64).collect(),
        Kind::VolumeImpair => (0..ledger.owner.len()).map(|at| at as u64).collect(),
        Kind::VolumeLoss if ledger.volume_lost => Vec::new(),
        // The loss charges the shard's owner and standby one slot each, and needs a second shard in its zone to
        // read impaired beside it.
        Kind::VolumeLoss => (0..ledger.owner.len())
            .filter(|&at| {
                let standby = ledger.standby[at];
                ledger.slots[ledger.owner[at]] >= 1
                    && standby.is_some_and(|standby| ledger.slots[standby] >= 1)
                    && !ledger.moved.contains(&at)
                    && !ledger.uncertain[at]
                    && beside(topology, at).is_some()
            })
            .map(|at| at as u64)
            .collect(),
    }
}

/// The member of `member`'s zone after it, by member index, wrapping: the peer a [`Kind::LinkDrop`] cuts it from.
fn peer(topology: &Topology, member: usize) -> usize {
    let zone = topology.members[member].zone;
    let of_zone: Vec<usize> = (0..topology.members.len())
        .filter(|&m| topology.members[m].zone == zone)
        .collect();
    let index = of_zone
        .iter()
        .position(|&m| m == member)
        .expect("a member of its zone");
    of_zone[(index + 1) % of_zone.len()]
}

/// The first shard of cell `at`'s zone other than `at`, by cell index: the volume a [`Kind::VolumeLoss`] impairs.
fn beside(topology: &Topology, at: usize) -> Option<usize> {
    let zone = topology.placements[at].zone;
    (0..topology.placements.len())
        .find(|&other| other != at && topology.placements[other].zone == zone)
}

/// The place of the operator's release among the three episodes of a drawn volume loss ([`Kind::episodes`]), behind
/// the impairment and the loss.
const RELEASE_EPISODE: usize = 2;

/// The episodes of one drawn round: one, or for a composed kind the host's crash and the store fault of its owner
/// processes (`restarting::owner_actor`) or of its taking standby's agent, or for a volume loss the impairment beside
/// it, the loss and the operator's release. `commit` is whether an unknown reply's write commits, and `taker` the
/// standby a [`Kind::LossUnknown`] arms, which the draw reads for that kind alone: [`targets`] admits a host for it
/// only when a standby on another host takes each shard it owns.
fn episodes(
    kind: Kind,
    target: u64,
    at: u64,
    (commit, taker): (bool, Option<usize>),
    topology: &Topology,
) -> Vec<Episode> {
    let crash = |heal| Episode {
        trigger: Trigger::AtTime(at),
        scope: vec![target as usize],
        action: Action::Crash,
        heal: Some(heal),
    };
    let arm = |member: usize| Episode {
        trigger: Trigger::AtTime(at),
        scope: vec![member],
        action: Action::RestartArm(crate::storage::store::sim::Arm::Timeout { commit }),
        heal: None,
    };
    match kind {
        Kind::RestartOutage => vec![
            crash(super::restarting::DOWN_ROUNDS),
            Episode {
                trigger: Trigger::AtTime(at),
                ..super::degraded::window(
                    vec![super::restarting::owner_actor(target as usize) as usize],
                    Action::Outage,
                )
            },
        ],
        Kind::RestartUnknown => vec![crash(super::restarting::DOWN_ROUNDS), arm(target as usize)],
        Kind::LossUnknown => vec![crash(LOSS_ROUNDS), arm(taker.expect("a known standby"))],
        Kind::VolumeLoss => {
            let at_cell = target as usize;
            let beside = beside(topology, at_cell).expect("a shard beside the lost volume");
            let volume = |trigger, action| Episode {
                trigger,
                scope: Vec::new(),
                action,
                heal: None,
            };
            vec![
                volume(Trigger::AtTime(at), Action::Impair(beside)),
                volume(Trigger::AtTime(at), Action::LoseVolume(at_cell)),
                volume(
                    Trigger::When(super::hosts::loss_release_due),
                    Action::Release(at_cell),
                ),
            ]
        }
        _ => vec![episode(kind, target, at, topology)],
    }
}

fn episode(kind: Kind, target: u64, at: u64, topology: &Topology) -> Episode {
    let trigger = Trigger::AtTime(at);
    let members = topology.members.len();
    let one = |action, heal| Episode {
        trigger,
        scope: vec![target as usize],
        action,
        heal: Some(heal),
    };
    let zone_cells = |zone: u64| {
        (topology.placements.iter().enumerate())
            .filter(move |(_, p)| u64::from(p.zone.0) == zone)
            .map(|(at, _)| super::duty_actor(at) as usize)
            .collect::<Vec<usize>>()
    };
    let window = |scope, action| Episode {
        trigger,
        scope,
        action,
        heal: Some(super::degraded::FAULT_ROUNDS),
    };
    let reconciler = members + target as usize - 1;
    let latency = Action::Latency(super::degraded::LATENCY_ROUNDS);
    match kind {
        Kind::Restart => one(Action::Crash, super::restarting::DOWN_ROUNDS),
        Kind::Loss => one(Action::Crash, LOSS_ROUNDS),
        Kind::Pause => one(Action::Pause, PAUSE_ROUNDS),
        Kind::Isolation => one(Action::Partition, PAUSE_ROUNDS),
        Kind::Stall => Episode {
            trigger,
            scope: Vec::new(),
            action: Action::Stall(target as usize),
            heal: Some(BRIEF_ROUNDS),
        },
        Kind::ReconcilerOutage => window(vec![reconciler], Action::Outage),
        Kind::ReconcilerLatency => window(vec![reconciler], latency),
        Kind::DutyOutage => window(zone_cells(target), Action::Outage),
        Kind::DutyLatency => window(zone_cells(target), latency),
        Kind::PlaneOutage => window(Vec::new(), Action::PlaneOutage(target as u16)),
        Kind::RestartOutage | Kind::RestartUnknown | Kind::LossUnknown | Kind::VolumeLoss => {
            unreachable!("a composed kind's episodes come from `episodes`")
        }
        Kind::ReconcilerCrash => Episode {
            trigger,
            scope: Vec::new(),
            action: Action::ReconcilerCrash(target as usize - 1),
            heal: None,
        },
        Kind::LinkDrop => one(
            Action::Drop(vec![peer(topology, target as usize)]),
            LINK_ROUNDS,
        ),
        Kind::LinkDelay => {
            let others = (0..members).filter(|&m| m != target as usize).collect();
            one(Action::Delay(others, 1), LINK_ROUNDS)
        }
        Kind::DeviceError => Episode {
            trigger,
            scope: Vec::new(),
            action: Action::DeviceError(target as usize),
            heal: Some(ERROR_ROUNDS),
        },
        Kind::VolumeImpair => Episode {
            trigger,
            scope: Vec::new(),
            action: Action::Impair(target as usize),
            heal: Some(super::hosts::IMPAIRED_ROUNDS),
        },
        Kind::ZoneLoss => Episode {
            trigger,
            scope: (0..members)
                .filter(|&m| u64::from(topology.members[m].zone.0) == target)
                .collect(),
            action: Action::Crash,
            heal: Some(super::zones::ZONE_DOWN_ROUNDS),
        },
    }
}

pub(super) fn draw(
    (topology, reconcilers): (&Topology, u8),
    draws: &mut Draws,
    drawn: Kinds,
) -> Result<(Vec<Episode>, Vec<Drawn>), Refusal> {
    let mut ledger = Ledger::new(topology);
    ledger.reconcilers = u64::from(reconcilers.max(1));
    let (mut episodes, mut kinds) = (Vec::new(), Vec::new());
    // The kinds a spread set's run took since the last round that found every legal kind taken.
    let mut taken: Vec<Kind> = Vec::new();
    for round in 0..ROUNDS {
        let mut open: Vec<(Kind, Vec<u64>)> = (Kind::ALL.into_iter())
            .map(|kind| (kind, targets(kind, topology, (&ledger, drawn))))
            .filter(|(_, targets)| !targets.is_empty())
            .collect();
        if drawn.spreads() {
            if open.iter().all(|(kind, _)| taken.contains(kind)) {
                taken.clear();
            }
            open.retain(|(kind, _)| !taken.contains(kind));
        }
        let codes: Vec<u64> = open.iter().map(|(kind, _)| kind.code()).collect();
        let (kind, targets) = &open[draws.pick(draws::EPISODE, Tag::Kind, &codes)?];
        taken.push(*kind);
        let target = draws.value(draws::EPISODE, Tag::Actor, targets)?;
        let commit = match kind {
            Kind::RestartUnknown | Kind::LossUnknown => {
                draws.value(draws::EPISODE, Tag::Actor, &[0, 1])? == 1
            }
            _ => false,
        };
        // The standby a loss with an unknown reply arms, read before the ledger's loss takes it.
        let taker = match kind {
            Kind::LossUnknown => ledger.taker(target as usize),
            _ => None,
        };
        match kind {
            Kind::Restart | Kind::RestartOutage => ledger.restart(target as usize),
            Kind::RestartUnknown => {
                ledger.restart(target as usize);
                ledger.hand_over_held(target as usize)
            }
            // An error window can end the tenure at an exit whose rerun takes a slot of the owner.
            Kind::Stall | Kind::DeviceError => {
                ledger.slots[ledger.owner[target as usize]] -= 1;
                ledger.moved.insert(target as usize);
            }
            Kind::PlaneOutage => {
                ledger.planes.insert(target);
            }
            Kind::Loss | Kind::Pause | Kind::Isolation => ledger.lose(target as usize),
            Kind::LossUnknown => {
                ledger.restart(target as usize);
                ledger.lose(target as usize)
            }
            Kind::ZoneLoss => {
                ledger.zone_lost = true;
                let members = 0..topology.members.len();
                let of_zone = members.filter(|&m| u64::from(topology.members[m].zone.0) == target);
                for member in of_zone.collect::<Vec<_>>() {
                    ledger.restart(member);
                }
            }
            Kind::VolumeLoss => {
                ledger.volume_lost = true;
                let at = target as usize;
                ledger.volume_zone = Some(topology.placements[at].zone.0);
                ledger.slots[ledger.owner[at]] -= 1;
                if let Some(standby) = ledger.standby[at] {
                    ledger.slots[standby] -= 1;
                }
            }
            Kind::ReconcilerOutage
            | Kind::ReconcilerLatency
            | Kind::DutyOutage
            | Kind::DutyLatency
            | Kind::ReconcilerCrash
            | Kind::LinkDrop
            | Kind::LinkDelay
            | Kind::VolumeImpair => {}
        }
        let offset = match kind.crashes() {
            true => draws.value(draws::EPISODE, Tag::Round, &OFFSETS)?,
            false => 0,
        };
        let at = FIRST_ROUND + round as u64 * SPAN_ROUNDS + offset;
        episodes.extend(self::episodes(*kind, target, at, (commit, taker), topology));
        kinds.push((*kind, target));
    }
    Ok((episodes, kinds))
}

pub(super) fn horizon(scenario: Scenario, base: u64) -> u64 {
    match scenario {
        Scenario::Cycles => base + FIRST_ROUND + ROUNDS as u64 * SPAN_ROUNDS,
        _ => base,
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Boundary {
    pub(crate) round: u32,
    pub(crate) shard: u32,
    /// Filling slots, reserved bytes, pending ledger marks, escrowed units, held INVALIDATEs and quarantined slots;
    /// `None` when the tenure's pool or its ledger reads nothing.
    pub(crate) transients: Option<[u64; 6]>,
    pub(crate) tables: Tables,
}

/// What the background workload of the drawn spans did, over the run: the GETs it sent, served and lost to a crash of
/// their tenure, the FILLs it published, and the INVALIDATEs it held and saw acknowledged.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct Work {
    pub(crate) spans: u32,
    pub(crate) gets: u32,
    pub(crate) served: u32,
    pub(crate) interrupted: u32,
    pub(crate) fills: u32,
    pub(crate) held: u32,
    pub(crate) acknowledged: u32,
    /// Each span's round, counted from the first round, and the first host round when it ran.
    pub(crate) ran: Vec<(u64, u64)>,
    /// The round, counted from the first round, at which the boundary before each span's round was sampled, in span
    /// order.
    pub(crate) bounded: Vec<u64>,
    /// Each span's opened, stepping tenures whose cell [`Fleet::holds_in`] admits, and the INVALIDATEs the span
    /// held, in span order.
    pub(crate) by_span: Vec<[u32; 2]>,
}

/// What the drawn link delays held over the run: the host rounds in which a delay was in force on some pair of hosts,
/// the heartbeats and probe messages sent under one, and those rounds by delay, in firing order. A delay's rounds
/// are those after its firing in which a delay was in force, up to the next delay's firing; the drawn delays fire in
/// rounds [`SPAN_ROUNDS`] apart and each heals after [`LINK_ROUNDS`], so no two are in force together.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct Delay {
    pub(crate) rounds: u32,
    pub(crate) messages: u32,
    pub(crate) held: Vec<u32>,
}

/// One host crash of the drawn cycles, read from the production owners of the tenures the crash dropped: the
/// crashed member, the GETs the owners held, active or draining, and the INVALIDATEs they held unacknowledged.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Window {
    pub(crate) member: u32,
    pub(crate) gets: u32,
    pub(crate) invalidations: u32,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct CycleLog {
    pub(crate) kinds: Vec<Drawn>,
    /// Each drawn episode as the dependency-fault judgments read a script, in script order: its action, its store
    /// reach and its heal. A round of `kinds` gives as many entries as [`Kind::episodes`] counts for its kind: two for
    /// a composed kind and three for a volume loss.
    pub(crate) script: Vec<(Action, Reach, Option<u64>)>,
    pub(crate) samples: Vec<Boundary>,
    pub(crate) sampled: u32,
    pub(crate) reached: BTreeSet<(Class, Site)>,
    pub(crate) crashes: u32,
    /// Each boundary's shards with no serving tenure, by boundary and shard: unjudged at that boundary.
    pub(crate) unserved: Vec<(u32, u32)>,
    /// What the fault script held when each boundary was sampled, by boundary: the count of episodes fired, and
    /// whether each fired episode that has a heal had healed (`Faults::healed`).
    pub(crate) fired_at: Vec<(usize, bool)>,
    pub(crate) work: Work,
    /// The drawn reconciler crashes that dropped a running loop.
    pub(crate) reconciler_crashes: u32,
    /// Each host crash's window, in crash order.
    pub(crate) windows: Vec<Window>,
    /// The background workload's INVALIDATEs that are held and unacknowledged: the cell, the object, the tenure that
    /// holds it and [`Fleet::page_counts`] of its shard at the hold.
    pub(crate) holds: Vec<(usize, u8, super::Tenure, Vec<usize>)>,
    pub(crate) delay: Delay,
}

impl CycleLog {
    /// The report's line of the log: the drawn rounds, then what the boundary witness reads, the boundaries sampled,
    /// the count of samples, the unserved entries and each boundary's record of the fault script, then the crash
    /// windows' and the workload's counts.
    pub(super) fn line(&self) -> String {
        let kinds: Vec<String> = (self.kinds.iter())
            .map(|(kind, target)| format!("{}:{target}", kind.name()))
            .collect();
        let reached: Vec<String> = (self.reached.iter())
            .map(|(class, site)| format!("{class:?}/{}", site.name()))
            .collect();
        let work = &self.work;
        let windows: Vec<String> = (self.windows.iter())
            .map(|w| format!("{}:{}/{}", w.member, w.gets, w.invalidations))
            .collect();
        format!(
            "cycles rounds {kinds:?} boundaries {} samples {} unserved {:?} fired {:?} crashes {} reached {reached:?} work spans {} gets {} served {} interrupted {} fills {} held {} acknowledged {} windows {windows:?} delayed rounds {} messages {}",
            self.sampled,
            self.samples.len(),
            self.unserved,
            self.fired_at,
            self.crashes,
            work.spans,
            work.gets,
            work.served,
            work.interrupted,
            work.fills,
            work.held,
            work.acknowledged,
            self.delay.rounds,
            self.delay.messages,
        )
    }
}

pub(crate) const REQUIRED: Descriptor = [
    (Class::ProcessDeath, &[]),
    (Class::HostOrDevice, &[Site::Response, Site::Persistence]),
    (Class::ControllerReset, &[]),
    (Class::ReplacementAttach, &[]),
];

/// The sites one crash window reached under host loss: `Response` when an owner the crash dropped held a GET, and
/// `Persistence` when it held an INVALIDATE it had not acknowledged.
pub(crate) fn reach(window: &Window) -> Vec<(Class, Site)> {
    let mut reached = Vec::new();
    if window.gets > 0 {
        reached.push((Class::HostOrDevice, Site::Response));
    }
    if window.invalidations > 0 {
        reached.push((Class::HostOrDevice, Site::Persistence));
    }
    reached
}

impl Fleet<'_> {
    /// Reads the window of `member`'s crash from the production owners of the tenures it is about to drop, and adds
    /// the sites it reached. The crash's foreground GETs drained before; each background GET in flight to a shard
    /// `member` holds collects what its client surfaced and settles interrupted ([`Fleet::interrupt`]), since its
    /// tenure drops with the host.
    pub(super) fn drop_window(&mut self, live: &mut Live<'_>, member: usize) {
        if self.config.scenario != Scenario::Cycles {
            return;
        }
        let mut window = Window {
            member: member as u32,
            gets: 0,
            invalidations: 0,
        };
        for (cell, serving) in self.cells.iter().zip(live.iter()) {
            let Some(serving) = serving.as_ref().filter(|_| cell.holder == member) else {
                continue;
            };
            let requests = serving.owner.census();
            window.gets += requests.active + requests.draining;
            window.invalidations += serving.owner.held_invalidations() as u32;
        }
        self.cycles.reached.extend(reach(&window));
        self.cycles.windows.push(window);
        let cells = &self.cells;
        let (cut, kept): (Vec<_>, Vec<_>) = std::mem::take(&mut self.flights)
            .into_iter()
            .partition(|f| f.purpose == Purpose::Background && cells[f.at].holder == member);
        self.flights = kept;
        for mut flight in cut {
            if let Some(serving) = live[flight.at]
                .as_mut()
                .filter(|s| s.tenure == flight.tenure)
            {
                super::collect(&mut serving.client, flight.id, &mut flight.bytes);
                let high_water = self.cells[flight.at].world.high_water();
                flight.surface(serving.unrouted, high_water);
            }
            self.interrupt(flight);
        }
    }

    /// Settles a background GET whose tenure dropped before its outcome: it counts interrupted, and bytes its client
    /// surfaced join the shard's history as a read cut short, judged against the object's content with the route's
    /// high-water and the client's admission of the turn they surfaced. It earns no hit.
    pub(super) fn interrupt(&mut self, flight: super::Flight) {
        self.cycles.work.interrupted += 1;
        let Some((high_water, accepted)) = flight.surfaced else {
            return;
        };
        let world = &mut self.cells[flight.at].world;
        let read = super::super::Event::Read {
            n: flight.n,
            tenure: flight.tenure,
            high_water,
            accepted,
            answer: super::super::Answer::Cut(super::super::first(flight.n), flight.bytes),
        };
        world.events.push(read);
    }

    /// The background workload of one drawn span, [`WORK_ROUND`] rounds after the span's first host round once the
    /// boundary before the span's round is sampled, the gate the round's episode waits on ([`Fleet::bounded`]): each
    /// tenure whose serving duties are open, whose host steps and whose cell [`Fleet::holds_in`] admits holds an
    /// INVALIDATE: of the span's fresh object after a FILL of it, which a cell publishes in one span of every
    /// [`FILL_SPANS`] when its storage grants the fill, and of a second fresh key otherwise. Such a tenure whose client
    /// holds no GET in flight also sends a GET of a checkpoint object outside its acknowledged INVALIDATEs, when one
    /// remains. An INVALIDATE counts as held when the owner's held count rose. The duties acknowledge it on a later
    /// turn ([`Fleet::background_acks`]); a crash before that drops it held.
    pub(super) fn background(&mut self, live: &mut Live<'_>) {
        // The span clock counts from the first host round, so the workload waits for the hosts to start.
        if self.config.scenario != Scenario::Cycles || self.hosts.is_empty() {
            return;
        }
        let span = self.cycles.work.spans as u64;
        let since = self.round - self.host_start;
        let due = FIRST_ROUND + span * SPAN_ROUNDS + WORK_ROUND;
        if span >= ROUNDS as u64 || since < due || u64::from(self.cycles.sampled) <= span {
            return;
        }
        self.cycles.work.spans += 1;
        self.cycles.work.ran.push((self.round, self.host_start));
        self.cycles.work.by_span.push([0, 0]);
        let (fill, invalidate) = background_objects(span as usize);
        for at in 0..self.cells.len() {
            let opened = live[at].as_ref().is_some_and(|serving| {
                let open = serving.duties.as_ref().map(|duties| duties.open());
                serving.duty_exit.is_none() && open == Some(crate::host::duties::Open::Opened)
            });
            if !opened || !self.stepping(at) {
                continue;
            }
            let tenure = live[at].as_ref().expect("an opened tenure").tenure;
            // A FILL goes where the INVALIDATE of its object follows, in one span of every `FILL_SPANS` a cell.
            let holds = self.holds_in(span as usize, at);
            if holds && let Some(counts) = self.cycles.work.by_span.last_mut() {
                counts[0] += 1;
            }
            let turn = span as usize % FILL_SPANS == at % FILL_SPANS;
            let submitted = self.page_counts(at);
            let serving = live[at].as_mut().expect("an opened tenure");
            let filled = holds && turn && serving.try_fill(&mut self.cells[at].world, fill);
            if filled {
                self.cycles.work.fills += 1;
                self.admit(at, tenure, super::oracles::Admitted::Fill, submitted);
            }
            let invalidate = if filled { fill } else { invalidate };
            let submitted = self.page_counts(at);
            let serving = live[at].as_mut().expect("an opened tenure");
            let before = serving.owner.held_invalidations();
            let taken = holds && super::super::hold(serving, invalidate).is_ok();
            if taken && serving.owner.held_invalidations() > before {
                let page = self.cells[at].page_key(invalidate);
                self.cells[at].unsettled.push((invalidate, page, tenure));
                self.cycles.holds.push((at, invalidate, tenure, submitted));
                self.cycles.work.held += 1;
                if let Some(counts) = self.cycles.work.by_span.last_mut() {
                    counts[1] += 1;
                }
            }
            let idle = self.flights.iter().all(|flight| flight.at != at);
            let invalidated = &self.cells[at].invalidated;
            let objects: Vec<u8> = (1..=self.config.shape.objects)
                .filter(|n| !invalidated.contains(n))
                .collect();
            // The GET goes where the INVALIDATE may: a cell an open loss watches keeps its two peer requests for the
            // loss's drawn GETs, and in a crash span only the round's targets take one.
            if idle && holds && !objects.is_empty() {
                let n = objects[span as usize % objects.len()];
                self.cycles.work.gets += 1;
                self.send(live, at, n, Purpose::Background);
            }
        }
    }

    /// Whether cell `at` holds a background INVALIDATE in drawn span `span`. A cell that an open loss watches holds
    /// none, since the untouched-shards check judges its records' requests until the loss closes. In a span whose
    /// round loses, crashes, pauses or isolates hosts, drops a host's links, stalls or loses a volume, or opens a
    /// window of device errors on it, only the cells of the round's targets hold one: the other cells are the loss's
    /// neighbours, and a crash can fall inside the targets' held window.
    fn holds_in(&self, span: usize, at: usize) -> bool {
        let watched = (self.losses.iter())
            .any(|loss| loss.episode.before.iter().any(|sampled| sampled.at == at));
        if watched {
            return false;
        }
        let Some(&(kind, target)) = self.cycles.kinds.get(span) else {
            return false;
        };
        let holder = self.cells[at].holder;
        match kind {
            Kind::Restart
            | Kind::Loss
            | Kind::Pause
            | Kind::Isolation
            | Kind::RestartOutage
            | Kind::RestartUnknown
            | Kind::LossUnknown
            | Kind::LinkDrop => holder as u64 == target,
            Kind::ZoneLoss => u64::from(self.topology.members[holder].zone.0) == target,
            Kind::Stall | Kind::VolumeLoss | Kind::DeviceError => at as u64 == target,
            Kind::ReconcilerOutage
            | Kind::ReconcilerLatency
            | Kind::DutyOutage
            | Kind::DutyLatency
            | Kind::PlaneOutage
            | Kind::ReconcilerCrash
            | Kind::LinkDelay
            | Kind::VolumeImpair => true,
        }
    }

    /// Whether cell `at` holds a background INVALIDATE its duties have not acknowledged.
    pub(super) fn holding(&self, live: &Live<'_>, at: usize) -> bool {
        let tenure = live[at].as_ref().map(|serving| serving.tenure);
        (self.cycles.holds.iter()).any(|hold| hold.0 == at && Some(hold.2) == tenure)
    }

    /// Each background INVALIDATE whose tenure's duties acknowledged it: it leaves the held set and the cell's
    /// unsettled entries, and is recorded as the shard's INVALIDATE. A hold whose tenure no longer serves leaves the
    /// held set; `Cell::close` resolved its unsettled entry.
    pub(super) fn background_acks(&mut self, live: &Live<'_>) {
        if self.config.scenario != Scenario::Cycles || self.cycles.holds.is_empty() {
            return;
        }
        for (at, n, tenure, submitted) in std::mem::take(&mut self.cycles.holds) {
            let Some(serving) = live[at].as_ref().filter(|serving| serving.tenure == tenure) else {
                continue;
            };
            let key = crate::storage::warm_sim::object_key(n);
            let acknowledged = (serving.duties.as_ref())
                .is_some_and(|duties| duties.acknowledged().iter().any(|(of, _)| *of == key));
            if !acknowledged {
                self.cycles.holds.push((at, n, tenure, submitted));
                continue;
            }
            let cell = &mut self.cells[at];
            cell.unsettled
                .retain(|entry| !(entry.0 == n && entry.2 == tenure));
            // The history holds the INVALIDATE of a published object; a fresh key's leaves no object to judge.
            if cell.world.objects.iter().any(|object| object.n == n) {
                let event = super::super::Event::Invalidate {
                    n,
                    tenure: Some(tenure),
                };
                cell.world.events.push(event);
            }
            cell.invalidated.insert(n);
            self.cycles.work.acknowledged += 1;
            self.admit(at, tenure, super::oracles::Admitted::Invalidate, submitted);
        }
    }

    pub(super) fn boundary(&mut self, live: &mut Live<'_>) -> Result<(), Stopped> {
        if self.config.scenario != Scenario::Cycles {
            return Ok(());
        }
        let next = self.cycles.sampled as usize;
        if next >= ROUNDS {
            return Ok(());
        }
        let since = self.round - self.host_start;
        let round = FIRST_ROUND + next as u64 * SPAN_ROUNDS;
        if since + 1 < round {
            return Ok(());
        }
        // Every episode of the drawn rounds before this boundary fires first: a late boundary moves a crash drawn
        // after the workload past this boundary's round (`Fleet::bounded`), and a volume loss's release fires on its
        // own clock after the loss.
        let kinds = self.cycles.kinds.iter().take(next);
        let before: usize = kinds.map(|(kind, _)| kind.episodes()).sum();
        if self.faults.fired.iter().take(before).any(Option::is_none) {
            return Ok(());
        }
        // A boundary samples the fleet at rest. Until then the host loop heals the fired episodes and runs the queued
        // owner processes on its turns, and the round's episode waits for the sample (`Fleet::bounded`). A tenure
        // that named its exit and waits for the turn that tears it down (`Fleet::ending`) is not at rest either: the
        // teardown queues its process's next incarnation, which reads the shard's records, and the sample would
        // read the tables of an owner about to close. The drain's turns can leave such a tenure behind, once the GET
        // its teardown waited for has settled.
        if !self.rested() || self.ending(live) {
            return Ok(());
        }
        self.drain(live)?;
        if !self.rested() || self.ending(live) {
            return Ok(());
        }
        self.sample_boundary(live);
        Ok(())
    }

    /// Whether the fleet is at rest: every fired episode has healed, every bring-up has risen, and the host loop holds
    /// no restart of a named owner or of a returned host, no next incarnation of an owner process and no takeover
    /// witness, queued or held, for a standby's period. Such a process or period reads its shard's records when it
    /// runs, so an episode that fired ahead of it would sample that shard as untouched and then see the read. Each
    /// reconciler whose loop dropped has also started its next incarnation: a drawn crash drops a loop only on a
    /// running reconciler ([`Fleet::crash_reconciler`]), so the next round's episode waits with its boundary for the
    /// restart. A fresh activation the host loop has yet to run keeps the fleet from rest as a queued process does,
    /// since it reads and writes its shard's records when it runs: one that is due, a first activation or a retry
    /// ([`Fleet::fresh_due`]), and one refused for the first time that waits for its retry's turn
    /// ([`Fleet::fresh_first`]). A cell whose device reads `Device::Lost`, whose operator's release (`Action::Release`)
    /// has fired and whose record still names the lost volume active keeps the fleet from rest as well: the flip
    /// writes that shard's record when it runs, so an episode that fired ahead of it would sample the shard as
    /// untouched and then see the write. The queues hold what the host loop has yet to run and no tenure's own state:
    /// a tenure that named its exit and waits for its teardown is in none of them, and [`Fleet::boundary`] reads it
    /// from the live tenures (`Fleet::ending`).
    pub(super) fn rested(&self) -> bool {
        use super::reconcile::Status::Running;
        use super::volumes::Device;
        let down = self.reconcilers.iter().any(|actor| actor.status != Running);
        let released = |at: usize| {
            let script = self.faults.episodes.iter().zip(&self.faults.fired);
            let mut fired = script.filter(|(_, fired)| fired.is_some());
            fired.any(|(episode, _)| episode.action == Action::Release(at))
        };
        let unflipped = self.cells.iter().enumerate().any(|(at, cell)| {
            cell.device == Device::Lost
                && released(at)
                && self.record_now(at).active == cell.placement.volume
        });
        self.faults.healed()
            && self.rises.is_empty()
            && self.restarts.is_empty()
            && self.returns.is_empty()
            && self.reruns.is_empty()
            && self.refused.is_empty()
            && self.nominated.is_empty()
            && self.held_witness.is_none()
            && !down
            && self.fresh_due().is_none()
            && !self.fresh_first()
            && !unflipped
    }

    /// Whether an episode set for round `at` may fire: in a drawn-cycles run, once the boundary before its round is
    /// sampled, and for an episode set after its span's [`WORK_ROUND`], once the span's workload ran as many rounds
    /// ago as `at` follows the work round. A boundary sampled at its round runs the workload at the work round, so the
    /// episode fires at `at`; a boundary sampled late moves the workload and the episode by the same rounds.
    pub(super) fn bounded(&self, at: u64) -> bool {
        if self.config.scenario != Scenario::Cycles || at < FIRST_ROUND {
            return true;
        }
        let (span, offset) = (
            (at - FIRST_ROUND) / SPAN_ROUNDS,
            (at - FIRST_ROUND) % SPAN_ROUNDS,
        );
        let ran = self.cycles.work.ran.get(span as usize);
        u64::from(self.cycles.sampled) > span
            && (offset <= WORK_ROUND
                || ran.is_some_and(|&(ran, _)| self.round >= ran + offset - WORK_ROUND))
    }

    pub(super) fn last_boundary(&mut self, live: &Live<'_>) {
        if self.config.scenario == Scenario::Cycles {
            self.sample_boundary(live);
        }
    }

    fn sample_boundary(&mut self, live: &Live<'_>) {
        let round = self.cycles.sampled;
        let fired = self
            .faults
            .fired
            .iter()
            .filter(|fired| fired.is_some())
            .count();
        self.cycles.fired_at.push((fired, self.faults.healed()));
        if (round as usize) < ROUNDS {
            self.cycles.work.bounded.push(self.round);
        }
        for at in 0..self.cells.len() {
            let Some(serving) = live.get(at).and_then(Option::as_ref) else {
                let shard = self.cells[at].placement.shard.get();
                self.cycles.unserved.push((round, shard));
                continue;
            };
            let pool = serving.storage.pool_report();
            let ledger = pool.as_ref().and_then(|pool| pool.ledger);
            let transients = pool.as_ref().zip(ledger).map(|(pool, ledger)| {
                [
                    ledger.slots.filling as u64,
                    ledger.raw.reserved as u64,
                    pool.pending_marks as u64,
                    pool.escrow_units,
                    serving.owner.held_invalidations() as u64,
                    ledger.slots.quarantined as u64,
                ]
            });
            let tables = tables(serving.storage, &mut Lenses::default());
            self.cycles.samples.push(Boundary {
                round,
                shard: self.cells[at].placement.shard.get(),
                transients,
                tables,
            });
        }
        self.cycles.sampled += 1;
    }
}

use super::hosts::{
    CYCLE_BOUNDARIES, CYCLE_ERRORS, CYCLE_LOSSES, CYCLE_ROUNDS, CYCLE_UNREAD, CYCLE_UNTOUCHED,
    CYCLE_WINDOWS, CYCLE_WORK,
};
use super::oracles::CYCLE_TRANSIENT;

pub(crate) fn broken(report: &Report) -> Option<Verdict> {
    let log = &report.cycles;
    for boundary in &log.samples {
        let at = format!("boundary {} shard {}", boundary.round, boundary.shard);
        if let Some(transients) = boundary.transients
            && transients.iter().any(|&count| count != 0)
        {
            return Some(Verdict::Fail(
                CYCLE_TRANSIENT,
                format!("{at}: {transients:?}"),
            ));
        }
        if let Tables::Violated(rule) = boundary.tables {
            return Some(Verdict::Fail(rule, at));
        }
    }
    None
}

/// The episodes the drawn rounds `kinds` install: [`Kind::episodes`] of each round's kind.
fn drawn_episodes(kinds: &[Drawn]) -> usize {
    kinds.iter().map(|(kind, _)| kind.episodes()).sum()
}

pub(crate) fn witnesses(report: &Report) -> Vec<(bool, &'static str)> {
    let log = &report.cycles;
    // Every drawn episode fires: the hosts' log holds a firing round for each episode the drawn rounds install, a
    // composed round's two and a volume loss's three among them, and for no other.
    let fired = &report.hosts.fired;
    let fired = fired.len() == drawn_episodes(&log.kinds) && fired.iter().all(Option::is_some);
    // Each drawn reconciler crash dropped a running loop: one that fired on a reconciler already down counts none.
    let crashes = (log.kinds.iter()).filter(|(kind, _)| *kind == Kind::ReconcilerCrash);
    let dropped = log.reconciler_crashes as usize == crashes.count();
    let read = (log.samples.iter())
        .all(|b| b.transients.is_some() && !matches!(b.tables, Tables::Unreadable(_)));
    // Each boundary holds a sample: one that names every shard unserved read no tenure's counts or tables.
    let sampled =
        (0..=ROUNDS as u32).all(|round| log.samples.iter().any(|sample| sample.round == round));
    let untouched = match report.verdicts.untouched {
        Verdict::Pass => true,
        Verdict::Unrun(why) => why == super::oracles::NO_OVERLAP,
        _ => false,
    };
    vec![
        (fired && log.kinds.len() == ROUNDS && dropped, CYCLE_ROUNDS),
        (boundaries_complete(report), CYCLE_BOUNDARIES),
        (read && sampled, CYCLE_UNREAD),
        (untouched, CYCLE_UNTOUCHED),
        (worked(&log.work), CYCLE_WORK),
        (windowed(report), CYCLE_WINDOWS),
        (errored(report), CYCLE_ERRORS),
        (lost(report), CYCLE_LOSSES),
    ]
}

/// Whether each drawn volume loss lost the volume of the cell it drew and the operator's release cleared that shard's
/// held receipt, and no other volume was lost or receipt cleared ([`lost_and_released`]). `Topology::draw` numbers
/// cell `at`'s shard `at + 1`.
pub(crate) fn lost(report: &Report) -> bool {
    let drawn: Vec<u32> = (report.cycles.kinds.iter())
        .filter(|(kind, _)| *kind == Kind::VolumeLoss)
        .map(|&(_, at)| at as u32 + 1)
        .collect();
    lost_and_released(&drawn, &report.volumes)
}

/// Whether the run's failed device commands follow its draw: a run that drew a window of device errors failed a
/// device command in one, and a run that drew none failed no device command, since the fleet fails a command only in
/// a window ([`Fleet::device_errors`]). The count is the run's and no window's, so a window that failed no command
/// beside one that did passes.
pub(crate) fn errored(report: &Report) -> bool {
    let drawn = (report.cycles.kinds.iter()).any(|(kind, _)| *kind == Kind::DeviceError);
    drawn == (report.volumes.errored > 0)
}

/// Whether the background workload ran in every drawn span once the hosts had started, each inside its span at the
/// later of the span's [`WORK_ROUND`] and the round at which the boundary before the span's round was sampled; held
/// an INVALIDATE on every tenure of each span that [`Fleet::holds_in`] admits, the spans' holds summing to the run's;
/// and sent a GET, published a FILL and held an INVALIDATE over the run. A span whose round crashed or lost every
/// admitted tenure before its workload ([`OFFSETS`]) admits none and holds none.
pub(crate) fn worked(work: &Work) -> bool {
    let mut rounds = work.ran.iter().zip(&work.bounded).enumerate();
    let scheduled = rounds.all(|(span, (&(round, start), &bounded))| {
        let first = start + FIRST_ROUND + span as u64 * SPAN_ROUNDS;
        start > 0 && round == bounded.max(first + WORK_ROUND) && round < first + SPAN_ROUNDS
    });
    work.spans as usize == ROUNDS
        && work.ran.len() == ROUNDS
        && work.bounded.len() == ROUNDS
        && scheduled
        && work.by_span.len() == ROUNDS
        && (work.by_span.iter()).all(|&[holding, held]| held == holding)
        && (work.by_span.iter()).map(|&[_, held]| held).sum::<u32>() == work.held
        && work.gets > 0
        && work.fills > 0
        && work.held > 0
}

/// Whether the log read one window a host crash, its windows number the host crashes its drawn kinds define
/// ([`Kind::crashed`], with the hosts of a zone from the run's shape), and the census's reached sites are exactly
/// those its windows reached. A crash that meets a host already down counts no crash and reads no window, so a run
/// with fewer windows than its drawn kinds define takes no credit for a round whose crash dropped no tenure.
pub(crate) fn windowed(report: &Report) -> bool {
    let log = &report.cycles;
    let zone = report.config.shape.hosts as usize;
    let drawn: usize = (log.kinds.iter()).map(|(kind, _)| kind.crashed(zone)).sum();
    let reached: BTreeSet<(Class, Site)> = log.windows.iter().flat_map(reach).collect();
    log.windows.len() == log.crashes as usize
        && log.windows.len() == drawn
        && reached == log.reached
}

/// Whether the run sampled a boundary before each drawn round and after the last, and each boundary names every
/// shard of the run's shape once, as a sample of its serving tenure or as unserved: boundary `k` was sampled with
/// exactly the episodes of the `k` rounds before it fired, each of them that has a heal healed, and the last with all
/// of them. Episodes fire in script order. Each drawn round's episodes fire together, in a later round than the
/// preceding group's, so the episodes fired by boundary `k` are those of the script's first `k` rounds. The one
/// episode that fires apart from its round's is a volume loss's release ([`RELEASE_EPISODE`]), in a later round
/// than the loss. A sample taken while a fired episode awaits its heal judges the tenures under that fault and not
/// at rest. The log draws [`ROUNDS`] rounds, so its boundaries' records number the boundaries.
pub(crate) fn boundaries_complete(report: &Report) -> bool {
    let log = &report.cycles;
    let boundaries = ROUNDS + 1;
    // `Topology::draw` numbers the shape's shards from 1.
    let shards = 1..=report.config.shape.shards;
    let mut named: BTreeMap<(u32, u32), usize> = BTreeMap::new();
    let sampled = log
        .samples
        .iter()
        .map(|sample| (sample.round, sample.shard));
    for key in sampled.chain(log.unserved.iter().copied()) {
        *named.entry(key).or_default() += 1;
    }
    let every = (0..boundaries as u32).all(|round| {
        shards
            .clone()
            .all(|shard| named.get(&(round, shard)) == Some(&1))
    });
    // Each boundary's count of fired episodes, sampled with every one of them that has a heal healed.
    let mut fired = vec![(0, true)];
    for (kind, _) in &log.kinds {
        fired.push((fired[fired.len() - 1].0 + kind.episodes(), true));
    }
    // The episodes of one drawn round fire in one round, and each drawn round's in a later round than the last's. A
    // volume loss's operator release fires on its own clock after the loss, before the next drawn round: its trigger
    // reads the round of the loss, which the fleet sets once the loss's round fired its episodes, so the release
    // fires in a later round than the loss.
    let mut later = Vec::new();
    for (kind, _) in &log.kinds {
        for episode in 0..kind.episodes() {
            later.push(matches!(
                (kind, episode),
                (_, 0) | (Kind::VolumeLoss, RELEASE_EPISODE)
            ));
        }
    }
    let rounds = &report.hosts.fired;
    let in_order = rounds.len() == drawn_episodes(&log.kinds)
        && rounds.len() == later.len()
        && rounds.iter().all(Option::is_some)
        && (1..rounds.len()).all(|episode| match later[episode] {
            true => rounds[episode - 1] < rounds[episode],
            false => rounds[episode - 1] == rounds[episode],
        });
    log.sampled as usize == boundaries
        && named.len() == boundaries * shards.count()
        && every
        && fired.len() == boundaries
        && log.fired_at == fired
        && in_order
}

/// What a passing run of [`discovery`] keeps for its closing lines.
pub(crate) struct Ran {
    pub(crate) identity: String,
    pub(crate) reached: BTreeSet<(Class, Site)>,
    kinds: Vec<Drawn>,
    samples: usize,
    crashes: u32,
    takeovers: u32,
    untouched: bool,
}

/// The crash-window census of `reports` under [`REQUIRED`], through the warm cycles' census, which refuses a
/// descriptor that requires an undecided site and two runs of one identity.
///
/// # Errors
///
/// The census's refusal.
pub(crate) fn census(reports: &[Ran]) -> Result<Vec<(Class, Site, Status)>, Refused> {
    let runs: Vec<(&str, &BTreeSet<(Class, Site)>)> = (reports.iter())
        .map(|ran| (ran.identity.as_str(), &ran.reached))
        .collect();
    census_of(&REQUIRED, &runs)
}

/// The configuration of the drawn cycles' row on `root`: the `large` layout under [`Kinds::DRAWN`], drawn spread, so
/// each run meets every kind that stays legal and the row's runs meet the kinds in more orders than a draw with
/// return gives them. A case that draws `Config::large` or names a set of its own keeps the draw with return.
pub(crate) fn row_config(root: u64) -> Config {
    Config {
        drawn: Kinds::DRAWN.spread(),
        ..Config::large(root)
    }
}

/// Runs the drawn cycles of [`row_config`] on each of `roots`, as [`discover`] does.
///
/// # Errors
///
/// As [`discover`].
pub(crate) fn discovery(roots: std::ops::RangeInclusive<u64>) -> Result<Vec<String>, String> {
    discover(roots.map(row_config))
}

/// Runs and replays each of `configs` and returns one line a run, the crash-window census, the drawn kinds' counts
/// and the totals. The first passing run's report also goes through the boundary ledger's planted forms
/// ([`controls`]), and every passing run's report through the window controls ([`unwindowed`]).
///
/// # Errors
///
/// When a run stops, ends without credit pass or replays to another report: the count of such runs, each with its
/// root and its reason, the run lines so far and the report lines of the first of them that ended with a report; a
/// stopped run has none. The first passing run's report returns the error of [`controls`], which refuses a report
/// with no boundary sample and a planted form that reads otherwise than its own, and each passing run's report the
/// error of [`unwindowed`]; either error is followed by the count of the runs that failed ahead of that report,
/// each with its root and its reason, when there are any. No run to judge, with `configs` empty, is an error, and
/// a census that refuses the runs returns its refusal.
pub(crate) fn discover(configs: impl Iterator<Item = Config>) -> Result<Vec<String>, String> {
    discover_by(configs, replay)
}

/// [`discover`] with each run's recording replayed by `replayed`.
///
/// # Errors
///
/// As [`discover`].
pub(crate) fn discover_by(
    configs: impl Iterator<Item = Config>,
    replayed: impl Fn(&Config, &super::Recording) -> Result<Report, Stopped>,
) -> Result<Vec<String>, String> {
    let (mut lines, mut reports, mut failed, mut first) =
        (Vec::new(), Vec::new(), Vec::new(), None);
    for config in configs {
        let root = config.root;
        let report = match run(&config) {
            Ok(report) => report,
            Err(stopped) => {
                failed.push(format!("root {root}: {stopped:?}"));
                continue;
            }
        };
        let replayed = replayed(&config, &report.recording());
        lines.push(super::catalog::verdict_line(
            "fleet: cycles",
            &report,
            |_| true,
        ));
        // A run is credited by credit pass beside an equal replay, under every profile.
        let entry = Entry {
            required: Required::Pass,
            ..Entry::new("cycles", config)
        };
        let credited = entry.credited(&report, &replayed);
        if let Err(why) = credited {
            failed.push(format!("root {root}: {why}"));
            first.get_or_insert_with(|| report.lines().join("\n"));
            continue;
        }
        let checked = if reports.is_empty() {
            controls(&report)
        } else {
            Ok(())
        };
        if let Err(why) = checked.and_then(|()| unwindowed(&report)) {
            if failed.is_empty() {
                return Err(why);
            }
            let count = failed.len();
            return Err(format!("{why}\n{count} runs failed: {}", failed.join("; ")));
        }
        reports.push(Ran {
            identity: report.identity,
            reached: report.cycles.reached,
            kinds: report.cycles.kinds,
            samples: report.cycles.samples.len(),
            crashes: report.cycles.crashes,
            takeovers: report.takeovers,
            untouched: report.verdicts.untouched == Verdict::Pass,
        });
    }
    if !failed.is_empty() {
        let first = first.unwrap_or_default();
        return Err(format!(
            "{} runs failed: {}\n{}\n{first}",
            failed.len(),
            failed.join("; "),
            lines.join("\n")
        ));
    }
    if reports.is_empty() {
        return Err("no run to judge".to_owned());
    }
    let rows =
        census(&reports).map_err(|refused| format!("the census refused the runs: {refused:?}"))?;
    let count = |status: Status| rows.iter().filter(|(.., of)| *of == status).count();
    let gaps: Vec<String> = (rows.iter())
        .filter(|(.., status)| *status == Status::Gap)
        .map(|(class, site, _)| format!("{class:?}/{}", site.name()))
        .collect();
    lines.push(format!(
        "fleet: cycles census: covered {} gap {} undecided {} not-required {}; gaps {gaps:?}",
        count(Status::Covered),
        count(Status::Gap),
        count(Status::Undecided),
        count(Status::NotRequired)
    ));
    // The composed line counts each kind the case draws.
    let drawn = Kind::ALL
        .into_iter()
        .filter(|&kind| Kinds::DRAWN.contains(kind));
    let mut kinds: BTreeMap<Kind, u32> = drawn.map(|kind| (kind, 0)).collect();
    for report in &reports {
        for (kind, _) in &report.kinds {
            *kinds.entry(*kind).or_default() += 1;
        }
    }
    let counts: Vec<String> = (kinds.iter())
        .map(|(kind, count)| format!("{} {count}", kind.name()))
        .collect();
    lines.push(format!("fleet: cycles composed: {}", counts.join(", ")));
    let samples: usize = reports.iter().map(|r| r.samples).sum();
    let crashes: u32 = reports.iter().map(|r| r.crashes).sum();
    let takeovers: u32 = reports.iter().map(|r| r.takeovers).sum();
    let untouched = reports.iter().filter(|r| r.untouched).count();
    lines.push(format!(
        "fleet: cycles: {} runs of {ROUNDS} rounds passed and replayed; boundary samples {samples} conserved; crashes {crashes}; owner changes {takeovers}; untouched shards passed in {untouched} runs; boundary controls failed by name",
        reports.len()
    ));
    Ok(lines)
}

/// Runs `config`, replays its recording and credits the run as a cycles entry of required outcome pass: the report
/// when it earns credit beside an equal replay.
///
/// # Errors
///
/// `root N: ` and the stop, the credit's refusal or the replay's difference.
fn credited_run(config: Config) -> Result<Report, String> {
    let root = config.root;
    let report = run(&config).map_err(|stopped| format!("root {root}: {stopped:?}"))?;
    let replayed = replay(&config, &report.recording());
    let entry = Entry {
        required: Required::Pass,
        ..Entry::new("cycles", config)
    };
    let credited = entry.credited(&report, &replayed);
    credited.map_err(|why| format!("root {root}: {why}"))?;
    Ok(report)
}

/// The error of a set loop whose runs `failed`: their count, each run's reason, and the run lines so far.
fn failed_runs(failed: &[String], lines: &[String]) -> String {
    format!(
        "{} runs failed: {}\n{}",
        failed.len(),
        failed.join("; "),
        lines.join("\n")
    )
}

/// The roots of the drawn cycles under a link delay ([`delayed_discovery`]).
pub(crate) const DELAY_ROOTS: std::ops::RangeInclusive<u64> = 1..=4;

/// The kinds the drawn cycles under a link delay draw from ([`delayed_discovery`]): [`Kinds::DRAWN`] and
/// [`Kind::LinkDelay`].
pub(crate) const DELAY_KINDS: Kinds = Kinds::DRAWN.with(Kind::LinkDelay);

/// The roots of the drawn cycles under windows of device errors ([`errored_discovery`]).
pub(crate) const ERROR_ROOTS: std::ops::RangeInclusive<u64> = 1..=4;

/// The kinds the drawn cycles under windows of device errors draw from ([`errored_discovery`]): [`Kinds::DRAWN`] and
/// [`Kind::DeviceError`].
pub(crate) const ERROR_KINDS: Kinds = Kinds::DRAWN.with(Kind::DeviceError);

/// Whether a run's drawn link delays were in force: each of the `delays` drawn rounds of [`Kind::LinkDelay`] held a
/// delay on some pair of hosts for [`LINK_ROUNDS`] host rounds at least, its own rounds counted apart, and the run sent
/// a message under one; or the run drew none and delayed neither a round nor a message.
pub(crate) fn delayed(delays: usize, delay: &Delay) -> bool {
    match delays {
        0 => *delay == Delay::default(),
        _ => {
            let held = delay.held.iter().map(|&rounds| u64::from(rounds));
            delay.held.len() == delays
                && held.clone().all(|rounds| rounds >= LINK_ROUNDS)
                && held.sum::<u64>() == u64::from(delay.rounds)
                && delay.messages > 0
        }
    }
}

/// Runs the drawn cycles of `Config::large` with [`DELAY_KINDS`] on each of `roots`: each
/// run must end with credit pass beside an equal replay, and its drawn link delays must have been in force
/// ([`delayed`]). Under a link delay the untouched-shards check can read unrun, since the delayed rounds move the
/// windows its neighbour GETs must fall in, so these runs witness no pass of it; every other fleet check judges them.
/// Returns one line a run and a closing line with the delays drawn and the rounds and messages they delayed.
///
/// # Errors
///
/// When a run stops, ends without credit pass, replays to another report or drew a delay that was not in force, and
/// when no run drew a delay: the count of such runs with each root and reason, and the run lines so far.
pub(crate) fn delayed_discovery(
    roots: std::ops::RangeInclusive<u64>,
) -> Result<Vec<String>, String> {
    let (mut lines, mut failed) = (Vec::new(), Vec::new());
    let (mut runs, mut delays, mut total) = (0, 0, Delay::default());
    for root in roots {
        let config = Config {
            drawn: DELAY_KINDS,
            ..Config::large(root)
        };
        let report = match credited_run(config) {
            Ok(report) => report,
            Err(why) => {
                failed.push(why);
                continue;
            }
        };
        let log = &report.cycles;
        let drawn = (log.kinds.iter())
            .filter(|(kind, _)| *kind == Kind::LinkDelay)
            .count();
        if !delayed(drawn, &log.delay) {
            failed.push(format!(
                "root {root}: {drawn} link delays drawn and {:?} held",
                log.delay
            ));
            continue;
        }
        lines.push(format!(
            "fleet: cycles-delay root {root}: credit pass; link delays {drawn}; delayed rounds {} messages {}; rounds by delay {:?}; identity {}",
            log.delay.rounds, log.delay.messages, log.delay.held, report.identity
        ));
        runs += 1;
        delays += drawn;
        total.rounds += log.delay.rounds;
        total.messages += log.delay.messages;
    }
    if delays == 0 && failed.is_empty() {
        failed.push("no run drew a link delay".to_owned());
    }
    if !failed.is_empty() {
        return Err(failed_runs(&failed, &lines));
    }
    lines.push(format!(
        "fleet: cycles-delay: {runs} runs of {ROUNDS} rounds under link delays passed and replayed; link delays {delays}; delayed rounds {}; messages sent under a delay {}",
        total.rounds, total.messages
    ));
    Ok(lines)
}

/// Runs the drawn cycles of `Config::large` with [`ERROR_KINDS`] on each of `roots`: each
/// run must end with credit pass beside an equal replay, which holds the witness that each run that drew windows of
/// device errors failed a device command in one ([`errored`]). The windows move the rounds of the requests the
/// untouched-shards check needs, so these runs witness no pass of it. Returns one line a run and a closing line with
/// the windows drawn and the commands they failed.
///
/// # Errors
///
/// When a run stops, ends without credit pass or replays to another report, and when no run drew a window: the count
/// of such runs with each root and reason, and the run lines so far.
pub(crate) fn errored_discovery(
    roots: std::ops::RangeInclusive<u64>,
) -> Result<Vec<String>, String> {
    let (mut lines, mut failed) = (Vec::new(), Vec::new());
    let (mut runs, mut windows, mut commands) = (0, 0, 0);
    for root in roots {
        let config = Config {
            drawn: ERROR_KINDS,
            ..Config::large(root)
        };
        let report = match credited_run(config) {
            Ok(report) => report,
            Err(why) => {
                failed.push(why);
                continue;
            }
        };
        let drawn = (report.cycles.kinds.iter())
            .filter(|(kind, _)| *kind == Kind::DeviceError)
            .count();
        let errored = report.volumes.errored;
        lines.push(format!(
            "fleet: cycles-errors root {root}: credit pass; error windows {drawn}; failed commands {errored}; identity {}",
            report.identity
        ));
        runs += 1;
        windows += drawn;
        commands += errored;
    }
    if windows == 0 && failed.is_empty() {
        failed.push("no run drew a window of device errors".to_owned());
    }
    if !failed.is_empty() {
        return Err(failed_runs(&failed, &lines));
    }
    lines.push(format!(
        "fleet: cycles-errors: {runs} runs of {ROUNDS} rounds under device-error windows passed and replayed; error windows {windows}; failed commands {commands}"
    ));
    Ok(lines)
}

/// Whether a run's drawn volume losses were in force with their release: the shards whose volume was lost and those
/// whose held receipt the operator's release cleared are each exactly `drawn`, the shards of the drawn rounds of
/// [`Kind::VolumeLoss`] in draw order, so a run that drew none lost no volume and cleared no receipt.
pub(crate) fn lost_and_released(drawn: &[u32], volumes: &super::volumes::VolumeLog) -> bool {
    volumes.lost == drawn && volumes.cleared == drawn
}

/// The roots of the drawn cycles on two reconcilers a zone ([`reconciled_discovery`]).
pub(crate) const RECONCILER_ROOTS: std::ops::RangeInclusive<u64> = 1..=2;

/// What a run on two reconcilers a zone shows of its reconcilers: the reconcilers that ticked, each counted by a
/// tick that names its zone under its actor (`oracles::of_loop`), the drawn reconciler faults, and those faults that
/// reached their reconciler alone ([`Reconciled::reaches`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub(crate) struct Reconciled {
    pub(crate) ticking: usize,
    pub(crate) faults: usize,
    pub(crate) reached: usize,
}

impl Reconciled {
    /// Reads the reconciler ticks and store windows of `degraded` against the drawn rounds `kinds` of a topology of
    /// `shape`, whose reconcilers' actors follow its members'. Each drawn round's episodes take the next script
    /// positions, so a drawn reconciler fault's window carries the position its round's episodes start at.
    pub(crate) fn of(
        degraded: &super::degraded::DegradedLog,
        kinds: &[Drawn],
        shape: &super::Shape,
    ) -> Self {
        let members = shape.members();
        let (mut faults, mut reached, mut episode) = (0, 0, 0);
        for &(kind, target) in kinds {
            let at = episode;
            episode += kind.episodes();
            let action = match kind {
                Kind::ReconcilerOutage => Action::Outage,
                Kind::ReconcilerLatency => Action::Latency(super::degraded::LATENCY_ROUNDS),
                _ => continue,
            };
            faults += 1;
            let named = members + target as u32 - 1;
            reached += usize::from(Self::reaches(degraded, (at, action), named, shape));
        }
        // A reconciler ticked where the log holds a tick of its zone's loops under its actor.
        let looped =
            (degraded.ticks.iter()).filter(|tick| super::oracles::of_loop(shape, tick, tick.zone));
        let actors: BTreeSet<u32> = looped.map(|tick| tick.actor).collect();
        Self {
            ticking: actors.len(),
            faults,
            reached,
        }
    }

    /// Whether the drawn reconciler fault of script position `episode` and store action `action` reached reconciler
    /// `named` alone: exactly one window holds that position, of that action and listing `named` alone; it healed;
    /// `named`'s first tick is a tick of its zone's loops and another reconciler `shape` runs in that zone ticked
    /// as one in the window's rounds `fired..healed` (`oracles::of_loop`); an outage stopped a request of
    /// `named` in them and none of that peer's, and the fleet took a latency charge of `named` in the rounds
    /// `fired..=healed` and none of that peer's, the heal's round holding the charge of a request sent in the last
    /// round in force. A charge is a row of one round or more: a row that charged no round defers no tick, so it
    /// reaches neither the named reconciler nor its peer.
    pub(crate) fn reaches(
        degraded: &super::degraded::DegradedLog,
        (episode, action): (usize, Action),
        named: u32,
        shape: &super::Shape,
    ) -> bool {
        use super::faults::Reach;
        let ticks = &degraded.ticks;
        let mut of = degraded
            .windows
            .iter()
            .filter(|window| window.episode == episode);
        let (Some(window), None) = (of.next(), of.next()) else {
            return false;
        };
        let (Some(healed), Some((_, sent))) = (window.healed(), window.during()) else {
            return false;
        };
        if window.action != action || window.reach != Reach::Listed(vec![named]) {
            return false;
        }
        use super::oracles::{loop_zone, of_loop};
        let Some(zone) = (ticks.iter())
            .find(|tick| tick.actor == named)
            .map(|tick| tick.zone)
            .filter(|zone| loop_zone(shape, named) == Some(*zone))
        else {
            return false;
        };
        let peers: BTreeSet<u32> = (ticks.iter())
            .filter(|tick| {
                of_loop(shape, tick, zone)
                    && tick.actor != named
                    && (window.fired..healed).contains(&tick.round)
            })
            .map(|tick| tick.actor)
            .collect();
        let of_actor = |actor: u32| (sent.iter()).filter(move |((of, _), _)| *of == actor);
        let stopped = |actor: u32| of_actor(actor).map(|(_, sent)| sent.stopped).sum::<u64>();
        let charged = |actor: u32| {
            (degraded.charges.iter()).any(|&(of, round, charge)| {
                of == actor && charge > 0 && (window.fired..=healed).contains(&round)
            })
        };
        let outage = action == Action::Outage;
        let took = if outage {
            stopped(named) > 0
        } else {
            charged(named)
        };
        let spared = |peer: u32| {
            if outage {
                stopped(peer) == 0
            } else {
                !charged(peer)
            }
        };
        took && !peers.is_empty() && peers.iter().all(|&peer| spared(peer))
    }

    /// Whether every reconciler of the shape ticked and every drawn reconciler fault reached its named reconciler
    /// alone beside a ticking peer of its zone.
    pub(crate) fn complete(self, shape: &super::Shape) -> bool {
        let reconcilers = usize::from(shape.zones) * usize::from(shape.reconcilers);
        self.ticking == reconcilers && self.reached == self.faults
    }
}

/// The configuration of the drawn cycles on two reconcilers a zone for `root`: `Config::large` with two reconcilers
/// a zone and [`Kinds::DRAWN`] less the reconciler crash, since [`Reconciled`] judges a drawn reconciler fault by its
/// store window and a crash opens none.
pub(crate) fn reconciled_config(root: u64) -> Config {
    let mut config = Config {
        drawn: Kinds::DRAWN.without(Kind::ReconcilerCrash),
        ..Config::large(root)
    };
    config.shape.reconcilers = 2;
    config
}

/// Runs the drawn cycles of [`reconciled_config`] on each of `roots`: each
/// run must end with credit pass beside an equal replay, every reconciler of the four must have ticked, and each
/// drawn reconciler fault must have reached the one reconciler it names while the other reconciler of its zone ticked
/// ([`Reconciled::complete`]). Returns one line a run, with the reconcilers that ticked and the drawn faults beside
/// those that reached their named reconciler, and a closing line with the runs and the faults summed over them.
///
/// # Errors
///
/// When a run stops, ends without credit pass, replays to another report or reads short of [`Reconciled::complete`],
/// and when no run drew a reconciler fault: the count of such runs with each root and reason, and the run lines so
/// far.
pub(crate) fn reconciled_discovery(
    roots: std::ops::RangeInclusive<u64>,
) -> Result<Vec<String>, String> {
    let (mut lines, mut failed) = (Vec::new(), Vec::new());
    let (mut runs, mut faults) = (0, 0);
    for root in roots {
        let config = reconciled_config(root);
        let shape = config.shape;
        let report = match credited_run(config) {
            Ok(report) => report,
            Err(why) => {
                failed.push(why);
                continue;
            }
        };
        let reconciled = Reconciled::of(&report.degraded, &report.cycles.kinds, &shape);
        if !reconciled.complete(&shape) {
            failed.push(format!("root {root}: {reconciled:?}"));
            continue;
        }
        lines.push(format!(
            "fleet: cycles-reconcilers root {root}: credit pass; reconcilers ticked {}; reconciler faults {} reached {}; identity {}",
            reconciled.ticking, reconciled.faults, reconciled.reached, report.identity
        ));
        runs += 1;
        faults += reconciled.faults;
    }
    if faults == 0 && failed.is_empty() {
        failed.push("no run drew a reconciler fault".to_owned());
    }
    if !failed.is_empty() {
        return Err(failed_runs(&failed, &lines));
    }
    lines.push(format!(
        "fleet: cycles-reconcilers: {runs} runs of {ROUNDS} rounds on two reconcilers a zone passed and replayed; reconciler faults {faults}, each reaching its named reconciler"
    ));
    Ok(lines)
}

/// The window controls of one passing run: the report without its first store window and the report without its
/// first control-plane outage each fail [`UNSCRIPTED`](super::oracles::UNSCRIPTED), since every store window and
/// every plane outage the run's drawn rounds define has its window. A report that holds neither runs no control.
///
/// # Errors
///
/// The verdict of an altered copy that reads another verdict.
fn unwindowed(report: &Report) -> Result<(), String> {
    let mut altered = Vec::new();
    if !report.degraded.windows.is_empty() {
        let mut windowless = report.clone();
        windowless.degraded.windows.remove(0);
        altered.push(windowless);
    }
    if !report.degraded.planes.is_empty() {
        let mut planeless = report.clone();
        planeless.degraded.planes.remove(0);
        altered.push(planeless);
    }
    for report in altered {
        let verdict = super::hosts::expected(&report);
        if verdict.rule() != Some(super::oracles::UNSCRIPTED) {
            return Err(format!("a report short of a drawn window read {verdict:?}"));
        }
    }
    Ok(())
}

/// The boundary ledger's planted controls over a passing report: a transient at one sample fails by
/// `CYCLE_TRANSIENT`, storage tables the conservation judge refuses fail by the judge's rule, and an unread pool or
/// unreadable tables read `Unrun(CYCLE_UNREAD)`. The witnesses' controls: a drawn round the log lacks and one dropped
/// reconciler loop more than the drawn reconciler crashes read `Unrun(CYCLE_ROUNDS)`, and an untouched-shards check
/// that is unrun for a reason other than `NO_OVERLAP` reads `Unrun(CYCLE_UNTOUCHED)`.
/// A log that holds a round past its root's drawn rounds fails `UNSCRIPTED`, and a log short of its last drawn round
/// whose installed script lacks that round's episodes reads `Unrun(CYCLE_ROUNDS)`: the dependency-fault judgments
/// hold no log short of a drawn round to its installed script.
/// A hosts' log whose first episode did not fire and one short of its last episode's firing round each miss the
/// rounds witness first in [`witnesses`], which their controls read alone, since the dependency-fault judgments hold
/// that log to the driver's log of firings, and each store and control-plane window to its episode's firing, and
/// refuse the copy first.
/// The boundary witness's controls read `Unrun(CYCLE_BOUNDARIES)`: a boundary short of the count, a duplicate
/// `(round, shard)` sample, a boundary missing one shard's sample, a boundary sampled after its round's episode
/// fired, a boundary sampled while a fired episode awaited its heal, and an entry outside the shape, at a round past
/// the last boundary or for a shard past the shape's; on a report that drew a volume loss one more does, the report
/// whose release fired in the round of its loss. A report short of one shard of the shape with that shard's
/// boundary entries computes no verdict, since the outcome's other judges index the report's shard list by shard
/// number: its control reads [`witnesses`] alone, where the boundary witness is the first one the report misses. So
/// do the controls of a report whose first episodes of rounds one and two fired in each other's places, of one whose
/// first two drawn rounds fired in one round and of one whose first drawn round of several episodes fired its first
/// episode a round before its second, which the dependency-fault judgments would refuse first; a report that drew
/// no round of several episodes plants no such copy. A log short of its last drawn round, with that round's episodes
/// and the last boundary's record, misses the boundary witness behind the rounds witness.
/// Ten workloads read `Unrun(CYCLE_WORK)`:
/// one that held no INVALIDATE in any span, sent no GET or published no FILL, one that ran in one span fewer, one
/// short of its last boundary's round, one that ran a span before the hosts started, a round before its work round or
/// a round after it beside a boundary sampled at its round, one whose span held no INVALIDATE on a tenure it admits,
/// and one whose held count is above its spans' sum.
/// A census that credits the persistence site while no crash window held an INVALIDATE, a crash with no window, and
/// a counted crash with its window beyond the host crashes the drawn kinds define read `Unrun(CYCLE_WINDOWS)`. A
/// receipt cleared for a shard whose volume loss the run did not draw reads `Unrun(CYCLE_LOSSES)`. A count of failed
/// device commands that crosses the report's draw reads `Unrun(CYCLE_ERRORS)`: one failed command on a report that
/// drew no window of device errors, and none on a report that drew one.
///
/// If the boundaries name every shard as unserved, the run yields `Verdict::Unrun(CYCLE_UNREAD)`, and so does a run
/// one of whose boundaries names every shard as unserved, planted at each boundary in turn.
///
/// # Errors
///
/// A report with no boundary sample, and the verdict of the first altered copy that reads another verdict than its
/// planted form's or, for a copy read through [`witnesses`], the witness it misses in place of its form's.
fn controls(report: &Report) -> Result<(), String> {
    if report.cycles.samples.is_empty() {
        return Err("the boundary controls need a report with a boundary sample".to_owned());
    }
    let altered = |edit: &dyn Fn(&mut Boundary)| {
        let mut report = report.clone();
        edit(&mut report.cycles.samples[0]);
        super::hosts::expected(&report)
    };
    let rule = "the planted conservation rule";
    let checks = [
        (
            altered(&|sample| sample.transients = Some([0, 1, 0, 0, 0, 0])),
            CYCLE_TRANSIENT,
        ),
        (
            altered(&|sample| sample.tables = Tables::Violated(rule)),
            rule,
        ),
    ];
    for (verdict, expected) in checks {
        if verdict.rule() != Some(expected) {
            return Err(format!(
                "a boundary control read {verdict:?}, not {expected}"
            ));
        }
    }
    // Each row of `unreached` alters a copy of the whole report and reads unrun by the witness beside it.
    let whole = |edit: &dyn Fn(&mut Report)| {
        let mut report = report.clone();
        edit(&mut report);
        super::hosts::expected(&report)
    };
    let unreached = [
        // The log lacks its last drawn round, with the loop that round dropped when it crashed a reconciler.
        (
            whole(&|report| {
                let lacked = report.cycles.kinds.pop();
                if matches!(lacked, Some((Kind::ReconcilerCrash, _))) {
                    report.cycles.reconciler_crashes -= 1;
                }
            }),
            CYCLE_ROUNDS,
        ),
        // One dropped reconciler loop more than the drawn reconciler crashes.
        (
            whole(&|report| report.cycles.reconciler_crashes += 1),
            CYCLE_ROUNDS,
        ),
        (
            whole(&|report| report.cycles.sampled -= 1),
            CYCLE_BOUNDARIES,
        ),
        (
            whole(&|report| report.verdicts.untouched = Verdict::Unrun("a planted reason")),
            CYCLE_UNTOUCHED,
        ),
        // A workload that held no INVALIDATE in any span, whose spans admit no tenure and sum to its held count.
        (
            whole(&|report| {
                report.cycles.work.held = 0;
                report.cycles.work.by_span.fill([0, 0]);
            }),
            CYCLE_WORK,
        ),
        (whole(&|report| report.cycles.work.spans -= 1), CYCLE_WORK),
        // A workload short of its last boundary's round.
        (
            whole(&|report| {
                report.cycles.work.bounded.pop();
            }),
            CYCLE_WORK,
        ),
        // A span whose workload ran before the hosts started, as the boot's turns would run it, and a workload that
        // sent no GET or published no FILL.
        (whole(&|report| report.cycles.work.ran[0].1 = 0), CYCLE_WORK),
        // A span whose workload ran before its span's work round, and one whose workload ran a round after the later
        // of its work round and its boundary's round.
        (
            whole(&|report| report.cycles.work.ran[0].0 -= 1),
            CYCLE_WORK,
        ),
        (
            whole(&|report| report.cycles.work.ran[0].0 += 1),
            CYCLE_WORK,
        ),
        (whole(&|report| report.cycles.work.gets = 0), CYCLE_WORK),
        (whole(&|report| report.cycles.work.fills = 0), CYCLE_WORK),
        // A span that held no INVALIDATE on a tenure it admits, in a run whose held count is its spans' sum and
        // stays positive, so the span's own count alone refuses it; and a run whose held count is above its spans'
        // sum.
        (
            whole(&|report| {
                let work = &mut report.cycles.work;
                let holding = (work.by_span.iter_mut()).find(|counts| counts[0] > 0);
                let held = &mut holding.expect("a span that admits a tenure")[1];
                work.held -= std::mem::take(held);
                assert!(work.held > 0, "a hold in another span");
            }),
            CYCLE_WORK,
        ),
        (whole(&|report| report.cycles.work.held += 1), CYCLE_WORK),
        (
            whole(&|report| {
                let log = &mut report.cycles;
                for window in &mut log.windows {
                    window.invalidations = 0;
                }
                log.reached.insert((Class::HostOrDevice, Site::Persistence));
            }),
            CYCLE_WINDOWS,
        ),
        (whole(&|report| report.cycles.crashes += 1), CYCLE_WINDOWS),
        // One counted crash, with a window that held nothing, beyond the host crashes the drawn kinds define.
        (
            whole(&|report| {
                let log = &mut report.cycles;
                log.crashes += 1;
                log.windows.push(Window {
                    member: 0,
                    gets: 0,
                    invalidations: 0,
                });
            }),
            CYCLE_WINDOWS,
        ),
        (
            whole(&|report| report.volumes.cleared.push(u32::MAX)),
            CYCLE_LOSSES,
        ),
        // The count of failed device commands against the report's draw: one failed command on a run that drew no
        // window of device errors, and none on a run that drew one.
        (
            whole(&|report| {
                let mut kinds = report.cycles.kinds.iter();
                let drawn = kinds.any(|(kind, _)| *kind == Kind::DeviceError);
                report.volumes.errored = u32::from(!drawn);
            }),
            CYCLE_ERRORS,
        ),
    ];
    // A duplicate `(round, shard)` sample yields `Verdict::Unrun(CYCLE_BOUNDARIES)`.
    let twice = whole(&|report| {
        let again = report.cycles.samples[0].clone();
        report.cycles.samples.push(again);
    });
    // If the boundaries name every shard as unserved, the run yields `Verdict::Unrun(CYCLE_UNREAD)`.
    let unserved = whole(&|report| {
        let log = &mut report.cycles;
        let named = log
            .samples
            .drain(..)
            .map(|sample| (sample.round, sample.shard));
        log.unserved.extend(named);
    });
    let unreached = unreached
        .into_iter()
        .chain([(twice, CYCLE_BOUNDARIES), (unserved, CYCLE_UNREAD)]);
    for (verdict, witness) in unreached {
        if verdict != Verdict::Unrun(witness) {
            return Err(format!("a report short of [{witness}] read {verdict:?}"));
        }
    }
    // The log holds its last drawn round twice, a round the root did not draw: the dependency-fault judgment fails
    // it by the unscripted rule, ahead of the rounds witness.
    let longer = whole(&|report| {
        let again = report.cycles.kinds.last().copied();
        report.cycles.kinds.extend(again);
    });
    if longer.rule() != Some(super::oracles::UNSCRIPTED) {
        return Err(format!(
            "a log one round past its drawn rounds read {longer:?}"
        ));
    }
    // The log lacks its last drawn round and the installed script that round's episodes: the judgment that holds
    // the installed script to the drawn rounds reads no log short of a drawn round, so the rounds witness leaves the
    // copy unrun.
    let shorter = whole(&|report| {
        let lacked = report.cycles.kinds.pop();
        let lacked = lacked.map_or(0, |(kind, _)| kind.episodes());
        let kept = report.cycles.script.len() - lacked;
        report.cycles.script.truncate(kept);
    });
    if shorter != Verdict::Unrun(CYCLE_ROUNDS) {
        return Err(format!(
            "a log and an installed script short of the last drawn round read {shorter:?}"
        ));
    }
    let unread = [
        altered(&|sample| sample.transients = None),
        altered(&|sample| sample.tables = Tables::Unreadable("the planted read")),
    ];
    for verdict in unread {
        if verdict != Verdict::Unrun(CYCLE_UNREAD) {
            return Err(format!("an unread boundary read {verdict:?}"));
        }
    }
    let incomplete = |edit: &dyn Fn(&mut CycleLog)| {
        let mut report = report.clone();
        edit(&mut report.cycles);
        super::hosts::expected(&report)
    };
    // A boundary missing one shard's sample, a boundary sampled after its round's episode fired, and a boundary
    // sampled while a fired episode awaited its heal each read unrun by the boundary witness.
    let skipped = [
        incomplete(&|log| {
            log.samples.remove(0);
        }),
        incomplete(&|log| log.fired_at[1].0 += 1),
        incomplete(&|log| log.fired_at[1].1 = false),
    ];
    for verdict in skipped {
        if verdict != Verdict::Unrun(CYCLE_BOUNDARIES) {
            return Err(format!("an incomplete boundary read {verdict:?}"));
        }
    }
    // A boundary that names every shard as unserved read no tenure: each boundary in turn reads unrun by the witness
    // of the boundary reads, with every shard still named once.
    for round in 0..=ROUNDS as u32 {
        let verdict = incomplete(&|log| {
            let of_round = log.samples.iter().filter(|sample| sample.round == round);
            let named: Vec<(u32, u32)> = of_round.map(|sample| (round, sample.shard)).collect();
            log.samples.retain(|sample| sample.round != round);
            log.unserved.extend(named);
        });
        if verdict != Verdict::Unrun(CYCLE_UNREAD) {
            return Err(format!(
                "a report whose boundary {round} names every shard unserved read {verdict:?}"
            ));
        }
    }
    // A report that lacks one shard of the run's shape, with every boundary entry of that shard, misses the boundary
    // witness and no witness ahead of it. The control reads the witnesses alone: the outcome's other judges index
    // the report's shard list by shard number.
    let mut short = report.clone();
    let dropped = short.shards.pop().map(|shard| shard.placement.shard.get());
    let kept = |shard: u32| Some(shard) != dropped;
    short.cycles.samples.retain(|sample| kept(sample.shard));
    short.cycles.unserved.retain(|&(_, shard)| kept(shard));
    let first_missed = |report: &Report| {
        let mut witnesses = witnesses(report).into_iter();
        let missed = witnesses.find(|(reached, _)| !reached);
        missed.map(|(_, witness)| witness)
    };
    let missed = first_missed(&short);
    if missed != Some(CYCLE_BOUNDARIES) {
        return Err(format!(
            "a report short of one shard missed {missed:?} first"
        ));
    }
    // A hosts' log whose first episode did not fire misses the rounds witness first. The control reads the witnesses
    // alone: the dependency-fault judgments hold that log to the driver's log of firings and each store and
    // control-plane window to its episode's firing, so on a report whose first episode opened a window they refuse
    // the copy first, whether or not the copy keeps that episode's firing row.
    let mut unfired = report.clone();
    unfired.hosts.fired[0] = None;
    let missed = first_missed(&unfired);
    if missed != Some(CYCLE_ROUNDS) {
        return Err(format!(
            "a report whose first episode did not fire missed {missed:?} first"
        ));
    }
    // Reversing the first episodes of rounds one and two preserves each boundary's episode count. The control reads
    // the witnesses alone: a window that either episode opened keeps its round, so the dependency-fault judgments
    // refuse the copy first, whether or not the copy exchanges the two episodes' firing rows.
    let mut swapped = report.clone();
    let other = report.cycles.kinds[0].0.episodes();
    swapped.hosts.fired.swap(0, other);
    let missed = first_missed(&swapped);
    if missed != Some(CYCLE_BOUNDARIES) {
        return Err(format!(
            "a report with two episodes out of order missed {missed:?} first"
        ));
    }
    // A volume loss's release that both logs hold in the round of its loss misses the boundary witness: the release
    // fires in a later round than the loss.
    let mut first = 0;
    for &(kind, _) in &report.cycles.kinds {
        if kind == Kind::VolumeLoss {
            let release = first + RELEASE_EPISODE;
            let mut early = report.clone();
            let lost = early.hosts.fired[release - 1];
            early.hosts.fired[release] = lost;
            for firing in &mut early.degraded.firings {
                if firing.episode == release {
                    firing.round = lost.expect("a loss that fired");
                }
            }
            let verdict = super::hosts::expected(&early);
            if verdict != Verdict::Unrun(CYCLE_BOUNDARIES) {
                return Err(format!(
                    "a report whose release fired in its loss's round read {verdict:?}"
                ));
            }
        }
        first += kind.episodes();
    }
    // An entry outside the shape, at a round past the last boundary or for a shard past the shape's, leaves every
    // shard of every boundary named once: the count of named keys alone refuses it.
    let shards = report.config.shape.shards;
    for outside in [(ROUNDS as u32 + 1, 1), (0, shards + 1)] {
        let verdict = incomplete(&|log| log.unserved.push(outside));
        if verdict != Verdict::Unrun(CYCLE_BOUNDARIES) {
            return Err(format!(
                "a report that names {outside:?} outside its shape read {verdict:?}"
            ));
        }
    }
    // Round one's episodes at the firing round of round two's first episode keep every group in one round and the
    // script's order: only the rule that a drawn round fires in a later round than the one before it refuses the
    // copy. The control reads the witnesses alone: the dependency-fault judgments read the same firing rounds beside
    // the driver's log of them and refuse the copy first.
    let mut level = report.clone();
    let later = level.hosts.fired[other];
    level.hosts.fired[..other].fill(later);
    let missed = first_missed(&level);
    if missed != Some(CYCLE_BOUNDARIES) {
        return Err(format!(
            "a report whose first two rounds fired in one round missed {missed:?} first"
        ));
    }
    // The first drawn round of several episodes, with its first episode one round before its second: the episodes
    // keep the script's order and each drawn round a later round than the one before it, so only the rule that a
    // round's episodes fire in one round refuses the copy. A report with no such round plants nothing.
    let composed = (report.cycles.kinds.iter()).position(|(kind, _)| kind.episodes() > 1);
    if let Some(round) = composed {
        let first = drawn_episodes(&report.cycles.kinds[..round]);
        let mut split = report.clone();
        split.hosts.fired[first] = split.hosts.fired[first].map(|at| at - 1);
        let missed = first_missed(&split);
        if missed != Some(CYCLE_BOUNDARIES) {
            return Err(format!(
                "a report whose round of several episodes fired in two rounds missed {missed:?} first"
            ));
        }
    }
    // A log short of its last drawn round, with that round's episodes and the last boundary's record, keeps its
    // sampled count and names every shard at each of the seventeen boundaries, and each record it holds reads its
    // round's count: only the count of the drawn rounds refuses the copy. The rounds witness misses it first, so the
    // control reads the boundary witness's entry of the list.
    let mut cut = report.clone();
    let lacked = cut.cycles.kinds.pop();
    let lacked = lacked.map_or(0, |(kind, _)| kind.episodes());
    cut.cycles.fired_at.pop();
    let kept = cut.hosts.fired.len() - lacked;
    cut.hosts.fired.truncate(kept);
    if !witnesses(&cut).contains(&(false, CYCLE_BOUNDARIES)) {
        return Err(
            "a report short of its last drawn round reached the boundary witness".to_owned(),
        );
    }
    // A hosts' log short of its last episode holds no unfired entry: the rounds witness misses it first, by the
    // count of the episodes the drawn rounds install. The control reads the witnesses alone: the dependency-fault
    // judgments hold the log to the driver's log of firings and refuse the copy first.
    let mut unlogged = report.clone();
    unlogged.hosts.fired.pop();
    let missed = first_missed(&unlogged);
    if missed != Some(CYCLE_ROUNDS) {
        return Err(format!(
            "a report short of its last episode's firing round missed {missed:?} first"
        ));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::super::{Verdicts, hosts, oracles, run_shared};
    use super::*;

    /// The planted forms of [`controls`] read their verdicts on a passing report that crashed hosts and on one that
    /// crashed none. Root 1 of the `large` layout passes with crash windows, and its controls read their verdicts.
    /// Root 2 under a drawn set with no kind that crashes a host passes with no crash, no window and no reached site,
    /// since the windows witness holds for a run that drew no host crash, and its controls read their verdicts too:
    /// the crash with no window is planted as one crash more than the windows, a form that changes every report.
    /// Root 1's report with its crashes, windows and reached sites cleared is no run without a host crash: its drawn
    /// kinds crash hosts, so it reads the windows witness unrun.
    #[test]
    fn the_boundary_controls_read_their_verdicts_on_a_passing_report_with_no_crash() {
        let report = run_shared(&Config::large(1)).expect("a run inside the limits");
        assert_eq!(
            hosts::expected(&report),
            Verdict::Pass,
            "{}",
            report.summary()
        );
        assert!(!report.cycles.windows.is_empty(), "root 1 crashes a host");
        let composed = |(kind, _): &Drawn| kind.episodes() > 1;
        assert!(
            report.cycles.kinds.iter().any(composed),
            "root 1 draws a round of several episodes, which the controls split"
        );
        assert_eq!(controls(&report), Ok(()));
        let mut cleared = report;
        cleared.cycles.windows.clear();
        cleared.cycles.crashes = 0;
        cleared.cycles.reached.clear();
        assert_eq!(hosts::expected(&cleared), Verdict::Unrun(CYCLE_WINDOWS));
        // The eleven kinds less the restart, the loss and the zone's loss, with the four kinds of `Kinds::DRAWN`
        // beside them that crash no host: an explicit set, so a kind that joins `DRAWN` leaves this tape as it is.
        let drawn = Kinds::ELEVEN
            .without(Kind::Restart)
            .without(Kind::Loss)
            .without(Kind::ZoneLoss)
            .with(Kind::LinkDrop)
            .with(Kind::VolumeImpair)
            .with(Kind::VolumeLoss)
            .with(Kind::ReconcilerCrash);
        let config = Config {
            drawn,
            ..Config::large(2)
        };
        let quiet = run_shared(&config).expect("a run inside the limits");
        let crashing = |(kind, _): &Drawn| kind.crashes();
        assert!(!quiet.cycles.kinds.iter().any(crashing), "no host crash");
        assert_eq!(
            hosts::expected(&quiet),
            Verdict::Pass,
            "{}",
            quiet.summary()
        );
        assert_eq!(quiet.cycles.crashes, 0);
        assert!(quiet.cycles.windows.is_empty() && quiet.cycles.reached.is_empty());
        assert_eq!(controls(&quiet), Ok(()));
    }

    /// The planted forms of [`controls`] read their verdicts on a passing report whose first or second drawn round
    /// opens a dependency-fault window. Root 8 of the `large` layout draws a reconciler's store latency in its first
    /// round, and root 4 a control-plane outage in its second, behind a reconciler's crash. Both pass. The
    /// dependency-fault judgments hold a window to its episode's firing, so they fail root 8's report with its first
    /// episode unfired, and root 4's with the first episodes of rounds one and two exchanged, ahead of the copy's
    /// witness: the controls of the two copies read the witness list alone.
    #[test]
    fn the_boundary_controls_read_their_verdicts_where_a_first_round_opens_a_window() {
        let windows = [(8, 0, Kind::ReconcilerLatency), (4, 1, Kind::PlaneOutage)];
        let mut read = Vec::new();
        for (root, round, window) in windows {
            let report = run_shared(&Config::large(root)).expect("a run inside the limits");
            assert_eq!(
                hosts::expected(&report),
                Verdict::Pass,
                "{}",
                report.summary()
            );
            let (kind, _) = report.cycles.kinds[round];
            assert_eq!(kind, window, "root {root} round {round}");
            read.push(controls(&report));
        }
        assert_eq!(read, [Ok(()), Ok(())]);
    }

    /// The drawn cycles' credit reads the census verdict and the fence verdict. Root 1 of the `large` layout passes
    /// both and earns credit. Its report with the census left unrun, for no reservation or for a zone whose census
    /// never covered its named standbys, has that verdict as its credit, and so has its report with the fence check
    /// left unrun for no admission. The untouched-shards verdict stays out of the credit: its witness admits the one
    /// unrun reading of a request that no recovery overlapped, and the report that reads so keeps its credit.
    #[test]
    fn a_drawn_cycles_report_with_the_census_or_the_fence_check_unrun_earns_no_credit() {
        let report = run_shared(&Config::large(1)).expect("a run inside the limits");
        assert_eq!(report.credit(), Verdict::Pass, "{}", report.summary());
        let credit = |edit: &dyn Fn(&mut Verdicts)| {
            let mut report = report.clone();
            edit(&mut report.verdicts);
            report.credit()
        };
        for why in [oracles::NO_RESERVATION, oracles::NO_COVERAGE] {
            let unrun = Verdict::Unrun(why);
            let judged = credit(&|verdicts| verdicts.census = Some(Verdict::Unrun(why)));
            assert_eq!(judged, unrun, "a census left unrun");
        }
        let unrun = Verdict::Unrun(oracles::NO_ADMISSION);
        let judged =
            credit(&|verdicts| verdicts.fenced = Some(Verdict::Unrun(oracles::NO_ADMISSION)));
        assert_eq!(judged, unrun, "a fence check left unrun");
        let judged = credit(&|verdicts| verdicts.untouched = Verdict::Unrun(oracles::NO_OVERLAP));
        assert_eq!(judged, Verdict::Pass, "a request no recovery overlapped");
    }

    /// A drawn-cycles run whose loops reserved no census slot earns no credit. Root 1 of the `large` layout under
    /// host restarts alone loses no host, so no loop names a standby after boot: the run reaches every witness of
    /// the cycles, every other verdict passes, and the census verdict, unrun for no reservation, is its credit.
    #[test]
    fn a_drawn_cycles_run_that_reserved_no_census_slot_earns_no_credit() {
        let config = Config {
            drawn: Kinds(0).with(Kind::Restart),
            ..Config::large(1)
        };
        let report = run(&config).expect("a run inside the limits");
        let restarted = |(kind, _): &Drawn| *kind == Kind::Restart;
        assert!(report.cycles.kinds.iter().all(restarted), "restarts alone");
        assert_eq!(report.recon.reservations, 0);
        assert_eq!(
            hosts::expected(&report),
            Verdict::Pass,
            "{}",
            report.summary()
        );
        let unreserved = Verdict::Unrun(oracles::NO_RESERVATION);
        for (name, verdict) in report.verdicts.named() {
            match name {
                "census cap" => assert_eq!(*verdict, unreserved),
                _ => assert_eq!(*verdict, Verdict::Pass, "{name}"),
            }
        }
        assert_eq!(report.credit(), unreserved, "{}", report.summary());
    }

    /// The device-error witness follows the draw in both directions. Root 1 of the `large` layout draws no window of
    /// device errors and fails no device command, so it reaches the witness; the same report with one failed command
    /// misses it, and reads unrun by it. The report with a window as its first drawn kind misses the witness while no
    /// command failed and reaches it with one.
    #[test]
    fn the_device_error_witness_follows_the_draw_in_both_directions() {
        let report = run_shared(&Config::large(1)).expect("a run inside the limits");
        let windowed = |(kind, _): &Drawn| *kind == Kind::DeviceError;
        assert!(!report.cycles.kinds.iter().any(windowed), "no window");
        assert_eq!(report.volumes.errored, 0);
        assert!(errored(&report), "no window and no failed command");
        let mut failed = report.clone();
        failed.volumes.errored = 1;
        assert!(!errored(&failed), "a failed command outside a window");
        assert_eq!(hosts::expected(&failed), Verdict::Unrun(CYCLE_ERRORS));
        let mut drawn = report;
        drawn.cycles.kinds[0].0 = Kind::DeviceError;
        assert!(!errored(&drawn), "a window that failed no command");
        drawn.volumes.errored = 1;
        assert!(errored(&drawn), "a window that failed a command");
    }

    /// The cycles line prints the lists the boundary witness reads beside the sample count: the unserved entries, to
    /// hold against the shards of each boundary, and each boundary's count of fired episodes with whether the fault
    /// script had healed, to hold against the episodes of the printed rounds.
    #[test]
    fn the_cycles_line_prints_the_unserved_entries_and_each_boundary_s_record() {
        let log = CycleLog {
            sampled: 2,
            unserved: vec![(1, 7)],
            fired_at: vec![(0, true), (3, false)],
            ..CycleLog::default()
        };
        let line = log.line();
        let lists =
            " boundaries 2 samples 0 unserved [(1, 7)] fired [(0, true), (3, false)] crashes 0 ";
        assert!(line.contains(lists), "{line}");
    }

    /// A drawn reconciler crash counts as a fired round only when it dropped a running loop. Root 2 of the `large`
    /// layout draws two reconciler crashes, one in its last round, and each dropped a loop: the run passes, and its
    /// controls read their verdicts, the log that lacks its last round among them, planted with the loop that round
    /// dropped. The same report with one loop fewer dropped, as a crash that fired on a reconciler still down
    /// leaves it, reads the rounds witness unrun. Root 2 also draws a volume loss, so its controls hold the report
    /// whose release fired in the round of its loss.
    #[test]
    fn a_drawn_reconciler_crash_that_dropped_no_loop_leaves_the_rounds_witness_unrun() {
        let report = run_shared(&Config::large(2)).expect("a run inside the limits");
        let crashed = |(kind, _): &Drawn| *kind == Kind::ReconcilerCrash;
        assert!(report.cycles.kinds.last().is_some_and(crashed));
        let crashes = report.cycles.kinds.iter().filter(|drawn| crashed(drawn));
        assert_eq!(crashes.count(), 2);
        assert_eq!(report.cycles.reconciler_crashes, 2);
        let lost = |(kind, _): &Drawn| *kind == Kind::VolumeLoss;
        assert!(
            report.cycles.kinds.iter().any(lost),
            "root 2 loses a volume"
        );
        assert_eq!(
            hosts::expected(&report),
            Verdict::Pass,
            "{}",
            report.summary()
        );
        assert_eq!(controls(&report), Ok(()));
        let mut undropped = report;
        undropped.cycles.reconciler_crashes -= 1;
        assert_eq!(hosts::expected(&undropped), Verdict::Unrun(CYCLE_ROUNDS));
    }

    /// The kinds root `root` of the `large` layout draws from `drawn`, in round order.
    fn kinds_of(root: u64, drawn: Kinds) -> Vec<Kind> {
        let mut draws = Draws::record(root);
        let shape = Config::large(root).shape;
        let topology = Topology::draw(&shape, &mut draws).expect("a placement");
        let (_, kinds) = draw((&topology, 1), &mut draws, drawn).expect("a drawn script");
        kinds.into_iter().map(|(kind, _)| kind).collect()
    }

    /// A spread set's run takes each legal kind once before it takes one again. Each of the four kinds here names a
    /// zone, a reconciler or a host and charges no slot, so each is legal at every round on the `large` layout. The
    /// sixteen rounds of a spread run are therefore four runs of four rounds that each hold the four kinds, on every
    /// root. The same set drawn with return repeats a kind inside such a run of four on one of the eight roots: a
    /// draw with return fills one run of four with four kinds 24 times in 256.
    #[test]
    fn a_spread_set_takes_each_legal_kind_once_before_it_takes_one_again() {
        let four = [
            Kind::ReconcilerLatency,
            Kind::DutyOutage,
            Kind::DutyLatency,
            Kind::LinkDrop,
        ];
        let set = four.iter().fold(Kinds(0), |set, &kind| set.with(kind));
        let whole = |taken: &[Kind]| {
            let mut taken = taken.to_vec();
            taken.sort();
            taken == four
        };
        for root in 1..=8 {
            let kinds = kinds_of(root, set.spread());
            assert_eq!(kinds.len(), ROUNDS);
            assert!(kinds.chunks(4).all(whole), "root {root}: {kinds:?}");
        }
        let returned = (1..=8).any(|root| !kinds_of(root, set).chunks(4).all(whole));
        assert!(returned, "a set drawn with return takes a kind again");
    }

    /// A kind that stops being legal holds no round of a spread run back. The `large` layout has two zones, and a run
    /// draws at most one control-plane outage a zone, so the outage is legal until the run took it twice. Beside
    /// three kinds that are legal at every round, the first eight rounds are two runs of four that each hold the four
    /// kinds; from the ninth round the three legal kinds fill two runs of three, and the last two rounds take two of
    /// them.
    #[test]
    fn a_spread_run_goes_on_over_the_kinds_that_stay_legal() {
        let three = [Kind::DutyOutage, Kind::DutyLatency, Kind::LinkDrop];
        let set = three.iter().fold(Kinds(0), |set, &kind| set.with(kind));
        let set = set.with(Kind::PlaneOutage).spread();
        let sorted = |taken: &[Kind]| {
            let mut taken = taken.to_vec();
            taken.sort();
            taken
        };
        for root in 1..=8 {
            let kinds = kinds_of(root, set);
            for first in [0, 4] {
                let mut four = three.to_vec();
                four.push(Kind::PlaneOutage);
                assert_eq!(
                    sorted(&kinds[first..first + 4]),
                    sorted(&four),
                    "root {root}"
                );
            }
            for first in [8, 11] {
                assert_eq!(sorted(&kinds[first..first + 3]), three, "root {root}");
            }
            let last = &kinds[14..];
            let legal = last.iter().all(|kind| three.contains(kind));
            assert!(legal && last[0] != last[1], "root {root}: {kinds:?}");
        }
    }
}
