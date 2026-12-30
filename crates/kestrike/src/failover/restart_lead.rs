//! [`Boundary`] carries the leading tenure of a split volume from the controller's holder to the thread of range 0.
//!
//! Invariants:
//!
//! - HOLDER-FIRST: the holder's thread completes the restart or the first acquisition of the leading shard before it
//!   splits the controller.
//! - OWN-REPORT: range 0 serves on a [`Fenced`] minted from a Report that its own thread took on its own queue pair.
//! - LED-ONCE: a boundary moves, so one thread serves the leading tenure.

use super::super::fresh::Activated;
use super::{Check, Device, Restart, Restarted, named_tenure, parse};
use crate::failover::evidence::Registrant;
use crate::failover::records::VolumeRecord;
use crate::storage::store::{Client, Key, Store, WatermarkLog};
use crate::storage::{Fenced, Session};

#[derive(Debug)]
pub enum Boundary {
    Restarted(Box<Restarted>),
    Activated(Box<Activated>),
}

impl Boundary {
    pub fn session(&self) -> &Session {
        match self {
            Self::Restarted(restarted) => restarted.session(),
            Self::Activated(activated) => activated.session(),
        }
    }

    pub(crate) fn fenced(&self) -> &Fenced {
        match self {
            Self::Restarted(restarted) => &restarted.fenced,
            Self::Activated(activated) => &activated.fenced,
        }
    }

    pub(crate) fn lineage(&self) -> bool {
        matches!(self, Self::Restarted(restarted) if restarted.lineage)
    }

    pub(crate) fn reported<S: Store, L: WatermarkLog>(
        self,
        restart: &Restart<'_>,
        client: &mut Client<S, L>,
        device: &mut impl Device,
    ) -> Result<Self, Check> {
        let own = self.fenced().own();
        let attach = match &self {
            Self::Restarted(restarted) => restarted.attach,
            Self::Activated(activated) => activated.attach,
        };
        let mut volume = client
            .read::<VolumeRecord>(Key::Volume(restart.holder.volume))
            .map_err(Check::Records)?
            .value()
            .clone();
        let record = named_tenure(client, restart.shard, restart.holder.volume, self.session())
            .map_err(Check::Records)?
            .ok_or(Check::Deposed)?;
        device.start().map_err(Check::Driver)?;
        device.ready().map_err(Check::Ready)?;
        device.set_host_id(own.exhid).map_err(Check::HostId)?;
        let bytes = device.report().map_err(Check::SecondReport)?;
        let row = Registrant {
            cntlid: 0,
            holder: false,
            pair: own,
        };
        let mut entries = vec![row; restart.limits.registrants() as usize + 1];
        let report = parse(restart.limits, &bytes, &mut entries).map_err(Check::NotSole)?;
        let judged = (record.value(), self.session().target());
        let own = (own, attach);
        let holder = restart.admit(client, &report, own, &mut volume, judged, Check::NotSole);
        let holder = holder.map_err(|check| match check {
            Check::Unfenced => Check::RecordedHolder,
            check => check,
        })?;
        if holder.is_some() {
            return Err(Check::RecordedHolder);
        }
        let recorded: Vec<_> = volume.admitted(report.entries).copied().collect();
        let fenced = Fenced::restarted(&report, own.0, &recorded, &restart.bounds)
            .map_err(Check::NotSole)?;
        let ended = volume.ended_attach_pairs().copied().collect();
        Ok(match self {
            Self::Restarted(restarted) => Self::Restarted(Box::new(Restarted {
                late: recorded.len().saturating_sub(volume.pairs.len()),
                fenced,
                recorded,
                ended,
                ..*restarted
            })),
            Self::Activated(activated) => Self::Activated(Box::new(Activated {
                fenced,
                recorded: volume.recorded_pairs(),
                ended,
                ..*activated
            })),
        })
    }
}
