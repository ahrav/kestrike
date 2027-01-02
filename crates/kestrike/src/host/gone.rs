use super::link::{Incarnation, Status};
use crate::failover::records::VolumeId;
use crate::failover::report::{
    Backlog, Captures, Ended, Enumeration, Gauge, Phase, RecordedRole, VolumeEntry,
};
use crate::failover::serving::State;
use crate::net::ownership::Shard;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Gone {
    pub label: Option<Ended>,
    pub incarnation: Option<Incarnation>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Named {
    pub shard: Shard,
    pub volume: VolumeId,
    /// [`Gone::status`] uses the process incarnation when both the last published status and
    /// [`Gone::incarnation`] are absent.
    pub process: Incarnation,
}

impl Gone {
    /// Builds the owner's final status over `last`, the last status it published. An owner that published none
    /// has a final status only where it ended by a fault.
    pub fn status(&self, last: Option<&Status>, named: Named) -> Option<Status> {
        let fault = self.label == Some(Ended::Fault);
        if last.is_none() && !fault {
            return None;
        }
        let Named {
            shard,
            volume,
            process,
        } = named;
        let published = last.map(|last| last.incarnation);
        let incarnation = published.max(self.incarnation).unwrap_or(process);
        let mut entry = last.and_then(|last| last.entry).map_or_else(
            || VolumeEntry::unobserved(volume, shard),
            |entry| kept(&entry),
        );
        // A kept entry's `recovery.attempts` belongs to the incarnation that published the status.
        if published < Some(incarnation) {
            entry.recovery.attempts = entry.recovery.attempts.map(|_| 0);
        }
        let role = entry.role.or(fault.then_some(RecordedRole::Owner));
        Some(Status {
            target: last.and_then(|last| last.target),
            entry: Some(VolumeEntry {
                role,
                phase: Some(Phase::Parked),
                ended: self.label,
                ..entry
            }),
            ended: self.label,
            ..Status::idle(
                shard,
                volume,
                (std::process::id(), incarnation),
                Phase::Parked,
            )
        })
    }
}

fn kept(entry: &VolumeEntry) -> VolumeEntry {
    let withdrew = matches!(entry.serving, Some(State::Withdrawn | State::Closed));
    VolumeEntry {
        serving: entry.serving.filter(|_| withdrew),
        withheld: entry.withheld && withdrew,
        quarantine: entry.quarantine && withdrew,
        flip: entry.flip && withdrew,
        spent: entry.spent && withdrew,
        refusal: None,
        readiness: None,
        publication_due: None,
        roll_due: None,
        roll_active: None,
        captures: Captures {
            side_list: false,
            ..entry.captures
        },
        invalidations: Gauge::Unavailable,
        suffix: Backlog::UNAVAILABLE,
        enumeration: match entry.enumeration {
            Enumeration::Unlisted => Enumeration::Unavailable,
            read => read,
        },
        ..*entry
    }
}

#[cfg(test)]
#[path = "gone_tests.rs"]
mod tests;
