//! One shard through two years of its owner's life: a restart a week, a takeover a month and a flip a quarter, over
//! the simulated device and store, with keys that come and go between the events. Each start is judged by the
//! ledger of acknowledged changes: a GET of each key that the ledger holds returns its bytes, and a GET of each
//! other key that the shard ever held answers missing with no byte.

use std::collections::{BTreeMap, BTreeSet};

use super::*;
use crate::failover::admission::AdmissionError;
use crate::failover::fresh::{LocalRecords, Refusals};
use crate::failover::poll::Holder;
use crate::failover::reconcile::{Binding, Reconciler, StandbyGate, enroll_standby};
use crate::failover::record::LocalRecord;
use crate::failover::records::{
    CoveragePage, ERA, Host, VolumeId, VolumeRecord, VolumeState, attachment_key,
};
use crate::failover::report::RecoveryStatus;
use crate::failover::restart::{Local, LocalSource};
use crate::failover::single_reach::{HoldRecords, HoldSource};
use crate::failover::takeover::tests::{
    GENERATED, bound_record, fence_owner, holder_on, instance_of, rewrite,
};
use crate::host::Inputs;
use crate::host::duties::Records;
use crate::host::fencer_tests::{fencer_of, shared_table};
use crate::host::recover::{Role, Sources, recover};
use crate::host::recover_tests::reached_over;
use crate::host::serve::loop_tests::{ROUND_CAP, staged_by};
use crate::host::serve::tests::host_over;
use crate::host::time_namespace::Source;
use crate::storage::IO_UNIT;
use crate::storage::device::Operation;
use crate::storage::device::sim::{Captured, media};
use crate::storage::gate_fixture::{Control, Ticking, arena_with, bounds_of, limits};
use crate::storage::owner_fixture::try_reserve_version;
use crate::storage::store_tests::{PAGE_CAP, PAGES, client as store_client};
use crate::storage::volume_fixture::MEDIA;
use crate::storage::warm_sim::{regioned, wide_storage};

/// Store requests of one kind of key: their count, their units and their bytes. A read costs one unit for each
/// started 4,096 bytes and a write one for each started 1,024, the rule of `docs/sizing.md`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
struct Sum {
    count: u64,
    units: u64,
    bytes: u64,
}

impl Sum {
    fn add(&mut self, bytes: usize, unit: usize) {
        self.count += 1;
        self.units += bytes.div_ceil(unit).max(1) as u64;
        self.bytes += bytes as u64;
    }

    fn since(self, earlier: Self) -> Self {
        Self {
            count: self.count - earlier.count,
            units: self.units - earlier.units,
            bytes: self.bytes - earlier.bytes,
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
struct Tally {
    page_reads: Sum,
    page_writes: Sum,
    other_reads: Sum,
    other_writes: Sum,
}

impl Tally {
    fn since(self, earlier: Self) -> Self {
        Self {
            page_reads: self.page_reads.since(earlier.page_reads),
            page_writes: self.page_writes.since(earlier.page_writes),
            other_reads: self.other_reads.since(earlier.other_reads),
            other_writes: self.other_writes.since(earlier.other_writes),
        }
    }
}

/// A store that counts what passes through it.
#[derive(Clone)]
struct Tallied {
    inner: Shared,
    tally: Rc<Cell<Tally>>,
    faults: Rc<RefCell<Option<Choices>>>,
}

impl Tallied {
    fn over(inner: &Shared) -> Self {
        Self {
            inner: inner.clone(),
            tally: Rc::default(),
            faults: Rc::default(),
        }
    }

    fn arm(&self, of: &[Arm]) {
        if let Some(faults) = self.faults.borrow_mut().as_mut()
            && faults.next(6) == 0
        {
            self.inner
                .schedule(of[faults.next(of.len() as u64) as usize]);
        }
    }
}

impl Store for Tallied {
    fn read(&mut self, key: &Key) -> Result<Option<Item>, Unavailable> {
        self.arm(&[Arm::Unavailable, Arm::Unsent]);
        let read = self.inner.read(key);
        let bytes = (read.as_ref().ok())
            .and_then(Option::as_ref)
            .map_or(0, |item| item.value.len());
        let mut tally = self.tally.get();
        match key {
            Key::Page(..) => tally.page_reads.add(bytes, 4096),
            _ => tally.other_reads.add(bytes, 4096),
        }
        self.tally.set(tally);
        read
    }

    fn write(&mut self, key: &Key, write: &Write) -> Outcome {
        let bytes = match write {
            Write::Create(value) | Write::Exact { value, .. } => value.len(),
        };
        let mut tally = self.tally.get();
        match key {
            Key::Page(..) => tally.page_writes.add(bytes, 1024),
            _ => tally.other_writes.add(bytes, 1024),
        }
        self.tally.set(tally);
        self.arm(&[
            Arm::Timeout { commit: true },
            Arm::Timeout { commit: false },
            Arm::Failure { commit: true },
            Arm::Failure { commit: false },
            Arm::Throttled { commit: true },
            Arm::Throttled { commit: false },
            Arm::Unavailable,
            Arm::Unsent,
            Arm::Delay,
            Arm::Hold,
            Arm::Duplicate,
        ]);
        self.inner.write(key, write)
    }

    fn namespace(&self) -> crate::failover::records::Namespace {
        self.inner.namespace()
    }
}

/// A host's local record of one attach, which stands once the fresh acquisition or the enrollment persisted it.
#[derive(Clone)]
struct Kept {
    record: LocalRecord,
    stands: Rc<Cell<bool>>,
}

impl Kept {
    fn of(host: Host, volume: VolumeId, seq: u32) -> Self {
        let key = attachment_key(seq).expect("an attach entry has a key");
        let exhid = (host.get() % 251) as u8 + 1;
        Self {
            record: bound_record(instance_of(host), volume, key.encode(), exhid),
            stands: Rc::default(),
        }
    }
}

impl LocalRecords for Kept {
    fn persist(
        &mut self,
        holder: &Holder,
        _: u32,
        key: crate::failover::identity::Key,
    ) -> Result<LocalRecord, AdmissionError> {
        if self.record.binding().volume != holder.volume.as_str() {
            return Err(AdmissionError::Binding);
        }
        if self.record.pair().key != key {
            return Err(AdmissionError::Key);
        }
        self.stands.set(true);
        Ok(self.record.clone())
    }

    fn retain_refusal(&mut self, record: &LocalRecord) -> Result<(), AdmissionError> {
        panic!("a refusal was retained for {record:?}")
    }
}

impl LocalSource for Kept {
    fn local(&self) -> Result<LocalRecord, Local> {
        match self.stands.get() {
            true => Ok(self.record.clone()),
            false => Err(Local::Absent),
        }
    }
}

impl HoldSource for Kept {
    fn held(&self, _: &LocalRecord) -> Result<bool, Local> {
        Ok(false)
    }

    fn release_held(&self, _: &LocalRecord) -> Result<(), AdmissionError> {
        Ok(())
    }
}

impl HoldRecords for Kept {
    fn hold(&mut self, _: &LocalRecord) -> Result<(), AdmissionError> {
        Ok(())
    }

    fn release_hold(&mut self, _: &LocalRecord) -> Result<(), AdmissionError> {
        Ok(())
    }
}

fn host_of(n: u64) -> Host {
    let first = crate::failover::restart::tests::host().get();
    Host::new(first + GENERATED + n).expect("a generated host has a number")
}

fn volume_of(n: u64) -> VolumeId {
    VolumeId::new(&format!("vol-{:017x}", 0xc0_0000 + n)).expect("a volume id")
}

fn holder(volume: VolumeId, host: Host) -> Holder {
    holder_on(volume, host, instance_of(host))
}

/// The shard's store records, its volume, the reservation table, and the host that owns it.
struct World {
    store: Shared,
    media: Media,
    registry: Control,
    volume: VolumeId,
    host: Host,
    kept: Kept,
    named: Option<(Host, Kept)>,
    hosts: u64,
    volumes: u64,
}

impl World {
    /// A shard of the pages that [`PAGES`] and [`PAGE_CAP`] state, created for its first owner on a blank volume.
    fn first() -> Self {
        let (host, volume) = (host_of(0), volume_of(0));
        let store = Shared::new();
        let record = ShardRecord {
            active: volume,
            owner: host,
            spare: None,
            ..crate::storage::store_tests::record()
        };
        crate::storage::store_tests::seed_shard(&store, record);
        let world = Self {
            store,
            media: media(MEDIA),
            registry: shared_table(Vec::new()),
            volume,
            host,
            kept: Kept::of(host, volume, 0),
            named: None,
            hosts: 1,
            volumes: 1,
        };
        world.provision(volume);
        world
    }

    /// The record of a blank volume with the owner's host as its first attach, as the reconciler leaves it.
    fn provision(&self, volume: VolumeId) {
        let mut record = VolumeRecord {
            volume,
            layout: layout(),
            ..crate::failover::poll_tests::volume(VolumeState::Active, self.host)
        };
        for event in &mut record.events {
            event.instance = Some(instance_of(event.host));
        }
        let created = store_client(&self.store).create(Key::Volume(volume), record);
        created.expect("the volume's record is new");
    }

    fn shard_record(&self) -> ShardRecord {
        crate::failover::restart::tests::shard_now(&self.store)
    }

    fn volume_record(&self) -> VolumeRecord {
        store_client(&self.store)
            .read::<VolumeRecord>(Key::Volume(self.volume))
            .expect("the volume's record reads")
            .into_value()
    }

    fn pages(&self) -> Vec<CoveragePage> {
        let held = self.store.0.borrow();
        (0..self.shard_record_in(&held).pages.get())
            .map(|page| {
                let item = held.current(&Key::Page(shard(), page));
                CoveragePage::decode(&item.expect("the page stands").value).expect("a page decodes")
            })
            .collect()
    }

    fn shard_record_in(&self, held: &crate::storage::store::sim::SimStore) -> ShardRecord {
        let item = held.current(&Key::Shard(shard()));
        ShardRecord::decode(&item.expect("the shard's record stands").value)
            .expect("the shard's record decodes")
    }

    /// Takes the shard over: a new host attaches and enrolls as the standby, the owner's attach ends and is
    /// marked, and the standby takes the shard over.
    fn take_over(&mut self) -> Tally {
        self.name_standby();
        let (host, kept) = self.named.take().expect("a named standby");
        fence_owner(&self.store);
        let pair = kept.record.pair();
        let (disk, _control) = host_over(&self.registry, &self.media, pair);
        let arena = arena_with(16, 9);
        let clock = Ticking::default();
        let mut fencer = fencer_of(disk, pair, &arena, &clock);
        let tallied = Tallied::over(&self.store);
        let mut client = Client::open(tallied.clone(), MemLog::default()).unwrap();
        let target = crate::failover::retire::Target::of(&self.shard_record());
        crate::failover::takeover::tests::takeover_on(target, self.volume, host)
            .run(&mut client, &kept, &mut fencer)
            .expect("the standby takes the shard over");
        (self.host, self.kept) = (host, kept);
        tallied.tally.get()
    }

    fn name_standby(&mut self) {
        if self.named.is_none() {
            let host = host_of(self.hosts);
            self.hosts += 1;
            self.shed();
            self.named = Some((host, self.enroll(host)));
        }
    }

    /// Takes the entries of the hosts displaced longest ago off a record near its bound, as the reconciler sheds gone
    /// entries. A pair that the record still holds keeps its host's entries.
    fn shed(&self) {
        let key = Key::Volume(self.volume);
        let item = self
            .store
            .0
            .borrow()
            .current(&key)
            .cloned()
            .expect("the record stands");
        let mut record = VolumeRecord::decode(&item.value).expect("the record decodes");
        while record.events.len() > 11 {
            let paired = |host: Host| record.pairs.iter().any(|pair| pair.host == host);
            let gone = (record.events.iter()).map(|event| event.host);
            let mut gone = gone;
            let gone = gone.find(|&host| host != self.host && !paired(host));
            let Some(gone) = gone else { break };
            record.events.retain(|event| event.host != gone);
        }
        let write = Write::Exact {
            expect: item.version,
            value: record.encode(),
        };
        let written = self.store.clone().write(&key, &write);
        assert!(matches!(written, Outcome::Committed(_)), "{written:?}");
    }

    /// The attach, the enrollment and the designation of `host`. The designation is the record's raw write.
    fn enroll(&self, host: Host) -> Kept {
        let gate = StandbyGate::qualified();
        let bounds = bounds_of(limits());
        let as_reconciler = crate::storage::store::sim::AsReconciler(self.store.clone());
        let client = Client::open(as_reconciler, MemLog::default()).unwrap();
        let listing = [instance_of(self.host).as_str().to_owned()];
        let binding = Binding {
            instance: instance_of(host),
            unbound: &[],
            listing: Some(&listing),
            stated: &[],
        };
        Reconciler::new(client)
            .record_standby(&gate, shard(), self.volume, host, ERA, &bounds, &binding)
            .expect("the volume's record takes the attach");
        let seq = (self.volume_record().live(host)).expect("the attach stands");
        let mut kept = Kept::of(host, self.volume, seq);
        let own = holder(self.volume, host);
        let mut client = store_client(&self.store);
        enroll_standby(&gate, shard(), &own, &bounds, &mut client, |key| {
            kept.persist(&own, 0, key)
        })
        .expect("the standby enrolls its pair");
        rewrite(&self.store, |record| ShardRecord {
            standby: Some(host),
            ..record
        });
        kept
    }

    /// Flips the shard: its next generation on a blank volume, under the same host.
    fn flip(&mut self) {
        let volume = volume_of(self.volumes);
        self.volumes += 1;
        self.provision(volume);
        let spare = Some((volume, self.host));
        rewrite(&self.store, |record| ShardRecord { spare, ..record });
        rewrite(&self.store, |record| {
            crate::failover::flip::flipped(&record).expect("the shard flips to its spare")
        });
        self.volume = volume;
        self.media = media(MEDIA);
        self.registry = shared_table(Vec::new());
        self.kept = Kept::of(self.host, volume, 0);
        self.named = None;
    }
}

/// The storage key of the `id`th key: its first eight bytes, which place its coverage page, are spread evenly.
fn key_of(id: u64) -> [u8; 32] {
    let mut mixed = id.wrapping_add(0x9e37_79b9_7f4a_7c15);
    mixed = (mixed ^ (mixed >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
    mixed = (mixed ^ (mixed >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
    mixed ^= mixed >> 31;
    let mut key = [0x6b; 32];
    key[..8].copy_from_slice(&mixed.to_le_bytes());
    key[8..16].copy_from_slice(&id.to_le_bytes());
    key
}

/// The body lengths that a fill draws from: objects of one to four units.
const BODIES: [usize; 4] = [40, 6_000, 10_000, 14_000];

const LARGE: [usize; 6] = [40, 6_000, 14_000, 60_000, 120_000, 250_000];

fn payload_of(id: u64, version: u64, body: usize) -> Vec<u8> {
    let mut payload = key_of(id)[..4].to_vec();
    payload.extend(
        (0..body as u64).map(|at| (at ^ id.wrapping_mul(31) ^ version.wrapping_mul(131)) as u8),
    );
    payload[4..12].copy_from_slice(&version.to_le_bytes());
    payload
}

#[derive(Clone, Debug, Default)]
struct Held {
    object: Option<(u64, Vec<u8>)>,
    /// The version intervals of the key's acknowledged invalidations.
    spans: Vec<(u64, u64)>,
    loose: Vec<(u64, u64)>,
    maybe: Vec<Option<(u64, Vec<u8>)>>,
}

/// The intervals that `INTERVALS` in `host/plan.rs` lets one key hold on its page.
const INTERVALS: usize = 4;

impl Held {
    fn covers(&self, version: u64) -> bool {
        (self.spans.iter()).any(|&(low, high)| (low..=high).contains(&version))
    }

    /// Whether the page may hold the key's hull: more intervals than a key keeps apart, with `version` between the
    /// lowest and the highest bound.
    fn hulled(&self, version: u64) -> bool {
        let mut spans = [&self.spans[..], &self.loose[..]].concat();
        spans.sort_unstable();
        let mut apart: Vec<(u64, u64)> = Vec::new();
        for (low, high) in spans {
            match apart.last_mut() {
                Some(last) if low <= last.1 => last.1 = last.1.max(high),
                _ => apart.push((low, high)),
            }
        }
        let (Some(first), Some(last)) = (apart.first(), apart.last()) else {
            return false;
        };
        apart.len() > INTERVALS && (first.0..=last.1).contains(&version)
    }
}

/// What the shard's clients were acknowledged, for each key that a change ever named.
#[derive(Clone, Default)]
struct Ledger {
    keys: BTreeMap<u64, Held>,
    /// The pages that the store holds saturated.
    saturated: BTreeSet<u16>,
    /// A tenure ended over a record that names no checkpoint, and no sweep read what the next start kept.
    unrecorded: bool,
    trail: BTreeMap<u64, Vec<Object>>,
    swept: bool,
    /// The evictions that the shard's tenures counted, and the misses that they stand for.
    evicted: u64,
    evicted_before: u64,
    unexplained: u64,
    named: u64,
    version: u64,
    fills: u64,
    replacements: u64,
    invalidations: u64,
    returns: u64,
    narrow: u64,
    stale: u64,
    unfilled: u64,
}

impl Ledger {
    /// The flip leaves the shard's objects behind on the displaced volume.
    fn emptied(&mut self) {
        for held in self.keys.values_mut() {
            held.object = None;
        }
    }

    fn note(&mut self, id: u64, state: Object) {
        let stood = self.keys.get(&id).and_then(|held| held.object.clone());
        self.trail
            .entry(id)
            .or_insert_with(|| vec![stood])
            .push(state);
    }

    fn cut_short(&mut self) {
        for (id, mut states) in std::mem::take(&mut self.trail) {
            let held = self.keys.entry(id).or_default();
            states.push(None);
            states.retain(|state| {
                state
                    .as_ref()
                    .is_none_or(|(version, _)| !held.covers(*version))
            });
            held.maybe = states;
        }
    }

    fn fill_pages(&mut self, world: &World) {
        let pages = (0..).zip(world.pages());
        self.saturated
            .extend(pages.filter(|(_, page)| page.saturated).map(|(at, _)| at));
    }

    fn page(id: u64) -> u16 {
        let pages = std::num::NonZeroU16::new(PAGES.get()).expect("a shard has pages");
        crate::storage::page_coverage::page_of(&key_of(id), pages)
    }

    /// Whether the owner may refuse `version` of the key, or drop it at a start, by its page alone or for want of a
    /// checkpoint.
    fn weak(&self, id: u64, version: u64) -> bool {
        self.unrecorded
            || self.saturated.contains(&Self::page(id))
            || self.keys.get(&id).is_some_and(|held| held.hulled(version))
    }

    fn objects(&self) -> Vec<u64> {
        let with = |(id, held): (&u64, &Held)| held.object.is_some().then_some(*id);
        self.keys.iter().filter_map(with).collect()
    }

    fn covered(&self) -> Vec<u64> {
        let with = |(id, held): (&u64, &Held)| (!held.spans.is_empty()).then_some(*id);
        self.keys.iter().filter_map(with).collect()
    }
}

#[derive(Clone, Debug)]
enum Change {
    Fill(u64, u64, Vec<u8>),
    /// A fill of a version that an acknowledged invalidation covers.
    Stale(u64, u64, Vec<u8>),
    Invalidate(u64, u64, u64),
}

/// The shape of one week: its changes, the count of objects that the shard keeps, and how its owner captures.
#[derive(Clone, Copy, Debug)]
struct Week {
    changes: u64,
    keeps: usize,
    policy_ns: u64,
    flush_ns: u64,
    /// The week ends once the store's record certifies the log's durable end.
    certified: bool,
    /// The objects outrun the volume's slots, so the owner evicts.
    evicts: bool,
    large: bool,
    /// The changes under way at one time.
    wide: usize,
    /// The week asks no GET and ends behind its last change.
    brief: bool,
    /// The duties publish no checkpoint ahead of the policy and of a due publication.
    held_back: bool,
    /// The keys that fills draw from once each was filled, where the count is bounded.
    pool: Option<u64>,
    faults: Option<u64>,
    rolls: bool,
}

const WEEK: Week = Week {
    changes: 40,
    keeps: 32,
    policy_ns: 40_000_000,
    flush_ns: 1,
    certified: false,
    evicts: false,
    wide: 1,
    brief: false,
    held_back: false,
    pool: None,
    faults: None,
    rolls: false,
    large: false,
};

fn picked(choices: &mut Choices, from: &[u64]) -> u64 {
    from[choices.next(from.len() as u64) as usize]
}

fn drawn(ledger: &mut Ledger, choices: &mut Choices, week: &Week) -> Change {
    let (objects, covered) = (ledger.objects(), ledger.covered());
    ledger.version += 1;
    let version = ledger.version;
    let full = objects.len() >= week.keeps;
    let lot = choices.next(100);
    let bodies = if week.large { &LARGE[..] } else { &BODIES[..] };
    let body = bodies[choices.next(bodies.len() as u64) as usize];
    let fill = |id| Change::Fill(id, version, payload_of(id, version, body));
    if lot < 8 && !covered.is_empty() {
        let id = picked(choices, &covered);
        let spans = &ledger.keys[&id].spans;
        let (low, high) = spans[choices.next(spans.len() as u64) as usize];
        let stale = high - choices.next(high - low + 1);
        return Change::Stale(id, stale, payload_of(id, stale, body));
    }
    if lot < 14 && !objects.is_empty() {
        let id = picked(choices, &objects);
        let (at, _) = ledger.keys[&id].object.as_ref().expect("an object stands");
        let high = choices.next(*at);
        return Change::Invalidate(id, high - choices.next(high + 1), high);
    }
    if lot < 18 && !covered.is_empty() {
        let id = picked(choices, &covered);
        return Change::Invalidate(id, version - choices.next(version.min(64)), version);
    }
    if full && choices.next(3) > 0 {
        let id = picked(choices, &objects);
        let (at, _) = ledger.keys[&id].object.as_ref().expect("an object stands");
        let low = [0, *at][choices.next(2) as usize];
        return Change::Invalidate(id, low, version);
    }
    if full {
        return fill(picked(choices, &objects));
    }
    if lot < 26 && !covered.is_empty() {
        return fill(picked(choices, &covered));
    }
    if let Some(pool) = week.pool
        && ledger.named >= pool
    {
        let idle = |id: &u64| ledger.keys.get(id).is_none_or(|held| held.object.is_none());
        let idle: Vec<u64> = (1..=pool).filter(idle).collect();
        return fill(picked(choices, &idle));
    }
    ledger.named += 1;
    fill(ledger.named)
}

/// What one start and the week behind it measured.
#[derive(Clone, Debug, Default)]
struct Row {
    recovered: Tally,
    /// The host's time from the start's first step to `Live`.
    live_host_us: u64,
    opened: Tally,
    live_us: u64,
    opened_us: u64,
    reads: Sum,
    writes: Sum,
    warm: bool,
    reason: String,
    installed: u64,
    omitted: u64,
    superseded: u64,
    hits: BTreeSet<u64>,
    dropped: usize,
    swept: usize,
    lost: usize,
    wrong: Vec<String>,
    units: usize,
    free: usize,
    waste: usize,
    slots_free: usize,
    runs: Vec<(u64, u64)>,
    publications: u64,
    covers: u64,
    cover_us: u64,
    cover_worst_us: u64,
    cover_store: Tally,
    refused: BTreeMap<String, u64>,
    turns: u64,
    /// The first acknowledged change behind the open, and the turns ahead of it on which the log stood closed.
    first_us: u64,
    closed_turns: u64,
    bounded: bool,
    /// GETs that answered missing beside a fill of their key.
    beside: u64,
    /// Hits of an object on a page that the store holds saturated.
    beyond: u64,
    /// The misses of a standing object that a GET beside the changes answered, with the versions it held.
    passing: Vec<(u64, Vec<u64>)>,
    apart: u64,
    /// Keys whose fill a full page refused over a standing object, and the hits of those objects at the week's end.
    refused_over: BTreeSet<u64>,
    outlived: u64,
    evicted: u64,
    exit: String,
}

fn units_of(payload: &[u8]) -> usize {
    (payload.len() + 512).div_ceil(IO_UNIT)
}

/// Runs one start of the shard's owner and the week of changes behind it. The week's first round sends a GET of
/// each key that the shard ever held, in key order, four at a time, and its changes wait until each is answered.
fn week(
    world: &World,
    ledger: &mut Ledger,
    choices: &mut Choices,
    week: Week,
) -> Result<Row, String> {
    let role = match world.kept.stands.get() {
        true => Role::Restart,
        false => Role::Fresh,
    };
    let tallied = Tallied::over(&world.store);
    let (pair, shared) = (world.kept.record.pair(), world.store.clone());
    let own = holder(world.volume, world.host);
    let began = std::time::Instant::now();
    let (through, kept) = (tallied.clone(), world.kept.clone());
    let listed = [Some(world.host), world.shard_record().standby];
    let listed = listed
        .into_iter()
        .flatten()
        .map(|host| instance_of(host).as_str().to_owned());
    let listed: Vec<String> = listed.collect();
    crate::sim::unwind::caught(|| {
        staged_by(
            (world.registry.clone(), pair, role == Role::Fresh),
            (world.store.clone(), world.media.clone()),
            (wide_storage, 0),
            move |disk, arena, clock, serving| {
                let bounds = bounds_of(limits());
                let inputs = Inputs::new(shard(), own, bounds, limits(), 4).unwrap();
                let mut client = Client::open(through, MemLog::default()).unwrap();
                let mut local = kept;
                let mut attempts = RecoveryStatus::NO_ATTEMPT;
                crate::host::recover_tests::tenure(recover(
                    (&HostGate::qualified(), &Source::INITIAL),
                    (role, reached_over(&shared)),
                    (&inputs, &[]),
                    Sources {
                        client: &mut client,
                        local: &mut local,
                        plane: &mut crate::failover::fresh::tests::plane_of(&own),
                        refusals: &mut Refusals::default(),
                    },
                    fencer_of(disk, pair, arena, clock),
                    serving,
                    (&mut attempts, 0),
                ))
            },
            |stage| served(stage, (tallied, own, listed, began), ledger, choices, week),
        )
    })
    .unwrap_or_else(|panic| Err(format!("panicked at {panic}")))
}

fn started(stage: &Stage<'_>, tallied: &Tallied) -> Row {
    let mut row = Row {
        recovered: tallied.tally.get(),
        live_us: stage.rounds.now.get(),
        ..Row::default()
    };
    for event in stage.rounds.control.capture().events {
        if let Captured::Submitted {
            operation, device, ..
        } = event
        {
            match operation {
                Operation::Read => row.reads.add(device.byte_len() as usize, IO_UNIT),
                Operation::Write => row.writes.add(device.byte_len() as usize, IO_UNIT),
            }
        }
    }
    let owner = stage.owner.as_ref().expect("a Live stage holds its owner");
    let warm = owner.recovery_report().warm;
    row.warm = owner.warm_committed();
    row.reason = owner.open_reason().to_string();
    (row.installed, row.omitted, row.superseded) =
        (warm.installed, warm.omitted, warm.slot_superseded);
    row
}

type Object = Option<(u64, Vec<u8>)>;

/// A GET under way, with each state that its key held since the GET was sent.
struct Get {
    id: u64,
    request: RequestId,
    bytes: Vec<u8>,
    states: Vec<Object>,
    /// A fill of the key was under way beside the GET.
    beside: bool,
}

/// The GETs of a client: the keys that a sweep still asks, in order, and the GETs under way.
#[derive(Default)]
struct Gets {
    ids: Vec<u64>,
    sent: usize,
    pending: Vec<Get>,
    /// The week's changes are under way.
    changing: bool,
    /// The keys of the fills under way.
    filling: Vec<u64>,
    /// The keys of the invalidations held toward their acknowledgment.
    covering: Vec<u64>,
}

impl Gets {
    fn sweep(&mut self, ledger: &Ledger) {
        (self.ids, self.sent) = (ledger.keys.keys().copied().collect(), 0);
    }

    fn done(&self) -> bool {
        self.sent == self.ids.len() && self.pending.is_empty()
    }

    /// A change of the key's state, for the GETs of the key that are under way.
    fn changed(&mut self, id: u64, state: &Object) {
        for get in self.pending.iter_mut().filter(|get| get.id == id) {
            get.states.push(state.clone());
        }
    }

    /// The keys of the fills under way on this turn.
    fn filled(&mut self, (ids, covering): (Vec<u64>, Vec<u64>)) {
        for get in &mut self.pending {
            get.beside |= ids.contains(&get.id);
        }
        (self.filling, self.covering) = (ids, covering);
    }

    fn send(&mut self, rounds: &Rounds<'_>, ledger: &Ledger, id: u64) -> bool {
        let now = rounds.now.get();
        let sent = (rounds.client.borrow_mut()).get(key_of(id), 1 << 16, 1 << 20, now, 30_000_000);
        let Ok(request) = sent else { return false };
        let state = (ledger.keys.get(&id)).and_then(|held| held.object.clone());
        let mut states = vec![state];
        states
            .extend((ledger.keys.get(&id).into_iter()).flat_map(|held| held.maybe.iter().cloned()));
        states.extend(self.covering.contains(&id).then_some(None));
        self.pending.push(Get {
            id,
            request,
            bytes: Vec::new(),
            states,
            beside: self.filling.contains(&id),
        });
        true
    }

    fn ask(&mut self, rounds: &Rounds<'_>, ledger: &Ledger) {
        while self.pending.len() < 4 && self.sent < self.ids.len() {
            if !self.send(rounds, ledger, self.ids[self.sent]) {
                break;
            }
            self.sent += 1;
        }
    }

    /// Judges each GET that ended: it answers a state that its key held while it ran, with that state's bytes or,
    /// for a key with no object, missing with no byte. An object that its page alone may drop, or that an owner of
    /// a full volume may evict, leaves the ledger.
    fn judge(&mut self, rounds: &Rounds<'_>, ledger: &mut Ledger, week: &Week, row: &mut Row) {
        self.pending.retain_mut(|get| {
            let Some(outcome) = rounds.fetched(get.request, &mut get.bytes) else {
                return true;
            };
            let id = get.id;
            row.swept += 1;
            let bytes = &get.bytes;
            let served = |state: &Object| state.as_ref().is_some_and(|(_, held)| held == bytes);
            if let Some(held) = ledger.keys.get_mut(&id).filter(|held| !held.maybe.is_empty()) {
                let told = match outcome {
                    Fetched::Complete => get.states.iter().find(|state| served(state)).cloned(),
                    Fetched::Missing if bytes.is_empty() => Some(None),
                    _ => None,
                };
                if let Some(told) = told {
                    (held.object, held.maybe) = (told, Vec::new());
                }
            }
            match outcome {
                Fetched::Complete if get.states.iter().any(served) => {
                    let full = ledger.saturated.contains(&Ledger::page(id));
                    row.outlived += u64::from(full && ledger.swept && !self.changing && row.refused_over.contains(&id));
                    row.beyond += u64::from(full && row.hits.insert(id));
                    row.hits.insert(id);
                }
                Fetched::Missing if bytes.is_empty() && get.states.contains(&None) => {}
                Fetched::Missing if bytes.is_empty() && get.beside => row.beside += 1,
                Fetched::Pressure(_) if bytes.is_empty() && get.beside => row.beside += 1,
                Fetched::Missing if bytes.is_empty() && self.changing && !week.evicts => {
                    let version = |state: &Object| state.as_ref().map_or(0, |(version, _)| *version);
                    row.passing.push((id, get.states.iter().map(version).collect()));
                }
                Fetched::Missing if bytes.is_empty() => {
                    row.hits.remove(&id);
                    let version = |state: &Object| state.as_ref().map_or(0, |(version, _)| *version);
                    let last = get.states.last().map_or(0, version);
                    let weak = ledger.weak(id, last) || week.evicts;
                    let evicted = !weak && ledger.unexplained < ledger.evicted;
                    ledger.unexplained += u64::from(evicted);
                    match weak || evicted {
                        true => row.dropped += 1,
                        false => {
                            row.lost += 1;
                            let passed = row.passing.iter().filter(|(of, _)| *of == id).count();
                            row.wrong.push(format!(
                                "key {id} version {last} is lost{}, under {:?}, {passed} misses beside the changes",
                                if ledger.swept { " at the end of its week" } else { " at the start" },
                                ledger.keys[&id].spans
                            ));
                        }
                    }
                    let held = ledger.keys.get_mut(&id).expect("an asked key");
                    if version(&held.object) == last {
                        held.object = None;
                    }
                }
                outcome => row.wrong.push(format!(
                    "key {id}: {outcome:?} with {} bytes, where the key held the versions {:?} under {:?}",
                    bytes.len(),
                    (get.states.iter())
                        .map(|state| state.as_ref().map(|(version, _)| *version))
                        .collect::<Vec<_>>(),
                    ledger.keys[&id].spans
                )),
            }
            false
        });
    }
}

fn lookup(host: Host) -> Option<crate::failover::attachments::InstanceId> {
    Some(instance_of(host))
}

/// The attachment listing of the shard's volume: the instances of the hosts that the listing holds.
struct Attached(VolumeId, Vec<String>);

impl crate::failover::attachments::ControlPlane for Attached {
    fn attachments(
        &mut self,
        volume: &VolumeId,
    ) -> Result<Vec<String>, crate::failover::attachments::Unlisted> {
        assert_eq!(*volume, self.0, "the listing names the own volume");
        Ok(self.1.clone())
    }
}

/// The change under way: its fill's bytes taken, or the time its invalidation was held.
enum Under<'w> {
    Filling(Box<Filling<'w>>),
    Covering(u64),
}

/// How many refusals of one change in a row end the week's changes.
const PATIENCE: u64 = 6_000;

/// The turns that one tenure may take before it reports a stall.
const TURNS: u64 = 200_000;

thread_local! {
    static LAST: Cell<Option<String>> = const { Cell::new(None) };
}

/// A change under way, with its refusals in a row.
struct Flight<'w> {
    change: Change,
    under: Under<'w>,
    refusing: u64,
}

impl Change {
    fn id(&self) -> u64 {
        match self {
            Self::Fill(id, ..) | Self::Stale(id, ..) | Self::Invalidate(id, ..) => *id,
        }
    }
}

/// The keys of the fills and those of the held invalidations among `flights`.
fn under_way(flights: &[Flight<'_>]) -> (Vec<u64>, Vec<u64>) {
    let (mut filling, mut covering) = (Vec::new(), Vec::new());
    for flight in flights {
        match flight.under {
            Under::Filling(_) => filling.push(flight.change.id()),
            Under::Covering(held) if held != 0 => covering.push(flight.change.id()),
            Under::Covering(_) => {}
        }
    }
    (filling, covering)
}

fn served<'w>(
    mut stage: Stage<'w>,
    (tallied, own, listed, began): (Tallied, Holder, Vec<String>, std::time::Instant),
    ledger: &mut Ledger,
    choices: &mut Choices,
    week: Week,
) -> Result<Row, String> {
    let row = RefCell::new(started(&stage, &tallied));
    row.borrow_mut().live_host_us = began.elapsed().as_micros() as u64;
    let client = Client::open(tallied.clone(), MemLog::default()).unwrap();
    let duties = Duties::new(
        (&HostGate::qualified(), StandbyGate::qualified()),
        Lane::inline(client, stage.storage),
        Records {
            holder: own,
            instance: &lookup,
        },
        Some(Plane(Box::new(Attached(own.volume, listed)))),
        wide(),
        crate::host::duties::tests::brisk_periods().with_step(NonZeroU64::new(STEP_US).unwrap()),
    );
    let mut duties = (duties.capturing(policy_every(week.policy_ns), EngineBudget::unlimited()))
        .expect("the policy fits the storage");
    duties.bounds.limits.flush_ns = week.flush_ns;
    duties.margin_only = week.held_back;
    if week.rolls {
        use crate::host::duties::roll_tests::{deadline, least_us};
        duties = duties.rolling(deadline(), least_us());
    }
    *tallied.faults.borrow_mut() = week.faults.map(Choices::of);
    let storage = stage.storage;
    let store = stage.store.clone();
    let asked = RefCell::new(Choices::of(ledger.version ^ 0x5bd1_e995));
    let books = RefCell::new(ledger);
    let gets = RefCell::new(Gets::default());
    if !week.brief {
        gets.borrow_mut().sweep(&books.borrow());
    }
    let (swept, checked, ended) = (Cell::new(false), Cell::new(false), Cell::new(false));
    let recent = RefCell::new(Vec::<u64>::new());
    let mut flights: Vec<Flight<'w>> = Vec::new();
    let mut suspects: Vec<(u64, u64, String)> = Vec::new();
    let (mut made, mut sampled) = (0, false);
    let mut acknowledged: Vec<[u8; 32]> = Vec::new();
    let behind = Cell::new(Tally::default());
    let (ending, _) = stage.serve_until(
        |rounds, _, stop| {
            let (mut gets, mut row) = (gets.borrow_mut(), row.borrow_mut());
            let mut books = books.borrow_mut();
            gets.changing = swept.get() && !ended.get();
            books.swept = swept.get();
            books.evicted = books.evicted_before + storage.maintain_totals().evicted;
            gets.judge(rounds, &mut books, &week, &mut row);
            if rounds.client.borrow().state() == SessionState::Active && !checked.get() {
                gets.ask(rounds, &books);
                let changing = swept.get() && !ended.get();
                if changing && gets.pending.len() < 2 && !books.keys.is_empty() {
                    let mut asked = asked.borrow_mut();
                    let recent = recent.borrow();
                    let id = match asked.next(4) {
                        0 => asked.next(books.named) + 1,
                        _ if recent.is_empty() => 1,
                        _ => picked(&mut asked, &recent),
                    };
                    if books.keys.contains_key(&id) {
                        gets.send(rounds, &books, id);
                    }
                }
            }
            if gets.done() {
                match ended.get() {
                    true => checked.set(true),
                    false => swept.set(true),
                }
            }
            if checked.get() {
                stop.store(true, Ordering::Release);
            }
        },
        |owner, now| {
            let exit = duties.turn(owner, now);
            tick_fills(storage, now);
            let mut row = row.borrow_mut();
            row.turns += 1;
            if row.turns > TURNS {
                let position = storage.with_suffix(|log| (log.idle(), log.head(), log.durable()));
                let record = crate::failover::restart::tests::shard_now(&store);
                let stuck: Vec<String> = (flights.iter())
                    .map(|flight| {
                        let Under::Filling(filling) = &flight.under else {
                            return format!("change of {}", flight.change.id());
                        };
                        let progress = filling.as_ref().as_ref().map(|(fill, taken)| {
                            (*taken, owner.fill_progress(fill))
                        });
                        format!("fill of {}: {progress:?}, last {:?}", flight.change.id(), LAST.take())
                    })
                    .collect();
                let stood = (made, stuck, owner.held_invalidations(), position);
                let refused = (row.publications, format!("{:?}", row.refused));
                row.wrong.push(format!(
                    "the tenure stalled at {stood:?}, {:?}, publications and refusals {refused:?}, record {:?} {:?}",
                    duties.open, record.cut, record.ancestry
                ));
                checked.set(true);
                return exit;
            }
            acknowledged.extend(duties.acknowledged().iter().map(|(key, _)| *key));
            row.closed_turns += u64::from(row.opened_us > 0 && row.first_us == 0);
            if duties.open == Open::Opened && row.opened_us == 0 {
                row.opened_us = now;
                row.opened = tallied.tally.get().since(row.recovered);
                behind.set(tallied.tally.get());
            }
            if swept.get() && !sampled {
                sampled = true;
                books.borrow_mut().unrecorded &= week.brief;
                room(storage, &mut row);
                let wrong = returned(&books.borrow(), &row).filter(|_| !week.brief);
                row.wrong.extend(wrong);
            }
            if !swept.get() || duties.open != Open::Opened || ended.get() {
                return exit;
            }
            let (mut books, mut gets) = (books.borrow_mut(), gets.borrow_mut());
            if made + (flights.len() as u64) < week.changes && flights.len() < week.wide {
                let busy: Vec<u64> = flights.iter().map(|flight| flight.change.id()).collect();
                let change = drawn(&mut books, choices, &week);
                if !busy.contains(&change.id()) {
                    let mut recent = recent.borrow_mut();
                    recent.push(change.id());
                    if recent.len() > 8 {
                        recent.remove(0);
                    }
                    let under = match change {
                        Change::Fill(..) | Change::Stale(..) => Under::Filling(Box::default()),
                        Change::Invalidate(..) => Under::Covering(0),
                    };
                    flights.push(Flight {
                        change,
                        under,
                        refusing: 0,
                    });
                }
            }
            gets.filled(under_way(&flights));
            for mut flight in std::mem::take(&mut flights) {
                let settled = match (&flight.change, &mut flight.under) {
                    (
                        Change::Fill(id, version, payload) | Change::Stale(id, version, payload),
                        Under::Filling(filling),
                    ) => {
                        let object = (*id, *version, payload.as_slice());
                        fill_version(owner, storage, filling, object)
                            .map(|filled| filled.map(|()| None))
                    }
                    (Change::Invalidate(id, low, high), Under::Covering(held)) => {
                        let before = *held;
                        let entry = (*id, *low, *high);
                        let took = cover(owner, &mut acknowledged, entry, (held, now));
                        if before == 0 && *held != 0 {
                            gets.changed(*id, &None);
                            books.note(*id, None);
                            let held = books.keys.entry(*id).or_default();
                            held.loose.push((*low, *high));
                        }
                        took.map(|took| took.map(Some))
                    }
                    _ => unreachable!("a change runs its own step"),
                };
                let Some(settled) = settled else {
                    flights.push(flight);
                    continue;
                };
                let refused = settled.as_ref().err().cloned();
                if let Some(refusal) = &refused {
                    *row.refused.entry(refusal.clone()).or_default() += 1;
                    if let Change::Fill(_, _, payload) = &flight.change
                        && refusal == "reserve"
                    {
                        let runs = crate::storage::owner_fixture::free_runs(storage);
                        let longest = runs.iter().map(|run| run.1).max().unwrap_or(0);
                        let free: u64 = runs.iter().map(|run| run.1).sum();
                        let asked = units_of(payload) as u64;
                        row.apart += u64::from(free >= asked && longest < asked);
                    }
                } else if row.first_us == 0 {
                    row.first_us = now;
                }
                if refused.is_none() {
                    let id = flight.change.id();
                    let stood = books.keys.get(&id).and_then(|held| held.object.clone());
                    books.note(id, stood);
                }
                match judged(
                    &mut books,
                    &mut row,
                    (&store, &mut suspects),
                    &flight.change,
                    settled,
                ) {
                    true => {
                        made += 1;
                        if refused.is_none()
                            && let Some(held) = books.keys.get(&flight.change.id())
                        {
                            gets.changed(flight.change.id(), &held.object);
                            let state = held.object.clone();
                            let trail = books.trail.get_mut(&flight.change.id());
                            trail.expect("a noted key").push(state);
                        }
                    }
                    false => {
                        flight.refusing += 1;
                        if let Under::Filling(filling) = &mut flight.under {
                            **filling = None;
                        }
                        let refusals = |(refusal, count): (&String, &u64)| refusal.contains("History").then_some(*count);
                        let history = row.refused.iter().filter_map(refusals).sum::<u64>() > PATIENCE / 2;
                        if flight.refusing <= PATIENCE {
                            flights.push(flight);
                            continue;
                        }
                        made = week.changes;
                        match history {
                            true => row.bounded = true,
                            false => {
                                let refused = format!("{:?}", row.refused);
                                row.wrong.push(format!(
                                    "a change of key {} is refused for good: {:?}",
                                    flight.change.id(),
                                    refused
                                ));
                            }
                        }
                    }
                }
            }
            gets.filled(under_way(&flights));
            row.publications = published_by(&duties);
            let position = storage.with_suffix(|log| (log.idle(), log.durable()));
            let idle = match position {
                Ok((idle, durable)) if week.certified => {
                    let record = crate::failover::restart::tests::shard_now(&store);
                    let end = record
                        .ancestry
                        .as_slice()
                        .last()
                        .map(|suffix| suffix.certified);
                    idle && end.is_none_or(|end| end >= durable)
                }
                Ok((idle, _)) => idle,
                Err(_) => false,
            };
            let settled = storage.with_suffix(|log| log.idle() && log.head() == log.durable());
            if settled == Ok(true) && flights.is_empty() && owner.held_invalidations() == 0 {
                books.trail.clear();
            }
            let over =
                made >= week.changes && flights.is_empty() && owner.held_invalidations() == 0;
            if over && idle {
                for (id, version, refusal) in suspects.drain(..) {
                    match books.weak(id, version) {
                        true => books.unfilled += 1,
                        false => row.wrong.push(format!(
                            "key {id}: version {version} is refused {refusal} under {:?}",
                            books.keys[&id].spans
                        )),
                    }
                }
                if !week.brief {
                    gets.sweep(&books);
                }
                ended.set(true);
            }
            exit
        },
    );
    let mut row = row.into_inner();
    row.exit = format!("{:?}", ending.exit);
    let mut books = books.borrow_mut();
    row.evicted = storage.maintain_totals().evicted;
    books.evicted_before += row.evicted;
    books.evicted = books.evicted_before;
    row.cover_store = tallied.tally.get().since(behind.get());
    if let Err(kept) = &ending.teardown {
        return Err(format!("the teardown kept the owner under {:?}", kept.1));
    }
    match (&ending.exit, week.faults) {
        (Exit::Stopped, _) => {}
        (Exit::Rerun(Rerun::Planned), _) if week.rolls => {
            let under: Vec<u64> = flights.iter().map(|flight| flight.change.id()).collect();
            books.trail.retain(|id, _| under.contains(id));
            books.cut_short();
        }
        (Exit::Rerun(_), Some(_)) => books.cut_short(),
        (exit, _) => return Err(format!("the tenure ended {exit:?}")),
    }
    books.trail.clear();
    Ok(row)
}

/// Judges what a change ended with, and returns whether it is over: acknowledged, or refused as the ledger asks. A
/// refusal of another kind is tried again.
fn judged(
    ledger: &mut Ledger,
    row: &mut Row,
    (store, suspects): (&Shared, &mut Vec<(u64, u64, String)>),
    change: &Change,
    settled: Result<Option<u64>, String>,
) -> bool {
    let covering = |refusal: &str| refusal.contains("Superseded") || refusal.contains("Revoked");
    match (change, settled) {
        (Change::Fill(id, version, payload), Ok(_)) => {
            let held = ledger.keys.entry(*id).or_default();
            if held.covers(*version) || ledger.saturated.contains(&Ledger::page(*id)) {
                row.wrong
                    .push(format!("key {id}: a covered version {version} is admitted"));
            }
            let replaced = held.object.replace((*version, payload.clone())).is_some();
            ledger.returns += u64::from(!replaced && !held.spans.is_empty());
            ledger.replacements += u64::from(replaced);
            ledger.fills += u64::from(!replaced);
            true
        }
        (Change::Fill(id, version, _), Err(refusal)) if covering(&refusal) => {
            let stood = ledger.keys.entry(*id).or_default().object.is_some();
            if stood {
                row.refused_over.insert(*id);
            }
            suspects.push((*id, *version, refusal));
            true
        }
        (Change::Stale(id, version, _), Ok(_)) => {
            row.wrong
                .push(format!("key {id}: a covered version {version} is admitted"));
            true
        }
        (Change::Stale(..), Err(refusal)) if covering(&refusal) => {
            ledger.stale += 1;
            true
        }
        (Change::Invalidate(id, low, high), Ok(took)) => {
            let held = ledger.keys.entry(*id).or_default();
            held.spans.push((*low, *high));
            let ended = |(version, _): &(u64, Vec<u8>)| version <= high;
            ledger.narrow += u64::from(held.object.as_ref().is_some_and(|object| !ended(object)));
            if held.object.as_ref().is_some_and(ended) {
                held.object = None;
            }
            let page = Ledger::page(*id);
            let stored = store.0.borrow().current(&Key::Page(shard(), page)).cloned();
            let stored = CoveragePage::decode(&stored.expect("the page stands").value);
            if stored.expect("a page decodes").saturated {
                ledger.saturated.insert(page);
            }
            ledger.invalidations += 1;
            let took = took.expect("an acknowledged invalidation took time");
            row.covers += 1;
            row.cover_us += took;
            row.cover_worst_us = row.cover_worst_us.max(took);
            true
        }
        (_, Err(_)) => false,
    }
}

fn published_by<S: Store>(duties: &Duties<'_, S, MemLog, TestPlatform>) -> u64 {
    (duties.capture.as_ref()).map_or(0, |capture| capture.published)
}

/// The volume's partition behind a start, ahead of the week's first change.
fn room(storage: &Storage<TestPlatform>, row: &mut Row) {
    let ledger = (storage.pool_report().and_then(|report| report.ledger)).expect("a live pool");
    row.units = ledger.raw.resident + ledger.raw.retired + ledger.raw.reserved;
    (row.free, row.waste) = (ledger.raw.free, ledger.raw.waste);
    row.slots_free = ledger.slots.free;
    row.runs = crate::storage::owner_fixture::free_runs(storage);
}

/// One step of a fill: `None` while it is under way.
fn fill_version<'w>(
    owner: &mut TestOwner<'w>,
    storage: &'w Storage<TestPlatform>,
    filling: &mut Filling<'w>,
    (id, version, payload): (u64, u64, &[u8]),
) -> Option<Result<(), String>> {
    if filling.is_none() {
        let version = CacheVersion(version);
        let fill = try_reserve_version(storage, &key_of(id), version, 4, payload.len() - 4);
        let Some(fill) = fill else {
            return Some(Err("reserve".to_owned()));
        };
        *filling = Some((fill, 0));
    }
    let (fill, taken) = filling.as_mut()?;
    if !owner.fill_progress(fill).is_ready() {
        let mut budget = WorkBudget::with_io(0, usize::MAX, usize::MAX);
        {
            match owner.receive_fill(fill, &payload[*taken..], &mut budget) {
                Ok(more) => *taken += more,
                Err(crate::storage::ReceiveError::Revoked) => {
                    let (fill, _) = filling.take()?;
                    fill.abort();
                    return Some(Err("fill Revoked".to_owned()));
                }
                Err(refusal) => LAST.set(Some(format!("{refusal:?}"))),
            }
        }
        return None;
    }
    let (fill, _) = filling.take()?;
    let mut budget = WorkBudget::new(1024);
    let published = owner.publish_fill(fill, u64::MAX, 2, &mut budget).map(drop);
    Some(published.map_err(|refusal| format!("fill {refusal:?}")))
}

/// One step of an invalidation behind its page: the microseconds from its hold to its acknowledgment once it is
/// acknowledged, and `None` until then.
fn cover(
    owner: &mut TestOwner<'_>,
    acknowledged: &mut Vec<[u8; 32]>,
    (id, low, high): (u64, u64, u64),
    (held, now): (&mut u64, u64),
) -> Option<Result<u64, String>> {
    let key = key_of(id);
    if *held == 0 {
        let interval = Interval::new(CacheVersion(low), CacheVersion(high)).expect("ordered");
        let mut budget = WorkBudget::new(1 << 20);
        return match owner.invalidate_interval(&key, interval, 4, &mut budget) {
            Ok(_) => {
                *held = now;
                None
            }
            Err(refusal) => Some(Err(format!("invalidate {refusal:?}"))),
        };
    }
    let at = acknowledged.iter().position(|taken| *taken == key)?;
    acknowledged.swap_remove(at);
    Some(Ok(now - *held))
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Event {
    First,
    Restart,
    Takeover,
    Flip,
}

/// The events of `weeks` weeks in their order: a restart each week, twelve takeovers and four flips a year.
fn events(weeks: u64, flips: bool) -> Vec<Event> {
    let mut events = vec![Event::First];
    for at in 1..=weeks {
        events.push(Event::Restart);
        if at * 12 / 52 > (at - 1) * 12 / 52 {
            events.push(Event::Takeover);
        }
        if flips && at % 13 == 0 {
            events.push(Event::Flip);
        }
    }
    events
}

/// Sets the pages of the shards that the calling thread creates, until the value drops.
struct Paged(u16, u32);

fn paged(pages: u16, entries: u32) -> Paged {
    let cap = u32::try_from(crate::storage::page_coverage::page_len(entries as usize)).unwrap();
    Paged(PAGES.replace(pages), PAGE_CAP.replace(cap))
}

impl Drop for Paged {
    fn drop(&mut self) {
        PAGES.set(self.0);
        PAGE_CAP.set(self.1);
    }
}

fn entries_of(page: &CoveragePage) -> usize {
    page.entries.len() / crate::storage::page_coverage::ENTRY_LEN
}

const HEAD: &str = "at,event,g,e,chain,record_b,volume_b,events,pairs,entries,fullest,saturated,rec_other_r,rec_other_ru,rec_page_r,rec_page_ru,rec_page_rb,rec_other_w,rec_other_wu,rec_page_w,rec_page_wu,rec_page_wb,open_r,open_w,live_us,opened_us,dev_r,dev_ru,dev_w,dev_wu,warm,installed,omitted,superseded,swept,held,dropped,wrong,units,free,waste,slots_free,free_units,runs,largest,beside,beyond,passing,evicted,apart,refused_over,outlived,pubs,covers,cover_us,cover_worst_us,cover_pages,cover_units,cover_bytes,turns,first_us,closed_turns,bounded,exit,refused";

fn line(at: usize, event: Event, world: &World, row: &Row) -> String {
    use crate::failover::records::Record;
    let (record, volume, pages) = (world.shard_record(), world.volume_record(), world.pages());
    let (rec, open, cover) = (&row.recovered, &row.opened, &row.cover_store);
    let refused: Vec<String> = (row.refused.iter())
        .map(|(refusal, count)| format!("{refusal}:{count}"))
        .collect();
    let cells = [
        at.to_string(),
        format!("{event:?}"),
        record.generation.get().to_string(),
        record.attempts.to_string(),
        record.ancestry.as_slice().len().to_string(),
        record.encode().len().to_string(),
        volume.encode().len().to_string(),
        volume.events.len().to_string(),
        volume.pairs.len().to_string(),
        pages.iter().map(entries_of).sum::<usize>().to_string(),
        pages.iter().map(entries_of).max().unwrap_or(0).to_string(),
        pages
            .iter()
            .filter(|page| page.saturated)
            .count()
            .to_string(),
        rec.other_reads.count.to_string(),
        rec.other_reads.units.to_string(),
        rec.page_reads.count.to_string(),
        rec.page_reads.units.to_string(),
        rec.page_reads.bytes.to_string(),
        rec.other_writes.count.to_string(),
        rec.other_writes.units.to_string(),
        rec.page_writes.count.to_string(),
        rec.page_writes.units.to_string(),
        rec.page_writes.bytes.to_string(),
        (open.other_reads.count + open.page_reads.count).to_string(),
        (open.other_writes.count + open.page_writes.count).to_string(),
        row.live_us.to_string(),
        row.opened_us.to_string(),
        row.reads.count.to_string(),
        row.reads.units.to_string(),
        row.writes.count.to_string(),
        row.writes.units.to_string(),
        row.warm.to_string(),
        row.installed.to_string(),
        row.omitted.to_string(),
        row.superseded.to_string(),
        row.swept.to_string(),
        row.hits.len().to_string(),
        row.dropped.to_string(),
        row.wrong.len().to_string(),
        row.units.to_string(),
        row.free.to_string(),
        row.waste.to_string(),
        row.slots_free.to_string(),
        (row.runs.iter().map(|run| run.1).sum::<u64>()).to_string(),
        row.runs.len().to_string(),
        (row.runs.iter().map(|run| run.1).max().unwrap_or(0)).to_string(),
        row.beside.to_string(),
        row.beyond.to_string(),
        row.passing.len().to_string(),
        row.evicted.to_string(),
        row.apart.to_string(),
        row.refused_over.len().to_string(),
        row.outlived.to_string(),
        row.publications.to_string(),
        row.covers.to_string(),
        row.cover_us.to_string(),
        row.cover_worst_us.to_string(),
        cover.page_writes.count.to_string(),
        cover.page_writes.units.to_string(),
        cover.page_writes.bytes.to_string(),
        row.turns.to_string(),
        row.first_us.to_string(),
        row.closed_turns.to_string(),
        row.bounded.to_string(),
        row.exit.clone(),
        refused.join(";"),
    ];
    cells.join(",")
}

/// The units and the slots that `free` runs and free slots leave to objects, against those the served objects take.
fn returned(ledger: &Ledger, row: &Row) -> Option<String> {
    let payload = crate::storage::warm_sim::SEQUENCE_UNITS;
    let taken = payload - row.runs.iter().map(|run| run.1).sum::<u64>();
    let object = |id: &u64| {
        ledger.keys[id]
            .object
            .as_ref()
            .map(|(_, held)| units_of(held))
    };
    let held: usize = row.hits.iter().filter_map(object).sum();
    let slots = 64 - row.slots_free;
    (taken != held as u64 || slots != row.hits.len()).then(|| {
        format!(
            "{taken} units and {slots} slots are taken where {} served objects take {held}",
            row.hits.len()
        )
    })
}

/// Runs `events` on one shard and returns what broke: a start that failed, a key served against the ledger, and a
/// volume that behind a start holds other units or slots than the served objects take.
fn life(
    seed: u64,
    events: &[Event],
    mut shape: impl FnMut(&mut Choices, usize, Event) -> Week,
    mut disturb: impl FnMut(&World, usize),
) -> (World, Ledger, Vec<String>) {
    ROUND_CAP.set(8_000_000);
    let mut choices = Choices::of(seed);
    let mut ledger = Ledger::default();
    let mut world = World::first();
    let mut broke = Vec::new();
    let mut lines = vec![format!("ROW seed,{HEAD}")];
    for (at, &event) in events.iter().enumerate() {
        match event {
            Event::First | Event::Restart => {}
            Event::Takeover => {
                world.take_over();
            }
            Event::Flip => {
                world.flip();
                ledger.emptied();
            }
        }
        disturb(&world, at);
        let mut shape = shape(&mut choices, at, event);
        if shape.rolls && world.kept.stands.get() {
            world.name_standby();
        }
        shape.brief &= ledger.keys.values().all(|held| held.maybe.is_empty());
        if shape.faults.is_some_and(|seed| seed % 2 == 0) {
            world.store.release();
        }
        ledger.fill_pages(&world);
        match self::week(&world, &mut ledger, &mut choices, shape) {
            Err(failure) => {
                broke.push(format!("start {at} {event:?} under {shape:?}: {failure}"));
                break;
            }
            Ok(row) => {
                ledger.unrecorded |= world.shard_record().checkpoint.is_none();
                world.store.0.borrow_mut().unschedule();
                ledger.fill_pages(&world);
                lines.push(format!("ROW {seed},{}", line(at, event, &world, &row)));
                broke.extend(
                    row.wrong
                        .iter()
                        .map(|wrong| format!("start {at} {event:?}: {wrong}")),
                );
            }
        }
    }
    let Ledger {
        named,
        fills,
        replacements,
        invalidations,
        returns,
        narrow,
        stale,
        unfilled,
        evicted,
        unexplained,
        ..
    } = &ledger;
    lines.push(format!(
        "LIFE seed {seed}: {} starts, {named} keys, {fills} fills of which {returns} returns, {replacements} replacements, {invalidations} invalidations of which {narrow} spared their object, {stale} stale fills refused, {unfilled} fills refused by the page alone, {} objects, {} pages saturated, {evicted} evictions behind {unexplained} misses, broke {}",
        events.len(),
        ledger.objects().len(),
        ledger.saturated.len(),
        broke.len()
    ));
    println!("{}", lines.join("\n"));
    (world, ledger, broke)
}

fn seeds() -> std::ops::RangeInclusive<u64> {
    let named = |name: &str| {
        std::env::var(name)
            .ok()
            .and_then(|value| value.parse().ok())
    };
    named("YEARS_FROM").unwrap_or(1)..=named("YEARS_TO").unwrap_or(1)
}

#[test]
fn outside_a_shard_serves_its_ledger_at_each_start_of_two_years() {
    let _paged = paged(4, 540);
    let _region = regioned(96);
    let (_, _, broke) = life(1, &events(104, true), |_, _, _| WEEK, undisturbed);
    assert!(broke.is_empty(), "{broke:#?}");
}

/// A week whose shape the lot draws.
fn lot(choices: &mut Choices, evicts: bool) -> Week {
    Week {
        changes: [0, 4, 20, 40, 60][choices.next(5) as usize],
        keeps: match evicts {
            true => 1_000,
            false => [8, 24, 40][choices.next(3) as usize],
        },
        policy_ns: [NEVER, 10_000_000, 40_000_000][choices.next(3) as usize],
        flush_ns: [1, 2_000_000, 8_000_000][choices.next(3) as usize],
        certified: choices.next(2) == 0,
        evicts,
        wide: [1, 6][choices.next(2) as usize],
        brief: choices.next(4) == 0,
        held_back: choices.next(2) == 0,
        pool: None,
        faults: None,
        rolls: false,
        large: false,
    }
}

fn lives((evicts, flips): (bool, bool), entries: u32, blocks: u64) {
    let _region = regioned(blocks);
    let mut broke = Vec::new();
    for seed in seeds() {
        let _paged = paged(4, entries);
        let (_, _, wrong) = life(
            seed,
            &events(104, flips),
            |choices, _, _| lot(choices, evicts),
            undisturbed,
        );
        broke.extend(
            wrong
                .into_iter()
                .map(|wrong| format!("seed {seed} {wrong}")),
        );
    }
    assert!(broke.is_empty(), "{broke:#?}");
}

#[test]
fn outside_drawn_weeks_of_two_years_serve_the_ledger() {
    lives((false, true), 2_000, 96);
}

#[test]
fn outside_drawn_weeks_whose_pages_fill_serve_the_ledger() {
    lives((false, true), 200, 96);
}

#[test]
fn outside_drawn_weeks_of_a_full_volume_serve_the_ledger() {
    lives((true, true), 2_000, 96);
}

#[test]
fn outside_drawn_weeks_over_a_short_log_serve_the_ledger() {
    lives((false, true), 2_000, 24);
}

/// Runs a first start, a week, `starts` starts of shape `between` and `behind` weeks, and returns that life.
fn starts_in_a_row(starts: usize, between: Week, behind: usize) -> (World, Ledger, Vec<String>) {
    let events: Vec<Event> = std::iter::once(Event::First)
        .chain(std::iter::repeat_n(Event::Restart, 1 + starts + behind))
        .collect();
    let shape = |_: &mut Choices, at: usize, _: Event| match at {
        0 | 1 => WEEK,
        at if at < 2 + starts => between,
        _ => WEEK,
    };
    life(1, &events, shape, undisturbed)
}

/// Four restarts in a row that end behind one change each, with no checkpoint published between them, fill the
/// record's ancestry. The next tenure serves its ledger with its log closed, publishes, and takes changes again.
#[test]
fn outside_the_start_behind_four_with_no_checkpoint_takes_changes_again() {
    let _region = regioned(96);
    let _paged = paged(4, 640);
    let short = Week {
        changes: 1,
        policy_ns: NEVER,
        brief: true,
        held_back: true,
        ..WEEK
    };
    let (_, _, broke) = starts_in_a_row(4, short, 2);
    assert!(broke.is_empty(), "{broke:#?}");
}

/// Eight restarts in a row that end as soon as the log's open settled, with no change of their own.
#[test]
fn outside_the_start_behind_eight_that_ended_at_their_open_takes_changes_again() {
    let _region = regioned(96);
    let _paged = paged(4, 640);
    let short = Week {
        changes: 0,
        policy_ns: NEVER,
        brief: true,
        held_back: true,
        ..WEEK
    };
    let (_, _, broke) = starts_in_a_row(8, short, 2);
    assert!(broke.is_empty(), "{broke:#?}");
}

fn undisturbed(_: &World, _: usize) {}

fn faulted(entries: u32, blocks: u64) {
    let _region = regioned(blocks);
    let mut broke = Vec::new();
    for seed in seeds() {
        let _paged = paged(4, entries);
        let shape = |choices: &mut Choices, _: usize, _: Event| {
            let faults = [None, Some(choices.next(1 << 40))][choices.next(2) as usize];
            Week {
                faults,
                rolls: faults.is_some(),
                ..lot(choices, false)
            }
        };
        let (_, _, wrong) = life(seed, &events(104, true), shape, undisturbed);
        broke.extend(
            wrong
                .into_iter()
                .map(|wrong| format!("seed {seed} {wrong}")),
        );
    }
    assert!(broke.is_empty(), "{broke:#?}");
}

#[test]
fn outside_drawn_weeks_of_large_objects_on_a_full_volume_serve_the_ledger() {
    let _region = regioned(96);
    let mut broke = Vec::new();
    for seed in seeds() {
        let _paged = paged(4, 2_000);
        let shape = |choices: &mut Choices, _: usize, _: Event| Week {
            large: true,
            ..lot(choices, true)
        };
        let (_, _, wrong) = life(seed, &events(104, false), shape, undisturbed);
        broke.extend(
            wrong
                .into_iter()
                .map(|wrong| format!("seed {seed} {wrong}")),
        );
    }
    assert!(broke.is_empty(), "{broke:#?}");
}

fn rolled(entries: u32, blocks: u64) {
    let _region = regioned(blocks);
    let mut broke = Vec::new();
    for seed in seeds() {
        let _paged = paged(4, entries);
        let shape = |choices: &mut Choices, _: usize, _: Event| Week {
            changes: [20, 60, 200][choices.next(3) as usize],
            rolls: true,
            brief: false,
            faults: [None, None, Some(choices.next(1 << 40))][choices.next(3) as usize],
            ..lot(choices, false)
        };
        let (_, _, wrong) = life(seed, &events(104, true), shape, undisturbed);
        broke.extend(
            wrong
                .into_iter()
                .map(|wrong| format!("seed {seed} {wrong}")),
        );
    }
    assert!(broke.is_empty(), "{broke:#?}");
}

#[test]
fn outside_rolled_starts_over_a_full_ancestry_under_store_faults_take_changes_again() {
    let _region = regioned(96);
    let events: Vec<Event> = std::iter::once(Event::First)
        .chain(std::iter::repeat_n(Event::Restart, 180))
        .collect();
    let mut broke = Vec::new();
    for seed in seeds() {
        let _paged = paged(4, 2_000);
        let shape = |choices: &mut Choices, at: usize, _: Event| match at % 6 {
            _ if at < 6 => WEEK,
            1..=4 => Week {
                changes: 1,
                policy_ns: NEVER,
                brief: true,
                held_back: true,
                ..WEEK
            },
            5 => Week {
                rolls: true,
                faults: Some(choices.next(1 << 40)),
                ..WEEK
            },
            _ => WEEK,
        };
        let (_, _, wrong) = life(seed, &events, shape, undisturbed);
        broke.extend(
            wrong
                .into_iter()
                .map(|wrong| format!("seed {seed} {wrong}")),
        );
    }
    assert!(broke.is_empty(), "{broke:#?}");
}

#[test]
fn outside_rolled_weeks_of_two_years_serve_the_ledger() {
    rolled(4_000, 24);
}

#[test]
fn outside_rolled_weeks_whose_pages_fill_serve_the_ledger() {
    rolled(400, 48);
}

#[test]
fn outside_faulted_weeks_of_two_years_serve_the_ledger() {
    faulted(2_000, 96);
}

#[test]
fn outside_faulted_weeks_whose_pages_fill_serve_the_ledger() {
    faulted(200, 96);
}

/// The shard stays on one volume for its two years, through the attaches of 24 standbys.
#[test]
fn outside_drawn_weeks_on_one_volume_serve_the_ledger() {
    lives((false, false), 2_000, 96);
}

/// Restarts in a row over a bounded set of keys, so that the starts alone age the shard: `YEARS_STARTS` of them.
#[test]
fn outside_many_starts_over_a_bounded_set_of_keys_serve_the_ledger() {
    let _region = regioned(96);
    let _paged = paged(4, 640);
    let named = std::env::var("YEARS_STARTS").ok();
    let starts = named.and_then(|value| value.parse().ok()).unwrap_or(400);
    let events: Vec<Event> = std::iter::once(Event::First)
        .chain(std::iter::repeat_n(Event::Restart, starts))
        .collect();
    let mut broke = Vec::new();
    for seed in seeds() {
        let shape = |choices: &mut Choices, _: usize, _: Event| Week {
            pool: Some(100),
            keeps: 32,
            changes: 10,
            ..lot(choices, false)
        };
        let (_, _, wrong) = life(seed, &events, shape, undisturbed);
        broke.extend(
            wrong
                .into_iter()
                .map(|wrong| format!("seed {seed} {wrong}")),
        );
    }
    assert!(broke.is_empty(), "{broke:#?}");
}

/// Returns the failures of a 26-week life in which `disturb` changes the world ahead of start 20.
fn disturbed(disturb: impl Fn(&World)) -> Vec<String> {
    let _region = regioned(96);
    let _paged = paged(4, 640);
    let (_, _, broke) = life(
        1,
        &events(26, false),
        |_, _, _| WEEK,
        |world, at| {
            if at == 20 {
                disturb(world);
            }
        },
    );
    broke
}

#[test]
fn control_a_page_that_loses_its_entries_ahead_of_a_start_fails_the_life() {
    let broke = disturbed(|world| {
        let key = Key::Page(shard(), 1);
        let item = world
            .store
            .0
            .borrow()
            .current(&key)
            .cloned()
            .expect("the page stands");
        let page = CoveragePage::decode(&item.value).expect("a page decodes");
        let write = Write::Exact {
            expect: item.version,
            value: CoveragePage {
                entries: Vec::new(),
                ..page
            }
            .encode(),
        };
        let _ = world.store.clone().write(&key, &write);
    });
    assert!(
        broke.iter().any(|mark| mark.contains("a covered version")),
        "{broke:#?}"
    );
}

#[test]
fn control_a_replay_that_excludes_nothing_fails_the_life() {
    use crate::storage::warm_sim::{REPLAY_PLANT, ReplayPlant};
    REPLAY_PLANT.set(Some(ReplayPlant::NoExclusion));
    let broke = disturbed(|_| {});
    REPLAY_PLANT.set(None);
    assert!(
        broke.iter().any(|mark| mark.contains("Unrestorable")),
        "{broke:#?}"
    );
}

#[test]
fn control_a_replay_that_drops_every_insert_fails_the_life() {
    use crate::storage::warm_sim::{REPLAY_PLANT, ReplayPlant};
    REPLAY_PLANT.set(Some(ReplayPlant::DropInserts));
    let broke = disturbed(|_| {});
    REPLAY_PLANT.set(None);
    assert!(
        broke.iter().any(|mark| mark.contains("is lost")),
        "{broke:#?}"
    );
}

/// A shard of `pages` pages with `entries` entries on each, laid down and not grown: each entry covers the versions
/// up to 1 of a key that no object of the shard has. Returns the shard once its owner filled and published.
fn laid(pages: u16, entries: u32, cap: u32) -> (World, Ledger, Choices) {
    let _paged = paged(pages, cap);
    let (world, mut ledger, mut choices) = (World::first(), Ledger::default(), Choices::of(1));
    let first = Week { keeps: 32, ..WEEK };
    week(&world, &mut ledger, &mut choices, first).expect("the first tenure ends");
    let count = std::num::NonZeroU16::new(pages).expect("a shard has pages");
    let mut laid: Vec<Vec<u8>> = vec![Vec::new(); usize::from(pages)];
    let full = entries as usize * crate::storage::page_coverage::ENTRY_LEN;
    let mut short = if entries == 0 { 0 } else { usize::from(pages) };
    let mut id = 1_u64 << 40;
    while short > 0 {
        let key = key_of(id);
        let page = &mut laid[usize::from(crate::storage::page_coverage::page_of(&key, count))];
        if page.len() < full {
            page.extend(key);
            page.extend(0_u64.to_le_bytes());
            page.extend(1_u64.to_le_bytes());
            short -= usize::from(page.len() == full);
        }
        id += 1;
    }
    for (at, entries) in (0_u16..).zip(laid) {
        let key = Key::Page(shard(), at);
        let item = world
            .store
            .0
            .borrow()
            .current(&key)
            .cloned()
            .expect("the page stands");
        let page = CoveragePage::decode(&item.value).expect("a page decodes");
        let value = CoveragePage {
            entries: [page.entries, entries].concat(),
            ..page
        };
        let write = Write::Exact {
            expect: item.version,
            value: value.encode(),
        };
        let written = world.store.clone().write(&key, &write);
        assert!(matches!(written, Outcome::Committed(_)), "{written:?}");
    }
    (world, ledger, choices)
}

/// The host's time from a restart's first step to `Live`, over pages of a growing count of entries.
#[test]
fn outside_the_time_of_a_start_over_full_pages() {
    ROUND_CAP.set(8_000_000);
    let _region = regioned(96);
    let pages = 430;
    for entries in [0, 233, 2_326, 6_401, 8_500] {
        let _paged = paged(pages, 8_531);
        let (world, mut ledger, mut choices) = laid(pages, entries, 8_531);
        for turn in 0..4 {
            let idle = Week { changes: 1, ..WEEK };
            let row = week(&world, &mut ledger, &mut choices, idle).expect("the start serves");
            println!(
                "START pages {pages} entries {entries} turn {turn} live_host_us {} live_us {} reads {} {} {} writes {} {} {} wrong {:?} cover units {}",
                row.live_host_us,
                row.live_us,
                row.recovered.page_reads.count,
                row.recovered.page_reads.units,
                row.recovered.page_reads.bytes,
                row.recovered.page_writes.count,
                row.recovered.page_writes.units,
                row.recovered.page_writes.bytes,
                row.wrong,
                row.cover_store.page_writes.units
            );
        }
    }
}
