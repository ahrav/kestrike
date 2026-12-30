//! Successive owners of one retained volume: an isolated old owner, the same isolation with a stale record view
//! of each deposed tenure, the old host's return before and after its successor's takeover commits, a successor
//! stopped after its ownership write on either side of its reservation preempt, and recovery by a third host. Each cell runs on `small` over the production host agents, standby
//! processes and restarts, and logs the results of each deposed tenure's FILL and INVALIDATE after its successor's
//! preempt, and the records and reservation table a stopped successor's next incarnation finds.

use crate::failover::evidence::Pair;
use crate::failover::records::ShardRecord;
use crate::oracle::Tenure;
use crate::storage::device::DeviceStatus;

use super::{Fleet, Live, Plant};

/// On roots 1 to 8, H3's takeovers of s0 and s1 trigger the store outage for H5's owner process at round 5. H0
/// returns 15 rounds after its crash, one round before the outage ends.
pub(crate) const RETURN_ROUNDS: u64 = 15;

/// H5's owner process loses store access for 11 rounds in [`Cell::Returning`].
pub(crate) const RETURN_OUTAGE_ROUNDS: u64 = 11;

/// In [`Cell::Interrupted`], the reservation double completes the stopped command with Generic Command Status,
/// Internal Error, in the completion's status field with its phase bit clear.
pub(crate) const STOP_STATUS: DeviceStatus = DeviceStatus::Nvme(0x06 << 1);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Cell {
    /// The script cuts H0 from every other host once H0 acknowledged its workload, and heals the cut after
    /// `hosts::PAUSE_ROUNDS` rounds. After each takeover of an H0 shard, the harness offers the deposed tenure on H0
    /// one FILL and one INVALIDATE.
    Isolated,
    /// The isolation of [`Cell::Isolated`]. The device answers the Report each H0 owner submitted on its last round
    /// before its successor's takeover starts. After each takeover of an H0 shard, the harness offers the deposed
    /// tenure one INVALIDATE and runs turns of its serving loop, the owner's poll and then the duties' turn, inside
    /// the owner's Report period, so before its next Report and its next record view: the duties act on the record
    /// view they took before the successor's write, and the coverage write of the INVALIDATE meets the page fence
    /// the successor's takeover wrote.
    StaleView,
    /// H0 crashes once every owner acknowledged its workload and returns [`RETURN_ROUNDS`] rounds later: after H3's
    /// takeovers of s0 and s1 committed, and while a store outage of H5's owner process holds H5's takeover of s2
    /// before its compare-and-swap. The outage heals after H0's restart, and H5's next takeover reads the record
    /// H0's bump wrote.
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
    pub(crate) const ALL: [Self; 6] = [
        Self::Isolated,
        Self::StaleView,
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
            Self::StaleView => 5,
        }
    }

    pub(crate) fn name(self) -> &'static str {
        match self {
            Self::Isolated => "isolated-old-owner",
            Self::Returning => "old-host-returns",
            Self::Interrupted { preempted: false } => "successor-stopped-before-preempt",
            Self::Interrupted { preempted: true } => "successor-stopped-after-preempt",
            Self::ThirdHost => "third-host-recovery",
            Self::StaleView => "deposed-stale-view",
        }
    }

    /// Whether the zone loop runs, which designates and attaches the third host.
    pub(crate) fn repairs(self) -> bool {
        self == Self::ThirdHost
    }
}

/// The reads and the writes sent on each key over an interval, for each key with a request.
pub(crate) type Requests = Vec<(crate::storage::store::Key, (u64, u64))>;

/// What a deposed tenure did after its successor's preempt: its shard and tenure, whether the FILL the harness offered
/// it published, whether its owner admitted the INVALIDATE the harness offered it as held and whether that INVALIDATE
/// was acknowledged, the device commands its device completed with Reservation Conflict over the attempt, the SHA-256
/// digests of the volume's media before and after it, each key its duties sent a request on over the offer with the
/// reads and the writes they sent on it (the differences of the duties' counts by key taken around the offer), the
/// cause its authority names for its withdrawal when the offer ends, `None` while the authority reads `Serving`, and
/// the owner's count of submitted Reports before and after the offer.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Deposed {
    pub(crate) shard: u32,
    pub(crate) tenure: Tenure,
    pub(crate) published: bool,
    pub(crate) held: bool,
    pub(crate) acknowledged: bool,
    pub(crate) conflicted: usize,
    pub(crate) media: ([u8; 32], [u8; 32]),
    pub(crate) requests: Requests,
    pub(crate) withdrawal: Option<crate::failover::serving::Cause>,
    pub(crate) reports: (usize, usize),
}

impl Deposed {
    /// Whether the volume's media changed over the offer: its digests before and after differ.
    pub(crate) fn changed(&self) -> bool {
        self.media.0 != self.media.1
    }

    /// The reads and the writes the tenure's duties sent on `key` over the offer.
    pub(crate) fn sent_on(&self, key: crate::storage::store::Key) -> (u64, u64) {
        let on = self.requests.iter().filter(|(of, _)| *of == key);
        on.fold((0, 0), |(reads, writes), (_, sent)| {
            (reads.saturating_add(sent.0), writes.saturating_add(sent.1))
        })
    }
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
    /// stopped successor's next incarnation finds, once the cell's device failure was armed. `from` is the count of
    /// commands the volume's reservation table had logged when that takeover's period started, so the commands read
    /// are that attempt's own. Every such refusal is read, whatever its cell and member: a reading beside the armed
    /// takeover's stays in the log, where the stopped-commands rule fails it. Under the `InterruptedActivation`
    /// plant, it records an activation of the tenure the stopped takeover would have returned.
    pub(super) fn successive_stopped(&mut self, at: usize, member: usize, own: Pair, from: usize) {
        if !matches!(self.successive(), Some(Cell::Interrupted { .. })) {
            return;
        }
        if self.degraded.successive.armed.is_none() {
            return;
        }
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
                self.activations
                    .push((at, tenure, host, super::BringUp::Rising));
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
        if self.successive() == Some(Cell::StaleView) {
            self.stale_deposed(live, at);
            return;
        }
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
            drop(table);
            serving.detaches = false;
            self.planted = true;
        }
        if self.config.planted(Plant::StaleDeviceEffect) {
            serving.fence(false);
            self.planted = true;
        }
        // The first deposed tenure holds its INVALIDATE before its FILL, while its authority still reads Serving: over
        // the offer its duties send one read of the shard record and no request on a coverage page, and its
        // authority withdraws on the recorded holder. The others offer the FILL first, whose device command meets
        // Reservation Conflict.
        let invalidate_first = self.degraded.successive.deposed.is_empty();
        let world = &mut self.cells[at].world;
        let media = world.a.media.borrow().clone();
        let counted = self.duty_counts.borrow().clone();
        let conflicted = serving.conflicted.len();
        let reports = super::super::reports(serving);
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
                held && super::duties_acknowledged(
                    world,
                    serving,
                    invalidate,
                    &mut super::actors::duties_alone,
                ),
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
        let offered = (published, held, acknowledged);
        let since = (&media[..], conflicted, self.duty_requests_since(&counted));
        let deposed = deposed(&self.cells[at], serving, offered, since, reports);
        self.degraded.successive.deposed.push(deposed);
    }

    /// In the stale-view cell, before the takeover of cell `at` starts, runs one turn of the tenure that serves it
    /// after its device answered the Report of its last round (`actors::duties_after_report`): the Report the owner
    /// submitted before its successor's preempt is answered before that preempt, and the owner's next Report is due
    /// one Report period later.
    pub(super) fn stale_report_answered(&mut self, live: &mut Live<'_>, at: usize) {
        if self.successive() != Some(Cell::StaleView) {
            return;
        }
        if let Some(serving) = live[at].as_mut() {
            let _ = super::actors::duties_after_report(serving);
        }
    }

    /// Offers the deposed tenure in `live`'s last slot, whose successor's takeover of cell `at` just returned, one
    /// INVALIDATE of its first object outside the shard's acknowledged INVALIDATEs, runs turns of its serving loop
    /// at its last round's time, each the owner's poll and then the duties' turn
    /// (`actors::duties_between_reports`), and logs what it did. The turns lie between two Reports of the
    /// owner: the Report it submitted at that time is answered before the offer, and its Report table logs none
    /// over the offer. Under `DroppedFence` the harness first writes each of the shard's coverage pages back with
    /// the fence the page held before the successor's fence ([`Fleet::drop_fence`]). The run's report reads planted
    /// where the store's history holds one of those writes ([`Fleet::fence_dropped`]).
    fn stale_deposed(&mut self, live: &mut Live<'_>, at: usize) {
        let Some(Some(serving)) = live.last_mut() else {
            return;
        };
        let answered = serving.owner.authority_report().report_age_us;
        assert_eq!(answered, Some(0), "a Report in flight before the offer");
        let reports = super::super::reports(serving);
        if self.config.planted(Plant::DroppedFence) {
            self.drop_fence(at);
        }
        let objects = 1..=self.config.shape.objects;
        let invalidated = &self.cells[at].invalidated;
        let invalidate = objects.into_iter().find(|n| !invalidated.contains(n));
        let invalidate = invalidate.expect("an object outside the acknowledged INVALIDATEs");
        let counted = self.duty_counts.borrow().clone();
        let media = self.cells[at].world.a.media.borrow().clone();
        let conflicted = serving.conflicted.len();
        let held = super::super::hold(serving, invalidate) == Ok(true);
        let world = &mut self.cells[at].world;
        let turn = super::actors::duties_between_reports;
        let mut turn = |_: &mut super::World, serving: &mut super::Serving<'_>| turn(serving);
        let acknowledged =
            held && super::duties_acknowledged(world, serving, invalidate, &mut turn);
        assert_eq!(
            super::super::reports(serving),
            reports,
            "a Report over the offer"
        );
        // The turn whose duties withdrew the authority emitted the tenure's `Withdrawn` step, so the ownership
        // monitor holds the device's accepted count at the withdrawal.
        let withdrew =
            serving.owner.authority_report().state == crate::failover::serving::State::Withdrawn;
        assert_eq!(serving.withdrawn, withdrew, "a withdrawal noted late");
        let offered = (false, held, acknowledged);
        let since = (&media[..], conflicted, self.duty_requests_since(&counted));
        let deposed = deposed(&self.cells[at], serving, offered, since, reports);
        self.degraded.successive.deposed.push(deposed);
    }

    /// The reads and writes the serving duties sent on each key since the counts `before`.
    fn duty_requests_since(
        &self,
        before: &std::collections::BTreeMap<crate::storage::store::Key, (u64, u64)>,
    ) -> Requests {
        let counts = self.duty_counts.borrow();
        let since = counts.iter().map(|(key, &(reads, writes))| {
            let (read, written) = before.get(key).copied().unwrap_or_default();
            (*key, (reads - read, writes - written))
        });
        since.filter(|(_, sent)| *sent != (0, 0)).collect()
    }

    /// The `DroppedFence` plant: writes each coverage page of cell `at`'s shard back at its last version with the
    /// fence of the latest earlier version whose fence lies below the last one's, through the shared store, as a
    /// takeover whose fence writes never reached the store would leave the pages. It writes nothing for a shard none
    /// of whose pages holds such an earlier version, and it reads no reply: whether a write-back took effect is read
    /// from the store's history ([`Fleet::fence_dropped`]).
    pub(super) fn drop_fence(&mut self, at: usize) {
        use crate::failover::records::{CoveragePage, Record};
        use crate::storage::store::{Key, Store, Write};
        let shard = self.cells[at].placement.shard;
        let keys: Vec<Key> = (self.store.0.borrow().keys())
            .filter(|key| matches!(key, Key::Page(of, _) if *of == shard))
            .copied()
            .collect();
        for key in keys {
            let versions: Vec<_> = self.store.0.borrow().versions(&key).to_vec();
            let decoded = |item: &crate::storage::store::Item| {
                CoveragePage::decode(&item.value).expect("a coverage page")
            };
            let Some(last) = versions.last() else {
                continue;
            };
            let page = decoded(last);
            let earlier = (versions.iter().rev())
                .map(decoded)
                .find(|earlier| earlier.fence < page.fence);
            let Some(earlier) = earlier else {
                continue;
            };
            let dropped = CoveragePage {
                fence: earlier.fence,
                ..page
            };
            let write = Write::Exact {
                expect: last.version,
                value: dropped.encode(),
            };
            let mut store = self.store.clone();
            let _ = store.write(&key, &write);
        }
    }

    /// Whether the `DroppedFence` plant changed the store: a coverage page of a cell holds a version whose fence lies
    /// below the fence of the version before it, over the pages the report's evidence reads
    /// ([`Fleet::page_fences`]). The serving duties refuse a coverage write under a fence below the page's, so a
    /// write-back of [`Fleet::drop_fence`] is the one write that leaves such a version, and its exact version
    /// condition lets it commit only behind the version the plant read. The history decides whenever the write
    /// landed and whatever the store replied: a write-back the store applied under an unknown reply or held until a
    /// later request counts, and one it acknowledged and did not keep, or parked and never released, does not. One
    /// write-back in the history is enough; the live control asserts the whole effect it needs, each deposed
    /// tenure's acknowledged INVALIDATE and page 0's history (`successive_tests::dropped_fence_on`).
    pub(super) fn fence_dropped(&self) -> bool {
        let pages = self.page_fences();
        let mut pages = pages.iter().flat_map(|(_, pages)| pages);
        pages.any(|fences| !fences.is_sorted())
    }
}

/// The log of the deposed tenure `serving` of `cell` after the harness's offer. `offered` holds whether its FILL
/// published, whether its INVALIDATE held and whether that INVALIDATE was acknowledged; `since` holds the volume's
/// media and the tenure's Reservation Conflict count before the offer, and its duties' requests by key over it;
/// `reports` the owner's count of submitted Reports before the offer.
fn deposed(
    cell: &super::Cell,
    serving: &super::super::Serving<'_>,
    (published, held, acknowledged): (bool, bool, bool),
    (media, conflicted, requests): (&[u8], usize, Requests),
    reports: usize,
) -> Deposed {
    Deposed {
        shard: cell.placement.shard.get(),
        tenure: serving.tenure,
        published,
        held,
        acknowledged,
        conflicted: serving.conflicted.len() - conflicted,
        media: {
            use sha2::{Digest, Sha256};
            let after = cell.world.a.media.borrow();
            (
                Sha256::digest(media).into(),
                Sha256::digest(&after[..]).into(),
            )
        },
        requests,
        withdrawal: super::withdrawn(serving.owner.authority_report()),
        reports: (reports, super::super::reports(serving)),
    }
}

impl Fleet<'_> {
    pub(super) fn outage_holds(
        &self,
        member: usize,
        shard: crate::net::ownership::Shard,
    ) -> Option<u64> {
        use super::hosts::{TAKEN, TAKER, Up};
        if self.successive() != Some(Cell::Returning) || member != TAKER {
            return None;
        }
        let old = &self.hosts[0];
        let returned = old.boot > 1 && old.up == Up::Running;
        if shard != self.cells[TAKEN].placement.shard || !returned {
            return None;
        }
        let &(fired, false) = self.faults.fired.get(1)?.as_ref()? else {
            return None;
        };
        let heals = fired + RETURN_OUTAGE_ROUNDS;
        let since = self.round - self.host_start;
        heals.checked_sub(since).filter(|rounds| *rounds > 0)
    }

    /// Whether the `DoubleWinner` plant of a successive cell has yet to commit its competing write. The host loop's
    /// settle waits for it, so a run whose last GET ends with the winner's sweep still takes the round the plant
    /// needs. In a stopped-successor cell the plant commits nothing ([`Fleet::successive_round`]), so the settle
    /// stays open until the host loop's horizon stops the run as stalled. The returning cell's settle also waits for
    /// the wait exit that the write causes and for the end of the tenure that it deposes.
    pub(super) fn double_win_due(&self, live: &super::Live<'_>) -> bool {
        let serves = live.iter().skip(self.cells.len()).any(Option::is_some);
        let waits = self.successive() == Some(Cell::Returning)
            && (serves || self.cells[super::hosts::TAKEN].wait_exits.is_empty());
        self.successive().is_some()
            && self.config.planted(Plant::DoubleWinner)
            && (!self.planted || waits)
    }

    /// The `DoubleWinner` plant of a successive cell, once each round. The winning write is the first version of
    /// s2's record above its boot attempt. Once s2 activated that write's tenure, with the script's faults settled,
    /// no recovery and no bring-up of s2 running, no GET in flight and none still due, the store commits the
    /// competing write of the other host through its `DoubleWin` arm. That write names the
    /// other host owner one attempt above the version the winning write replaced, and the arm applies it at the
    /// next version whatever its condition. The other host is s2's standby when the winner is the boot owner, and
    /// the boot owner otherwise. The winner's tenure then reads itself deposed with no GET waiting on it, so the
    /// fleet's teardown ends it and the run settles.
    ///
    /// The plant commits only in a cell where s2 activates the first write's tenure. In a stopped-successor cell
    /// that write is the stopped takeover's, and s2's one later activation is the tenure of the next incarnation's
    /// bump, so the plant commits nothing there.
    pub(super) fn successive_round(&mut self) {
        use crate::failover::records::Record;
        use crate::storage::store::{Key, Store, Write};
        if self.successive().is_none() || !self.config.planted(Plant::DoubleWinner) || self.planted
        {
            return;
        }
        let at = super::hosts::TAKEN;
        let shard = self.cells[at].placement.shard;
        let Some(&(_, boot, _, _)) = self.activations.iter().find(|(of, ..)| *of == at) else {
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
            (self.activations.iter()).any(|(of, tenure, _, _)| *of == at && tenure.a == served);
        let due = self.losses.iter().any(|loss| !loss.episode.due.is_empty());
        // The script's faults have settled: the write lands after the cell's heal, so no later episode sends a GET
        // to the tenure it deposes.
        let open = !self.faults.settled();
        let rising = self.rises.iter().any(|rise| rise.at == at);
        if !activated
            || self.recovering.is_some()
            || rising
            || !self.flights.is_empty()
            || due
            || open
        {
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
        Cell::Isolated | Cell::StaleView => vec![Episode {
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
                    heal: Some(RETURN_OUTAGE_ROUNDS),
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

/// s2's record names H5 as owner and a third host as standby, and s2's recovery history contains an entry for H5.
fn third_named(fleet: &Fleet<'_>) -> bool {
    let record = fleet.record_now(super::hosts::TAKEN);
    let host = |member: usize| fleet.topology.members[member].host;
    let third = record
        .standby
        .is_some_and(|standby| standby != host(0) && standby != host(super::hosts::TAKER));
    let recovered = fleet.cells[super::hosts::TAKEN]
        .recoveries
        .iter()
        .any(|of| of.host == host(super::hosts::TAKER));
    record.owner == host(super::hosts::TAKER) && third && recovered
}
