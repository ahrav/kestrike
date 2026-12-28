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
use crate::storage::{CaptureError, CapturePolicy, Disk, EngineBudget, Storage};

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
    /// The pass that a turn's due check began, from its start to its end.
    pass: Option<Pass>,
    /// The storage's clock at the cut of the last published pass, and at the cut of the last pass begun.
    cut_at: [u64; 2],
    /// The log's recorded start at the last store step that read it.
    start: Option<u64>,
    /// The greatest age of an unpublished record since [`Journal::aged`] last took it.
    aged_ns: u64,
    /// A store step reported a publication due and no pass has published since: the pass stage counts it as the policy's byte trigger, as an owner's capture duty does.
    publish_due: bool,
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
            pass: None,
            cut_at: [at; 2],
            start: None,
            aged_ns: 0,
            publish_due: false,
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
        (self.counts.passes, self.cut_at[1]) = (self.counts.passes + 1, at);
        let parts = (&mut self.store, &mut self.policy);
        let ended = driven(rig, volume, parts, pass, (now, admit))?;
        self.settled(&ended);
        Ok(Some(ended))
    }

    /// `settled` counts a pass at its end. A published pass moves the cut that the age of an unpublished record is taken from to its own.
    fn settled(&mut self, ended: &Ended) {
        self.counts.passes_ended += 1;
        match ended {
            Ended::Published { .. } => {
                self.counts.publications += 1;
                (self.cut_at[0], self.publish_due) = (self.cut_at[1], false);
            }
            Ended::Quarantined(_) => self.counts.quarantined += 1,
            Ended::Unwritten(_) => {}
        }
    }

    /// `passed` runs one turn's pass stage, as an owner's turn runs its capture duty. With no pass running it asks the capture policy whether one is due, by its time ceiling or its byte trigger, and begins it; a start that the storage refuses for another cause than a busy capture restarts the ceiling and counts. With a pass running it makes one transition of the pass: a walk turn of the policy's slots, the encode's dispatch or its adoption, one checkpoint-unit command, the proof with its publication, or the pass's end. Each turn takes the time since the last published cut as the age of the oldest unpublished record.
    pub(crate) fn passed<D: Disk>(&mut self, volume: &mut RigVolume<'_, '_, D>) -> Result<(), Cut> {
        let began = owner_ns();
        let storage = volume.storage();
        let now = crate::storage::Platform::now_ticks(&storage.platform);
        let now = now.ok_or_else(|| Cut::new("clock"))?;
        self.aged_ns = self.aged_ns.max(now.saturating_sub(self.cut_at[0]));
        match self.pass.take() {
            Some(pass) => match pass.step(volume, &mut self.store, &mut self.policy, now) {
                Pass::Done(ended) => self.settled(&ended),
                pass => self.pass = Some(pass),
            },
            None => {
                if self.publish_due {
                    self.policy.changed_bytes(u64::MAX);
                }
                match Pass::start(storage, &self.store, &mut self.policy, (now, false)) {
                    Ok(Some(pass)) => {
                        (self.counts.passes, self.cut_at[1]) = (self.counts.passes + 1, now);
                        self.pass = Some(pass);
                    }
                    Ok(None) | Err(CaptureError::Unavailable) => {}
                    // The next try stands behind the policy's ceiling or the next store step that reports a publication due.
                    Err(_) => {
                        self.policy.unchanged(now);
                        self.publish_due = false;
                        self.counts.passes_refused += 1;
                    }
                }
            }
        }
        match began
            .zip(owner_ns())
            .and_then(|(began, ended)| ended.checked_sub(began))
        {
            Some(ns) => self.counts.pass_ns = self.counts.pass_ns.saturating_add(ns),
            None => self.counts.pass_unread = true,
        }
        Ok(())
    }

    /// `ended` drives a running pass to its end, so that the tenure stops with no pass in flight.
    pub(crate) fn ended<'a, R: CellRig<'a>>(
        &mut self,
        rig: &mut R,
        volume: &mut RigVolume<'_, 'a, R::Disk>,
        (now, admit): (Clock<'_>, Admit<'_>),
    ) -> Result<(), Cut> {
        let Some(pass) = self.pass.take() else {
            return Ok(());
        };
        let parts = (&mut self.store, &mut self.policy);
        let ended = driven(rig, volume, parts, pass, (now, admit))?;
        self.settled(&ended);
        Ok(())
    }

    /// `aged` takes the greatest age of an unpublished record since the last call.
    pub(crate) fn aged(&mut self) -> u64 {
        std::mem::take(&mut self.aged_ns)
    }
}

fn owner_ns() -> Option<u64> {
    crate::storage::os::clock_ticks(libc::CLOCK_MONOTONIC)
}

impl Journal {
    pub(crate) fn stopped<'a, R: CellRig<'a>>(
        &mut self,
        rig: &mut R,
        volume: &mut RigVolume<'_, 'a, R::Disk>,
        (now, admit): (Clock<'_>, Admit<'_>),
    ) -> Result<Option<Ended>, Cut> {
        self.ended(rig, volume, (&mut *now, &mut *admit))?;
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
        if let Some(due) = due {
            self.stamp = Some(storage.suffix_stamp());
            self.counts.steps += 1;
            self.publish_due |= due.publication;
        }
        // A step that records the suffix's continuation from a published cut advances the log's start: those blocks are the region's again.
        let start = storage.with_suffix(|log| log.recorded().start).ok();
        if let Some((before, start)) = self.start.zip(start) {
            let returned = start.saturating_sub(before);
            self.counts.blocks_returned = self.counts.blocks_returned.saturating_add(returned);
        }
        self.start = start.or(self.start);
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
        buffer_bytes: u32,
    ) -> Result<crate::storage::HostShare, String> {
        crate::host::plan::recovery(recovery.cpus, slots, payload, buffer_bytes)
            .map(|limits| limits.io)
    }

    /// The bounds are those of the attached device's kind. A driver that states no facts takes the bounds of
    /// `SUFFIX`.
    pub(crate) fn planned(
        layout: Layout,
        storage: &Storage<TestPlatform>,
        facts: Option<&crate::storage::AttachFacts>,
    ) -> Option<Planned> {
        use crate::host::plan::{SUFFIX, capture, suffix_bounds};
        use crate::storage::AttachShape;
        let region = crate::failover::records::delta_blocks(&layout);
        let bounds = facts.map_or(SUFFIX, |facts| {
            let flush_ns = AttachShape::suffix_flush_ns(facts.kind);
            suffix_bounds(
                flush_ns,
                AttachShape::suffix_uncertified(facts.kind),
                region,
            )
        });
        Some((layout, bounds, capture(storage.pool().records().len())))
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
            // A running pass shares the volume's journal cell with the log's blocks, so its turns go on while the blocks are written out.
            if self.pass.is_some() {
                self.passed(volume)?;
            }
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

    /// The blocks the tenure's journal wrote: those above the log's recorded start and those that publications gave back.
    pub(crate) fn blocks(&self, storage: &Storage<TestPlatform>) -> Option<u64> {
        let read = storage.with_suffix(|log| log.durable().saturating_sub(log.recorded().start));
        read.ok()
            .map(|blocks| blocks.saturating_add(self.counts.blocks_returned))
    }

    pub(crate) fn region(&self) -> u64 {
        crate::failover::records::delta_blocks(self.store.possible.layout())
    }
}
