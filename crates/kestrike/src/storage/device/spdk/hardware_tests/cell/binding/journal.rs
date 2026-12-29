mod beside;
mod pass;
mod refused;

use self::beside::Pace;
use self::pass::{Pass, driven};
use super::super::journal::{Admit, Cause, Clock, Counts, Ended, Planned, Refused, Stored};
use super::super::owner::{CellRig, Cut};
use super::planned_record;
use crate::failover::records::{
    CoveragePage, Layout, Reach, ShardRecord, UNIT_ENTRIES, delta_blocks,
};
use crate::failover::restart::FENCE_ROUNDS;
use crate::failover::retire::Target;
use crate::host::plan::{INTERVALS, SLOTS};
use crate::storage::cache::coverage::{Fencing, Interval, Progress};
use crate::storage::checkpoint::{
    Cut as CutCopy, LostTries, PossiblyNamed, SuffixBounds, Units, certain_end, inherited,
    open_suffix, suffix_step,
};
use crate::storage::store::sim::{MemLog, Shared};
use crate::storage::store::{Client, Key, Read};
use crate::storage::test_platform::TestPlatform;
use crate::storage::warm_cycle::RigVolume;
use crate::storage::{AttachShape, CacheVersion, CapturePolicy, Disk, EngineBudget, Storage};

pub(crate) struct Store {
    client: Client<Shared, MemLog>,
    possible: PossiblyNamed,
    read: Read<ShardRecord>,
    own: Target,
    fencing: Fencing,
    moved: (u64, u64),
    spare: CutCopy,
    kept: Units,
    #[cfg(test)]
    shared: Shared,
}

const PAGES: std::num::NonZeroU16 = std::num::NonZeroU16::new(256).expect("nonzero pages");
const PAGE_CAP: std::num::NonZeroU32 =
    std::num::NonZeroU32::new(1 << 16).expect("a nonzero page cap");

impl Store {
    fn seeded<D: Disk>(
        volume: &RigVolume<'_, '_, D>,
        (layout, alone): (Layout, bool),
        stored: Option<&Stored>,
    ) -> Result<Self, Cut> {
        let session = volume.tenure();
        let own = session.target();
        let history = stored.map(|stored| &stored.record);
        let history = history.map(|record| (record.checkpoint, record.cut, record.ancestry));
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
            pages: PAGES,
            page_cap: PAGE_CAP,
            ..planned_record()
        };
        let shared = Shared::new();
        let client = Client::open(shared.clone(), MemLog::default());
        let mut client = client.map_err(|error| Cut::new(format!("store {:?}", error.kind())))?;
        let stored_cut = |error| Cut::new(format!("store {error:?}"));
        let read = client.create_shard(seed).map_err(stored_cut)?;
        let pages = stored.map_or(&[][..], |stored| &stored.pages);
        for (page, value) in (0..).zip(pages) {
            if *value != CoveragePage::default() {
                let empty = client.read::<CoveragePage>(Key::Page(seed.shard, page));
                let empty = empty.map_err(stored_cut)?;
                client.replace(&empty, value.clone()).map_err(stored_cut)?;
            }
        }
        let fencing = Fencing::fenced(&mut client, read.value(), session, INTERVALS, FENCE_ROUNDS);
        Ok(Self {
            read,
            possible: PossiblyNamed::new((seed.shard, session.get()), layout, checkpoint)
                .drained(alone),
            client,
            own,
            fencing: fencing.map_err(|refused| Cut::new(format!("coverage {refused:?}")))?,
            moved: (0, 0),
            spare: CutCopy::new(),
            kept: Units::new(),
            #[cfg(test)]
            shared,
        })
    }
}

pub(crate) struct Journal {
    store: Store,
    bounds: SuffixBounds,
    policy: CapturePolicy,
    stamp: Option<u64>,
    counts: Counts,
    beside: Option<Pass>,
    pace: Pace,
    pub(crate) timer: fn() -> Option<u64>,
    /// When `cut` is `Some(entries)`, `last` models a power cut by pairing the store's existing checkpoint with `entries`, or returns `Cut` if the checkpoint is absent.
    #[cfg(test)]
    pub(crate) cut: Option<usize>,
    #[cfg(test)]
    pub(crate) held: bool,
}

fn monotonic() -> Option<u64> {
    crate::storage::os::clock_ticks(libc::CLOCK_MONOTONIC)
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
        stored: &Stored,
        hooks: (Clock<'_>, Admit<'_>),
    ) -> Result<Self, Cut> {
        Self::seeded(volume, planned, Some(stored), hooks)?.logged(volume)
    }

    fn seeded<D: Disk>(
        volume: &mut RigVolume<'_, '_, D>,
        (layout, bounds, capture): Planned,
        stored: Option<&Stored>,
        (now, admit): (Clock<'_>, Admit<'_>),
    ) -> Result<Self, Cut> {
        let kind = volume.attach_facts().map(|facts| facts.kind);
        let stated = volume.table_mut().single_reach();
        let alone = match stated.map(|stated| stated.reach()) {
            Some(reach) => reach != Reach::Shared,
            None => kind.is_some_and(super::alone),
        };
        // Every kind's journal turns, as the owner of host/duties.rs builds its set with `drained(true)`.
        let alone = alone || kind.is_some();
        let mut store = Store::seeded(volume, (layout, alone), stored)?;
        admit()?;
        let at = now().ok_or_else(|| Cut::new("clock"))?;
        let walk_slots = kind.map_or(UNIT_ENTRIES as u32, AttachShape::walk_slots);
        let defer_blocks = delta_blocks(&layout) / SLOTS;
        let policy = CapturePolicy::new(capture, at, &mut EngineBudget::new(usize::MAX))
            .and_then(|policy| policy.in_runs(volume.pass_run()))
            .and_then(|policy| policy.walking(walk_slots))
            .map(|policy| policy.deferring(defer_blocks))
            .map_err(|error| Cut::new(format!("capture-policy {error:?}")))?;
        let members = volume.storage().most_members(policy.n_max());
        store.spare = CutCopy::provided(members, &EngineBudget::new(usize::MAX));
        Ok(Self {
            store,
            bounds,
            policy,
            stamp: None,
            counts: Counts::default(),
            beside: None,
            pace: Pace::default(),
            timer: monotonic,
            #[cfg(test)]
            cut: None,
            #[cfg(test)]
            held: false,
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
            ..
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
            &mut self.store,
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
        self.ended(&ended);
        Ok(Some(ended))
    }

    fn ended(&mut self, ended: &Ended) {
        match ended {
            Ended::Published { .. } => {
                self.counts.publications += 1;
                self.stamp = None;
                self.pace.published();
            }
            Ended::Quarantined(_) => self.counts.quarantined += 1,
            Ended::Unwritten(_) => self.pace.unwritten(),
        }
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
            ..
        } = &mut self.store;
        let held = (read.clone(), *own);
        let mut lost = LostTries::default();
        let began = (self.timer)();
        let (stepped, due) = suffix_step(client, possible, held, storage, self.bounds, &mut lost);
        let ended = (self.timer)();
        *read = stepped.map_err(|refused| Cut::new(format!("suffix-step {refused:?}")))?;
        if let Some(due) = due {
            self.counts.steps += 1;
            self.pace.due |= due.publication;
            self.spent(began.zip(ended));
        }
        let whole = due.is_some() && lost == LostTries::default();
        self.stamp = whole.then(|| storage.suffix_stamp());
        Ok(())
    }

    pub(crate) fn refused(&mut self, storage: &Storage<TestPlatform>) -> Refused {
        let now = crate::storage::Platform::now_ticks(&storage.platform);
        let bounds = (&self.bounds.limits, self.bounds.margin);
        let read = storage.with_suffix(|log| (log.is_open(), refused::cause(log, bounds, now)));
        let refused = match read {
            Ok((false, _)) => Refused::Closed,
            Ok((true, Some(Cause::Capacity | Cause::Room))) if self.frees() => {
                self.pace.due = true;
                Refused::By(Cause::Awaited)
            }
            Ok((true, Some(cause))) => Refused::By(cause),
            Ok((true, None)) | Err(_) => Refused::Unread,
        };
        self.counts.refusals.count(refused);
        refused
    }

    #[cfg(test)]
    pub(crate) fn copy_bytes(&self) -> usize {
        self.store.spare.bytes()
    }

    pub(crate) fn counts(&self) -> Counts {
        let (pass_written_bytes, pass_read_bytes) = self.store.moved;
        Counts {
            pass_written_bytes,
            pass_read_bytes,
            ..self.counts
        }
    }

    fn spent(&mut self, span: Option<(u64, u64)>) {
        match span.and_then(|(began, ended)| ended.checked_sub(began)) {
            Some(ns) => self.counts.step_ns = self.counts.step_ns.saturating_add(ns),
            None => self.counts.step_unread += 1,
        }
    }

    pub(crate) fn pace(&self) -> (u64, u32) {
        (self.policy.paced_unit_ns(), self.policy.run_units())
    }

    pub(crate) fn acked(&mut self, records: u64, bytes: u64) {
        self.counts.records = self.counts.records.saturating_add(records);
        self.counts.acked_bytes = self.counts.acked_bytes.saturating_add(bytes);
    }

    pub(crate) fn staged(&mut self, bytes: u64) {
        self.counts.staged_bytes = self.counts.staged_bytes.saturating_add(bytes);
    }

    pub(crate) fn record(&self) -> &ShardRecord {
        self.store.read.value()
    }

    pub(crate) fn stored(&self) -> Stored {
        let record = *self.record();
        let known = |page| {
            self.store
                .fencing
                .known(page)
                .map(|read| read.value().clone())
        };
        let pages = (0..record.pages.get()).map(|page| known(page).unwrap_or_default());
        Stored {
            record,
            pages: pages.collect(),
        }
    }

    /// `Ok(true)` acknowledges a coverage-page commit of `key`'s versions `low..=high`; `Ok(false)` means coverage remains unresolved.
    pub(crate) fn covered(&mut self, key: &[u8; 32], (low, high): (u64, u64)) -> Result<bool, Cut> {
        let interval = Interval::new(CacheVersion(low), CacheVersion(high));
        let interval = interval.ok_or_else(|| Cut::new("coverage"))?;
        let Store {
            client, fencing, ..
        } = &mut self.store;
        match fencing.cover_page(client, &[(*key, interval)]) {
            Ok(Progress::Done) => {
                self.counts.page_commits += 1;
                Ok(true)
            }
            Ok(Progress::Unresolved) => Ok(false),
            Err(withdraw) => Err(Cut::new(format!("coverage {withdraw:?}"))),
        }
    }

    #[cfg(test)]
    pub(crate) fn store(&self) -> Shared {
        self.store.shared.clone()
    }
    pub(crate) fn lends<D: Disk>(&self, volume: &mut RigVolume<'_, '_, D>) {
        let (record, session) = (self.record(), volume.tenure().get());
        volume.lend_ahead(!inherited(record, session));
        volume.certify_to(certain_end(record, session));
    }
}

impl Journal {
    /// The slots and the delta blocks of a journal over `keys` keys: four blocks a key, at most `most`, the kind's region, and at least the plan's least.
    pub(crate) fn laid(keys: u64, most: u64) -> Option<(u64, u64)> {
        use crate::host::plan::{CHANGES_A_KEY, JOURNAL_MIN};
        let blocks = keys.saturating_mul(CHANGES_A_KEY);
        Some((SLOTS, blocks.min(most).max(JOURNAL_MIN)))
    }

    pub(crate) fn regions() -> std::ops::RangeInclusive<u64> {
        use crate::bind::DeviceKind;
        use crate::failover::records::MAX_ROOT_UNIT;
        use crate::host::plan::JOURNAL_MIN;
        let rounded = MAX_ROOT_UNIT / crate::storage::IO_UNIT as u64 - 1;
        let listed = [DeviceKind::Ebs, DeviceKind::Nvme, DeviceKind::Hdd];
        let most = listed.map(AttachShape::delta_region).into_iter().max();
        JOURNAL_MIN + rounded..=most.unwrap_or(JOURNAL_MIN) + rounded
    }

    pub(crate) fn share(
        recovery: &crate::storage::RecoveryLimits,
        (slots, payload): (usize, usize),
        paced: (u32, u64),
    ) -> Result<Option<crate::storage::HostShare>, String> {
        if paced.0 == 0 {
            return Ok(None);
        }
        let owners = u8::try_from(recovery.io.owners).map_err(|error| error.to_string())?;
        crate::host::plan::recovery(recovery.cpus, slots, payload, paced, owners)
            .map(|limits| Some(limits.io))
    }

    /// The bounds and the pace of a pass are those of the attached device's kind. A driver that states no facts
    /// takes those of an EBS volume.
    pub(crate) fn planned(
        layout: Layout,
        storage: &Storage<TestPlatform>,
        facts: Option<&crate::storage::AttachFacts>,
    ) -> Option<Planned> {
        use crate::host::plan::{SUFFIX, capture, suffix_bounds};
        let region = delta_blocks(&layout);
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
        let kind = facts.map_or(AttachShape::UNMAPPED, |facts| facts.kind);
        let aged = (flush_ns, AttachShape::suffix_rest_ns(kind));
        let kept = (
            AttachShape::suffix_uncertified(kind),
            AttachShape::suffix_queue(kind),
            AttachShape::suffix_gathered(kind),
        );
        let capture = capture(storage.pool().records().len(), pass);
        Some((layout, suffix_bounds(aged, kept, region), capture))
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
            if self.beside.is_some() {
                self.beside(volume, false)?;
                (since, polls) = (std::time::Instant::now(), 0);
                admit()?;
                super::super::owner::idle(rig, volume, &mut out);
                continue;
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
        (layout, stored): (Layout, Option<&Stored>),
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
        #[cfg(test)]
        if let Some(entries) = self.cut {
            let named = self.record().checkpoint;
            let named = named.ok_or_else(|| Cut::new("journal: the store names no checkpoint"))?;
            return Ok(crate::storage::warm_cycle::Captured { named, entries });
        }
        self.drained(rig, volume, admit)?;
        let mut now = || crate::storage::Platform::now_ticks(&storage.platform);
        let ended = self.stopped(rig, volume, (&mut now, admit))?;
        if !matches!(ended, Some(Ended::Published { .. })) {
            return Err(Cut::new(format!(
                "journal-stop: the last pass ended {ended:?}"
            )));
        }
        self.drained(rig, volume, admit)?;
        let named = self.record().checkpoint;
        let named = named.ok_or_else(|| Cut::new("journal: the store names no checkpoint"))?;
        Ok(crate::storage::warm_cycle::Captured {
            named,
            entries: Self::members(storage),
        })
    }

    pub(crate) fn blocks(&self, storage: &Storage<TestPlatform>) -> Option<u64> {
        let read = storage.with_suffix(|log| log.durable().saturating_sub(log.recorded().start));
        read.ok()
    }

    pub(crate) fn region(&self) -> u64 {
        delta_blocks(self.store.possible.layout())
    }
}
