//! Successive owners of one retained volume: an isolated old owner, the old host's return before and after its
//! successor's takeover commits, a successor stopped after its ownership write on either side of its reservation
//! preempt, and recovery by a third host. Each cell runs on `small` over the production host agents, standby
//! processes and restarts, and logs the results of each deposed tenure's FILL and INVALIDATE after its successor's
//! preempt, and the records and reservation table a stopped successor's next incarnation finds.

use crate::failover::evidence::Pair;
use crate::failover::records::ShardRecord;
use crate::oracle::Tenure;
use crate::storage::device::DeviceStatus;

use super::{Fleet, Live, Plant};

/// Rounds from H0's crash to its return in [`Cell::Returning`]. H3's takeovers of s0 and s1 run at round 5, which
/// opens the store outage of H5's owner process for [`FAULT_ROUNDS`](super::degraded::FAULT_ROUNDS) rounds, to round
/// 45; H5's takeovers of s2 run and are refused in rounds 5 to 17. H0 returns at round 15, during that outage and
/// among those takeovers, on roots 1 to 8.
pub(crate) const RETURN_ROUNDS: u64 = 15;

/// In [`Cell::Interrupted`], the reservation double completes the stopped command with Generic Command Status,
/// Internal Error, in the completion's status field with its phase bit clear.
pub(crate) const STOP_STATUS: DeviceStatus = DeviceStatus::Nvme(0x06 << 1);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Cell {
    /// The script cuts H0 from every other host once H0 acknowledged its workload, and heals the cut after
    /// `hosts::PAUSE_ROUNDS` rounds. After each takeover of an H0 shard, the harness offers the deposed tenure on H0
    /// one FILL and one INVALIDATE.
    Isolated,
    /// H0 crashes once every owner acknowledged its workload and returns [`RETURN_ROUNDS`] rounds later: after H3's
    /// takeovers of s0 and s1 committed, and while a store outage of H5's owner process holds H5's takeover of s2
    /// before its compare-and-swap.
    Returning,
    /// H0 crashes once every owner acknowledged its workload and stays down. H5's first takeover of s2 meets a
    /// device failure of its reservation double after its ownership write: at its preempt, which then leaves the
    /// table as it was, when `preempted` is false, and at the Report after its executed preempt when it holds.
    Interrupted { preempted: bool },
    /// H0 crashes once every owner acknowledged its workload; H5 takes s2 over; once the zone loop names a third
    /// host standby of s2, H5 crashes too and the third host takes s2 over.
    ThirdHost,
}

impl Cell {
    pub(crate) const ALL: [Self; 5] = [
        Self::Isolated,
        Self::Returning,
        Self::Interrupted { preempted: false },
        Self::Interrupted { preempted: true },
        Self::ThirdHost,
    ];

    pub(crate) fn code(self) -> u8 {
        match self {
            Self::Isolated => 0,
            Self::Returning => 1,
            Self::Interrupted { preempted: false } => 2,
            Self::Interrupted { preempted: true } => 3,
            Self::ThirdHost => 4,
        }
    }

    pub(crate) fn name(self) -> &'static str {
        match self {
            Self::Isolated => "isolated-old-owner",
            Self::Returning => "old-host-returns",
            Self::Interrupted { preempted: false } => "successor-stopped-before-preempt",
            Self::Interrupted { preempted: true } => "successor-stopped-after-preempt",
            Self::ThirdHost => "third-host-recovery",
        }
    }

    /// Whether the zone loop runs, which designates and attaches the third host.
    pub(crate) fn repairs(self) -> bool {
        self == Self::ThirdHost
    }
}

/// What a deposed tenure did after its successor's preempt: its shard and tenure, whether the FILL the harness
/// offered it published, whether its owner admitted the INVALIDATE the harness offered it as held and whether that
/// INVALIDATE was acknowledged, the device commands its
/// device completed with Reservation Conflict over the attempt, and whether the volume's media changed over it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Deposed {
    pub(crate) shard: u32,
    pub(crate) tenure: Tenure,
    pub(crate) published: bool,
    pub(crate) held: bool,
    pub(crate) acknowledged: bool,
    pub(crate) conflicted: usize,
    pub(crate) changed: bool,
}

/// The state a stopped successor's next incarnation finds: the shard record, the reservation table's holder and
/// registrants, and the commands the stopped incarnation logged, read after its refusal and before the next
/// incarnation's first request. `own` is the pair the stopped takeover registered under, and `enrolled` holds each
/// host with the pair the volume record enrolls for it at that reading; the judgment compares the table's pairs
/// with the enrolled pairs of the takeover's host and of the predecessor's.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Found {
    pub(crate) shard: u32,
    pub(crate) own: Pair,
    pub(crate) enrolled: Vec<(u64, Pair)>,
    pub(crate) record: ShardRecord,
    pub(crate) holder: Option<Pair>,
    pub(crate) registered: Vec<Pair>,
    pub(crate) commands: Vec<&'static str>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct SuccessiveLog {
    pub(crate) deposed: Vec<Deposed>,
    pub(crate) found: Vec<Found>,
    /// The reservation table's command count when the harness armed the device failure.
    pub(crate) armed: Option<usize>,
    /// The tenure the interrupted takeover would have returned, which the `InterruptedActivation` plant activates.
    pub(crate) interrupted: Option<Tenure>,
}

/// The object the harness offers a deposed tenure as its FILL, past every object of the shape and the boot
/// workload's FILL.
fn deposed_fill(objects: u8) -> u8 {
    objects + 2
}

impl Fleet<'_> {
    pub(super) fn successive(&self) -> Option<Cell> {
        self.config.scenario.successive_cell()
    }

    /// Arms the device failure of [`Cell::Interrupted`] before H5's first takeover of s2: the reservation double
    /// executes the takeover's Report #1 and Register and fails the next command, the lineage preempt, or, with
    /// `preempted`, executes that preempt too and fails the Report after it.
    pub(super) fn successive_arm(&mut self, at: usize, member: usize) {
        let Some(Cell::Interrupted { preempted }) = self.successive() else {
            return;
        };
        let log = &mut self.degraded.successive;
        if at != super::hosts::TAKEN || member != super::hosts::TAKER || log.armed.is_some() {
            return;
        }
        let mut table = self.cells[at].world.reservation.borrow_mut();
        let executed = 2 + usize::from(preempted);
        table.fail_after = Some((executed, STOP_STATUS));
        log.armed = Some(table.log.len());
    }

    /// After refusal of the takeover registered under `own` for cell `at`, `successive_stopped` reads the state the
    /// stopped successor's next incarnation finds. Under the `InterruptedActivation` plant, it records an activation
    /// of the tenure the stopped takeover would have returned.
    pub(super) fn successive_stopped(&mut self, at: usize, member: usize, own: Pair) {
        if !matches!(self.successive(), Some(Cell::Interrupted { .. })) {
            return;
        }
        let Some(from) = self.degraded.successive.armed else {
            return;
        };
        let record = self.record_now(at);
        let table = std::rc::Rc::clone(&self.cells[at].world.reservation);
        let (holder, registered) = {
            let table = table.borrow();
            let holder = table.entries.iter().find(|entry| entry.holder);
            let registered = table.entries.iter().map(|entry| entry.pair).collect();
            (holder.map(|entry| entry.pair), registered)
        };
        let enrolled = self.volume_now(at).pairs;
        let enrolled = enrolled.iter().map(|of| (of.host.get(), of.pair));
        let found = Found {
            shard: self.cells[at].placement.shard.get(),
            own,
            enrolled: enrolled.collect(),
            record,
            holder,
            registered,
            commands: super::owners::commands_since(&table, from),
        };
        if self.degraded.successive.found.is_empty() {
            let tenure = Tenure {
                g: record.generation.get(),
                a: 2 * u64::from(record.attempts),
            };
            self.degraded.successive.interrupted = Some(tenure);
            if self.config.planted(Plant::InterruptedActivation) {
                let host = self.topology.members[member].host;
                self.activations.push((at, tenure, host));
                self.planted = true;
            }
        }
        self.degraded.successive.found.push(found);
    }

    /// Offers the deposed tenure in `live`'s last slot, whose successor's takeover of cell `at` just returned, one
    /// FILL of a new object and one INVALIDATE of its first object outside the shard's acknowledged INVALIDATEs, and
    /// logs what it did. Under `SkippedPreempt` the volume's table first takes the deposed tenure's registration
    /// back as holder, as a preempt that kept it would; under `StaleDeviceEffect` the deposed tenure's device completes its
    /// commands with no Reservation Conflict.
    pub(super) fn successive_deposed(&mut self, live: &mut Live<'_>, at: usize) {
        if self.successive() != Some(Cell::Isolated) {
            return;
        }
        let Some(Some(serving)) = live.last_mut() else {
            return;
        };
        if self.config.planted(Plant::SkippedPreempt) {
            let mut table = serving.reservation.borrow_mut();
            let cntlid = table.entries.iter().map(|entry| entry.cntlid).max();
            table
                .entries
                .iter_mut()
                .for_each(|entry| entry.holder = false);
            let entry = crate::failover::evidence::Registrant {
                cntlid: cntlid.unwrap_or(0) + 1,
                holder: true,
                pair: serving.own,
            };
            table.entries.push(entry);
            self.planted = true;
        }
        if self.config.planted(Plant::StaleDeviceEffect) {
            serving.scripts_conflict = false;
            self.planted = true;
        }
        // The first deposed tenure holds its INVALIDATE before its FILL, while its authority still reads Serving, so
        // its coverage write meets the successor's fence; the others offer the FILL first, whose device command meets
        // Reservation Conflict.
        let invalidate_first = self.degraded.successive.deposed.is_empty();
        let world = &mut self.cells[at].world;
        let media = world.a.media.borrow().clone();
        let conflicted = serving.conflicted.len();
        let fill = deposed_fill(self.config.shape.objects);
        let objects = 1..=self.config.shape.objects;
        let invalidated = &self.cells[at].invalidated;
        let invalidate = objects.into_iter().find(|n| !invalidated.contains(n));
        let invalidate = invalidate.expect("an object outside the acknowledged INVALIDATEs");
        let world = &mut self.cells[at].world;
        let offer = |world: &mut super::super::World, serving: &mut super::super::Serving<'_>| {
            let held = super::super::hold(serving, invalidate) == Ok(true);
            (
                held,
                held && super::duties_acknowledged(world, serving, invalidate),
            )
        };
        let (published, (held, acknowledged)) = match invalidate_first {
            true => {
                let invalidated = offer(world, serving);
                (serving.fill(world, fill), invalidated)
            }
            false => {
                let published = serving.fill(world, fill);
                (published, offer(world, serving))
            }
        };
        let cell = &self.cells[at];
        let changed = cell.world.a.media.borrow()[..] != media[..];
        let deposed = Deposed {
            shard: cell.placement.shard.get(),
            tenure: serving.tenure,
            published,
            held,
            acknowledged,
            conflicted: serving.conflicted.len() - conflicted,
            changed,
        };
        self.degraded.successive.deposed.push(deposed);
    }
}

impl Fleet<'_> {
    /// The `DoubleWinner` plant of a successive cell, once each round: once a write above s2's boot attempt
    /// committed and the winner's tenure activated, with the script's faults settled, no recovery running, no GET
    /// in flight and none still due, the store commits the competing write of the other host through its `DoubleWin` arm. That write names the
    /// other host owner one attempt above the version the winning write replaced, and the arm applies it at the
    /// next version whatever its condition. The other host is s2's standby when the winner is the boot owner, and
    /// the boot owner otherwise. The winner's tenure then reads itself deposed with no GET waiting on it, so the
    /// fleet's teardown ends it and the run settles.
    pub(super) fn successive_round(&mut self) {
        use crate::failover::records::Record;
        use crate::storage::store::{Key, Store, Write};
        if self.successive().is_none() || !self.config.planted(Plant::DoubleWinner) || self.planted
        {
            return;
        }
        let at = super::hosts::TAKEN;
        let shard = self.cells[at].placement.shard;
        let Some(&(_, boot, _)) = self.activations.iter().find(|(of, ..)| *of == at) else {
            return;
        };
        let key = Key::Shard(shard);
        let versions: Vec<_> = self.store.0.borrow().versions(&key).to_vec();
        let decoded = |item: &crate::storage::store::Item| {
            ShardRecord::decode(&item.value).expect("a shard record")
        };
        let won = versions
            .iter()
            .position(|item| u64::from(decoded(item).attempts) * 2 > boot.a);
        let Some(won) = won.filter(|&won| won > 0) else {
            return;
        };
        let base = &versions[won - 1];
        let (before, winner) = (decoded(base), decoded(&versions[won]));
        let served = 2 * u64::from(winner.attempts);
        let activated =
            (self.activations.iter()).any(|(of, tenure, _)| *of == at && tenure.a == served);
        let due = self.losses.iter().any(|loss| !loss.episode.due.is_empty());
        // The script's faults have settled: the write lands after the cell's heal, so no later episode sends a GET
        // to the tenure it deposes.
        let open = !self.faults.settled();
        if !activated || self.recovering.is_some() || !self.flights.is_empty() || due || open {
            return;
        }
        let seeded = self.topology.members[self.cells[at].placement.owner].host;
        let other = match winner.owner == seeded {
            true => before.standby.expect("s2's named standby"),
            false => seeded,
        };
        let competing = ShardRecord {
            owner: other,
            attempts: before.attempts + 1,
            standby: before.standby.filter(|standby| *standby != other),
            ..before
        };
        let write = Write::Exact {
            expect: base.version,
            value: competing.encode(),
        };
        self.store
            .schedule(crate::storage::store::sim::Arm::DoubleWin);
        let mut store = self.store.clone();
        let _ = store.write(&key, &write);
        self.planted = true;
    }
}

/// The fault script of `cell`. Every episode scopes hosts by member index, and the outage of [`Cell::Returning`]
/// scopes the store actor of H5's owner process.
pub(super) fn script(cell: Cell) -> Vec<super::faults::Episode> {
    use super::faults::{Action, Episode, Pattern, Trigger};
    use super::hosts::{TAKER, acknowledged_on_h0};
    let acknowledged = |fleet: &Fleet<'_>| fleet.cells.iter().all(|cell| cell.acknowledged);
    let crash = |heal| Episode {
        trigger: Trigger::When(acknowledged),
        scope: vec![0],
        action: Action::Crash,
        heal,
    };
    match cell {
        Cell::Isolated => vec![Episode {
            trigger: Trigger::When(acknowledged_on_h0),
            scope: vec![0],
            action: Action::Partition,
            heal: Some(super::hosts::PAUSE_ROUNDS),
        }],
        Cell::Returning => {
            let actor = super::restarting::owner_actor(TAKER) as usize;
            vec![
                crash(Some(RETURN_ROUNDS)),
                Episode {
                    trigger: Trigger::After(Pattern::TakeOver, 2),
                    ..super::degraded::window(vec![actor], Action::Outage)
                },
            ]
        }
        Cell::Interrupted { .. } => vec![crash(None)],
        Cell::ThirdHost => vec![
            crash(None),
            Episode {
                trigger: Trigger::When(third_named),
                scope: vec![TAKER],
                action: Action::Crash,
                heal: None,
            },
        ],
    }
}

/// s2's record names H5 owner and a third host, other than H0 and H5, standby.
fn third_named(fleet: &Fleet<'_>) -> bool {
    let record = fleet.record_now(super::hosts::TAKEN);
    let host = |member: usize| fleet.topology.members[member].host;
    let third = record
        .standby
        .is_some_and(|standby| standby != host(0) && standby != host(super::hosts::TAKER));
    record.owner == host(super::hosts::TAKER) && third
}
