//! The fleet's topology: zones of hosts, each host in one placement partition of its zone, and shards, each with a
//! volume of its own in one zone, an owner host and a named standby host of that zone. Under [`Placing::Drawn`],
//! [`Topology::draw`] places the shards by the run's decisions: an owner among the zone's hosts that own the fewest
//! shards, then a standby among the zone's other hosts that stand by for the fewest, outside the owner's partition
//! when such a host exists. Under [`Placing::Small`], [`Placing::Tiny`], [`Placing::Az`], [`Placing::Trio`] and
//! [`Placing::Large`] it builds the fixed `small`, `tiny`, `az`, `trio` and `large` layouts with no decision.

use std::cell::{Cell, RefCell};

use crate::failover::arbiter::Partition;
use crate::failover::attachments::InstanceId;
use crate::failover::detect::host::WatchCensus;
use crate::failover::records::{Host, VolumeId};
use crate::failover::standbys::Zone;
use crate::failover::zone_loop::status::{ShardState, ZoneStatus};
use crate::net::ownership::Shard;

use super::draws::{self, Draws, Refusal, Tag};

/// What a case changes of the placement of the fleets the calling thread seeds, and whether their agents' turns fill
/// the thread's [`DetectorLog`] and their zone loops' ticks its [`TickLog`]. A run's configuration and its identity
/// name no knob, so a case plays a fleet of its own while the knobs are set and reads no shared run.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Knobs {
    /// The owner and standby host indices of the six shards of `small` or `trio`, in place of [`Placing::SMALL`] or
    /// [`Placing::TRIO`].
    pub(crate) pairs: Option<[(usize, usize); 6]>,
    /// The cells whose records name no standby at the start, so the zone loop names each one's first.
    pub(crate) bare: &'static [usize],
    /// `large` places one zone of eight hosts and eight shards, [`Placing::WIDE_PARTITIONS`] and [`Placing::WIDE`],
    /// in place of its two zones.
    pub(crate) wide: bool,
    pub(crate) logs: bool,
}

/// One agent turn's reading of its detector.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct DetectorRow {
    /// The rounds since the hosts started.
    pub(crate) round: u64,
    pub(crate) host: u64,
    pub(crate) census: WatchCensus,
    /// Whether the turn returned a repair demand.
    pub(crate) demand: bool,
    /// The hosts the detector tracks, in member order, each with whether it reads dead.
    pub(crate) tracks: Vec<(u64, bool)>,
}

/// The rows of a run in turn order, each one a host's first or one that differs from the host's row before it in
/// more than its round.
pub(crate) type DetectorLog = Vec<DetectorRow>;

/// What one tick of a zone loop read of its zone's repairs.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct TickRow {
    /// The rounds since the hosts started.
    pub(crate) round: u64,
    pub(crate) reconciler: usize,
    /// The status's count of enrollments in flight.
    pub(crate) inflight: Option<usize>,
    /// Whether the status reports the zone's host hold.
    pub(crate) held: bool,
    pub(crate) states: Vec<(u32, ShardState)>,
}

/// The rows of a run in tick order, each one a reconciler's first or one whose units, hold or states differ from the
/// reconciler's row before it.
pub(crate) type TickLog = Vec<TickRow>;

thread_local! {
    static KNOBS: Cell<Knobs> = const { Cell::new(Knobs::OFF) };
    static DETECTOR_LOG: RefCell<DetectorLog> = const { RefCell::new(Vec::new()) };
    static TICK_LOG: RefCell<TickLog> = const { RefCell::new(Vec::new()) };
}

impl Knobs {
    pub(crate) const OFF: Self = Self {
        pairs: None,
        bare: &[],
        wide: false,
        logs: false,
    };

    pub(crate) fn now() -> Self {
        KNOBS.get()
    }

    /// Sets the calling thread's knobs for the life of the guard, which starts with empty logs.
    pub(crate) fn set(self) -> KnobsSet {
        assert_eq!(Self::now(), Self::OFF, "a case set the knobs already");
        KNOBS.set(self);
        KnobsSet(std::marker::PhantomData)
    }
}

#[must_use = "the knobs turn off when the guard drops"]
pub(crate) struct KnobsSet(std::marker::PhantomData<*const ()>);

impl KnobsSet {
    pub(crate) fn take_log(&self) -> DetectorLog {
        DETECTOR_LOG.take()
    }

    pub(crate) fn take_ticks(&self) -> TickLog {
        TICK_LOG.take()
    }
}

impl Drop for KnobsSet {
    fn drop(&mut self) {
        KNOBS.set(Knobs::OFF);
        DETECTOR_LOG.take();
        TICK_LOG.take();
    }
}

pub(crate) fn refuse_armed(entry: &str) {
    let knobs = Knobs::now();
    assert!(
        knobs == Knobs::OFF,
        "the topology's knobs are set, and {entry} stands for a run with none: {knobs:?}"
    );
}

/// Adds the row `read` returns where the logs are on and the host's last row differs from it.
pub(super) fn log_detector(read: impl FnOnce() -> DetectorRow) {
    if !Knobs::now().logs {
        return;
    }
    let row = read();
    DETECTOR_LOG.with_borrow_mut(|rows| {
        let last = rows.iter().rev().find(|kept| kept.host == row.host);
        let round = row.round;
        if last.is_none_or(|kept| {
            DetectorRow {
                round,
                ..kept.clone()
            } != row
        }) {
            rows.push(row);
        }
    });
}

/// Adds the row of reconciler `reconciler`'s tick in round `round` where the logs are on and the reconciler's last
/// row reads other units, another hold or other states.
pub(super) fn log_tick(round: u64, reconciler: usize, status: &ZoneStatus) {
    if !Knobs::now().logs {
        return;
    }
    let states = status.shards.iter().map(|row| (row.shard.get(), row.state));
    let row = TickRow {
        round,
        reconciler,
        inflight: status.inflight,
        held: status.holds.zone_host,
        states: states.collect(),
    };
    TICK_LOG.with_borrow_mut(|rows| {
        let mut kept = rows.iter().rev();
        let last = kept.find(|kept| kept.reconciler == reconciler);
        let differs = |kept: &TickRow| {
            (kept.inflight, kept.held, &kept.states) != (row.inflight, row.held, &row.states)
        };
        if last.is_none_or(differs) {
            rows.push(row);
        }
    });
}

/// A fleet's counts: `partitions`, `hosts` and `reconcilers` per zone, `objects` per shard, and how the shards are
/// placed. `cap` limits the number of shards each zone's standby census lists. `roles_max` is the one static bound
/// on a host's roles, owned shards and census entries together: it divides the host's recovery share in a
/// reconciler scenario and sets the zone directory's `host_roles_max`.
/// `share_bytes` is each host's recovery device bytes per share interval (`HostShare::bytes`), which the host's
/// owners divide: [`SHARE_BYTES`](super::SHARE_BYTES) except under [`Config::limited`](super::Config::limited).
/// The host-share check (`oracles::within_share`) compares twice `share_bytes` with `HostUse::peak_bytes`: the sum,
/// over the shards with a load on the host, of each shard's largest load there. A correct run passes the check only
/// while that sum is at most twice `share_bytes` on each host. Under `Config::limited` H3 loads three shards once
/// each.
/// H3's two takeovers and one boot read twice [`LIMITED_SHARE_BYTES`](super::LIMITED_SHARE_BYTES) in sum.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Shape {
    pub(crate) zones: u16,
    pub(crate) partitions: u32,
    pub(crate) hosts: u32,
    pub(crate) shards: u32,
    pub(crate) objects: u8,
    pub(crate) reconcilers: u8,
    pub(crate) placing: Placing,
    pub(crate) cap: u16,
    pub(crate) roles_max: u32,
    pub(crate) share_bytes: u64,
}

/// How [`Topology::draw`] places the shards.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Placing {
    /// Least-loaded owners and standbys by the run's decisions; host `j` of a zone sits in partition
    /// `j % partitions`.
    Drawn,
    /// The `small` layout: one zone of six hosts in the partitions (H0, H1), (H2, H3), (H4) and (H5), and six
    /// shards placed owner to standby s0 H0 to H3, s1 H0 to H3, s2 H0 to H5, s3 H3 to H0, s4 H2 to H5 and
    /// s5 H4 to H1. After the loss of s0's or s3's owner and standby (H0 and H3), or of s5's (H4 and H1), every
    /// surviving host keeps probers in two partitions other than the lost owner's; after the loss of H0 and H5, or
    /// of H2 and H5, H4 keeps probers in one.
    Small,
    /// The `tiny` layout: one zone of four hosts in the partitions (H0), (H1, H2) and (H3), and two shards placed
    /// s0 H0 to H1 and s1 H3 to H2. After a double loss a survivor keeps one prober partition, so no fresh host of
    /// `tiny` gathers a detector quorum.
    Tiny,
    /// The `az` layout: zone 1 holds the `small` layout and zone 2 four hosts and two shards placed as `tiny`, so
    /// `Shape::hosts` counts zone 1's six hosts and zone 2 holds four.
    Az,
    /// The `trio` layout: one zone of eight hosts in the partitions (H0, H1, H2), (H3, H4), (H5, H6) and (H7), and six
    /// shards placed owner to standby s0 H0 to H3, s1 H1 to H5, s2 H4 to H2, s3 H5 to H7, s4 H6 to H4 and s5 H7 to
    /// H3. The first partition is the zone's largest and holds three hosts, so its loss reaches the host agent's
    /// self-suspicion threshold (`host::agent::SELF_SUSPECT`, 3) and stays within the zone loop's host hold, which
    /// counts lost hosts beyond the largest partition. Every shard with a host in it keeps its other host outside it,
    /// and after its loss every survivor keeps probers in two partitions other than the lost one. H2 holds a standby
    /// role alone, so the designation that replaces s2's standby drops it from every record.
    Trio,
    /// The `large` layout without [`Knobs::wide`]: two zones, each of six hosts in the partitions (H0, H1), (H2, H3),
    /// (H4) and (H5), and eight shards placed owner to standby s0 H0 to H3, s1 H0 to H5, s2 H0 to H3, s3 H0 to H5,
    /// s4 H2 to H1, s5 H2 to H5, s6 H4 to H1 and s7 H4 to H3, zone 2's hosts and shards following zone 1's. In each
    /// zone H0 owns four shards, H2 and H4 two each, and H1, H3 and H5 none; each of those three stands by for shards
    /// of two owners, outside each owner's partition. Under [`Knobs::wide`] it is the one zone of
    /// [`Placing::WIDE_PARTITIONS`] and [`Placing::WIDE`].
    Large,
}

impl Placing {
    /// Whether the fixed layout places more than one zone.
    pub(crate) fn zoned(self) -> bool {
        self.counts().is_some_and(|(zones, ..)| zones > 1)
    }

    /// The `small` layout's partition of each host, and its placements as owner and standby host indices.
    pub(crate) const SMALL_PARTITIONS: [u32; 6] = [0, 0, 1, 1, 2, 3];
    pub(crate) const SMALL: [(usize, usize); 6] = [(0, 3), (0, 3), (0, 5), (3, 0), (2, 5), (4, 1)];
    /// [`Placing::SMALL`] with H2 as s2's standby, so the partition (H2, H3) holds every standby of H0's shards.
    pub(crate) const SMALL_ONE_PARTITION: [(usize, usize); 6] =
        [(0, 3), (0, 3), (0, 2), (3, 0), (2, 5), (4, 1)];
    /// The pairs of the `small` layout's owners with the standbys the zone loop names from an empty census.
    pub(crate) const SMALL_LOOP: [(usize, usize); 6] =
        [(0, 2), (0, 3), (0, 4), (3, 0), (2, 1), (4, 5)];
    pub(crate) const TINY_PARTITIONS: [u32; 4] = [0, 1, 1, 2];
    pub(crate) const TINY: [(usize, usize); 2] = [(0, 1), (3, 2)];
    pub(crate) const TRIO_PARTITIONS: [u32; 8] = [0, 0, 0, 1, 1, 2, 2, 3];
    pub(crate) const TRIO: [(usize, usize); 6] = [(0, 3), (1, 5), (4, 2), (5, 7), (6, 4), (7, 3)];
    /// The `trio` owners with s2 placed H2 to H4, so each host of the largest partition owns one shard and none of
    /// the three stands by for another.
    pub(crate) const TRIO_OWNERS: [(usize, usize); 6] =
        [(0, 3), (1, 5), (2, 4), (5, 7), (6, 4), (7, 3)];
    /// [`Placing::TRIO`] with H2 as s3's standby, so H7 stands by for no shard and s5's record alone names it.
    pub(crate) const TRIO_H7_OWNER: [(usize, usize); 6] =
        [(0, 3), (1, 5), (4, 2), (5, 2), (6, 4), (7, 3)];
    /// The hosts of the `trio` layout's largest partition, whose loss the at-threshold partition arms run.
    pub(crate) const TRIO_LOST: [usize; 3] = [0, 1, 2];
    pub(crate) const LARGE: [(usize, usize); 8] = [
        (0, 3),
        (0, 5),
        (0, 3),
        (0, 5),
        (2, 1),
        (2, 5),
        (4, 1),
        (4, 3),
    ];
    /// One zone of eight hosts in the partitions (H0, H1), (H2, H3, H6), (H4, H7) and (H5), and the eight shards of
    /// [`Placing::LARGE`] with H6 in H2's place as s5's owner and H7 in H4's as s7's. The largest partition holds three
    /// hosts, so three lost or unknown hosts stay within the zone loop's host hold.
    pub(crate) const WIDE_PARTITIONS: [u32; 8] = [0, 0, 1, 1, 2, 3, 1, 2];
    pub(crate) const WIDE: [(usize, usize); 8] = [
        (0, 3),
        (0, 5),
        (0, 3),
        (0, 5),
        (2, 1),
        (6, 5),
        (4, 1),
        (7, 3),
    ];

    /// The zone, partition, host and shard counts a fixed layout places, or `None` for a drawn one.
    pub(crate) fn counts(self) -> Option<(u16, u32, u32, u32)> {
        match self {
            Self::Drawn => None,
            Self::Small => Some((1, 4, 6, 6)),
            Self::Tiny => Some((1, 3, 4, 2)),
            Self::Az => Some((2, 4, 6, 8)),
            Self::Trio => Some((1, 4, 8, 6)),
            Self::Large if Knobs::now().wide => Some((1, 4, 8, 8)),
            Self::Large => Some((2, 4, 6, 16)),
        }
    }

    /// The identity's code of the placing.
    pub(crate) fn code(self) -> u8 {
        match self {
            Self::Drawn => 0,
            Self::Small => 1,
            Self::Tiny => 2,
            Self::Az => 3,
            Self::Trio => 4,
            Self::Large => 5,
        }
    }

    /// The hosts of `zone` under `shape`: `Shape::hosts` in every zone, and in zone 2 of `az` the four of `tiny`.
    fn zone_hosts(self, shape: &Shape, zone: u16) -> u32 {
        match (self, zone) {
            (Self::Az, 2) => Self::TINY_PARTITIONS.len() as u32,
            _ => shape.hosts,
        }
    }

    /// Host `j`'s partition in `zone` of a fixed layout.
    fn partition(self, zone: u16, j: u32, partitions: u32) -> u32 {
        match (self, zone) {
            (Self::Drawn, _) => j % partitions,
            (Self::Large, _) if Knobs::now().wide => Self::WIDE_PARTITIONS[j as usize],
            (Self::Small | Self::Large, _) | (Self::Az, 1) => Self::SMALL_PARTITIONS[j as usize],
            (Self::Tiny, _) | (Self::Az, _) => Self::TINY_PARTITIONS[j as usize],
            (Self::Trio, _) => Self::TRIO_PARTITIONS[j as usize],
        }
    }

    /// Shard `i`'s zone, owner and standby in a fixed layout. Zone 2 of `az` places `tiny`'s shards on its own hosts,
    /// which follow zone 1's six.
    fn fixed(self, i: usize) -> (Zone, (usize, usize)) {
        let small = Self::SMALL.len();
        match self {
            Self::Az if i >= small => {
                let (owner, standby) = Self::TINY[i - small];
                (Zone(2), (owner + small, standby + small))
            }
            Self::Tiny => (Zone(1), Self::TINY[i]),
            Self::Large if Knobs::now().wide => (Zone(1), Self::WIDE[i]),
            Self::Large => {
                let (zone, j) = (i / Self::LARGE.len(), i % Self::LARGE.len());
                let hosts = Self::SMALL_PARTITIONS.len() * zone;
                let (owner, standby) = Self::LARGE[j];
                (Zone(zone as u16 + 1), (owner + hosts, standby + hosts))
            }
            Self::Trio => (Zone(1), Knobs::now().pairs.unwrap_or(Self::TRIO)[i]),
            _ => (Zone(1), Knobs::now().pairs.unwrap_or(Self::SMALL)[i]),
        }
    }
}

impl Shape {
    /// The placement a fixed layout gives shard `i`, as [`Topology::draw`] builds it: the shard's number and volume
    /// by its index, and the zone and members the layout seeds as its owner and standby. `None` for a drawn layout
    /// and past the shape's last shard. The shape is one `Shape::check` admits: a fixed layout places its own count
    /// of shards, so a shape that names more reads past the layout's last shard, and one of other host counts gives
    /// the layout's members other hosts ([`Shape::host_of`]).
    ///
    /// # Panics
    ///
    /// On `small`, `tiny`, `az` or `trio`, whose tables hold one row a shard, when the shape names more shards than
    /// the layout places, at an index past the layout's last. `large` reads its table of eight rows once a zone and
    /// does not panic there: such an index gets a placement in a zone past the layout's two. Under [`Knobs::wide`]
    /// `large` reads one row a shard and panics as those four do.
    pub(crate) fn seeded(&self, i: usize) -> Option<Placement> {
        self.placing.counts()?;
        if i >= self.shards as usize {
            return None;
        }
        let (zone, (owner, standby)) = self.placing.fixed(i);
        let number = i as u32 + 1;
        Some(Placement {
            shard: Shard::new(number)?,
            zone,
            volume: VolumeId::new(&format!("vol-0f{number:015x}"))?,
            owner,
            standby,
        })
    }

    /// The host of member `member`, as [`Topology::draw`] numbers the members: zone by zone, each zone's hosts in
    /// order from 1 above a thousand times the zone. `None` past the shape's last member.
    pub(crate) fn host_of(&self, member: usize) -> Option<Host> {
        let mut first = 0usize;
        for zone in 1..=self.zones {
            let hosts = self.placing.zone_hosts(self, zone) as usize;
            if member < first + hosts {
                return Host::new(u64::from(zone) * 1000 + (member - first) as u64 + 1);
            }
            first += hosts;
        }
        None
    }

    /// The hosts of every zone together.
    pub(crate) fn members(&self) -> u32 {
        let hosts = (1..=self.zones).map(|zone| self.placing.zone_hosts(self, zone));
        hosts.fold(0, u32::saturating_add)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Member {
    pub(crate) host: Host,
    pub(crate) zone: Zone,
    pub(crate) partition: Partition,
    pub(crate) instance: InstanceId,
}

/// `owner` and `standby` index [`Topology::members`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Placement {
    pub(crate) shard: Shard,
    pub(crate) zone: Zone,
    pub(crate) volume: VolumeId,
    pub(crate) owner: usize,
    pub(crate) standby: usize,
}

#[derive(Clone, Copy)]
enum Role {
    Owner,
    /// The standby of the shard the member at this index owns.
    StandbyOf(usize),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Topology {
    pub(crate) members: Vec<Member>,
    pub(crate) placements: Vec<Placement>,
}

impl Topology {
    /// Places every shard of a shape that `Shape::check` accepted.
    ///
    /// # Errors
    ///
    /// A refused decision leaves its shard unplaced.
    pub(super) fn draw(shape: &Shape, draws: &mut Draws) -> Result<Self, Refusal> {
        let mut members = Vec::new();
        for zone in 1..=shape.zones {
            for j in 0..shape.placing.zone_hosts(shape, zone) {
                let value = u64::from(zone) * 1000 + u64::from(j) + 1;
                let partition = shape.placing.partition(zone, j, shape.partitions);
                let host = Host::new(value).expect("a nonzero host");
                members.push(Member {
                    host,
                    zone: Zone(zone),
                    partition: Partition(partition),
                    instance: crate::failover::sim::instance_of_host(host),
                });
            }
        }
        let mut topology = Self {
            members,
            placements: Vec::new(),
        };
        for i in 0..shape.shards {
            let (zone, (owner, standby)) = match shape.placing {
                Placing::Drawn => {
                    let zone = Zone(1 + (i % u32::from(shape.zones)) as u16);
                    let owner = topology.least(zone, Role::Owner, draws)?;
                    (
                        zone,
                        (owner, topology.least(zone, Role::StandbyOf(owner), draws)?),
                    )
                }
                fixed => fixed.fixed(i as usize),
            };
            topology.placements.push(Placement {
                shard: Shard::new(i + 1).expect("a nonzero shard"),
                zone,
                volume: VolumeId::new(&format!("vol-0f{:015x}", i + 1)).expect("a volume ID"),
                owner,
                standby,
            });
        }
        Ok(topology)
    }

    /// The member of `zone` the decision picks among those that hold the fewest placements in `role`. A standby
    /// comes from the hosts other than its owner, and outside the owner's partition when such a host exists.
    fn least(&self, zone: Zone, role: Role, draws: &mut Draws) -> Result<usize, Refusal> {
        let held = |at: usize| {
            (self.placements.iter())
                .filter(|p| match role {
                    Role::Owner => p.owner == at,
                    Role::StandbyOf(_) => p.standby == at,
                })
                .count()
        };
        let (site, owner) = match role {
            Role::Owner => (draws::OWNER, None),
            Role::StandbyOf(owner) => (draws::STANDBY, Some(owner)),
        };
        let mut eligible: Vec<usize> = (0..self.members.len())
            .filter(|&at| self.members[at].zone == zone && Some(at) != owner)
            .collect();
        if let Some(owner) = owner {
            let partition = self.members[owner].partition;
            let apart: Vec<usize> = (eligible.iter().copied())
                .filter(|&at| self.members[at].partition != partition)
                .collect();
            if !apart.is_empty() {
                eligible = apart;
            }
        }
        let fewest = eligible
            .iter()
            .map(|&at| held(at))
            .min()
            .expect("a zone of two hosts");
        eligible.retain(|&at| held(at) == fewest);
        let values: Vec<u64> = (eligible.iter())
            .map(|&at| self.members[at].host.get())
            .collect();
        Ok(eligible[draws.pick(site, Tag::Host, &values)?])
    }

    /// Both owner and standby assignments count toward `member`'s roles.
    pub(crate) fn roles(&self, member: usize) -> u32 {
        (self.placements.iter())
            .filter(|p| p.owner == member || p.standby == member)
            .count() as u32
    }
}
