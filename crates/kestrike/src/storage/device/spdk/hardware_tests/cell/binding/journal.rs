mod pass;
mod refused;

use self::pass::{Pass, driven};
use super::super::journal::{Admit, Clock, Counts, Ended, Planned, Refused};
use super::super::owner::{CellRig, Cut};
use super::planned_record;
use crate::failover::records::{Layout, ShardRecord};
use crate::failover::retire::Target;
use crate::storage::checkpoint::{
    LostTries, PossiblyNamed, SuffixBounds, open_suffix, suffix_step,
};
use crate::storage::store::sim::{MemLog, Shared};
use crate::storage::store::{Client, Read};
use crate::storage::test_platform::TestPlatform;
use crate::storage::warm_cycle::RigVolume;
use crate::storage::{CapturePolicy, Disk, EngineBudget, Storage};

pub(crate) struct Store {
    client: Client<Shared, MemLog>,
    possible: PossiblyNamed,
    read: Read<ShardRecord>,
    own: Target,
}

impl Store {
    fn seeded<D: Disk>(volume: &RigVolume<'_, '_, D>, layout: Layout) -> Result<Self, Cut> {
        let session = volume.tenure();
        let own = session.target();
        let seed = ShardRecord {
            shard: session.shard(),
            generation: own.generation,
            owner: own.owner,
            attempts: own.attempts,
            active: session.active(),
            spare: None,
            ..planned_record()
        };
        let client = Client::open(Shared::new(), MemLog::default());
        let mut client = client.map_err(|error| Cut::new(format!("store {:?}", error.kind())))?;
        let read = client.create_shard(seed);
        Ok(Self {
            read: read.map_err(|error| Cut::new(format!("store {error:?}")))?,
            possible: PossiblyNamed::new((seed.shard, session.get()), layout, None),
            client,
            own,
        })
    }
}

pub(crate) struct Journal {
    store: Store,
    bounds: SuffixBounds,
    policy: CapturePolicy,
    stamp: Option<u64>,
    counts: Counts,
}

impl Journal {
    pub(crate) fn opened<'a, R: CellRig<'a>>(
        rig: &mut R,
        volume: &mut RigVolume<'_, 'a, R::Disk>,
        (layout, bounds, capture): Planned,
        (now, admit): (Clock<'_>, Admit<'_>),
    ) -> Result<Self, Cut> {
        let store = Store::seeded(volume, layout)?;
        admit()?;
        let at = now().ok_or_else(|| Cut::new("clock"))?;
        let policy = CapturePolicy::new(capture, at, &mut EngineBudget::new(usize::MAX))
            .and_then(|policy| policy.in_runs(super::checkpoint_run(volume)))
            .map_err(|error| Cut::new(format!("capture-policy {error:?}")))?;
        let mut journal = Self {
            store,
            bounds,
            policy,
            stamp: None,
            counts: Counts::default(),
        };
        journal.policy.changed_bytes(u64::MAX);
        match journal.published(rig, volume, false, (now, admit))? {
            Some(Ended::Published { .. }) => {}
            Some(Ended::Unwritten(step) | Ended::Quarantined(step)) => return Err(Cut::new(step)),
            None => return Err(Cut::new("capture-start: no pass is due")),
        }
        let ends = volume
            .certified()
            .ok_or_else(|| Cut::new("suffix: the volume is not open"))?;
        let Store {
            client,
            possible,
            read,
            own,
        } = &mut journal.store;
        let held = (read.clone(), *own);
        let storing = (volume.storage(), &ends);
        let (opened, _) = open_suffix(
            client,
            possible,
            held,
            storing,
            bounds,
            &mut LostTries::default(),
        );
        let (committed, opened) =
            opened.map_err(|refused| Cut::new(format!("suffix {refused:?}")))?;
        *read = committed;
        match opened {
            true => Ok(journal),
            false => Err(Cut::new("suffix: the log reads not open")),
        }
    }

    fn published<'a, R: CellRig<'a>>(
        &mut self,
        rig: &mut R,
        volume: &mut RigVolume<'_, 'a, R::Disk>,
        planned: bool,
        (now, admit): (Clock<'_>, Admit<'_>),
    ) -> Result<Option<Ended>, Cut> {
        let at = now().ok_or_else(|| Cut::new("clock"))?;
        let started = Pass::start(
            volume.storage(),
            &self.store,
            &mut self.policy,
            (at, planned),
        );
        let Some(pass) = started.map_err(|error| Cut::new(format!("capture-start {error:?}")))?
        else {
            return Ok(None);
        };
        self.counts.passes += 1;
        let parts = (&mut self.store, &mut self.policy);
        let ended = driven(rig, volume, parts, pass, (now, admit))?;
        match &ended {
            Ended::Published { .. } => self.counts.publications += 1,
            Ended::Quarantined(_) => self.counts.quarantined += 1,
            Ended::Unwritten(_) => {}
        }
        Ok(Some(ended))
    }
}

impl Journal {
    pub(crate) fn stopped<'a, R: CellRig<'a>>(
        &mut self,
        rig: &mut R,
        volume: &mut RigVolume<'_, 'a, R::Disk>,
        (now, admit): (Clock<'_>, Admit<'_>),
    ) -> Result<Option<Ended>, Cut> {
        if self.store.possible.free_slot().is_none() {
            return Ok(None);
        }
        self.published(rig, volume, true, (now, admit))
    }

    pub(crate) fn certify(&mut self, storage: &Storage<TestPlatform>) -> Result<(), Cut> {
        let stamp = storage.suffix_stamp();
        if self.stamp == Some(stamp) {
            return Ok(());
        }
        let Store {
            client,
            possible,
            read,
            own,
        } = &mut self.store;
        let held = (read.clone(), *own);
        let mut lost = LostTries::default();
        let (stepped, due) = suffix_step(client, possible, held, storage, self.bounds, &mut lost);
        *read = stepped.map_err(|refused| Cut::new(format!("suffix-step {refused:?}")))?;
        if due.is_some() {
            self.stamp = Some(storage.suffix_stamp());
            self.counts.steps += 1;
        }
        Ok(())
    }

    pub(crate) fn refused(&mut self, storage: &Storage<TestPlatform>) -> Refused {
        let now = crate::storage::Platform::now_ticks(&storage.platform);
        let limits = self.bounds.limits;
        let read = storage.with_suffix(|log| refused::cause(log, &limits, now));
        let refused = match read {
            Ok(Some(cause)) => Refused::By(cause),
            Ok(None) => Refused::Closed,
            Err(_) => Refused::Unread,
        };
        self.counts.refusals.count(refused);
        refused
    }

    pub(crate) fn counts(&self) -> Counts {
        self.counts
    }

    pub(crate) fn acked(&mut self, records: u64) {
        self.counts.records = self.counts.records.saturating_add(records);
    }

    pub(crate) fn record(&self) -> &ShardRecord {
        self.store.read.value()
    }

    pub(crate) fn free_slot(&self) -> bool {
        self.store.possible.free_slot().is_some()
    }
}

impl Journal {
    pub(crate) fn laid(keys: u64) -> Option<(u64, u64)> {
        use crate::host::plan::{CHANGES_A_KEY, JOURNAL_MAX, JOURNAL_MIN, SLOTS};
        let blocks = keys.saturating_mul(CHANGES_A_KEY);
        Some((SLOTS, blocks.clamp(JOURNAL_MIN, JOURNAL_MAX)))
    }

    pub(crate) fn share(
        recovery: &crate::storage::RecoveryLimits,
        (slots, payload): (usize, usize),
        buffer_bytes: u32,
    ) -> Result<crate::storage::HostShare, String> {
        crate::host::plan::recovery(recovery.cpus, slots, payload, buffer_bytes)
            .map(|limits| limits.io)
    }

    pub(crate) fn planned(layout: Layout, storage: &Storage<TestPlatform>) -> Option<Planned> {
        let slots = storage.pool().records().len();
        let capture = crate::host::plan::capture(slots);
        Some((layout, crate::host::plan::SUFFIX, capture))
    }

    pub(crate) fn members(storage: &Storage<TestPlatform>) -> usize {
        let eligible = &storage.pool().eligible;
        eligible.load(std::sync::atomic::Ordering::Relaxed)
    }
}
