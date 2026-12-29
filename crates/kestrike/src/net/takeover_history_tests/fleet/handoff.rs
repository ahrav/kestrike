//! The planned handoff and the parked owner process.
//!
//! A handoff episode withdraws the serving owner of one shard for `Cause::Planned`, closes its admission, records
//! the transfer and commits it to the record's named standby through `Client::transfer`, conditioned on the shard
//! record the owner's client read. The outgoing tenure settles on the acknowledged transfer, ends `Exit::Stopped` and
//! is torn down with no rerun. The target's standby wait then reads the restart role, and its next incarnation
//! restarts through the lineage arm.
//!
//! In the ended-target form the target's attach entry turns `Ended` between the transfer's reads and its write. The
//! target's restart then refuses at its record reads and parks: the process keeps the tenure slot its incarnation
//! took and runs one `host::serve::wait` period per view period until that wait ends the park, on another role or on
//! a failed role read of a withdrawn client, or its host crashes. A parked restart publishes no status, which the
//! host rule `PARKED_STATUS` judges, and a restart that refused at the ended attach issued no reservation command,
//! which `PARKED_DEVICE` judges.
//!
//! A serving tenure that a `Retire` exit ended parks too (`Fleet::park_retired`). Its process runs the same view
//! periods and publishes the tenure's last status as `host::link::Status::parked`, which `PARKED_STATUS` sets aside.
//! The slot of its torn-down tenure stays taken, and the park frees no slot when it ends.
//!
//! A parked process holds no device, however its park began: the park's log entry lists the reservation commands
//! of its view periods apart from its restart's, and the host rule `PARKED_PERIOD` fails a command inside a view
//! period of any park. The three rules judge every host scenario's run.
//!
//! A process holds at most one park of a cell: a host runs one process a shard, and a parked process stays that
//! process until its park ends. `Fleet::park` and `Fleet::park_retired` assert it, and a restart queued for a cell
//! whose named owner is parked starts no incarnation (`Fleet::restart_named`).

use std::sync::atomic::{AtomicBool, Ordering};

use crate::failover::reconcile::ReconcileError;
use crate::failover::records::Namespace;
use crate::failover::records::{EventKind, Host, ShardRecord, VolumeId, VolumeRecord};
use crate::failover::takeover::tests::holder_on;
use crate::host::{Exit, HostGate, Role};
use crate::storage::store::sim::Shared;
use crate::storage::store::{Item, Key, Outcome, Outgoing, Refusal, Store, Unavailable, Write};

use super::{Fleet, Live, Slots, Stopped};

pub(crate) const NOT_TRANSFERABLE: &str = "the volume record admits no transfer to the target";

struct Moved(Shared);

impl Store for Moved {
    fn namespace(&self) -> Namespace {
        self.0.namespace()
    }

    fn read(&mut self, key: &Key) -> Result<Option<Item>, Unavailable> {
        self.0.read(key)
    }

    fn write(&mut self, key: &Key, write: &Write) -> Outcome {
        match key {
            Key::Shard(_) => Outcome::NotCommitted(Refusal::Condition),
            _ => self.0.write(key, write),
        }
    }

    fn request_us(&self) -> Option<u64> {
        self.0.request_us()
    }
}

/// One handoff episode as the host log lists it: the transfer the outgoing owner issued, or why it issued none.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Handed {
    /// The round since the hosts started.
    pub(crate) round: u64,
    pub(crate) shard: u32,
    /// The outgoing owner's host.
    pub(crate) from: u64,
    /// The standby the shard record named.
    pub(crate) to: u64,
    /// The outgoing owner's tenure.
    pub(crate) tenure: crate::oracle::Tenure,
    /// The attempt counter of the record the transfer committed.
    pub(crate) attempts: Option<u32>,
    /// Whether the target's attach ended inside the transfer.
    pub(crate) ended: bool,
    /// Whether the store acknowledged the transfer and the outgoing owner settled on it.
    pub(crate) committed: bool,
    /// The exit `serve::ended` named for the outgoing tenure after the transfer.
    pub(crate) exit: Option<Exit>,
    /// Why no transfer was issued or the issued one failed.
    pub(crate) refused: Option<String>,
}

/// One park as the host log lists it, from its start to its end: a restart that ended with a parking exit, or a
/// serving tenure that a `Retire` exit ended.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Park {
    /// The round since the hosts started at which the park began.
    pub(crate) round: u64,
    pub(crate) shard: u32,
    pub(crate) host: u64,
    /// The parking exit: the restart's, or the serving tenure's `Retire`.
    pub(crate) exit: Exit,
    /// The view periods of `host::serve::wait` the park ran.
    pub(crate) periods: u32,
    /// The reservation commands the cell's table logged during the restart that parked; a retired serving tenure's
    /// park begins with no restart and lists none. A restart that refused after its device step lists that step's
    /// commands.
    pub(crate) commands: Vec<&'static str>,
    /// The reservation commands the cell's table logged inside the view periods of the park. Commands other hosts
    /// issue on the volume between two periods are theirs and are not listed.
    pub(crate) in_periods: Vec<&'static str>,
    /// The round since the hosts started at which the park ended, and the exit of its last view period, or `None`
    /// for a crash of its host.
    pub(crate) left: Option<(u64, Option<Exit>)>,
    /// The rounds in which a retired serving tenure's parked process sent its host's agent a status. A parked
    /// restart counts none here; [`super::hosts::HostLog::parked_published`] lists its statuses.
    pub(crate) published: u32,
}

/// A parked process the fleet still runs: the member's process for cell `at`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Parked {
    pub(crate) at: usize,
    pub(crate) member: usize,
    /// The tenure slot a parked restart holds and frees when its park ends; a retired serving tenure's process keeps
    /// the slot of its torn-down tenure, which no later tenure takes.
    pub(crate) slot: Option<usize>,
    /// Its entry in [`super::hosts::HostLog::parks`].
    pub(crate) entry: usize,
    /// The last status a retired serving tenure published, which the parked process publishes as
    /// `host::link::Status::parked` of its exit; a parked restart publishes none.
    pub(crate) last: Option<crate::host::link::Status>,
    pub(crate) refused: Option<crate::host::link::Status>,
}

impl<'c> Fleet<'c> {
    /// The planned handoff of cell `at`'s serving tenure to the standby its shard record names. Once the GETs in
    /// flight settled, the owner's host client reads the shard record and the volume record; a record that names no
    /// standby, or a standby with no live enrolled pair, ends the episode with no transfer. The owner then withdraws
    /// for `Cause::Planned`. The withdrawal falls outside an owner turn, so the episode emits the tenure's `Commands`
    /// and `Withdrawn` steps there: the ownership monitor judges the close, the transfer and the teardown's drain
    /// against the device's accepted count at the withdrawal. An authority that then does not stand withdrawn for
    /// `Cause::Planned`, because an earlier cause withdrew it or it closed, ends the episode with no transfer and its
    /// owner left open, at the exit `serve::ended` names. Otherwise the owner closes its admission and records the
    /// transfer, and the client commits it on the shard record it read. With `ended`, the target's attach entry turns
    /// `Ended` and every running agent takes the scaled restart grace after those reads and before that write. A
    /// committed transfer settles the owner, every host rereads the record, and a tenure that `serve::ended` names
    /// `Stopped` is torn down as `serve` ends it. An uncommitted transfer settles the withdrawn owner for its one
    /// same-host restart. The episode joins `HostLog::handoffs` either way.
    pub(super) fn hand_off(
        &mut self,
        live: &mut Live<'_>,
        at: usize,
        ended: bool,
    ) -> Result<(), Stopped> {
        self.drain(live)?;
        let shard = self.cells[at].placement.shard;
        let member = self.cells[at].holder;
        let from = self.topology.members[member].host;
        let mut handed = Handed {
            round: self.round - self.host_start,
            shard: shard.get(),
            from: from.get(),
            to: 0,
            tenure: crate::oracle::Tenure { g: 0, a: 0 },
            attempts: None,
            ended,
            committed: false,
            exit: None,
            refused: None,
        };
        let refused = |fleet: &mut Self, mut handed: Handed, why: String| {
            handed.refused = Some(why);
            fleet.log.handoffs.push(handed);
            Ok(())
        };
        if live[at].is_none() {
            return refused(self, handed, "no serving tenure".to_owned());
        }
        let mut client = self.client(member);
        let read = match client.read::<ShardRecord>(Key::Shard(shard)) {
            Ok(read) => read,
            Err(error) => return refused(self, handed, format!("{error:?}")),
        };
        let record = *read.value();
        let Some(target) = record.standby.filter(|_| record.owner == from) else {
            return refused(self, handed, format!("record {record:?}"));
        };
        handed.to = target.get();
        let transferable = match client.read::<VolumeRecord>(Key::Volume(record.active)) {
            Ok(volume) => crate::host::lane::transferable(&record, volume.value(), target),
            Err(error) => return refused(self, handed, format!("{error:?}")),
        };
        if !transferable {
            return refused(self, handed, NOT_TRANSFERABLE.to_owned());
        }
        let serving = live[at].as_mut().expect("the serving tenure");
        handed.tenure = serving.tenure;
        let now = serving.turn * super::ROUND_US;
        use crate::failover::serving::{Cause, Event, State};
        serving
            .owner
            .authority_event(Event::Withdraw(Cause::Planned), now);
        serving.note_late_withdrawal();
        // A tenure that an earlier cause withdrew, or whose authority closed, issues no transfer and keeps its owner
        // open: its exit is the one that state names.
        let authority = serving.owner.authority_report();
        if authority.state != State::Withdrawn || authority.withdrawal != Some(Cause::Planned) {
            handed.exit = crate::host::serve::ended(&serving.owner);
            let why = "the tenure did not withdraw for the planned exit";
            return refused(self, handed, why.to_owned());
        }
        serving.owner.close(now);
        if !serving.owner.transfer_submitted(target) {
            handed.exit = crate::host::serve::ended(&serving.owner);
            return refused(self, handed, "the owner recorded no transfer".to_owned());
        }
        let outgoing = Outgoing::of(serving.owner.tenure());
        if ended {
            self.end_attach_of(record.active, target);
            let unscaled = self.config.planted_at(super::Plant::UnscaledGrace, at);
            self.planted |= unscaled;
            let grace = super::hosts::HANDOFF_GRACE_ROUNDS * super::ROUND_US;
            if !unscaled {
                self.grace_us = Some(grace);
                for host in &mut self.hosts {
                    if let Some(agent) = host.agent.as_mut() {
                        agent.set_restart_grace(grace);
                    }
                }
            }
        }
        let gate = crate::failover::reconcile::StandbyGate::qualified();
        if self.former_ends {
            let ended = self.end_former(Moved(self.store.clone()), &record, target);
            assert_eq!(ended, Err(ReconcileError::Conflict));
        }
        let transferred = client.transfer(&gate, &read, &outgoing, target);
        drop(client);
        let serving = live[at].as_mut().expect("the serving tenure");
        match transferred {
            Ok(transferred) => {
                handed.attempts = Some(transferred.committed().value().attempts);
                handed.committed =
                    (serving.owner).transfer_committed(&transferred, record.active, now);
            }
            Err(error) => handed.refused = Some(format!("{error:?}")),
        }
        // An uncommitted or unsettled transfer leaves the withdrawn tenure to its one same-host restart.
        if !handed.committed {
            serving.owner.transfer_settled();
        }
        let exit = crate::host::serve::ended(&serving.owner);
        handed.exit = exit.clone();
        let committed = handed.committed;
        self.log.handoffs.push(handed);
        if committed {
            self.reread_hosts(at);
        }
        if exit == Some(Exit::Stopped) {
            live[at].as_mut().expect("the serving tenure").duty_exit = Some(Exit::Stopped);
            let serving = live[at].take().expect("the serving tenure");
            // The outgoing owner's process is over once the teardown returned its parts, and no next
            // incarnation of it is queued: its supervisor reads the end there. A kept owner's process runs on.
            let holder = self.cells[at].holder;
            if self.tear_down(at, serving) {
                self.end_process(holder, at, &Exit::Stopped);
            }
            self.release_watches(at);
        }
        Ok(())
    }

    /// Writes the `Ended` kind into `target`'s live attach entry of `volume`'s record, the entry change
    /// `Reconciler::end_attach` writes. `hand_off` passes the volume its shard record names active, on whose record
    /// it found the target's live enrolled pair; a cell's own volume follows the record's only at the cell's
    /// activation on a replacement (`Fleet::activate_fresh`).
    fn end_attach_of(&mut self, volume: VolumeId, target: Host) {
        let mut client = crate::storage::store_tests::client(&self.store);
        let read = (client.read::<VolumeRecord>(Key::Volume(volume)))
            .expect("the fleet's store answers the volume read");
        let seq = read.value().live(target).expect("the target's live attach");
        let mut next = read.value().clone();
        let entry = (next.events.iter_mut())
            .find(|entry| entry.seq == seq)
            .expect("the live attach's entry");
        entry.kind = EventKind::Ended;
        (client.replace(&read, next)).expect("the attach end commits");
    }

    pub(super) fn end_former(
        &self,
        store: impl Store,
        record: &ShardRecord,
        standby: Host,
    ) -> Result<(), ReconcileError> {
        use crate::failover::attachments::Peer;
        use crate::failover::reconcile::{Reconciler, StandbyGate};
        use crate::storage::store::Client;
        use crate::storage::store::sim::{AsReconciler, MemLog};
        let gate = StandbyGate::qualified();
        let client = Client::open(AsReconciler(store), MemLog::default());
        let mut steps = Reconciler::new(client.expect("the reconciler's client"));
        let rows = self.topology.members.iter().map(|member| Peer {
            host: member.host,
            instance: member.instance,
        });
        let peers: Vec<Peer> = rows.collect();
        let target = crate::failover::retire::Target::of(record);
        let witness = steps.deposition(
            &gate,
            record.shard,
            target,
            standby,
            record.owner,
            &peers,
            &[],
        );
        let witness = witness.expect("the fence's witness of the outgoing owner");
        let read = steps.read::<VolumeRecord>(Key::Volume(record.active));
        let read = read.expect("the active volume's record");
        let bound = read.value().live(record.owner);
        let bound = bound.and_then(|seq| read.value().event(seq)?.instance);
        let own = peers.iter().find(|peer| peer.host == record.owner);
        let lookup = own.map(|peer| peer.instance).filter(|_| bound.is_none());
        let live: Vec<Host> = read.value().live_hosts().collect();
        let shown = peers.iter().filter(|peer| live.contains(&peer.host));
        let listing: Vec<String> = shown
            .map(|peer| peer.instance.as_str().to_owned())
            .collect();
        steps.end_deposed(&gate, &witness, lookup, &peers, &listing, (&[], &[]))
    }

    /// Parks `member`'s process for cell `at` after a restart on `grounds` that ended with the parking exit `exit`.
    /// The process keeps that ground's tenure slot, and the park's log entry lists, as the restart's, the reservation
    /// commands the cell's table logged from index `from`, the log's length when the restart began; each view period
    /// of the park lists the commands logged inside it apart ([`Fleet::park_periods`]).
    pub(super) fn park<'w>(
        &mut self,
        slots: &Slots<'w>,
        (at, member, from): (usize, usize, usize),
        grounds: &'w super::super::Grounds,
        exit: &Exit,
    ) {
        self.assert_unparked(at, member);
        let slot = slots.index_of(grounds);
        let entry = self.log.parks.len();
        let table = &self.cells[at].world.reservation;
        let commands = super::owners::commands_since(table, from);
        self.log.parks.push(Park {
            round: self.round - self.host_start,
            shard: self.cells[at].placement.shard.get(),
            host: self.topology.members[member].host.get(),
            exit: exit.clone(),
            periods: 0,
            commands,
            in_periods: Vec::new(),
            left: None,
            published: 0,
        });
        let host = self.topology.members[member].host;
        let refused = (self.cells[at].take_unheld(host)).map(super::ended::renamed);
        self.parks.push(Parked {
            at,
            member,
            slot: Some(slot),
            entry,
            last: None,
            refused,
        });
    }

    /// Parks the process of cell `at`'s serving tenure on `member`, which `exit` (a `Retire`) ended and
    /// `Fleet::tear_down` tore down, as `serve` parks it: the process runs the restart role's view periods
    /// ([`Fleet::park_periods`]) and publishes `last.parked(exit)`, the tenure's last status with its entry and flip
    /// flag, until a period's role read ends the park.
    pub(super) fn park_retired(
        &mut self,
        (at, member): (usize, usize),
        exit: &Exit,
        last: Option<crate::host::link::Status>,
    ) {
        self.assert_unparked(at, member);
        let entry = self.log.parks.len();
        self.log.parks.push(Park {
            round: self.round - self.host_start,
            shard: self.cells[at].placement.shard.get(),
            host: self.topology.members[member].host.get(),
            exit: exit.clone(),
            periods: 0,
            commands: Vec::new(),
            in_periods: Vec::new(),
            left: None,
            published: 0,
        });
        self.parks.push(Parked {
            at,
            member,
            slot: None,
            entry,
            last,
            refused: None,
        });
    }

    /// The members whose processes hold a park of cell `at`, in park order.
    pub(super) fn parked_on(&self, at: usize) -> Vec<usize> {
        (self.parks.iter())
            .filter(|parked| parked.at == at)
            .map(|parked| parked.member)
            .collect()
    }

    /// Asserts that `member`'s process holds no park of cell `at`. A host runs one process a shard, and a parked
    /// process stays that process until its park ends, so no second incarnation of it parks beside the first.
    fn assert_unparked(&self, at: usize, member: usize) {
        assert!(
            !self.parked_on(at).contains(&member),
            "member {member} parks twice on cell {at}"
        );
    }

    /// One view period of every park: `host::serve::wait` in the restart role over the host's standby-wait client,
    /// whose requests on the parked shard's records the cell excuses as it does a standby wait's. The reservation
    /// commands the cell's table logs inside the period join the park's period list ([`Park::in_periods`]). A period
    /// that ends other than `Exit::Stopped` ends the park, and so does a crash of the host. A paused host runs no
    /// period.
    pub(super) fn park_periods(&mut self) {
        let mut index = 0;
        while index < self.parks.len() {
            let parked = self.parks[index];
            let up = self.hosts[parked.member].up;
            if up == super::hosts::Up::Down {
                self.leave_park(index, None);
                continue;
            }
            if up != super::hosts::Up::Running {
                index += 1;
                continue;
            }
            let cell = &self.cells[parked.at];
            let of = self.topology.members[parked.member];
            let holder = holder_on(cell.placement.volume, of.host, of.instance);
            let shard = cell.placement.shard;
            // No other actor runs inside this period, so the commands the table logs from here to the period's end
            // are the parked process's.
            let from = cell.world.reservation.borrow().log.len();
            let counts = super::owners::WaitCounts::default();
            let mut client = self.standby_client(parked.member, &counts);
            let stop = AtomicBool::new(false);
            let periods = std::cell::Cell::new(0_u32);
            let period = || {
                periods.set(periods.get() + 1);
                if periods.get() > 1 {
                    stop.store(true, Ordering::Release);
                }
            };
            let gate = HostGate::qualified();
            let exit = crate::host::wait(
                &gate,
                Role::Restart,
                (shard, &holder),
                &mut client,
                &stop,
                period,
            );
            drop(client);
            // The park's requests on its shard's records are the process's own, as a standby wait's are.
            self.cells[parked.at].excuse(&counts);
            let first = self.log.parks[parked.entry].periods == 0;
            if first
                && self
                    .config
                    .planted_at(super::Plant::ParkedCommand, parked.at)
            {
                let cell = &self.cells[parked.at];
                let (pair, _) = cell
                    .local_of(parked.member)
                    .expect("the parked process's local record");
                super::owners::report_in_wait(cell, pair);
                self.planted = true;
            }
            self.log.parks[parked.entry].periods += 1;
            let table = &self.cells[parked.at].world.reservation;
            let issued = super::owners::commands_since(table, from);
            self.log.parks[parked.entry].in_periods.extend(issued);
            if exit == Exit::Stopped {
                index += 1;
                continue;
            }
            self.leave_park(index, Some(exit));
        }
    }

    /// Ends the park at `index` with its last period's `exit`, or with `None` at a crash of its host. The tenure slot
    /// a parked restart holds is freed before the host loop next reads or takes a slot ([`Fleet::free_unparked`]). A
    /// park whose last period ended with an exit that names a rerun queues the process's next incarnation as a first
    /// refusal ([`Fleet::schedule_rerun`]) from the round before this one, so the host loop runs it in this round.
    /// The period's exit tells how the park ended and is no exit of the process: the supervisor reads the end of
    /// the incarnation that parked under the exit that parked it. Its
    /// recovery counts its rounds from this round, the round the park ended, as a standby wait's does
    /// ([`Fleet::standby_waits`]).
    pub(super) fn leave_park(&mut self, index: usize, exit: Option<Exit>) {
        let parked = self.parks.remove(index);
        if let Some(exit) = &exit {
            self.schedule_rerun(parked.at, parked.member, exit, false);
            if matches!(exit, Exit::Rerun(_)) {
                let key = (parked.at, parked.member);
                // The queued entry is due in this round: `Fleet::refused_due` reads an entry of an earlier round.
                let before = self.round.saturating_sub(1);
                self.refused.insert(key, (before, false));
                self.rerun_starts.insert(key, self.round);
            }
        }
        self.log.parks[parked.entry].left = Some((self.round - self.host_start, exit));
        self.unparked.extend(parked.slot);
    }

    /// Frees the tenure slots of the parks that ended since the last call. A park ends inside a turn or at a crash
    /// of its host, neither of which holds the slots, so the host loop calls this after each step of a pass in which
    /// a turn or a crash can run and before it reads or takes a slot: at the top of the pass, after its episodes,
    /// and after the drains inside a takeover, a restart and a volume fault.
    pub(super) fn free_unparked(&mut self, slots: &mut Slots<'_>) {
        for slot in std::mem::take(&mut self.unparked) {
            slots.release_at(slot);
        }
    }
}
