//! During a rollback wave, [`WayBack`] decides which pairs count against a host's restart.
//!
//! - LEAVES: for a host whose fresh report names another build than the rollback's target, [`WayBack::admits`] skips
//!   a pair when its owner reads [`Reason::OwnerNotServing`], the owner's spell has lasted at least `progress_us`
//!   microseconds, and [`flips`] is false.
//! - OUT-AHEAD: for an admission in the rollback release by this gate, or by one whose record it took,
//!   [`WayBack::passes`] skips a pair when its owner reads [`Reason::OwnerNotServing`] and the owner's spell began at
//!   or ahead of that admission. A row from a log shows no such time, so its pairs count.
//! - OUTLIVED: an abandoned restart of another release holds its host in no flight while the owner it was to restart
//!   reads [`Reason::OwnerNotServing`], this gate has heard it out for at least `progress_us` microseconds, and
//!   [`flips`] is false. That owner is out already, and the request binds no later tenure. A row from a log stays,
//!   and so does the row of a shard whose record names no standby, for which [`Spells`] counts no time.
//! - ENDS-AT-THE-TARGET: [`WayBack::counts`] admits an owner's unplanned end to the wave's count of ends only where
//!   the fresh reports of the owner's host and of the host that its record names standby both name the target.

use std::collections::BTreeSet;

use super::spells::Spells;
use super::{Action, Admitted, Observation, Progress, Reason, ShardFact, Started, owner_serving};
use crate::failover::records::{Host, ShardRecord};
use crate::failover::rollout::grade::entry_of;
use crate::failover::zone_loop::status::ShardState;

#[derive(Debug, Clone, Copy)]
pub(super) struct WayBack<'a> {
    pub(super) release: u64,
    target: [u8; 32],
    left: &'a BTreeSet<Host>,
    spells: &'a Spells,
}

impl<'a> WayBack<'a> {
    pub(super) fn of(wave: Option<&'a Started>, spells: &'a Spells) -> Option<Self> {
        let started = wave.filter(|started| started.rollback)?;
        Some(Self {
            release: started.release.id,
            target: started.release.target,
            left: &started.left,
            spells,
        })
    }

    pub(super) fn leaves(&self, host: Host, observation: &Observation<'_>) -> bool {
        let another = |digest| digest != self.target;
        self.left.contains(&host) || reported(host, observation).is_some_and(another)
    }

    pub(super) fn eases(
        &self,
        action: &Action,
        observation: &Observation<'_>,
        progress_us: u64,
    ) -> bool {
        let host = action.host;
        let beside = |fact: &ShardFact<'_>| {
            let paired = fact.record.filter(|record| record.standby == Some(host));
            paired.is_some_and(|record| self.admits(host, fact, record, observation, progress_us))
        };
        action.release() == Some(self.release)
            && self.leaves(host, observation)
            && (self.left.contains(&host) || observation.shards.iter().any(beside))
    }

    pub(super) fn outlives(
        &self,
        row: &Admitted,
        observation: &Observation<'_>,
        progress_us: u64,
    ) -> bool {
        let (shard, ..) = row.action.shard;
        let stays = |fact: &ShardFact<'_>| {
            fact.record.is_some_and(|record| {
                record.owner == row.action.host
                    && out(record, observation)
                    && !flips(fact, record, observation)
                    && self.spells.owner_heard_us(record) >= Some(progress_us)
            })
        };
        matches!(row.progress, Progress::Abandoned { spent: false, .. })
            && row.own_us.is_some()
            && row
                .action
                .release()
                .is_some_and(|release| release != self.release)
            && observation.shard(shard).is_some_and(stays)
    }

    pub(super) fn counts(&self, record: &ShardRecord, observation: &Observation<'_>) -> bool {
        let runs = |host| reported(host, observation) == Some(self.target);
        runs(record.owner) && record.standby.is_none_or(runs)
    }

    pub(super) fn admits(
        &self,
        standby: Host,
        fact: &ShardFact<'_>,
        record: &ShardRecord,
        observation: &Observation<'_>,
        progress_us: u64,
    ) -> bool {
        self.leaves(standby, observation)
            && out(record, observation)
            && !flips(fact, record, observation)
            && self.spells.owner_ran_us(record) >= Some(progress_us)
    }

    #[cfg(test)]
    pub(super) fn frees(&self, action: &Action, observation: &Observation<'_>) -> bool {
        action.release() == Some(self.release) && self.leaves(action.host, observation)
    }

    #[cfg(test)]
    pub(super) fn why(
        &self,
        standby: Host,
        fact: &ShardFact<'_>,
        record: &ShardRecord,
        observation: &Observation<'_>,
    ) -> String {
        format!(
            "t={} leaves={} left={} serving={:?} flips={} ran_us={:?} state={:?}",
            observation.now_us / 10_000_000,
            self.leaves(standby, observation),
            self.left.contains(&standby),
            owner_serving(record, observation).err(),
            flips(fact, record, observation),
            self.spells.owner_ran_us(record),
            fact.state,
        )
    }

    pub(super) fn passes(
        &self,
        row: &Admitted,
        record: &ShardRecord,
        observation: &Observation<'_>,
    ) -> bool {
        let times = (self.spells.owner_began_us(record)).zip(row.own_us);
        row.of(self.release)
            && out(record, observation)
            && times.is_some_and(|(began_us, own_us)| began_us <= own_us)
    }
}

fn reported(host: Host, observation: &Observation<'_>) -> Option<[u8; 32]> {
    (observation.report(host)).and_then(|report| report.host.build.digest)
}

pub(super) fn out(record: &ShardRecord, observation: &Observation<'_>) -> bool {
    owner_serving(record, observation).err() == Some(Reason::OwnerNotServing)
}

fn flips(fact: &ShardFact<'_>, record: &ShardRecord, observation: &Observation<'_>) -> bool {
    let asked = (observation.report(record.owner))
        .and_then(|report| entry_of(report, record))
        .is_some_and(|entry| entry.flip);
    let runs = matches!(
        fact.state,
        ShardState::Replacing { .. } | ShardState::ReplacementHeld
    );
    asked || runs
}
