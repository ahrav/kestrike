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
    fn seeded<D: Disk>(
        volume: &RigVolume<'_, '_, D>,
        layout: Layout,
        stored: Option<&ShardRecord>,
    ) -> Result<Self, Cut> {
        let session = volume.tenure();
        let own = session.target();
        let history = stored.map(|stored| (stored.checkpoint, stored.cut, stored.ancestry));
        let (checkpoint, cut, ancestry) = history.unwrap_or_default();
        let seed = ShardRecord {
            shard: session.shard(),
            generation: own.generation,
            owner: own.owner,
            attempts: own.attempts,
            active: session.active(),
            spare: None,
            checkpoint,
            cut,
            ancestry,
            ..planned_record()
        };
        let client = Client::open(Shared::new(), MemLog::default());
        let mut client = client.map_err(|error| Cut::new(format!("store {:?}", error.kind())))?;
        let read = client.create_shard(seed);
        Ok(Self {
            read: read.map_err(|error| Cut::new(format!("store {error:?}")))?,
            possible: PossiblyNamed::new((seed.shard, session.get()), layout, checkpoint),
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
        planned: Planned,
        (now, admit): (Clock<'_>, Admit<'_>),
    ) -> Result<Self, Cut> {
        let mut journal = Self::seeded(volume, planned, None, (&mut *now, &mut *admit))?;
        journal.policy.changed_bytes(u64::MAX);
        match journal.published(rig, volume, false, (now, admit))? {
            Some(Ended::Published { .. }) => {}
            Some(Ended::Unwritten(step) | Ended::Quarantined(step)) => return Err(Cut::new(step)),
            None => return Err(Cut::new("capture-start: no pass is due")),
        }
        journal.logged(volume)
    }

    pub(crate) fn resumed<D: Disk>(
        volume: &mut RigVolume<'_, '_, D>,
        planned: Planned,
        stored: &ShardRecord,
        hooks: (Clock<'_>, Admit<'_>),
    ) -> Result<Self, Cut> {
        Self::seeded(volume, planned, Some(stored), hooks)?.logged(volume)
    }

    fn seeded<D: Disk>(
        volume: &RigVolume<'_, '_, D>,
        (layout, bounds, capture): Planned,
        stored: Option<&ShardRecord>,
        (now, admit): (Clock<'_>, Admit<'_>),
    ) -> Result<Self, Cut> {
        let store = Store::seeded(volume, layout, stored)?;
        admit()?;
        let at = now().ok_or_else(|| Cut::new("clock"))?;
        let policy = CapturePolicy::new(capture, at, &mut EngineBudget::new(usize::MAX))
            .and_then(|policy| policy.in_runs(super::checkpoint_run(volume)))
            .map_err(|error| Cut::new(format!("capture-policy {error:?}")))?;
        Ok(Self {
            store,
            bounds,
            policy,
            stamp: None,
            counts: Counts::default(),
        })
    }

    fn logged<D: Disk>(mut self, volume: &RigVolume<'_, '_, D>) -> Result<Self, Cut> {
        let ends = volume.certified();
        let ends = ends.ok_or_else(|| Cut::new("suffix: the volume is not open"))?;
        let Store {
            client,
            possible,
            read,
            own,
        } = &mut self.store;
        let held = (read.clone(), *own);
        let storing = (volume.storage(), &ends);
        let mut lost = LostTries::default();
        let (opened, _) = open_suffix(client, possible, held, storing, self.bounds, &mut lost);
        let opened = opened.map_err(|refused| Cut::new(format!("suffix {refused:?}")))?;
        *read = opened.0;
        match opened.1 {
            true => Ok(self),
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

    pub(crate) fn acked(&mut self, records: u64, bytes: u64) {
        self.counts.records = self.counts.records.saturating_add(records);
        self.counts.acked_bytes = self.counts.acked_bytes.saturating_add(bytes);
    }

    pub(crate) fn timed(&mut self, span: Option<(u64, u64)>) {
        let spent = span.and_then(|(began, ended)| ended.checked_sub(began));
        match spent {
            Some(ns) => self.counts.step_ns = self.counts.step_ns.saturating_add(ns),
            None => self.counts.step_unread = true,
        }
    }

    pub(crate) fn staged(&mut self, bytes: u64) {
        self.counts.staged_bytes = self.counts.staged_bytes.saturating_add(bytes);
    }

    pub(crate) fn record(&self) -> &ShardRecord {
        self.store.read.value()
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
        paced: (u32, u64),
    ) -> Result<crate::storage::HostShare, String> {
        crate::host::plan::recovery(recovery.cpus, slots, payload, paced).map(|limits| limits.io)
    }

    /// The bounds and the pace of a pass are those of the attached device's kind. A driver that states no facts
    /// takes those of an EBS volume.
    pub(crate) fn planned(
        layout: Layout,
        storage: &Storage<TestPlatform>,
        facts: Option<&crate::storage::AttachFacts>,
    ) -> Option<Planned> {
        use crate::host::plan::{SUFFIX, capture, suffix_bounds};
        use crate::storage::AttachShape;
        let region = crate::failover::records::delta_blocks(&layout);
        let (flush_ns, pass) = facts.map_or(
            (SUFFIX.limits.flush_ns, AttachShape::SHARED_PASS),
            |facts| {
                let kind = facts.kind;
                (
                    AttachShape::suffix_flush_ns(kind),
                    AttachShape::pass_share(kind),
                )
            },
        );
        let capture = capture(storage.pool().records().len(), pass);
        Some((layout, suffix_bounds(flush_ns, region), capture))
    }

    pub(crate) fn members(storage: &Storage<TestPlatform>) -> usize {
        let eligible = &storage.pool().eligible;
        eligible.load(std::sync::atomic::Ordering::Relaxed)
    }
}

impl Journal {
    pub(crate) fn drained<'a, R: CellRig<'a>>(
        &mut self,
        rig: &mut R,
        volume: &mut RigVolume<'_, 'a, R::Disk>,
        admit: Admit<'_>,
    ) -> Result<(), Cut> {
        let storage = volume.storage();
        let mut out = Vec::with_capacity(super::super::owner::EVENTS);
        let (mut since, mut polls, mut written) = (std::time::Instant::now(), 0, None);
        loop {
            if let Some(failure) = rig.read_failure() {
                return Err(Cut::new(format!("read-step {failure}")));
            }
            self.certify(storage)?;
            let read = storage.with_suffix(|log| (log.is_open(), log.idle(), log.durable()));
            match read {
                Ok((false, ..)) => return Err(Cut::new("journal: the log closed")),
                Ok((true, true, _)) => return Ok(()),
                Ok((true, false, durable)) if written != Some(durable) => {
                    (since, polls, written) = (std::time::Instant::now(), 0, Some(durable));
                    admit()?;
                }
                Ok(_) | Err(_) if R::PATIENCE.allows(polls, since.elapsed()) => {}
                Ok(_) | Err(_) => return Err(Cut::new("journal: a block stands unwritten")),
            }
            super::super::owner::idle(rig, volume, &mut out);
            polls += 1;
        }
    }

    pub(crate) fn begun<'a, R: CellRig<'a>>(
        rig: &mut R,
        volume: &mut RigVolume<'_, 'a, R::Disk>,
        (layout, stored): (Layout, Option<&ShardRecord>),
        admit: Admit<'_>,
    ) -> Result<Self, Cut> {
        let storage = volume.storage();
        let facts = volume.table_mut().attach_facts();
        let planned =
            Self::planned(layout, storage, facts).ok_or_else(|| Cut::new("journal: no plan"))?;
        let mut now = || crate::storage::Platform::now_ticks(&storage.platform);
        match stored {
            Some(stored) => Self::resumed(volume, planned, stored, (&mut now, admit)),
            None => Self::opened(rig, volume, planned, (&mut now, admit)),
        }
    }

    pub(crate) fn last<'a, R: CellRig<'a>>(
        &mut self,
        rig: &mut R,
        volume: &mut RigVolume<'_, 'a, R::Disk>,
        admit: Admit<'_>,
    ) -> Result<crate::storage::warm_cycle::Captured, Cut> {
        let storage = volume.storage();
        self.drained(rig, volume, admit)?;
        let mut now = || crate::storage::Platform::now_ticks(&storage.platform);
        self.stopped(rig, volume, (&mut now, admit))?;
        self.drained(rig, volume, admit)?;
        let named = self.record().checkpoint;
        Ok(crate::storage::warm_cycle::Captured {
            named: named.ok_or_else(|| Cut::new("journal: the store names no checkpoint"))?,
            entries: Self::members(storage),
        })
    }

    pub(crate) fn blocks(&self, storage: &Storage<TestPlatform>) -> Option<u64> {
        let read = storage.with_suffix(|log| log.durable().saturating_sub(log.recorded().start));
        read.ok()
    }

    pub(crate) fn region(&self) -> u64 {
        crate::failover::records::delta_blocks(self.store.possible.layout())
    }
}
