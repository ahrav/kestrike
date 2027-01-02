//! A zone episode stops every host of one zone while the store and the reconcilers stay up. When the last host of
//! the zone is down the fleet opens an [`Outage`]. `Outage` records the down zone's commit counts for shard records,
//! volume records and receipts, the provider's call count and the zone loop's create, attach and detach requests.
//! For each other zone, it records census and shard-record commit counts, record tenures and routes, and serving
//! tenures. When the hosts return the fleet compares them. For the down zone [`ZoneLog`] holds the shard-record and
//! receipt commits and each volume-record commit other than the end of one leftover entry and the loop's release of
//! an ended entry it detached before the outage ([`ZoneLog::down_writes`]), those ends ([`ZoneLog::down_ends`]),
//! those releases ([`ZoneLog::down_releases`]), the provider calls and the requests; for another zone it holds the
//! shards and censuses that changed. The outage closes in the round every host of its zone runs again, and the
//! comparison covers the rounds until then.
//!
//! The fleet queues each shard a returning host held when it stopped, and the run's decisions select the order of
//! the restart attempts. A host whose shard record names another owner reads its role unnamed or standby, waits and
//! serves nothing, and a tenure acquired under a pre-read record naming another owner is dropped unserved. A restart that
//! returns bumps the attempt, loads warm and sweeps its retained set, and the tenure then acknowledges one FILL and
//! one INVALIDATE.
//!
//! The fleet stamps each tenure's first admitted operation with the commit count of every coverage page of its
//! shard. It reads the counts when it submits the operation to the tenure: a GET's when the client accepts the send,
//! a FILL's before the publication starts, an INVALIDATE's before the owner takes its hold. It keeps the stamp once
//! the result shows the tenure admitted the operation: the GET settles with the object's exact bytes, the
//! publication returns, the owner acknowledges the INVALIDATE. The tenure admits an operation at or after its
//! submission, so the stamp bounds the admission from below. A tenure's fence commit on a page is the first version
//! of the page that carries the tenure's session, so a fence commit within the stamp precedes the admission. Of a
//! tenure's admitted operations the stamp is of the one submitted first.
//! Invariant: acknowledged coverage precedes a successor tenure's admission.

use crate::failover::records::{
    CoveragePage, EventKind, Host, Record, RecordedPair, ShardRecord, VolumeRecord,
};
use crate::failover::standbys::Zone;
use crate::failover::zone_loop::status::Blocker;
use crate::oracle::Tenure;
use crate::storage::store::Key;

use super::draws::{self, Tag};
use super::hosts::Up;
use super::oracles::{Admission, Admitted, PageFences};
use super::reconcile::{Ended, Reclaim};
use super::volumes::Restarted;
use super::{Fleet, Live, Plant, Profile, Seen, Slots, Stopped};

/// Whether a returning host whose record names another owner ended as a deposed host does: its role read named it
/// unnamed or standby, so its incarnation waited and ran no restart, or a restart its role read started refused
/// `Deposed` on a record that changed after that read.
pub(crate) fn deposed(check: &str) -> bool {
    check == "Deposed" || check == "Unnamed" || check.starts_with("Standby")
}

/// The entry a deposed host's incarnation leaves in [`ZoneLog::deposed`] when it acquired a tenure.
pub(crate) const RESTARTED: &str = "Restarted";

pub(crate) const STANDBY_LOST: usize = 5;

/// The rounds a lost zone stays down.
pub(crate) const ZONE_DOWN_ROUNDS: u64 = 60;

/// The rounds H3 stays down in [`Scenario::ZoneDeposed`](super::hosts::Scenario::ZoneDeposed) before its own crash
/// heals.
pub(crate) const DEPOSED_DOWN_ROUNDS: u64 = 156;

/// The counts the fleet holds from the round a zone's last host stopped until its hosts return.
pub(super) struct Outage {
    zone: Zone,
    /// The provider's calls of the down zone's double.
    calls: usize,
    /// Each other zone's census commit count, and each of its cells with the commit count of its shard record,
    /// volume record and receipt, its record's tenure and route, and its serving tenure.
    censuses: Vec<(Zone, usize)>,
    others: Vec<(usize, usize, Seen, Option<Tenure>)>,
    /// The length of the reconcilers' blocker log.
    blockers: usize,
    /// The down zone's create, attach and detach requests so far.
    requests: [u32; 3],
    /// Each down cell's active volume record: its commits, the owner and standby its shard record named, and the
    /// live entries of other hosts, the leftover entries whose end the zone rule admits during the outage.
    volumes: Vec<DownVolume>,
    /// The loop's `ReleaseAttach` steps of the down zone's shards logged so far.
    releases: usize,
}

/// One down cell's active volume record as the outage opened.
struct DownVolume {
    shard: u32,
    key: Key,
    commits: usize,
    tenure_commits: usize,
    receipt_commits: usize,
    roles: [Option<Host>; 2],
    leftover: Vec<u64>,
}

/// One zone episode's log.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct ZoneLog {
    /// The shards of the zone whose every host stopped.
    pub(crate) down: Vec<u32>,
    pub(crate) returned: bool,
    /// The down zone's shards that took `NoEligibleHost` during the outage and carried it when the outage closed,
    /// and those that took and carried `VolumeImpaired`.
    pub(crate) unplaced: Vec<u32>,
    pub(crate) impaired: Vec<u32>,
    /// The down zone's shard-record commits other than an end's own write-back (`Effected::backs`), its receipt
    /// commits, and its volume-record commits other than the end of one leftover entry ([`ends_one_leftover`]) and the
    /// loop's `ReleaseAttach` commits ([`releases_one`]), a volume record's first version included, between the last
    /// host's stop and the return; then those releases. A release marks gone an ended entry the loop detached before
    /// the outage, a reclaim the zone hold withholds nothing of.
    pub(crate) down_writes: usize,
    pub(crate) down_releases: usize,
    /// The provider's create calls for the down zone in the same rounds.
    pub(crate) down_calls: usize,
    /// The shards of another zone whose shard record, volume record or receipt took a commit, or whose route or
    /// serving tenure changed, during the outage, and the zones whose census took a commit.
    pub(crate) other_moved: Vec<u32>,
    pub(crate) other_censuses: Vec<u16>,
    /// Each restart of a returning owner that served: its shard, its host, its tenure, and the shard record's
    /// attempt count read just before the restart.
    pub(crate) restarts: Vec<(u32, u64, Tenure, u32)>,
    /// Each returning host whose shard record named another owner just before its incarnation, one entry for each
    /// incarnation: the shard, the host, the check, and that record's attempt count. The check is the waiting role
    /// from the role read, the refusal's blocker, the role read's error, or [`RESTARTED`] for an incarnation that
    /// acquired a tenure. While a return stays open ([`Fleet::restart_returned`]) each later incarnation under such
    /// a record adds its entry behind the earlier ones.
    pub(crate) deposed: Vec<(u32, u64, String, u32)>,
    /// The returning tenures that acknowledged a FILL and an INVALIDATE after their sweep.
    pub(crate) acknowledged: u32,
    /// The fence commits of the returning tenures.
    pub(crate) fence_writes: usize,
    /// The rounds from the return until no restart was queued and every shard of the returned zone served with a
    /// standby.
    pub(crate) settled_in: Option<u64>,
    /// The down zone's create, attach and detach requests between the last host's stop and the return.
    pub(crate) down_requests: [u32; 3],
    /// The live entries of hosts outside each down shard's roles when the outage opened, by shard and host.
    pub(crate) leftover: Vec<(u32, u64)>,
    /// The volume-record commits of the outage that end one leftover entry and change nothing else, by shard and
    /// host.
    pub(crate) down_ends: Vec<(u32, u64)>,
    pub(crate) end_ticks: Vec<(u32, u64, u64, bool)>,
    /// The leftover entries counted by both `dropped` and `detached` whose latest entry in the volume record is a
    /// `Gone` event by the run's end ([`Fleet::reclaims`]).
    pub(crate) reclaimed: usize,
    /// Of the leftover entries, those whose host held a pair in the volume record when the outage closed and holds
    /// none by the run's end after the serving duties' committed drops removed each of those pairs from that record,
    /// and those whose instance the zone double logged a detach for after the return ([`Fleet::reclaims`]).
    pub(crate) dropped: usize,
    pub(crate) detached: usize,
    pub(crate) ended: Vec<(u32, u64)>,
    pub(crate) commits_at_return: Vec<Option<(Key, usize)>>,
    /// The zone double's request log length at the return.
    pub(crate) events_at_return: usize,
    /// Each leftover entry's active volume record at the return, the count of pairs the serving duties' committed
    /// drops removed from it by then and the pairs of the entry's host it held then, in [`ZoneLog::leftover`]'s
    /// order.
    pub(crate) drops_at_return: Vec<Option<(Key, usize, Vec<RecordedPair>)>>,
}

/// Whether `after` differs from `before` in one entry alone, which moves from `Attach` to `Ended` for a host outside
/// `roles`, with the pairs, the fence, the state and the next sequence unchanged.
pub(crate) fn ends_one_leftover(
    before: &VolumeRecord,
    after: &VolumeRecord,
    roles: &[Option<Host>],
) -> Option<Host> {
    if before.events.len() != after.events.len() {
        return None;
    }
    let mut changed = (before.events.iter().zip(&after.events)).filter(|(was, now)| was != now);
    let (was, now) = changed.next()?;
    if changed.next().is_some() || was.kind != EventKind::Attach || now.kind != EventKind::Ended {
        return None;
    }
    if before.live(now.host) != Some(now.seq) {
        return None;
    }
    let mut restored = after.clone();
    let at = (restored.events.iter()).position(|event| event.seq == now.seq)?;
    restored.events[at].kind = EventKind::Attach;
    (restored == *before && !roles.contains(&Some(now.host))).then_some(now.host)
}

/// Whether `after` differs from `before` in one entry alone, which moves from `Ended` to `Gone`, with the pairs, the
/// fence, the state and the next sequence unchanged: the commit of the loop's `ReleaseAttach`.
pub(crate) fn releases_one(before: &VolumeRecord, after: &VolumeRecord) -> bool {
    if before.events.len() != after.events.len() {
        return false;
    }
    let mut changed = (before.events.iter().zip(&after.events)).filter(|(was, now)| was != now);
    let Some((was, now)) = changed.next() else {
        return false;
    };
    if changed.next().is_some() || was.kind != EventKind::Ended || now.kind != EventKind::Gone {
        return false;
    }
    let mut restored = after.clone();
    let at = (restored.events.iter()).position(|event| event.seq == now.seq);
    at.is_some_and(|at| {
        restored.events[at].kind = EventKind::Ended;
        restored == *before
    })
}

/// The commits a down zone's volume record took during its outage, judged by the zone rule: `versions` holds every
/// committed version of the record in order, and the first `opened` of them stood when the outage opened. Returns the
/// count of commits the rule refuses, the host of each leftover end it accepts ([`ends_one_leftover`]), in commit
/// order, and the count of the commits that mark one ended entry gone ([`releases_one`]). The rule accepts such a
/// release, and the caller holds the count to the `ReleaseAttach` steps the loop logged. A record the outage created
/// is refused: its first version has no predecessor whose entry it could end.
pub(crate) fn outage_commits(
    opened: usize,
    versions: &[VolumeRecord],
    roles: &[Option<Host>],
) -> (usize, Vec<Host>, usize) {
    let mut refused = usize::from(opened == 0 && !versions.is_empty());
    let (mut ends, mut releases) = (Vec::new(), 0);
    for at in opened.max(1)..versions.len() {
        let (before, after) = (&versions[at - 1], &versions[at]);
        match ends_one_leftover(before, after, roles) {
            Some(host) => ends.push(host),
            None if releases_one(before, after) => releases += 1,
            None => refused += 1,
        }
    }
    (refused, ends, releases)
}

impl Fleet<'_> {
    /// The commits of cell `at`'s shard record, volume record and replacement receipt.
    fn cell_commits(&self, at: usize) -> usize {
        let store = self.store.0.borrow();
        let cell = &self.cells[at];
        let shard = cell.placement.shard;
        let keys = [
            Key::Shard(shard),
            Key::Volume(cell.placement.volume),
            Key::Replacement(shard),
        ];
        keys.iter().map(|key| store.commit_count(key)).sum()
    }

    /// The loop's `ReleaseAttach` steps of `zone`'s shards whose own committed write marked the entry `Gone`, each one
    /// committed volume-record write.
    fn zone_releases(&self, zone: Zone) -> usize {
        let shards: Vec<u32> = (self.zone_cells(zone).into_iter())
            .map(|at| self.cells[at].placement.shard.get())
            .collect();
        let released = |&&(shard, phase, _): &&(u32, Reclaim, u64)| {
            phase == Reclaim::Release && shards.contains(&shard)
        };
        self.recon.reclaims.iter().filter(released).count()
    }

    fn census_commits(&self, zone: Zone) -> usize {
        self.store.0.borrow().commit_count(&Key::Standbys(zone))
    }

    /// Opens the outage of the first zone whose every host is down, once per run.
    pub(super) fn zone_down(&mut self, live: &Live<'_>) {
        if self.outage.is_some() || !self.zone_log.down.is_empty() {
            return;
        }
        let stopped = |zone: Zone| {
            let members = self.topology.members.iter().enumerate();
            let mut of_zone = members.filter(|(_, of)| of.zone == zone).peekable();
            of_zone.peek().is_some() && of_zone.all(|(member, _)| self.hosts[member].up == Up::Down)
        };
        let zones = (1..=self.config.shape.zones).map(Zone);
        let Some(zone) = zones.clone().find(|&zone| stopped(zone)) else {
            return;
        };
        let others: Vec<usize> = (0..self.cells.len())
            .filter(|&at| self.zone_of(at) != zone)
            .collect();
        self.outage = Some(Outage {
            zone,
            calls: self.zone_provider_calls(zone),
            censuses: (zones.filter(|&other| other != zone))
                .map(|other| (other, self.census_commits(other)))
                .collect(),
            others: (others.into_iter())
                .map(|at| {
                    let seen = self.cells[at].seen(&self.store);
                    let tenure = live[at].as_ref().map(|serving| serving.tenure);
                    (at, self.cell_commits(at), seen, tenure)
                })
                .collect(),
            blockers: self.recon.blockers.len(),
            requests: self.zone_requests_of(zone),
            volumes: (self.zone_cells(zone).into_iter())
                .map(|at| {
                    let record = self.record_now(at);
                    let key = Key::Volume(record.active);
                    let store = self.store.0.borrow();
                    let volume = store.current(&key).map(|item| {
                        VolumeRecord::decode(&item.value).expect("a stored volume record")
                    });
                    let roles = [Some(record.owner), record.standby];
                    let leftover = (volume.iter())
                        .flat_map(|volume| volume.live_hosts().collect::<Vec<_>>())
                        .filter(|host| !roles.contains(&Some(*host)))
                        .map(|host| host.get())
                        .collect();
                    DownVolume {
                        shard: record.shard.get(),
                        key,
                        commits: store.commit_count(&key),
                        tenure_commits: store.commit_count(&Key::Shard(record.shard)),
                        receipt_commits: store.commit_count(&Key::Replacement(record.shard)),
                        roles,
                        leftover,
                    }
                })
                .collect(),
            releases: self.zone_releases(zone),
        });
        self.plant_down_volume(zone);
        self.zone_log.down = (self.zone_cells(zone).into_iter())
            .map(|at| self.cells[at].placement.shard.get())
            .collect();
    }

    /// Closes the outage once every host of its zone runs again, and returns whether it closed: logs the down zone's
    /// requests and provider calls, its commits other than a leftover entry's end and the loop's release of an ended
    /// entry it detached before the outage, those ends, those releases, the shards and censuses of every other zone
    /// the outage changed, and the blockers the down zone's shards took and still carry. A return of another zone's
    /// host, or of some of the zone's hosts, leaves the outage open.
    pub(super) fn zone_returned(&mut self, live: &Live<'_>) -> bool {
        let zone = self.outage.as_ref().map(|outage| outage.zone);
        let members = self.topology.members.iter().enumerate();
        let mut of_zone = members.filter(|(_, of)| Some(of.zone) == zone);
        if !of_zone.all(|(member, _)| self.hosts[member].up == Up::Running) {
            return false;
        }
        let Some(outage) = self.outage.take() else {
            return false;
        };
        self.zone_log.returned = true;
        self.returned_at = Some(self.round);
        self.zone_log.events_at_return = self.events(outage.zone).len();
        let now = self.zone_requests_of(outage.zone);
        let requests: Vec<u32> = (now.iter().zip(outage.requests))
            .map(|(now, then)| now - then)
            .collect();
        self.zone_log.down_requests = [requests[0], requests[1], requests[2]];
        let releases = self.zone_releases(outage.zone) - outage.releases;
        self.zone_log.down_releases = releases;
        self.zone_log.down_calls = self.zone_provider_calls(outage.zone) - outage.calls;
        // During the outage, only two events can commit a volume record: a leftover entry ends, or the loop releases an
        // entry it detached before the outage. Only an end's own write-back can commit a shard record, and it leaves
        // the record's value as it was.
        let (mut violations, mut released) = (0usize, 0usize);
        for of in &outage.volumes {
            self.zone_log
                .leftover
                .extend(of.leftover.iter().map(|&host| (of.shard, host)));
            let store = self.store.0.borrow();
            let versions: Vec<VolumeRecord> = (store.versions(&of.key).iter())
                .map(|item| VolumeRecord::decode(&item.value).expect("a stored volume record"))
                .collect();
            let shard = crate::net::ownership::Shard::new(of.shard).expect("a shard");
            let tenures = store.versions(&Key::Shard(shard));
            let (refused, ends, gone) = outage_commits(of.commits, &versions, &of.roles);
            // The entry of a write-back is one the outage ended by a commit the rule accepts, or one that stood ended
            // when the outage opened, whose write-back commits late.
            let stood = |end: &Ended| {
                let opened = of.commits.checked_sub(1).and_then(|at| versions.get(at));
                let event = opened.and_then(|volume| volume.event(end.seq));
                event.is_some_and(|event| event.kind != EventKind::Attach)
            };
            let backed = |at: usize| {
                let writer = store.writer(&Key::Shard(shard), at);
                let own = |(end, serial): &(Ended, u64)| {
                    (end.shard, Key::Volume(end.volume)) == (shard, of.key)
                        && Some(*serial) == writer
                        && (ends.contains(&end.host) || stood(end))
                };
                tenures[at].value == tenures[at - 1].value
                    && (self.reconcilers.iter()).any(|of| of.effects.borrow().backs.iter().any(own))
            };
            violations += (of.tenure_commits..tenures.len())
                .filter(|&at| !backed(at))
                .count();
            violations += store.commit_count(&Key::Replacement(shard)) - of.receipt_commits;
            violations += refused;
            released += gone;
            let ends = ends.into_iter().map(|host| (of.shard, host.get()));
            self.zone_log.down_ends.extend(ends);
        }
        // A release the loop logged no `ReleaseAttach` step for is a write of another actor.
        self.zone_log.down_writes = violations + released.abs_diff(releases);
        self.plant_return_pair_drop();
        self.paired_at_return = (self.zone_log.leftover.iter())
            .map(|&(shard, host)| self.leftover_pair(shard, host) == Some(true))
            .collect();
        self.zone_log.commits_at_return = (self.zone_log.leftover.iter())
            .map(|&(shard, _)| {
                let key = self.volume_key(shard)?;
                Some((key, self.store.0.borrow().commit_count(&key)))
            })
            .collect();
        self.zone_log.drops_at_return = (self.zone_log.leftover.iter())
            .map(|&(shard, host)| {
                let key = self.volume_key(shard)?;
                let held = self.leftover_pairs(&key, host)?;
                Some((key, self.duty_dropped(&key).len(), held))
            })
            .collect();
        for (zone, commits) in outage.censuses {
            if self.census_commits(zone) != commits {
                self.zone_log.other_censuses.push(zone.0);
            }
        }
        for (at, commits, seen, tenure) in outage.others {
            let serving = live[at].as_ref().map(|serving| serving.tenure);
            let cell = &self.cells[at];
            let moved = self.cell_commits(at) != commits
                || cell.seen(&self.store) != seen
                || serving != tenure;
            if moved {
                self.zone_log.other_moved.push(cell.placement.shard.get());
            }
        }
        // A shard counts when the log entered the blocker during the outage and the cell carries it now, before any
        // returning restart or reconciler turn.
        let carried = |blocker: Blocker| {
            let taken = &self.recon.blockers[outage.blockers..];
            let entered = |shard: u32| {
                taken
                    .iter()
                    .any(|(_, of, b, _)| *of == shard && *b == blocker)
            };
            let cells = self.zone_cells(outage.zone).into_iter();
            cells
                .filter(|&at| self.cells[at].blocker == Some(blocker))
                .map(|at| self.cells[at].placement.shard.get())
                .filter(|&shard| entered(shard))
                .collect()
        };
        (self.zone_log.unplaced, self.zone_log.impaired) = (
            carried(Blocker::NoEligibleHost),
            carried(Blocker::VolumeImpaired),
        );
        true
    }

    /// Queues, for a host that returned, the restart of each shard it held when it stopped.
    pub(super) fn queue_returns(&mut self, member: usize) {
        returned(&mut self.returns, &mut self.held_at_stop, member);
    }

    /// The next restart of a returning host, a decision among the queued ones.
    pub(super) fn next_return(&mut self) -> Result<Option<(usize, usize)>, Stopped> {
        if self.returns.is_empty() {
            return Ok(None);
        }
        let values: Vec<u64> = (self.returns.iter())
            .map(|&(at, member)| self.shard_of(at) * 1_000 + member as u64)
            .collect();
        let mut draws = self.draws.take().expect("the run's decisions");
        let picked = draws.pick(draws::NEXT, Tag::Shard, &values);
        self.draws = Some(draws);
        Ok(Some(self.returns.remove(picked?)))
    }

    /// `member`'s restart of cell `at` after its return. Its rise carries the return, and once it serves
    /// [`Fleet::restart_served`] logs it. A restart whose incarnation queued its next one ([`Fleet::queue_rerun`]),
    /// or whose hold the cell keeps (`Exit::Held`, [`Fleet::held`]), leaves the return open, and
    /// [`Fleet::rerun_refused`] runs the next incarnation through this restart again. An incarnation that ends with a
    /// rerun exit or a failed role read queues the next one under either record. A held process's next incarnation is
    /// queued once the device of the cell's volume completes commands again ([`Fleet::rerun_held`]), and its return
    /// stays open across the hold ([`Fleet::held_returns`]); under the fleet's rerun arm it is queued where the hold
    /// is recorded ([`Fleet::held_as_marked`]), and this restart reads that entry as it reads a rerun exit's; the
    /// restart a stall's end queues for the record's owner
    /// ([`Fleet::restart_named`]) runs such a return through this restart too. Under a record that names another
    /// owner each incarnation appends its own entry to [`ZoneLog::deposed`]: the refusal's blocker or the read's
    /// error for the incarnation that ended, and behind it the check of the next incarnation when the record still
    /// names another owner.
    pub(super) fn restart_returned<'w>(
        &mut self,
        live: &mut Live<'w>,
        slots: &mut Slots<'w>,
        (at, member): (usize, usize),
    ) -> Result<(), Stopped> {
        let shard = self.cells[at].placement.shard.get();
        let host = self.topology.members[member].host.get();
        match self.restart_by(live, slots, (at, true, true), member)? {
            Restarted::Rising => {}
            Restarted::Deposed { check, attempts } => {
                let check = check.unwrap_or_else(|| RESTARTED.to_owned());
                (self.zone_log.deposed).push((shard, host, check, attempts));
                if self.refused.contains_key(&(at, member)) {
                    self.returning.insert((at, member));
                }
            }
            Restarted::Held => {
                if self.refused.contains_key(&(at, member)) {
                    self.returning.insert((at, member));
                } else if (self.cells[at].held.iter()).any(|(of, _)| *of == member) {
                    // A held process with no next incarnation queued keeps its return open across the hold. The
                    // script's rerun of the hold (`Fleet::rerun_held`) queues that incarnation and moves the marker
                    // to `Fleet::returning`; the hold stands until the incarnation starts.
                    self.held_returns.insert((at, member));
                }
            }
        }
        Ok(())
    }

    /// Logs `member`'s returning restart of cell `at`, whose tenure `tenure` served after a restart from the record's
    /// attempt count `from`. The tenure then acknowledges one FILL of a new object and one INVALIDATE of an object
    /// that no earlier tenure of the shard invalidated.
    pub(super) fn restart_served(
        &mut self,
        live: &mut Live<'_>,
        at: usize,
        member: usize,
        (tenure, from): (Tenure, u32),
    ) {
        let shard = self.cells[at].placement.shard.get();
        let host = self.topology.members[member].host.get();
        self.zone_log.restarts.push((shard, host, tenure, from));
        // Each return of a shard fills an object of its own: the first return fills `objects + 2`.
        let returns = (self.zone_log.restarts.iter())
            .filter(|restart| restart.0 == shard)
            .count();
        let fill = u8::try_from(returns)
            .ok()
            .and_then(|returns| (self.config.shape.objects + 1).checked_add(returns))
            .expect("a fill object number of the fixture");
        // Each return invalidates an object of its own: the first return invalidates object 2, after the boot's 1.
        let invalidate = u8::try_from(1 + returns).expect("an object number of the fixture");
        self.zone_log.acknowledged += u32::from(self.acknowledge(live, at, (fill, invalidate)));
    }

    /// Logs the rounds since the return once no restart is queued and every shard of the returned zone serves with a
    /// standby.
    pub(super) fn zone_settled(&mut self, live: &Live<'_>) {
        let Some(returned) = self.returned_at else {
            return;
        };
        // A returned host's restart that queued its next incarnation is still to run.
        let queued = !self.returns.is_empty() || !self.returning.is_empty();
        if self.zone_log.settled_in.is_some() || queued {
            return;
        }
        let down = &self.zone_log.down;
        let mut cells = (0..self.cells.len())
            .filter(|&at| down.contains(&self.cells[at].placement.shard.get()));
        if cells.all(|at| self.served_with_standby(live, at)) {
            self.zone_log.settled_in = Some(self.round - returned);
        }
    }

    /// The commit count of each coverage page of cell `at`'s shard, which the fleet reads when it submits an
    /// operation to the shard's tenure. A run with one zone stamps no admission and reads no count.
    pub(super) fn page_counts(&self, at: usize) -> Vec<usize> {
        if !self.config.zoned() {
            return Vec::new();
        }
        let shard = self.cells[at].placement.shard;
        let store = self.store.0.borrow();
        let pages = 0..self.cells[at].pages;
        pages
            .map(|page| store.commit_count(&Key::Page(shard, page)))
            .collect()
    }

    /// Stamps `tenure`'s first admitted operation on cell `at` with `pages`, the [`Fleet::page_counts`] read when the
    /// operation was submitted. Of two admitted operations of one tenure the stamp keeps the one submitted first,
    /// whose counts are the lower ones, whichever result the fleet observes first.
    pub(super) fn admit(
        &mut self,
        at: usize,
        tenure: Tenure,
        admitted: Admitted,
        pages: Vec<usize>,
    ) {
        if !self.config.zoned() {
            return;
        }
        let shard = self.cells[at].placement.shard;
        let first = Admission {
            shard,
            tenure,
            admitted,
            pages,
        };
        let mut stamped = self.admissions.iter_mut();
        match stamped.find(|of| of.shard == shard && of.tenure == tenure) {
            Some(known) if first.pages.iter().sum::<usize>() < known.pages.iter().sum() => {
                *known = first;
            }
            Some(_) => {}
            None => self.admissions.push(first),
        }
    }

    /// The fence of every committed version of each coverage page of each shard, read without a store request.
    pub(super) fn page_fences(&self) -> Vec<PageFences> {
        let store = self.store.0.borrow();
        let fences = |key: Key| {
            let versions = store.versions(&key).iter();
            versions
                .map(|item| {
                    CoveragePage::decode(&item.value)
                        .expect("a stored page")
                        .fence
                })
                .collect()
        };
        (self.cells.iter())
            .map(|cell| {
                let shard = cell.placement.shard;
                let pages = (0..cell.pages).map(|page| fences(Key::Page(shard, page)));
                (shard, pages.collect())
            })
            .collect()
    }

    /// The early-admission plant: the planted shard's first returning tenure's stamp reads zero commits on every
    /// page, so its first admitted operation precedes each of its fence commits.
    pub(super) fn plant_admission(&mut self) {
        let super::Profile::Hostile(Plant::EarlyAdmission, at) = self.config.profile else {
            return;
        };
        let Some(cell) = self.cells.get(at as usize) else {
            return;
        };
        let shard = cell.placement.shard;
        let mut returned = self.zone_log.restarts.iter();
        let Some(&(_, _, tenure, _)) = returned.find(|(of, ..)| *of == shard.get()) else {
            return;
        };
        let mut stamped = self.admissions.iter_mut();
        if let Some(admission) = stamped.find(|of| of.shard == shard && of.tenure == tenure) {
            admission.pages.iter_mut().for_each(|count| *count = 0);
            self.planted = true;
        }
    }
}

impl Fleet<'_> {
    pub(super) fn leftover_ended(&mut self, zone: Zone, (shard, host): (u32, u64)) {
        let open = (self.outage.as_ref()).is_some_and(|outage| outage.zone == zone);
        let returned = self.zone_log.leftover.contains(&(shard, host));
        if open || returned {
            let round = self.round - self.host_start;
            self.zone_log.end_ticks.push((shard, host, round, returned));
        }
    }

    pub(super) fn ended_behind_the_return(&self) -> Vec<(u32, u64)> {
        let mut ended = Vec::new();
        let returns = self.zone_log.commits_at_return.iter();
        for (&(shard, host), &at) in self.zone_log.leftover.iter().zip(returns) {
            let Some((key, commits)) = at else {
                continue;
            };
            let store = self.store.0.borrow();
            let versions: Vec<VolumeRecord> = (store.versions(&key).iter())
                .map(|item| VolumeRecord::decode(&item.value).expect("a stored volume record"))
                .collect();
            let ends = (commits.max(1)..versions.len()).filter(|&at| {
                let moved = ends_one_leftover(&versions[at - 1], &versions[at], &[]);
                moved.is_some_and(|moved| moved.get() == host)
            });
            ended.extend(ends.map(|_| (shard, host)));
        }
        ended
    }

    /// The witness of the one detach request [`Plant::DownDetach`] sends into an outage's down zone: an ended entry
    /// of the first down cell's volume bound to its owner's instance.
    pub(super) fn plant_down_detach(
        &mut self,
        zone: Zone,
    ) -> Option<crate::failover::reconcile::Detachable> {
        let down = self
            .outage
            .as_ref()
            .is_some_and(|outage| outage.zone == zone);
        if !down || self.down_detached || !self.config.planted(Plant::DownDetach) {
            return None;
        }
        self.down_detached = true;
        let at = *self.zone_cells(zone).first()?;
        let record = self.record_now(at);
        let member = (self.topology.members.iter()).find(|of| of.host == record.owner)?;
        let witness = crate::failover::reconcile::Detachable::forged(
            zone,
            record.active,
            record.owner,
            0,
            member.instance,
        );
        Some(witness)
    }

    /// At the outage's opening, [`Plant::RoleEnd`] ends the owner's live entry of the first down cell's volume record.
    /// [`Plant::DownPairDrop`] and [`Plant::LeftoverEnd`] take the first down cell with a leftover live entry:
    /// [`Plant::DownPairDrop`] drops the first pair recorded for that entry's host, and [`Plant::LeftoverEnd`] ends
    /// the entry.
    pub(super) fn plant_down_volume(&mut self, zone: Zone) {
        let plant = match self.config.profile {
            Profile::Hostile(
                plant @ (Plant::RoleEnd | Plant::DownPairDrop | Plant::LeftoverEnd),
                _,
            ) => plant,
            _ => return,
        };
        let leftover = |record: &ShardRecord, volume: &VolumeRecord| {
            let roles = [Some(record.owner), record.standby];
            volume
                .live_hosts()
                .find(|host| !roles.contains(&Some(*host)))
        };
        let read = |fleet: &Self, at: usize| {
            let record: ShardRecord = fleet.record_now(at);
            let key = Key::Volume(record.active);
            let item =
                (fleet.store.0.borrow().current(&key).cloned()).expect("a stored volume record");
            let volume = VolumeRecord::decode(&item.value).expect("a stored volume record");
            (record, key, item.version, volume)
        };
        let cells = self.zone_cells(zone);
        let at = match plant {
            Plant::LeftoverEnd | Plant::DownPairDrop => cells.iter().copied().find(|&at| {
                let (record, _, _, volume) = read(self, at);
                leftover(&record, &volume).is_some()
            }),
            _ => cells.first().copied(),
        };
        let Some(at) = at else {
            return;
        };
        let (record, key, version, mut volume) = read(self, at);
        let ended = match plant {
            Plant::RoleEnd => Some(record.owner),
            Plant::LeftoverEnd => leftover(&record, &volume),
            _ => None,
        };
        match ended {
            Some(host) => {
                let Some(seq) = volume.live(host) else {
                    return;
                };
                let entry = volume.events.iter_mut().find(|event| event.seq == seq);
                entry.expect("the host's live entry").kind = EventKind::Ended;
            }
            None => {
                let held = leftover(&record, &volume);
                let first =
                    held.and_then(|host| volume.pairs.iter().position(|pair| pair.host == host));
                let Some(first) = first else {
                    return;
                };
                volume.pairs.remove(first);
            }
        }
        let write = crate::storage::store::Write::Exact {
            expect: version,
            value: volume.encode(),
        };
        let outcome = crate::storage::store::Store::write(&mut self.store.clone(), &key, &write);
        self.planted |= matches!(outcome, crate::storage::store::Outcome::Committed(_));
    }
}

impl Fleet<'_> {
    /// The key of shard `shard`'s active volume record.
    pub(super) fn volume_key(&self, shard: u32) -> Option<Key> {
        let at = (0..self.cells.len()).find(|&at| self.cells[at].placement.shard.get() == shard)?;
        Some(Key::Volume(self.record_now(at).active))
    }

    /// Each pair the serving duties' committed drops of ended pairs removed from the record of `key` so far, in
    /// commit order.
    fn duty_dropped(&self, key: &Key) -> Vec<RecordedPair> {
        let drops = self.duty_drops.borrow();
        drops
            .get(key)
            .map(|drops| drops.1.clone())
            .unwrap_or_default()
    }

    /// The pairs of host `host` in the volume record of `key`, when the store holds the record.
    fn leftover_pairs(&self, key: &Key, host: u64) -> Option<Vec<RecordedPair>> {
        let store = self.store.0.borrow();
        let volume =
            VolumeRecord::decode(&store.current(key)?.value).expect("a stored volume record");
        let held = volume.pairs.iter().filter(|pair| pair.host.get() == host);
        Some(held.copied().collect())
    }

    /// Whether the active volume record of shard `shard` holds a pair of host `host`, when the store holds the record.
    fn leftover_pair(&self, shard: u32, host: u64) -> Option<bool> {
        let held = self.leftover_pairs(&self.volume_key(shard)?, host)?;
        Some(!held.is_empty())
    }

    /// As the outage closes, [`Plant::ReturnPairDrop`] drops the first leftover entry's pair with one exact-version
    /// write, after the outage's commits are judged and before the fleet reads which pairs the return holds.
    fn plant_return_pair_drop(&mut self) {
        if !self.config.planted(Plant::ReturnPairDrop) {
            return;
        }
        let Some(&(shard, host)) = self.zone_log.leftover.first() else {
            return;
        };
        let Some(at) =
            (0..self.cells.len()).find(|&at| self.cells[at].placement.shard.get() == shard)
        else {
            return;
        };
        let key = Key::Volume(self.record_now(at).active);
        let item = (self.store.0.borrow().current(&key).cloned()).expect("a stored volume record");
        let mut volume = VolumeRecord::decode(&item.value).expect("a stored volume record");
        volume.pairs.retain(|pair| pair.host.get() != host);
        let write = crate::storage::store::Write::Exact {
            expect: item.version,
            value: volume.encode(),
        };
        let outcome = crate::storage::store::Store::write(&mut self.store.clone(), &key, &write);
        self.planted |= matches!(outcome, crate::storage::store::Outcome::Committed(_));
    }

    /// What happened after the return to each leftover entry: whether its host held a pair in the active volume
    /// record when the outage closed, holds none by the run's end, and the serving duties' drops of ended pairs that
    /// committed after the return removed each pair the record held of its host at the return; whether the zone
    /// double logged a detach of its host's instance after the return; and whether the record's latest entry of its
    /// host is a `Gone` event, each by the run's end and in [`ZoneLog::leftover`]'s order.
    pub(super) fn reclaims(&self) -> Vec<[bool; 3]> {
        use crate::failover::zone_loop::tests::world::Event;
        let Some(zone) = (self.zone_log.down.first())
            .and_then(|&shard| {
                self.cells
                    .iter()
                    .find(|cell| cell.placement.shard.get() == shard)
            })
            .map(|cell| cell.placement.zone)
        else {
            return Vec::new();
        };
        let events = self.events(zone);
        let after = events
            .get(self.zone_log.events_at_return..)
            .unwrap_or_default();
        let reclaim = |(nth, &(shard, host)): (usize, &(u32, u64))| {
            let paired = self.paired_at_return.get(nth) == Some(&true);
            let Some(at) =
                (0..self.cells.len()).find(|&at| self.cells[at].placement.shard.get() == shard)
            else {
                return [false; 3];
            };
            let record = self.record_now(at);
            let store = self.store.0.borrow();
            let volume = store
                .current(&Key::Volume(record.active))
                .map(|item| VolumeRecord::decode(&item.value).expect("a stored volume record"));
            let Some(volume) = volume else {
                return [false; 3];
            };
            let host = Host::new(host).expect("a host");
            let gone = volume
                .latest_entry(host)
                .is_some_and(|(_, event)| event.kind == EventKind::Gone);
            let key = Key::Volume(record.active);
            let at_return = self.zone_log.drops_at_return.get(nth).cloned().flatten();
            let dropped = at_return.is_some_and(|(of, then, held)| {
                let removed = self.duty_dropped(&key).split_off(then);
                of == key && !held.is_empty() && held.iter().all(|pair| removed.contains(pair))
            });
            let unpaired = paired && dropped && volume.pairs.iter().all(|pair| pair.host != host);
            let instance = (self.topology.members.iter())
                .find(|of| of.host == host)
                .map(|of| of.instance);
            let detached = after.iter().any(|event| {
                matches!(event, Event::Detach(of, at) if of == &record.active && Some(*at) == instance)
            });
            [unpaired, detached, gone]
        };
        (self.zone_log.leftover.iter().enumerate())
            .map(reclaim)
            .collect()
    }
}

impl Fleet<'_> {
    /// The create, attach and detach requests the loop sent into `zone`, zeros in a fleet with no zone double. In a
    /// fleet that holds zone doubles the read stops on a missing double of `zone`.
    pub(super) fn zone_requests_of(&self, zone: Zone) -> [u32; 3] {
        if self.zones.is_empty() {
            return [0; 3];
        }
        self.zone_requests[self.double_at(zone)]
    }
}

/// The restart queue after `member` returns: the cells `member` held at its stops since its last return join the
/// queued restarts, in cell order.
pub(super) fn returned(
    returns: &mut Vec<(usize, usize)>,
    held_at_stop: &mut Vec<(usize, usize)>,
    member: usize,
) {
    let (due, held): (Vec<_>, Vec<_>) = (held_at_stop.drain(..)).partition(|(_, of)| *of == member);
    *held_at_stop = held;
    returns.extend(due);
    returns.sort_unstable();
}

/// The restart queue after `member` stops while holding the cells `lost`: each cell joins the cells held at a stop,
/// and `member`'s queued restarts leave the queue, since its next return queues each cell it holds once.
pub(super) fn stopped(
    returns: &mut Vec<(usize, usize)>,
    held_at_stop: &mut Vec<(usize, usize)>,
    (member, lost): (usize, &[usize]),
) {
    returns.retain(|&(_, of)| of != member);
    held_at_stop.extend(lost.iter().map(|&at| (at, member)));
}
