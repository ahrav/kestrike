//! Every serving tenure's duties list their volume's attachments through a [`FleetPlane`] (`host::lane::Plane`),
//! which reads the [`Listings`] the fleet published last: in a fleet whose reconcilers run, each zone double's
//! per-volume attachment listing, which the zone loop reads and its attach and detach requests change; in any other
//! fleet, each cell's seeded attachments, which no actor of such a fleet changes.
//!
//! The fleet publishes the listings once a round, after the hosts' and the reconcilers' turns and before the
//! tenures step, and when it builds a tenure's duties, so a listing call reads the zone as the round's earlier actors
//! left it. The fault script reaches the plane through its holder host: a listing call inside an outage window of
//! that host fails with [`Unlisted`], as the duties' store requests fail there (`fleet::HostOut`). A host pause
//! suspends the turns of its tenures, and the rounds of the pause count toward a listing's deadline and toward the
//! age of a held listing. A volume that no zone double lists, and a zone double whose listing fails, list nothing: the
//! call fails with [`Unlisted`].

use std::collections::{BTreeMap, BTreeSet};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use crate::failover::attachments::{ControlPlane, Unlisted};
use crate::failover::records::{AttachmentEvent, Record, VolumeId, VolumeRecord};
use crate::storage::store::Key;
use crate::storage::store::sim::Shared;

/// What the control plane lists at the round the fleet last published, and the calls it answered.
#[derive(Debug, Default)]
pub(crate) struct Listed {
    /// Each listed volume's attachment records, as the zone double returns them, or `Unlisted` where its listing
    /// fails.
    volumes: BTreeMap<VolumeId, Result<Vec<String>, Unlisted>>,
    /// The members inside an outage window of the fault script at the published round.
    out: BTreeSet<u32>,
    /// The listing calls of every tenure's duties, by volume: those answered with a listing, then those that failed.
    calls: BTreeMap<VolumeId, (u64, u64)>,
}

impl Listed {
    fn answer(&self, holder: Option<u32>, volume: &VolumeId) -> Result<Vec<String>, Unlisted> {
        match holder.is_some_and(|holder| self.out.contains(&holder)) {
            true => Err(Unlisted),
            false => (self.volumes.get(volume).cloned()).unwrap_or(Err(Unlisted)),
        }
    }
}

/// The listings one fleet publishes and its tenures' planes read, behind a lock since a lane's plane is `Send`; the
/// fleet runs on one thread.
#[derive(Debug, Clone, Default)]
pub(crate) struct Listings(Arc<Mutex<Listed>>);

impl Listings {
    fn lock(&self) -> MutexGuard<'_, Listed> {
        self.0.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Replaces the listed volumes and the members out with `volumes` and `out`; the call counts stay.
    pub(crate) fn publish(
        &self,
        volumes: impl Iterator<Item = (VolumeId, Result<Vec<String>, Unlisted>)>,
        out: BTreeSet<u32>,
    ) {
        let mut listed = self.lock();
        listed.volumes.clear();
        listed.volumes.extend(volumes);
        listed.out = out;
    }

    /// The listing calls answered so far, by volume: those that returned a listing, then those that failed.
    pub(crate) fn calls(&self) -> Vec<(VolumeId, (u64, u64))> {
        let listed = self.lock();
        (listed.calls.iter())
            .map(|(volume, calls)| (*volume, *calls))
            .collect()
    }

    /// A plane over these listings for a tenure held by member `holder`, or with `None` for a tenure no outage window
    /// reaches.
    pub(crate) fn plane(&self, holder: Option<u32>) -> FleetPlane {
        FleetPlane {
            listings: self.clone(),
            holder,
        }
    }
}

pub(crate) struct TakeoverPlane {
    pub(crate) listings: Listings,
    pub(crate) holder: Option<u32>,
    pub(crate) fenced: Option<Shared>,
}

impl TakeoverPlane {
    fn detached(&self, volume: &VolumeId, id: &str) -> bool {
        let Some(store) = &self.fenced else {
            return false;
        };
        let store = store.0.borrow();
        let record = (store.current(&Key::Volume(*volume)))
            .and_then(|item| VolumeRecord::decode(&item.value).ok());
        record.is_some_and(|record| {
            let bound =
                |event: &&AttachmentEvent| event.instance.is_some_and(|of| of.as_str() == id);
            let mut events = record.events.iter().filter(bound);
            events.any(|event| record.live(event.host).is_none())
        })
    }
}

impl ControlPlane for TakeoverPlane {
    fn attachments(&mut self, volume: &VolumeId) -> Result<Vec<String>, Unlisted> {
        if crate::failover::takeover::tests::unfenced().is_some() {
            return Err(Unlisted);
        }
        let mut ids = self.listings.lock().answer(self.holder, volume)?;
        ids.retain(|id| !self.detached(volume, id));
        Ok(ids)
    }
}

/// One tenure's [`ControlPlane::attachments`] over the fleet's published [`Listings`].
pub(crate) struct FleetPlane {
    listings: Listings,
    holder: Option<u32>,
}

impl ControlPlane for FleetPlane {
    fn attachments(&mut self, volume: &VolumeId) -> Result<Vec<String>, Unlisted> {
        let mut listed = self.listings.lock();
        let answer = listed.answer(self.holder, volume);
        let calls = listed.calls.entry(*volume).or_default();
        match answer {
            Ok(_) => calls.0 += 1,
            Err(_) => calls.1 += 1,
        }
        answer
    }
}
