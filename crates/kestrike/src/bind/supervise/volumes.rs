use std::fmt;

use crate::failover::records::VolumeId;
use crate::failover::report::{Phase, Withdrawal};
use crate::host::agent::Agent;
use crate::host::link::{Incarnation, Status, StatusCell};
use crate::net::ownership::Shard;
use crate::soak::store::SHARD;

pub(super) struct Volumes {
    drive: VolumeId,
    several: bool,
    each: Vec<Relayed>,
}

pub(super) struct Relayed {
    volume: VolumeId,
    shard: u32,
    pub(super) cell: StatusCell,
    newest: Option<Incarnation>,
    phase: Option<Phase>,
    withdrawal: Option<Withdrawal>,
    reports_late: Option<u32>,
    served: bool,
}

impl Relayed {
    fn of(volume: VolumeId, shard: u32, cell: StatusCell) -> Self {
        Self {
            volume,
            shard,
            cell,
            newest: None,
            phase: None,
            withdrawal: None,
            reports_late: None,
            served: false,
        }
    }

    pub(super) fn changed(&mut self, status: &Status) -> Option<Option<Withdrawal>> {
        let own = Agent::own_entry(status);
        let withdrawal = own.as_ref().and_then(|entry| entry.withdrawal);
        // A later retirement trigger replaces a withdrawn tenure's cause while its phase stays
        // `Withdrawn`, so a status of that phase under another label than the record's last line is a
        // line of its own.
        let relabelled = status.phase == Phase::Withdrawn
            && withdrawal.is_some_and(|label| self.withdrawal != Some(label));
        let changed = self.phase != Some(status.phase) || relabelled;
        self.phase = Some(status.phase);
        self.served |= status.served();
        if let Some(own) = own {
            self.reports_late = own.reports_late;
        }
        if changed {
            self.withdrawal = withdrawal.filter(|_| status.phase == Phase::Withdrawn);
        }
        changed.then_some(withdrawal)
    }
}

pub(super) enum Dropped {
    Volume {
        named: VolumeId,
        drive: VolumeId,
        several: usize,
    },
    Shard {
        named: Shard,
        of: Option<(VolumeId, u32)>,
    },
    Incarnation {
        named: Incarnation,
        running: Incarnation,
        of: Option<VolumeId>,
    },
}

impl fmt::Display for Dropped {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Volume {
                named,
                drive,
                several,
            } => {
                let (named, drive) = (named.as_str(), drive.as_str());
                write!(
                    f,
                    "a status of volume {named} is dropped: the supervised volume is {drive}"
                )?;
                match several {
                    0 => Ok(()),
                    ranges => write!(f, ", and the child serves its {ranges} ranges"),
                }
            }
            Self::Shard { named, of: None } => write!(
                f,
                "a status of shard {} is dropped: the lab store's shard is {SHARD}",
                named.get()
            ),
            Self::Shard {
                named,
                of: Some((volume, shard)),
            } => write!(
                f,
                "a status of shard {} is dropped: the shard of range {} is {shard}",
                named.get(),
                volume.as_str()
            ),
            Self::Incarnation {
                named,
                running,
                of: None,
            } => write!(
                f,
                "a status of incarnation {} is dropped: the child runs as incarnation {}",
                named.get(),
                running.get()
            ),
            Self::Incarnation {
                named,
                running,
                of: Some(volume),
            } => write!(
                f,
                "a status of incarnation {} is dropped: range {} runs as incarnation {}",
                named.get(),
                volume.as_str(),
                running.get()
            ),
        }
    }
}

impl Volumes {
    pub(super) fn of(drive: VolumeId, cell: &StatusCell, ranges: &[VolumeId]) -> Self {
        let each = match ranges {
            [] => vec![Relayed::of(drive, SHARD, cell.clone())],
            ranges => (SHARD..)
                .zip(ranges)
                .map(|(shard, range)| Relayed::of(*range, shard, StatusCell::default()))
                .collect(),
        };
        Self {
            drive,
            several: !ranges.is_empty(),
            each,
        }
    }

    pub(super) fn started(&mut self) {
        for relayed in &mut self.each {
            (relayed.phase, relayed.withdrawal) = (None, None);
            relayed.reports_late = None;
            relayed.served = false;
        }
    }

    pub(super) fn served(&self) -> bool {
        self.several && self.each.iter().any(|relayed| relayed.served)
    }

    pub(super) fn late(&self) -> Vec<(Option<Shard>, Option<u32>)> {
        let late = |relayed: &Relayed| {
            let shard = Shard::new(relayed.shard).filter(|_| self.several);
            (shard, relayed.reports_late)
        };
        self.each.iter().map(late).collect()
    }

    pub(super) fn cells(&self) -> Vec<(VolumeId, &StatusCell)> {
        (self.each.iter())
            .map(|relayed| (relayed.volume, &relayed.cell))
            .collect()
    }

    pub(super) fn names(&self) -> impl Iterator<Item = VolumeId> + '_ {
        self.each.iter().map(|relayed| relayed.volume)
    }

    pub(super) fn start_sent(&self) {
        self.each
            .iter()
            .for_each(|relayed| relayed.cell.start_sent());
    }

    pub(super) fn start_ended_unsent(&self) {
        (self.each.iter()).for_each(|relayed| relayed.cell.start_ended_unsent());
    }

    pub(super) fn ended_unsent(&self) {
        let silent = self.each.iter().filter(|relayed| relayed.phase.is_none());
        silent.for_each(|relayed| relayed.cell.start_ended_unsent());
    }

    pub(super) fn starts_rest(&self) {
        self.each
            .iter()
            .for_each(|relayed| relayed.cell.starts_rest());
    }

    pub(super) fn count_other_version(&self) {
        if let Some(first) = self.each.first() {
            first.cell.count_other_version();
        }
    }

    pub(super) fn admit(
        &mut self,
        status: &Status,
        running: Incarnation,
    ) -> Result<(&mut Relayed, Option<Shard>), Dropped> {
        let (drive, several) = (self.drive, self.several);
        let count = if several { self.each.len() } else { 0 };
        let named = |relayed: &&mut Relayed| relayed.volume == status.volume;
        let relayed = self.each.iter_mut().find(named).ok_or(Dropped::Volume {
            named: status.volume,
            drive,
            several: count,
        })?;
        #[cfg(test)]
        let known = super::shell::PLANT.get() != Some(super::shell::Plant::DropsASecondRange)
            || status.shard.get() == SHARD;
        #[cfg(not(test))]
        let known = true;
        if status.shard.get() != relayed.shard || !known {
            return Err(Dropped::Shard {
                named: status.shard,
                of: several.then_some((relayed.volume, relayed.shard)),
            });
        }
        let newest = relayed.newest.max(Some(running)).unwrap_or(running);
        let stale = match several {
            true => status.incarnation < newest,
            false => status.incarnation != running,
        };
        if stale {
            return Err(Dropped::Incarnation {
                named: status.incarnation,
                running: if several { newest } else { running },
                of: several.then_some(relayed.volume),
            });
        }
        relayed.newest = Some(status.incarnation);
        Ok((relayed, several.then_some(status.shard)))
    }
}
