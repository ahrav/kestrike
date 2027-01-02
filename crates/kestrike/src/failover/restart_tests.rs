use super::*;
use crate::failover::assignment_tests::record as local_record;
use crate::failover::attachments::{InstanceId, Peer};
use crate::failover::evidence::Registrant;
use crate::failover::poll_tests::volume as volume_of;
use crate::failover::record::Binding;
use crate::failover::records::{
    ATTEMPTS_MAX, AttachmentEvent, ERA, EventKind, Host, Layout, LayoutRefusal, Modification,
    PastLimit, RecordedPair, VolumeId, VolumeState,
};
use crate::failover::retire::{Admitted, Retirement, Stale};
use crate::failover::takeover::tests::{b_host, b_pair, lineage, rewrite_volume};
use crate::storage::gate_fixture::{ZeroClock, encode_report, limits};
use crate::storage::store::sim::{Arm, MemLog, Shared};
use crate::storage::store_tests::{client, record as shard_of, shard};

/// A restart defect a control plants.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Plant {
    /// The restart refuses a resolvable recorded holder of another host at Report #1 as `RecordedHolder`.
    NoLineage,
    /// The lineage arm activates its session from the step-1 read and preempts with no bump.
    NoBump,
    /// The lineage arm registers and preempts before its bump.
    PreemptBeforeBump,
    /// The lineage arm fences from the step-1 read with no shard reread after Report #2.
    NoFinalReread,
    /// The lineage arm registers into a Report #1 table at `N_reg` (REGISTER-ROOM removed).
    NoRoom,
    /// The parse reads a count of `N_reg + 1` as over the bound whatever its rows (`parse_above_bound` removed).
    NoBeside,
    /// Step 2 of the restart and of the takeover reads no instance of the live entry (INSTANCE-BOUND removed there).
    UnboundStep2,
    /// The restart starts its device before step 1's record reads, and again after steps 1 and 2 pass.
    StartBeforeRecords,
    /// The lineage arm issues and judges a shard reread ahead of its volume reread; its two standing rereads follow.
    ShardRereadBeforeVolume,
    /// Step 1 accepts a shard record that names another owner or another active volume.
    NoDeposition,
    /// The restart skips its two checks of a record it could not complete on, of the named checkpoint against the
    /// layout and of the page cap, at step 2 and on the lineage arm's last shard read.
    NoPreflight,
}

thread_local! {
    static PLANTED: std::cell::Cell<Option<Plant>> = const { std::cell::Cell::new(None) };
}

pub(crate) fn planted(plant: Plant) -> bool {
    PLANTED.with(std::cell::Cell::get) == Some(plant)
}

/// Whether a plant of the restart is set on the calling thread, whichever [`Plant`] it is.
pub(crate) fn armed() -> bool {
    PLANTED.with(std::cell::Cell::get).is_some()
}

pub(crate) fn with_plant<T>(plant: Plant, f: impl FnOnce() -> T) -> T {
    struct Cleared;
    impl Drop for Cleared {
        fn drop(&mut self) {
            PLANTED.with(|cell| cell.set(None));
        }
    }
    let _cleared = Cleared;
    PLANTED.with(|cell| cell.set(Some(plant)));
    f()
}

#[test]
fn a_plant_is_cleared_when_its_body_unwinds() {
    let unwinding = || {
        with_plant(Plant::NoDeposition, || -> () {
            panic!("a body that unwinds")
        })
    };
    assert!(!armed());
    assert!(crate::sim::unwind::caught(unwinding).is_err());
    assert!(!armed());
    assert!(with_plant(Plant::NoDeposition, armed));
    assert!(!armed());
}

pub(crate) fn volume_id() -> VolumeId {
    VolumeId::new(&local_record().binding().volume).unwrap()
}

pub(crate) fn host() -> Host {
    shard_of().owner
}

pub(crate) fn own() -> Pair {
    local_record().pair()
}

fn restart_holder() -> Holder {
    Holder {
        volume: volume_id(),
        host: host(),
        instance: InstanceId::new(&local_record().binding().instance).unwrap(),
    }
}

pub(crate) fn shard_record(attempts: u32) -> ShardRecord {
    ShardRecord {
        active: volume_id(),
        attempts,
        ..shard_of()
    }
}

pub(crate) fn volume_record() -> VolumeRecord {
    volume_record_of(volume_id(), host(), own())
}

/// `host` occupies the first attachment slot on `volume` and enrolls under `pair`.
pub(crate) fn volume_record_of(volume: VolumeId, host: Host, pair: Pair) -> VolumeRecord {
    VolumeRecord {
        volume,
        pairs: vec![RecordedPair {
            host,
            pair,
            attach: 0,
            limits: None,
        }],
        ..volume_of(VolumeState::Active, host)
    }
}

pub(crate) fn store(shard: ShardRecord, volume: VolumeRecord) -> Shared {
    let store = Shared::new();
    seed(&store, shard, volume);
    store
}

/// `seed` adds `shard`, its coverage pages, and `volume` to `store`, preserving existing records.
pub(crate) fn seed(store: &Shared, shard: ShardRecord, volume: VolumeRecord) {
    crate::storage::store_tests::seed_shard(store, shard);
    let mut seed = client(store);
    seed.create(Key::Volume(volume.volume), volume).unwrap();
}

pub(crate) fn rename(store: &Shared, named: Option<Shard>) {
    use crate::failover::records::Record;
    use crate::storage::store::{Outcome, Write};
    let key = Key::Volume(volume_id());
    let held = store.0.borrow().current(&key).cloned().unwrap();
    let renamed = VolumeRecord {
        shard: named,
        ..VolumeRecord::decode(&held.value).unwrap()
    };
    let write = Write::Exact {
        expect: held.version,
        value: renamed.encode(),
    };
    let written = store.clone().write(&key, &write);
    assert!(matches!(written, Outcome::Committed(_)), "{written:?}");
}

pub(crate) fn restart() -> Restart<'static> {
    restart_of(shard(), restart_holder())
}

pub(crate) fn restart_of(shard: Shard, holder: Holder) -> Restart<'static> {
    Restart {
        shard,
        holder,
        bounds: crate::storage::gate_fixture::bounds_of(limits()),
        limits: limits(),
        peers: &[],
        intervals: 4,
    }
}

pub(crate) fn shard_now(store: &Shared) -> ShardRecord {
    shard_now_of(store, shard())
}

pub(crate) fn shard_now_of(store: &Shared, shard: Shard) -> ShardRecord {
    *client(store)
        .read::<ShardRecord>(Key::Shard(shard))
        .unwrap()
        .value()
}

/// The commits `store` holds over all its keys: a count that is equal before and after a run shows the run wrote
/// no record and no coverage page.
pub(crate) fn commits(store: &Shared) -> usize {
    let held = store.0.borrow();
    held.keys().map(|key| held.commit_count(key)).sum()
}

/// The write requests `store` has received over all its keys, a refused and a deferred one included: a count that
/// is equal before and after a run shows the run sent no write.
pub(crate) fn writes(store: &Shared) -> u64 {
    store.0.borrow().received()
}

/// A page cap one byte below the encoded empty coverage page, the highest cap the fencing refuses.
pub(crate) fn below_the_empty_page() -> std::num::NonZeroU32 {
    let empty = crate::storage::page_coverage::page_len(0);
    std::num::NonZeroU32::new(u32::try_from(empty).unwrap() - 1).unwrap()
}

/// A page cap at the encoded empty coverage page, the lowest cap the fencing admits.
pub(crate) fn at_the_empty_page() -> std::num::NonZeroU32 {
    below_the_empty_page().checked_add(1).unwrap()
}

/// `record` with one coverage page fewer than it counts. A shard record keeps its page count from creation
/// (`SuccessorRule::Pages`), so no writer of the product writes this record over `record`.
pub(crate) fn a_page_fewer(record: ShardRecord) -> ShardRecord {
    let pages = std::num::NonZeroU16::new(record.pages.get() - 1)
        .expect("the record counts two pages or more");
    ShardRecord { pages, ..record }
}

/// `record` in single-reach form: the reach of a device that one instance reaches, and no spare, which that
/// form's encoding holds none of. A replacement keeps a record's reach, so no writer of the product writes this
/// record over a shared-reach `record`.
pub(crate) fn of_single_reach(record: ShardRecord) -> ShardRecord {
    ShardRecord {
        reach: Reach::Instance,
        spare: None,
        ..record
    }
}

/// `record`, which names no checkpoint and holds no suffix, with one suffix of its current session appended at
/// its cut and no checkpoint named. A successor that names no checkpoint keeps the ancestry it found or holds no
/// suffix, so no writer of the product writes this record over `record`.
pub(crate) fn with_a_suffix_alone(record: ShardRecord) -> ShardRecord {
    use crate::failover::records::{Ancestry, Suffix};
    assert!(record.checkpoint.is_none() && record.ancestry.as_slice().is_empty());
    let suffix = Suffix {
        session: session_at_attempt(&record, record.attempts),
        start: record.cut,
        certified: record.cut + 2,
        end: record.cut + 2,
    };
    ShardRecord {
        ancestry: Ancestry::new(&[suffix]).expect("one suffix"),
        ..record
    }
}

/// The session of the tenure at attempt `attempts` of `record`'s generation, `g * 2^32 + 2 * attempts`.
pub(crate) fn session_at_attempt(record: &ShardRecord, attempts: u32) -> u64 {
    crate::net::ownership::session_of(record.generation.get() as u32, 2 * attempts)
}

/// The key and the version of the one entry that [`invalidated_on_the_last_page`] lays.
pub(crate) type Invalidated = ([u8; 32], crate::storage::CacheVersion);

/// Leaves the last coverage page the stored shard record counts above its first version: one write of that page
/// sets a fence of `session` and one entry, of a key that the record's page count places on that page. It lays
/// a page that a fence refuses at the key one past a lower count, and no more: no page below it takes the fence
/// of `session`, so the entry is no invalidation that a tenure acknowledged, which a tenure does only behind a
/// whole fence. Returns the key and the version the page blocks.
pub(crate) fn invalidated_on_the_last_page(store: &Shared, session: u64) -> Invalidated {
    use crate::failover::records::CoveragePage;
    use crate::storage::page_coverage::{Interval, encode_entries, key_on};
    let pages = shard_now(store).pages;
    let last = pages.get() - 1;
    let key = key_on(last, pages, 0);
    let version = crate::storage::CacheVersion(7);
    let entry = (key, Interval::new(version, version).unwrap());
    let mut writer = client(store);
    let page = writer
        .read::<CoveragePage>(Key::Page(shard(), last))
        .unwrap();
    let left = CoveragePage {
        fence: session,
        entries: encode_entries(&[entry]),
        ..page.value().clone()
    };
    writer.replace(&page, left).unwrap();
    (key, version)
}

/// `record` with its checkpoint named again under the next capture at `slot`: a later identity than the one `record`
/// names, which a store client that last saw `record`'s checkpoint admits on its next read.
pub(crate) fn named_later_at(record: ShardRecord, slot: u32) -> ShardRecord {
    let named = record.checkpoint.expect("the record names a checkpoint");
    ShardRecord {
        checkpoint: Some(NamedCheckpoint {
            slot,
            capture: named.capture + 1,
            ..named
        }),
        ..record
    }
}

/// [`named_later_at`] with the checkpoint's unit count set to `units`.
pub(crate) fn named_later_of(record: ShardRecord, slot: u32, units: u32) -> ShardRecord {
    let later = named_later_at(record, slot);
    ShardRecord {
        checkpoint: later
            .checkpoint
            .map(|named| NamedCheckpoint { units, ..named }),
        ..later
    }
}

/// [`named_later_at`] with the cut raised to `end - 16` and the ancestry replaced by one suffix of `record`'s
/// current session, `g * 2^32 + 2E`, that starts at that cut and ends, certified, at `end`: the one suffix a
/// successor of `record` appends (`SuccessorRule::Ancestry`), so a last read that holds its record to the
/// successor rule against `record` passes it.
pub(crate) fn ending_later_at(record: ShardRecord, slot: u32, end: u64) -> ShardRecord {
    use crate::failover::records::{Ancestry, Suffix};
    let later = named_later_at(record, slot);
    let start = end - 16;
    let suffix = Suffix {
        session: session_at_attempt(&record, record.attempts),
        start,
        certified: end,
        end,
    };
    ShardRecord {
        cut: start,
        ancestry: Ancestry::new(&[suffix]).unwrap(),
        ..later
    }
}

/// The fence of each coverage page `store` holds for the fixture shard, in page order, read from the store's
/// committed state with no request of a client, so a scheduled arm stays unspent: a run that leaves the fences of a
/// freshly seeded store fenced no page.
pub(crate) fn fences(store: &Shared) -> Vec<u64> {
    use crate::storage::store_tests::{page, stored};
    let (_, record) = stored(store);
    (0..record.pages.get())
        .map(|at| page(store, at).fence)
        .collect()
}

pub(crate) fn holder(pair: Pair, cntlid: u16) -> Registrant {
    Registrant {
        cntlid,
        pair,
        holder: true,
    }
}

fn foreign() -> Pair {
    crate::storage::gate_fixture::foreign()
}

#[derive(Clone, Copy, Debug)]
pub(crate) enum Fault {
    Start(Driver),
    /// The ready step ends without success: with no completion, or with the generic status `code`.
    Ready(Option<u16>),
    HostId,
    FirstReportFails,
    /// The `nth` Report completes with the generic status `code`.
    ReportStatus(usize, u16),
    /// The `nth` Report returns its bytes short of the last entry's final byte.
    ReportTruncated(usize),
    Preempt(u16),
    /// The lineage arm's Register completes with the generic status `code`.
    Register(u16),
    PreemptUnregisters,
    PreemptLeaves(fn(&mut Vec<Registrant>)),
}

pub(crate) struct Card {
    pub(crate) log: Vec<&'static str>,
    pub(crate) entries: Vec<Registrant>,
    /// The reservation type byte of each Report: 2 for Exclusive Access, 0 for no reservation.
    pub(crate) rtype: u8,
    exhid: Option<Exhid>,
    pub(crate) fault: Option<Fault>,
    /// The number of device commands that complete; every later command ends with no completion.
    pub(crate) stop_at: Option<usize>,
    pub(crate) on_report: Option<Box<dyn FnOnce()>>,
    /// The Report, counted from 1, after whose bytes `on_report` runs.
    on_report_at: usize,
    /// Runs before the Report's bytes are taken, so a sequence of another host may change the registration a
    /// Report then shows; `entries_from` supplies those entries when set.
    pub(crate) before_report: Option<Box<dyn FnOnce()>>,
    pub(crate) entries_from: Option<std::rc::Rc<std::cell::RefCell<Vec<Registrant>>>>,
    /// Traces each command, at its entry, in order with the store requests the recorder holds.
    pub(crate) trace: Option<crate::storage::store::sim::Recorder>,
    /// The keys the lineage preempts named, in order.
    pub(crate) preempted: Vec<crate::failover::identity::Key>,
    /// Runs once over the registrations after the lineage arm's Register completes, so another actor may change the
    /// record or the reservation before the preempt.
    pub(crate) after_register: Option<CardStep>,
    /// Runs once over the registrations after the lineage preempt completes.
    pub(crate) after_lineage: Option<CardStep>,
    /// Runs over the bytes of each Report after its entries are encoded, so a row can carry a host ID or a key that
    /// the identity codec refuses and no `Registrant` holds.
    pub(crate) raw: Option<RawEdit>,
}

/// An edit of a Report's bytes.
pub(crate) type RawEdit = fn(&mut [u8]);

/// A step another actor takes inside a device command of the restart, over the card's registrations.
pub(crate) type CardStep = Box<dyn FnOnce(&mut Vec<Registrant>)>;

impl Card {
    pub(crate) fn new() -> Self {
        Self {
            log: Vec::new(),
            entries: vec![holder(own(), 1)],
            rtype: 2,
            exhid: None,
            fault: None,
            stop_at: None,
            on_report: None,
            on_report_at: 1,
            before_report: None,
            entries_from: None,
            trace: None,
            preempted: Vec::new(),
            after_register: None,
            after_lineage: None,
            raw: None,
        }
    }

    fn command(&mut self, name: &'static str) -> Result<(), Failed> {
        if let Some(trace) = &self.trace {
            trace.device(name);
        }
        self.log.push(name);
        if self.stop_at.is_some_and(|at| self.log.len() > at) {
            return Err(Failed(None));
        }
        Ok(())
    }
}

impl Device for Card {
    fn start(&mut self) -> Result<(), Driver> {
        self.command("start").map_err(|_| Driver::LiveQueues)?;
        match self.fault {
            Some(Fault::Start(driver)) => Err(driver),
            _ => Ok(()),
        }
    }

    fn ready(&mut self) -> Result<(), Failed> {
        self.command("ready")?;
        match self.fault {
            Some(Fault::Ready(status)) => {
                Err(Failed(status.map(|code| DeviceStatus::Nvme(code << 1))))
            }
            _ => Ok(()),
        }
    }

    fn set_host_id(&mut self, exhid: Exhid) -> Result<(), Failed> {
        self.command("host")?;
        if matches!(self.fault, Some(Fault::HostId)) {
            return Err(Failed(None));
        }
        self.exhid = Some(exhid);
        Ok(())
    }

    fn report(&mut self) -> Result<Vec<u8>, Failed> {
        self.command("report")?;
        let reports = self
            .log
            .iter()
            .filter(|&&command| command == "report")
            .count();
        if matches!(self.fault, Some(Fault::FirstReportFails)) {
            return Err(Failed(Some(DeviceStatus::Nvme(0x02 << 1))));
        }
        if let Some(Fault::ReportStatus(nth, code)) = self.fault
            && reports == nth
        {
            return Err(Failed(Some(DeviceStatus::Nvme(code << 1))));
        }
        if let Some(hook) = self.before_report.take() {
            hook();
        }
        if let Some(shared) = &self.entries_from {
            self.entries = shared.borrow().clone();
        }
        let mut bytes = encode_report(self.rtype, &self.entries);
        if let Some(raw) = self.raw {
            raw(&mut bytes);
        }
        if matches!(self.fault, Some(Fault::ReportTruncated(nth)) if nth == reports) {
            bytes.pop();
        }
        if reports >= self.on_report_at
            && let Some(hook) = self.on_report.take()
        {
            hook();
        }
        Ok(bytes)
    }

    fn preempt(&mut self, preempt: SelfPreempt) -> Result<(), Failed> {
        self.command("preempt")?;
        assert_eq!(preempt.pair(), own(), "the preempt names the own pair");
        assert_eq!(
            self.exhid,
            Some(own().exhid),
            "the host ID is set before the preempt"
        );
        match self.fault {
            Some(Fault::Preempt(code)) => Err(Failed(Some(DeviceStatus::Nvme(code << 1)))),
            Some(Fault::PreemptUnregisters) => {
                self.entries.retain(|entry| entry.pair != own());
                self.rtype = 0;
                Ok(())
            }
            Some(Fault::PreemptLeaves(edit)) => {
                edit(&mut self.entries);
                Ok(())
            }
            _ => Ok(()),
        }
    }

    /// The lineage arm's Register adds the own pair as a registrant that holds nothing.
    fn register(&mut self, own: Pair) -> Result<(), Failed> {
        self.command("register")?;
        assert_eq!(
            self.exhid,
            Some(own.exhid),
            "the host ID is set before the Register"
        );
        if let Some(Fault::Register(code)) = self.fault {
            return Err(Failed(Some(DeviceStatus::Nvme(code << 1))));
        }
        self.entries.push(Registrant {
            cntlid: 9,
            pair: own,
            holder: false,
        });
        if let Some(hook) = self.after_register.take() {
            hook(&mut self.entries);
        }
        Ok(())
    }

    /// The lineage preempt, as the shared reservation table applies it: an issuer that holds no registration gets a
    /// reservation conflict; otherwise the registrations under the preempted key leave, and the issuer becomes the one
    /// holder only when that key held the reservation.
    fn preempt_lineage(&mut self, preempt: LineagePreempt) -> Result<(), Failed> {
        self.command("lineage")?;
        assert_eq!(
            self.exhid,
            Some(preempt.pair().exhid),
            "the host ID is set before the preempt"
        );
        if let Some(Fault::Preempt(code)) = self.fault {
            return Err(Failed(Some(DeviceStatus::Nvme(code << 1))));
        }
        if !self
            .entries
            .iter()
            .any(|entry| entry.pair == preempt.pair())
        {
            return Err(Failed(Some(DeviceStatus::Nvme(0x83 << 1))));
        }
        self.preempted.push(preempt.preempted());
        let held = (self.entries.iter())
            .any(|entry| entry.holder && entry.pair.key == preempt.preempted());
        self.entries
            .retain(|entry| entry.pair.key != preempt.preempted());
        if held {
            for entry in &mut self.entries {
                entry.holder = entry.pair == preempt.pair();
            }
        }
        if let Some(hook) = self.after_lineage.take() {
            hook(&mut self.entries);
        }
        Ok(())
    }
}

pub(crate) struct Stored(pub(crate) Result<LocalRecord, Local>);

impl LocalSource for Stored {
    fn local(&self) -> Result<LocalRecord, Local> {
        self.0.clone()
    }
}

pub(crate) fn sample() -> Stored {
    Stored(Ok(local_record()))
}

/// A host-local record with a refusal marker beside it, as a source that reads a marker returns it
/// ([`LocalSource::local_where`]): `live` judges the decoded record ahead of the marker's read, so the source
/// answers `Local::Retained` only for a record `live` passes and the error of `live` for every other one.
pub(crate) struct Marked(pub(crate) LocalRecord);

impl LocalSource for Marked {
    fn local(&self) -> Result<LocalRecord, Local> {
        Err(Local::Retained)
    }

    fn local_where(
        &self,
        live: &dyn Fn(&LocalRecord) -> Result<(), Local>,
    ) -> Result<LocalRecord, Local> {
        live(&self.0)?;
        Err(Local::Retained)
    }
}

/// A local record that holds the sample record's pair under `binding`.
pub(crate) fn bound(binding: Binding) -> LocalRecord {
    let pair = local_record().pair();
    LocalRecord::fresh(binding, pair.key, || Some(pair.exhid.bytes())).unwrap()
}

pub(crate) const FULL: [&str; 6] = ["start", "ready", "host", "report", "preempt", "report"];

/// The lineage arm's commands for a Report #1 that lists the own pair: the preempt names the holder's key.
pub(crate) const ARM: [&str; 6] = ["start", "ready", "host", "report", "lineage", "report"];

struct Case {
    name: &'static str,
    shard: ShardRecord,
    volume: VolumeRecord,
    local: Result<LocalRecord, Local>,
    card: Card,
    arms: Vec<Arm>,
    hook: Hook,
    issued: usize,
    flip: Flip,
    recovery: Flip,
    moved: bool,
    check: Check,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Hook {
    None,
    Race,
    FailLog,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Flip {
    None,
    Read,
    Bumped,
}

fn case(name: &'static str, issued: usize, check: Check) -> Case {
    Case {
        name,
        shard: shard_record(4),
        volume: volume_record(),
        local: Ok(local_record()),
        card: Card::new(),
        arms: Vec::new(),
        hook: Hook::None,
        issued,
        flip: Flip::Read,
        recovery: Flip::None,
        moved: false,
        check,
    }
}

fn torn_bytes() -> [u8; 512] {
    let mut bytes = local_record().encode().unwrap();
    bytes[200] ^= 1;
    bytes
}

fn torn() -> Result<LocalRecord, RecordError> {
    LocalRecord::decode(&torn_bytes())
}

fn step_one_rows() -> Vec<Case> {
    vec![
        Case {
            volume: VolumeRecord {
                state: VolumeState::Retired,
                ..volume_record()
            },
            ..case("records not active", 0, Check::Volume(Trigger::VolumeState))
        },
        // HOLD-UNDER-NAMED-SHARD: the record of the active volume names another shard and is active otherwise.
        Case {
            volume: VolumeRecord {
                shard: Shard::new(shard().get() + 1),
                ..volume_record()
            },
            ..case(
                "the volume record names another shard",
                0,
                Check::Volume(Trigger::VolumeState),
            )
        },
        Case {
            volume: VolumeRecord {
                shard: None,
                ..volume_record()
            },
            flip: Flip::None,
            ..case("the volume record names no shard", 0, Check::Deposed)
        },
        Case {
            shard: ShardRecord {
                owner: Host::new(host().get() + 1).unwrap(),
                ..shard_record(4)
            },
            flip: Flip::None,
            ..case("owner changed", 0, Check::Deposed)
        },
        Case {
            shard: ShardRecord {
                active: VolumeId::new("vol-0c").unwrap(),
                ..shard_record(4)
            },
            flip: Flip::None,
            ..case("another active volume", 0, Check::Deposed)
        },
        Case {
            shard: shard_record(0),
            flip: Flip::None,
            ..case("E = 0 awaits the fresh path", 0, Check::Fresh)
        },
        Case {
            shard: ShardRecord {
                active: VolumeId::new("vol-0c").unwrap(),
                ..shard_record(0)
            },
            flip: Flip::None,
            ..case("another active volume at E = 0", 0, Check::Deposed)
        },
        Case {
            arms: vec![Arm::Unavailable],
            flip: Flip::None,
            ..case(
                "volume record unavailable",
                0,
                Check::Records(StoreError::Unavailable),
            )
        },
        Case {
            arms: vec![Arm::Pass, Arm::Unavailable],
            flip: Flip::None,
            ..case(
                "shard record unavailable",
                0,
                Check::Records(StoreError::Unavailable),
            )
        },
        Case {
            volume: VolumeRecord {
                layout: Layout {
                    slots: 2,
                    ..volume_record().layout
                },
                ..volume_record()
            },
            ..case(
                "layout with too few slots",
                0,
                Check::Volume(Trigger::Layout(LayoutRefusal::TooFewSlots { slots: 2 })),
            )
        },
        Case {
            volume: VolumeRecord {
                next: 4,
                events: (0..4)
                    .map(|at| AttachmentEvent {
                        seq: at as u32,
                        kind: EventKind::Attach,
                        host: Host::new(host().get() + at).unwrap(),
                        era: ERA,
                        instance: None,
                    })
                    .collect(),
                pairs: (0..4)
                    .map(|at| RecordedPair {
                        host: Host::new(host().get() + u64::from(at)).unwrap(),
                        pair: match at {
                            0 => own(),
                            _ => Pair {
                                exhid: Exhid::new([0x60 + at as u8; 16]).unwrap(),
                                key: crate::failover::identity::Key::decode(
                                    (3 << 32) | u64::from(at + 10),
                                )
                                .unwrap(),
                            },
                        },
                        attach: at,
                        limits: None,
                    })
                    .collect(),
                ..volume_record()
            },
            ..case(
                "fourth enrolled live attachment",
                0,
                Check::Volume(Trigger::Events),
            )
        },
        Case {
            volume: VolumeRecord {
                modification: Some(Modification::InProgress),
                ..volume_record()
            },
            ..case("modification", 0, Check::Volume(Trigger::Modification))
        },
        Case {
            volume: {
                let mut forced = volume_record();
                forced.push(EventKind::Force, host(), ERA);
                forced
            },
            ..case("force", 0, Check::Volume(Trigger::Events))
        },
        Case {
            shard: ShardRecord {
                generation: crate::net::ownership::ShardGeneration::new(u64::from(u32::MAX))
                    .unwrap(),
                ..shard_record(4)
            },
            ..case(
                "generation exhausted",
                0,
                Check::Exhausted(SessionRefusal::GenerationExhausted),
            )
        },
        Case {
            shard: shard_record(ATTEMPTS_MAX),
            ..case(
                "attempts exhausted",
                0,
                Check::Exhausted(SessionRefusal::AttemptsExhausted),
            )
        },
    ]
}

fn local_rows() -> Vec<Case> {
    vec![
        Case {
            local: Err(Local::Absent),
            flip: Flip::None,
            ..case("local record absent", 0, Check::Local(Local::Absent))
        },
        Case {
            local: Err(Local::Unreadable),
            flip: Flip::None,
            ..case(
                "local record unreadable",
                0,
                Check::Local(Local::Unreadable),
            )
        },
        Case {
            local: torn().map_err(Local::Invalid),
            flip: Flip::None,
            ..case(
                "local record torn",
                0,
                Check::Local(Local::Invalid(RecordError::Torn)),
            )
        },
        Case {
            local: Ok(bound(Binding {
                volume: "vol-0fffffffffffffff0".into(),
                ..local_record().binding().clone()
            })),
            flip: Flip::None,
            ..case(
                "local record of this instance bound to another volume",
                0,
                Check::Local(Local::Binding),
            )
        },
        Case {
            local: Ok(bound(Binding {
                instance: "i-0fffffffffffffff0".into(),
                ..local_record().binding().clone()
            })),
            flip: Flip::None,
            ..case(
                "local record of this volume bound to another instance",
                0,
                Check::Local(Local::Binding),
            )
        },
    ]
}

fn device_rows() -> Vec<Case> {
    let with = |mut row: Case, fault| {
        row.card.fault = Some(fault);
        row
    };
    // DEVICE-FAILURE-HOLD: a driver refusal and a device step that ends without success, with no
    // completion, a generic status or a deposing one, show no volume loss. Each refuses with no flip and names the
    // step-1 target as the recovery hint.
    let hold = |mut row: Case| {
        (row.flip, row.recovery) = (Flip::None, Flip::Read);
        row
    };
    // A tenure that took its first acquisition alone: the same refusal over the record at `E = 1`.
    let first = |mut row: Case| {
        row.shard = shard_record(1);
        row
    };
    let not_ready = Check::Ready(Failed(None));
    let not_ready_status = Check::Ready(Failed(Some(DeviceStatus::Nvme(0x06 << 1))));
    vec![
        hold(with(
            case("live queues", 1, Check::Driver(Driver::LiveQueues)),
            Fault::Start(Driver::LiveQueues),
        )),
        hold(with(
            case("kernel binding", 1, Check::Driver(Driver::KernelBinding)),
            Fault::Start(Driver::KernelBinding),
        )),
        hold(with(
            case(
                "a size other than the recorded one",
                1,
                Check::Driver(Driver::GeometryMismatch),
            ),
            Fault::Start(Driver::GeometryMismatch),
        )),
        first(hold(with(
            case(
                "kernel binding, E = 1",
                1,
                Check::Driver(Driver::KernelBinding),
            ),
            Fault::Start(Driver::KernelBinding),
        ))),
        hold(with(
            case(
                "Report #1 reservation conflict",
                4,
                Check::FirstReport(Failed(Some(DeviceStatus::Nvme(0x83 << 1)))),
            ),
            Fault::ReportStatus(1, 0x83),
        )),
        hold(with(
            case("controller not ready", 2, not_ready.clone()),
            Fault::Ready(None),
        )),
        first(hold(with(
            case("controller not ready, E = 1", 2, not_ready),
            Fault::Ready(None),
        ))),
        // The refusal carries the status the ready step completed with.
        hold(with(
            case(
                "controller not ready with a status",
                2,
                not_ready_status.clone(),
            ),
            Fault::Ready(Some(0x06)),
        )),
        first(hold(with(
            case(
                "controller not ready with a status, E = 1",
                2,
                not_ready_status,
            ),
            Fault::Ready(Some(0x06)),
        ))),
        hold(with(
            case("host ID unset", 3, Check::HostId(Failed(None))),
            Fault::HostId,
        )),
        hold(with(
            case(
                "Report #1 fails",
                4,
                Check::FirstReport(Failed(Some(DeviceStatus::Nvme(0x02 << 1)))),
            ),
            Fault::FirstReportFails,
        )),
        with(
            report_row(
                "Report #1 truncated",
                Some(NotSole::Unreadable),
                ReportStep::First,
            ),
            Fault::ReportTruncated(1),
        ),
    ]
}

type Edit = fn(&mut Vec<Registrant>);

/// Builds the volume record a row of `REGISTRANT_EDITS` runs over.
type RowRecord = fn() -> VolumeRecord;

/// Each edit of a Report's registrants, the volume record its row runs over and the refusal it yields, `None` for
/// `Check::Unheld`: a Report with nobody holding beside the own pair and recorded pairs only shows a registration
/// that ended without a preempt, no volume loss, so it holds with no flip and the recovery hint (NO-HOLDER-HOLD), and
/// every other edit keeps its refusal and its flip, nobody holding beside an unrecorded registrant included.
const REGISTRANT_EDITS: [(&str, &str, Option<NotSole>, RowRecord, Edit); 7] = [
    (
        "Report #1 without registration",
        "Report #2 without the own entry",
        None,
        volume_record,
        |entries| entries.clear(),
    ),
    (
        "Report #1 own pair registered without holding",
        "Report #2 own entry without holding",
        None,
        volume_record,
        |entries| entries[0].holder = false,
    ),
    (
        "Report #1 foreign holder",
        "Report #2 foreign holder",
        Some(NotSole::ForeignHolder),
        volume_record,
        |entries| {
            entries[0].holder = false;
            entries.push(holder(foreign(), 2));
        },
    ),
    (
        "Report #1 foreign registrant",
        "Report #2 foreign registrant",
        Some(NotSole::ForeignRegistrant),
        volume_record,
        |entries| {
            entries.push(Registrant {
                holder: false,
                ..holder(foreign(), 2)
            });
        },
    ),
    (
        "Report #1 nobody holding beside an unrecorded registrant",
        "Report #2 nobody holding beside an unrecorded registrant",
        Some(NotSole::ForeignRegistrant),
        volume_record,
        |entries| {
            entries[0].holder = false;
            entries.push(Registrant {
                holder: false,
                ..holder(foreign(), 2)
            });
        },
    ),
    (
        "Report #1 duplicate own record",
        "Report #2 duplicate own record",
        Some(NotSole::DuplicateOwnRecord),
        volume_record,
        |entries| {
            entries.push(Registrant {
                holder: false,
                ..holder(
                    Pair {
                        key: foreign().key,
                        ..own()
                    },
                    2,
                )
            });
        },
    ),
    // The record lists one of the two pairs and classes the other `Registration::Ended`, so its membership test
    // admits both rows: the parse alone refuses the table, for one key under two host IDs.
    (
        "Report #1 two host IDs under an ended key",
        "Report #2 two host IDs under an ended key",
        Some(NotSole::ForeignRegistrant),
        || with_ended_twin().0,
        |entries| {
            let (_, [late, twin]) = with_ended_twin();
            for (pair, cntlid) in [(late, 2), (twin, 3)] {
                entries.push(Registrant {
                    holder: false,
                    ..holder(pair, cntlid)
                });
            }
        },
    ),
];

#[derive(Clone, Copy, Debug)]
enum ReportStep {
    First,
    Second,
}

/// Each edit of a Report's bytes that leaves its second row outside the identity codec. The row follows the 64-byte
/// header and the first row, so it starts at byte 128: its key is the little-endian `u64` at bytes 8 to 16 of the
/// row, the incarnation in the low four bytes and the epoch in the high four, and its host ID is bytes 16 to 32.
const OUTSIDE_THE_CODEC: [(&str, RawEdit); 5] = [
    ("Report #1 all-zero host ID under an ended key", |bytes| {
        bytes[144..160].fill(0)
    }),
    ("Report #1 key with epoch 0", |bytes| {
        bytes[140..144].fill(0)
    }),
    ("Report #1 key with epoch 0xFFFF_FFFF", |bytes| {
        bytes[140..144].fill(0xFF)
    }),
    ("Report #1 key with incarnation 0", |bytes| {
        bytes[136..140].fill(0)
    }),
    ("Report #1 key with incarnation 0xFFFF_FFFF", |bytes| {
        bytes[136..140].fill(0xFF)
    }),
];

/// The row of `refusal` at the Report of `step`, with the step's command count, refusal and flip target: an observed
/// refusal requests the flip, and an unreadable Report (DEVICE-FAILURE-HOLD) and a `None` refusal (`Check::Unheld`)
/// hold with no flip and that target as the recovery hint.
fn report_row(name: &'static str, refusal: Option<NotSole>, step: ReportStep) -> Case {
    let (issued, flip, refused): (usize, Flip, fn(NotSole) -> Check) = match step {
        ReportStep::First => (4, Flip::Read, Check::NotHolding),
        ReportStep::Second => (6, Flip::Bumped, Check::NotSole),
    };
    match refusal {
        Some(refusal) if refusal.observed() => Case {
            flip,
            ..case(name, issued, refused(refusal))
        },
        Some(refusal) => Case {
            flip: Flip::None,
            recovery: flip,
            ..case(name, issued, refused(refusal))
        },
        None => Case {
            flip: Flip::None,
            recovery: flip,
            ..case(name, issued, Check::Unheld)
        },
    }
}

fn first_report_rows() -> Vec<Case> {
    let mut rtype = report_row("Report #1 rtype 0", None, ReportStep::First);
    rtype.card.rtype = 0;
    // Under rtype 0 the Report refuses `ReservationType` before any registrant check, so NO-HOLDER-HOLD's own-record
    // and membership tests alone keep these two refusals and their flips.
    let mut stranger = report_row(
        "Report #1 rtype 0 beside an unrecorded registrant",
        Some(NotSole::ReservationType),
        ReportStep::First,
    );
    stranger.card.rtype = 0;
    stranger.card.entries.push(Registrant {
        holder: false,
        ..holder(foreign(), 2)
    });
    let mut twice = report_row(
        "Report #1 rtype 0 with the own pair twice",
        Some(NotSole::ReservationType),
        ReportStep::First,
    );
    twice.card.rtype = 0;
    let own_entry = twice.card.entries[0];
    twice.card.entries.push(Registrant {
        holder: false,
        ..own_entry
    });
    // A racing bump after Report #1 moves the record past the step-1 target, so the observed refusal's flip admits
    // as stale.
    let mut raced = report_row(
        "Report #1 foreign registrant behind a racing bump",
        Some(NotSole::ForeignRegistrant),
        ReportStep::First,
    );
    raced.card.entries.push(Registrant {
        holder: false,
        ..holder(foreign(), 2)
    });
    (raced.hook, raced.moved) = (Hook::Race, true);
    let mut rows = vec![rtype, stranger, twice, raced];
    // A type NVMe defines other than Exclusive Access shows the reservation held under that type. The parse refuses
    // it before it reads a row, so the own pair holding alone keeps the refusal and its flip.
    for (name, rtype) in [
        ("Report #1 rtype 1", 1),
        ("Report #1 rtype 3", 3),
        ("Report #1 rtype 4", 4),
        ("Report #1 rtype 5", 5),
        ("Report #1 rtype 6", 6),
    ] {
        let mut row = report_row(name, Some(NotSole::ReservationType), ReportStep::First);
        row.card.rtype = rtype;
        rows.push(row);
    }
    // A row outside the identity codec registers a foreign pair: the parse refuses the Report before any row is
    // judged, so the refusal keeps its flip with the own pair holding. Each row starts as the late Register under an
    // ended entry's key that `both_restart_reports_admit_a_registrant_under_an_ended_key` passes, alone under that
    // key. With its host ID all zeros the row still stands under the ended key, so the parse alone refuses it.
    for (name, raw) in OUTSIDE_THE_CODEC {
        let mut row = report_row(name, Some(NotSole::ForeignRegistrant), ReportStep::First);
        let (ended, late) = with_ended_late();
        row.volume = ended;
        row.card.entries.push(Registrant {
            holder: false,
            ..holder(late, 2)
        });
        row.card.raw = Some(raw);
        rows.push(row);
    }
    for (name, _, refusal, volume, edit) in REGISTRANT_EDITS {
        let mut row = report_row(name, refusal, ReportStep::First);
        row.volume = volume();
        edit(&mut row.card.entries);
        rows.push(row);
    }
    rows
}

/// DEVICE-FAILURE-HOLD: a bump without an acknowledged success shows a store fault, no volume loss, so every bump
/// arm holds with no flip. The hint names the step-1 target, or the bumped target once the client saw the commit.
fn bump_rows() -> Vec<Case> {
    let bump = |name, arm, moved| Case {
        arms: vec![Arm::Pass, Arm::Pass, Arm::Pass, arm],
        moved,
        flip: Flip::None,
        recovery: Flip::Read,
        ..case(name, 4, Check::Bump(StoreError::Unknown))
    };
    vec![
        Case {
            hook: Hook::Race,
            check: Check::Bump(StoreError::Refused(
                crate::storage::store::Refusal::Condition,
            )),
            arms: Vec::new(),
            ..bump("CAS failure", Arm::Pass, true)
        },
        bump(
            "CAS timeout that commits",
            Arm::Timeout { commit: true },
            true,
        ),
        bump(
            "CAS timeout that does not commit",
            Arm::Timeout { commit: false },
            false,
        ),
        bump(
            "CAS acknowledgment lost",
            Arm::Failure { commit: true },
            true,
        ),
        bump("CAS unavailable", Arm::Unavailable, false),
        Case {
            check: Check::Bump(StoreError::Refused(crate::storage::store::Refusal::Unsent)),
            ..bump("CAS not sent", Arm::Unsent, false)
        },
        Case {
            hook: Hook::FailLog,
            flip: Flip::None,
            recovery: Flip::Bumped,
            ..case(
                "watermark log fails after the commit",
                4,
                Check::Bump(StoreError::Log),
            )
        },
    ]
}

fn second_report_rows() -> Vec<Case> {
    let after_preempt = |name, check, fault| {
        let mut row = case(name, 5, check);
        row.card.fault = Some(fault);
        row
    };
    // DEVICE-FAILURE-HOLD: the self preempt or Report #2 ending without success, with no completion, a generic
    // status or a deposing one (STATUS-IS-DEPOSITION), and an unreadable Report #2 hold the volume with the bumped
    // target as the recovery hint and no flip; the rerun's Report #1 judges the holder.
    let hold = |mut row: Case| {
        (row.flip, row.recovery) = (Flip::None, Flip::Bumped);
        row
    };
    let mut fails = case("Report #2 fails", 6, Check::SecondReport(Failed(None)));
    fails.card.stop_at = Some(5);
    let mut second_status = case(
        "Report #2 generic status",
        6,
        Check::SecondReport(Failed(Some(DeviceStatus::Nvme(0x02 << 1)))),
    );
    second_status.card.fault = Some(Fault::ReportStatus(2, 0x02));
    let mut truncated = report_row(
        "Report #2 truncated",
        Some(NotSole::Unreadable),
        ReportStep::Second,
    );
    truncated.card.fault = Some(Fault::ReportTruncated(2));
    let generic = after_preempt(
        "Preempt-and-Abort generic status",
        Check::Preempt(Failed(Some(DeviceStatus::Nvme(0x02 << 1)))),
        Fault::Preempt(0x02),
    );
    let conflict = after_preempt(
        "Preempt-and-Abort conflict",
        Check::Preempt(Failed(Some(DeviceStatus::Nvme(0x83 << 1)))),
        Fault::Preempt(0x83),
    );
    let aborted = after_preempt(
        "Preempt-and-Abort aborted",
        Check::Preempt(Failed(Some(DeviceStatus::Nvme(0x1B << 1)))),
        Fault::Preempt(0x1B),
    );
    let mut deposed_second = case(
        "Report #2 preempt aborted",
        6,
        Check::SecondReport(Failed(Some(DeviceStatus::Nvme(0x1B << 1)))),
    );
    deposed_second.card.fault = Some(Fault::ReportStatus(2, 0x1B));
    let mut unregistered = report_row("Report #2 unregistered", None, ReportStep::Second);
    unregistered.card.fault = Some(Fault::PreemptUnregisters);
    let mut rows = vec![
        hold(conflict),
        hold(aborted),
        hold(deposed_second),
        hold(fails),
        hold(second_status),
        hold(generic),
        truncated,
        unregistered,
    ];
    for (_, name, refusal, volume, edit) in REGISTRANT_EDITS {
        let mut row = report_row(name, refusal, ReportStep::Second);
        row.volume = volume();
        row.card.fault = Some(Fault::PreemptLeaves(edit));
        rows.push(row);
    }
    rows
}

fn cases() -> Vec<Case> {
    let mut rows = step_one_rows();
    rows.extend(local_rows());
    rows.extend(device_rows());
    rows.extend(first_report_rows());
    rows.extend(bump_rows());
    rows.extend(second_report_rows());
    rows
}

/// The refusal witness of every `cases()` row over `run`: the row's check, no device command after the refusal, the
/// flip request, the recovery hint, the bumps the shard record shows, the whole shard record as the run read it where
/// the row expects no bump, and the reconciler's verdict on the flip.
fn refuses_every_row(
    run: impl Fn(&mut Client<Shared, MemLog>, &Stored, &mut Card) -> Result<Restarted, Refused>,
) {
    for mut row in cases() {
        let store = store(row.shard, row.volume.clone());
        let log = MemLog::default();
        row.card.on_report = match row.hook {
            Hook::None => None,
            Hook::Race => {
                let racer = store.clone();
                Some(Box::new(move || {
                    let mut other = client(&racer);
                    let read = other.read::<ShardRecord>(Key::Shard(shard())).unwrap();
                    other.bump(&read).unwrap();
                }))
            }
            Hook::FailLog => {
                let fail = log.fail.clone();
                Some(Box::new(move || fail.set(true)))
            }
        };
        for arm in &row.arms {
            store.schedule(*arm);
        }
        let read = row.shard;
        let mut restarting = Client::open(store.clone(), log).unwrap();
        let refused =
            run(&mut restarting, &Stored(row.local.clone()), &mut row.card).expect_err(row.name);
        assert_eq!(refused.check, row.check, "{}", row.name);
        assert_eq!(
            row.card.log,
            FULL[..row.issued],
            "{}: no device command after the refusal",
            row.name
        );
        let expected = |flip| match flip {
            Flip::None => None,
            Flip::Read => Some(Target::of(&read)),
            Flip::Bumped => Some(Target {
                attempts: read.attempts + 1,
                ..Target::of(&read)
            }),
        };
        assert_eq!(
            refused.flip,
            expected(row.flip),
            "{}: the flip request",
            row.name
        );
        assert_eq!(
            refused.recovery,
            expected(row.recovery),
            "{}: the recovery hint",
            row.name
        );
        let after = shard_now(&store);
        let bumps =
            u32::from(row.moved || Flip::Bumped == row.flip || Flip::Bumped == row.recovery);
        assert_eq!(
            after.attempts,
            read.attempts + bumps,
            "{}: the bump follows Report #1's verdict",
            row.name
        );
        if bumps == 0 {
            assert_eq!(
                after, read,
                "{}: a refusal with no bump leaves the shard record as it was",
                row.name
            );
        }
        if let Some(target) = refused.flip {
            let admitted =
                Retirement::new(shard(), volume_id(), Role::Active, target, Trigger::Events)
                    .unwrap()
                    .admit(&after);
            let expected = if row.moved {
                Err(Stale::Target)
            } else {
                Ok(Admitted::Flip)
            };
            assert_eq!(admitted, expected, "{}: the reconciler's verdict", row.name);
        }
    }
}

/// Each row's check refuses with its flip and recovery hint and no later device command. A Report with nobody
/// holding beside the own pair and recorded pairs, the rtype-0, unregistered and own-not-holding rows at Report #1 and Report #2,
/// refuses `Unheld` with no flip and the Report's tenure as the hint (NO-HOLDER-HOLD): such a Report shows a
/// registration that ended without a preempt, which host loss leaves and which is no evidence of volume loss. Every
/// driver, device-step, unreadable-Report and bump row holds the same way (DEVICE-FAILURE-HOLD): a missing
/// completion, a status, unparseable bytes or a store fault shows no volume loss. Only the rows on observed evidence
/// or exhausted counters request the flip, which the reconciler admits against the record after the refusal.
#[test]
fn refuse_at_each_check() {
    refuses_every_row(|client, local, card| restart().run(client, local, card));
}

/// The attach's size error is a driver condition of its own, where a failed connect names none. Every sequence
/// reads a start's attach error through `Driver::of_attach`, so the value reaches the single-reach sequences as
/// it reaches the restart and the takeover; a start that told the size error apart in one sequence alone would
/// leave this reading `None`.
#[test]
fn the_attach_s_size_error_is_a_driver_condition_of_its_own() {
    use crate::storage::SpdkAttachError;
    let conditions = [SpdkAttachError::Geometry, SpdkAttachError::Connect]
        .map(|error| Driver::of_attach(&error));
    assert_eq!(conditions, [Some(Driver::GeometryMismatch), None]);
}

/// The negative control "a device command after the refusal": a restart that refuses as the production sequence
/// does and then waits for the device once more leaves one command past the row's issued prefix, so the witness
/// rejects it at its first row.
#[test]
#[should_panic(expected = "no device command after the refusal")]
fn negative_control_a_restart_that_commands_the_device_after_its_refusal() {
    refuses_every_row(|client, local, card| {
        let refused = restart().run(client, local, card);
        if refused.is_err() {
            let _ = card.ready();
        }
        refused
    });
}

/// The defensive check of step 1: a record at `E = 0` behind a role read that selected the restart refuses `Fresh`.
/// One client reads the role of an owned record at `E > 0`. A raw store write then raises the generation at `E = 0`
/// under the same owner and active volume, and the restart on that client refuses at its step 1 with no flip, no
/// recovery hint, no device command and no store write. The raised record stands above the mark the role read left
/// in the client's log, so the restart's read raises that mark and the client stays in service. A second raw write
/// sets that record to `E = 1`, and the restart on the same client then issues every device command of `FULL`: the
/// check refuses `E = 0` alone. The first raw write stands for a writer outside the code, since no writer in it
/// leaves that record. The store client raises a generation by its flip and its supersession alone. The flip writes
/// `flip::flipped`'s record, which names the spare, a volume other than the active one, as the next generation's
/// active volume, and the supersession refuses a shared reach. Step 1 refuses a record that names another active
/// volume as `Deposed` ahead of this check, which the row `another active volume at E = 0` of
/// `refuse_at_each_check` holds, and no later flip returns to this volume: the reconciler raises a displaced
/// volume's record to at least active ahead of its flip, and names or activates a spare only while that spare's
/// record reads unused (ONE-TENURE-PER-VOLUME in `failover::reconcile`). The client's create writes only where no
/// record stands, and each of its other writes keeps the generation and keeps or raises `E`.
#[test]
fn a_generation_raised_at_e_zero_behind_the_role_read_refuses_fresh_before_any_device_command() {
    let store = store(shard_record(4), volume_record());
    let log = MemLog::default();
    let mark = || log.held().shard_mark(shard()).map(|(_, value)| value);
    let mut restarting = Client::open(store.clone(), log.clone()).unwrap();
    assert_eq!(
        crate::host::recover::role(&mut restarting, shard(), &restart_holder()),
        Ok(crate::host::Role::Restart),
        "premise: the role read of the owned record at E > 0 selects the restart"
    );
    let generation = shard_record(4).generation.get();
    assert_eq!(
        mark(),
        Some((generation, 4)),
        "premise: the role read left its mark in the client's log"
    );
    crate::failover::takeover::tests::rewrite(&store, |record| ShardRecord {
        generation: crate::net::ownership::ShardGeneration::new(generation + 1).unwrap(),
        attempts: 0,
        ..record
    });
    let raised = shard_now(&store);
    assert_eq!(
        (raised.owner, raised.active, raised.attempts),
        (host(), volume_id(), 0),
        "premise: the raised record keeps the owner and the active volume at E = 0"
    );
    let received = store.0.borrow().received();
    let mut card = Card::new();
    let run = restart().run(&mut restarting, &sample(), &mut card);
    assert_eq!(
        run.map(drop),
        Err(Refused {
            check: Check::Fresh,
            flip: None,
            recovery: None,
        })
    );
    assert_eq!(card.log, Vec::<&str>::new(), "no device command");
    assert!(
        !restarting.withdrawn(),
        "the raised record stands above the mark the role read left"
    );
    assert_eq!(
        mark(),
        Some((generation + 1, 0)),
        "the restart's read raised the mark in the client's log to the raised record"
    );
    assert_eq!(shard_now(&store), raised, "no store write");
    assert_eq!(
        store.0.borrow().received(),
        received,
        "the store received no write"
    );
    crate::failover::takeover::tests::rewrite(&store, |record| ShardRecord {
        attempts: 1,
        ..record
    });
    restart()
        .run(&mut restarting, &sample(), &mut card)
        .expect("the raised record at E = 1 restarts");
    assert_eq!(card.log, FULL, "the check refuses E = 0 alone");
}

/// Every `Check` falls in exactly one class: the flip on observed evidence or exhausted counters, the hold with a
/// recovery hint (DEVICE-FAILURE-HOLD), or neither. The match names every variant, so a new one cannot compile
/// without a class. A Report refusal flips exactly when its retirement trigger retires (ACTIONABLE-TRIGGER), the
/// evidence rule `Retirement::new` applies.
#[test]
fn a_restart_flips_only_on_observed_evidence() {
    use crate::failover::evidence::{PREEMPT_ABORTED, RESERVATION_CONFLICT};
    use crate::storage::page_coverage::{FenceRefused, FencingRefusal, Withdraw};
    use crate::storage::store::{Refusal, Regression};
    use Disposition as Class;
    let refusals = [
        NotSole::Excess,
        NotSole::Unreadable,
        NotSole::ReservationType,
        NotSole::DuplicateOwnRecord,
        NotSole::ForeignHolder,
        NotSole::ForeignRegistrant,
        NotSole::NotHolder,
    ];
    let failed = [
        None,
        Some(0x02),
        Some(RESERVATION_CONFLICT),
        Some(PREEMPT_ABORTED),
    ]
    .map(|status| Failed(status.map(|code| DeviceStatus::Nvme(code << 1))));
    let mut checks = vec![
        Check::Records(StoreError::Unavailable),
        Check::Deposed,
        Check::RecordedHolder,
        Check::Unheld,
        Check::Fresh,
        Check::Reach(crate::failover::records::Reach::Instance),
        Check::PastLimit(past_limit(2)),
        Check::SuffixOnly,
        Check::Named,
        Check::Coverage(FenceRefused::Fencing(FencingRefusal::PageCap)),
        Check::Coverage(FenceRefused::Fence(Withdraw::NewerFence {
            page: 0,
            fence: 9,
        })),
        Check::Coverage(FenceRefused::Fence(Withdraw::Store(
            StoreError::Unavailable,
        ))),
        Check::Coverage(FenceRefused::Unresolved { page: 0 }),
        Check::Volume(Trigger::VolumeState),
        Check::Volume(Trigger::Events),
        Check::Volume(Trigger::Modification),
        Check::Volume(Trigger::Layout(LayoutRefusal::TooFewSlots { slots: 2 })),
        Check::Exhausted(SessionRefusal::GenerationExhausted),
        Check::Exhausted(SessionRefusal::AttemptsExhausted),
        Check::Unobserved,
        Check::Unfenced,
        Check::Driver(Driver::LiveQueues),
        Check::Driver(Driver::KernelBinding),
        Check::Driver(Driver::StaleRecord),
        Check::Driver(Driver::GeometryMismatch),
        Check::Bump(StoreError::Unavailable),
        Check::Bump(StoreError::Unknown),
        Check::Bump(StoreError::Refused(Refusal::Condition)),
        Check::Confirm(StoreError::Unknown),
        Check::Confirm(StoreError::Refused(Refusal::Condition)),
        Check::Bump(StoreError::Log),
        Check::Bump(StoreError::Regression(Regression::Value(Key::Shard(
            shard(),
        )))),
    ];
    checks.extend(
        [
            Local::Absent,
            Local::Unreadable,
            Local::Invalid(RecordError::Torn),
            Local::Binding,
            Local::Retained,
            Local::Unenrolled,
            Local::Altered,
        ]
        .map(Check::Local),
    );
    for failed in failed {
        checks.extend([
            Check::Ready(failed),
            Check::HostId(failed),
            Check::FirstReport(failed),
            Check::Preempt(failed),
            Check::SecondReport(failed),
        ]);
    }
    for failed in failed {
        checks.extend([
            Check::Lineage(Lineage::Register(failed)),
            Check::Lineage(Lineage::Preempt(failed)),
        ]);
    }
    checks.push(Check::Lineage(Lineage::Superseded));
    checks.push(Check::Lineage(Lineage::Full));
    checks.extend(refusals.map(Check::NotHolding));
    checks.extend(refusals.map(Check::NotSole));
    for check in checks {
        let class = match &check {
            Check::Volume(_) | Check::Exhausted(_) => Class::Flip,
            Check::Local(Local::Retained) => Class::Flip,
            Check::NotHolding(refusal) | Check::NotSole(refusal) => {
                assert_eq!(
                    disposition(&check) == Class::Flip,
                    Trigger::Report(*refusal).retires(),
                    "{check:?}: the flip follows the trigger's evidence rule"
                );
                if refusal.observed() {
                    Class::Flip
                } else {
                    Class::Hold
                }
            }
            Check::RecordedHolder
            | Check::Lineage(_)
            | Check::Unheld
            | Check::Unfenced
            | Check::Unobserved
            | Check::Driver(_)
            | Check::Coverage(_)
            | Check::Ready(_)
            | Check::HostId(_)
            | Check::FirstReport(_)
            | Check::Bump(_)
            | Check::Preempt(_)
            | Check::SecondReport(_)
            | Check::Confirm(_) => Class::Hold,
            Check::Records(_)
            | Check::Deposed
            | Check::Fresh
            | Check::Reach(_)
            | Check::PastLimit(_)
            | Check::SuffixOnly
            | Check::Named
            | Check::Local(_) => Class::Neither,
        };
        assert_eq!(disposition(&check), class, "{check:?}");
    }
}

fn reach_fb(store: &Shared, card: &mut Card, local: &impl LocalSource) -> Restarted {
    card.log.clear();
    let restarted = restart().run(&mut client(store), local, card).unwrap();
    assert_eq!(card.log, FULL);
    assert_eq!(restarted.fenced().own(), own());
    restarted
}

#[derive(Clone, Copy, Debug)]
enum Crash {
    Device(usize),
    Bump(Arm),
    AfterFb,
}

#[test]
fn crash_at_each_step() {
    let mut crashes: Vec<Crash> = (0..FULL.len()).map(Crash::Device).collect();
    crashes.extend([
        Crash::Bump(Arm::Unavailable),
        Crash::Bump(Arm::Timeout { commit: false }),
        Crash::Bump(Arm::Timeout { commit: true }),
        Crash::Bump(Arm::Failure { commit: true }),
        Crash::AfterFb,
    ]);
    let n = 4;
    let read = Target::of(&shard_record(n));
    let bumped = Target {
        attempts: n + 1,
        ..read
    };
    for crash in crashes {
        let store = store(shard_record(n), volume_record());
        let mut card = Card::new();
        let mut activated = Vec::new();
        match crash {
            Crash::Device(at) => {
                card.stop_at = Some(at);
                let refused = restart()
                    .run(&mut client(&store), &sample(), &mut card)
                    .expect_err("the crash refuses");
                let check = match at {
                    0 => Check::Driver(Driver::LiveQueues),
                    1 => Check::Ready(Failed(None)),
                    2 => Check::HostId(Failed(None)),
                    3 => Check::FirstReport(Failed(None)),
                    4 => Check::Preempt(Failed(None)),
                    _ => Check::SecondReport(Failed(None)),
                };
                // DEVICE-FAILURE-HOLD: a crash at any device step, the driver start included, holds with no flip and
                // names the step-1 target, or the bumped target after the bump, as the recovery hint.
                let hint = if at >= 4 { bumped } else { read };
                assert_eq!(
                    (refused.check, refused.flip, refused.recovery),
                    (check, None, Some(hint)),
                    "{crash:?}"
                );
                assert_eq!(
                    card.log.len(),
                    at + 1,
                    "{crash:?}: the process stops at its crash"
                );
                card.stop_at = None;
            }
            Crash::Bump(arm) => {
                store.schedule(Arm::Pass);
                store.schedule(Arm::Pass);
                store.schedule(Arm::Pass);
                store.schedule(arm);
                let refused = restart()
                    .run(&mut client(&store), &sample(), &mut card)
                    .expect_err("the crash refuses");
                assert_eq!(refused.check, Check::Bump(StoreError::Unknown), "{crash:?}");
                assert_eq!(
                    (refused.flip, refused.recovery),
                    (None, Some(read)),
                    "{crash:?}: an unknown bump outcome holds"
                );
            }
            Crash::AfterFb => {
                let first = reach_fb(&store, &mut card, &sample());
                activated.push(first.session.get());
            }
        }
        let after = shard_record(shard_now(&store).attempts);
        let committed = after.attempts - n;
        let expected = match crash {
            Crash::Device(at) => u32::from(at >= 4),
            Crash::Bump(Arm::Timeout { commit } | Arm::Failure { commit }) => u32::from(commit),
            Crash::Bump(_) => 0,
            Crash::AfterFb => 1,
        };
        assert_eq!(
            committed, expected,
            "{crash:?}: the shard record after the crash"
        );
        let next = reach_fb(&store, &mut card, &sample());
        assert_eq!(
            next.session.epoch().get(),
            2 * after.attempts + 2,
            "{crash:?}"
        );
        activated.push(next.session.get());
        assert!(
            activated.len() < 2 || activated[0] != activated[1],
            "{crash:?}: sessions"
        );
        let final_attempts = shard_now(&store).attempts;
        assert_eq!(final_attempts, after.attempts + 1, "{crash:?}");
        let commits = store.0.borrow().commit_count(&Key::Shard(shard()));
        assert_eq!(
            commits as u32,
            1 + final_attempts - n + activated.len() as u32,
            "{crash:?}: every commit after the creation raised E by one or closed a start that took its tenure"
        );
    }
}

/// A plain restart over a tenure at `E = 1` issues the device commands of `FULL` once each in that order, so the one
/// ready report follows the driver inspection and precedes the host ID. It returns the session of its acknowledged
/// bump, `(g, owner, E + 1)`, and the stored shard record names the same target.
#[test]
fn a_plain_restart_returns_the_session_of_its_acknowledged_bump() {
    let store = store(shard_record(1), volume_record());
    let read = Target::of(&shard_now(&store));
    let bumped = Target {
        attempts: read.attempts + 1,
        ..read
    };
    let mut card = Card::new();
    let restarted = restart()
        .run(&mut client(&store), &sample(), &mut card)
        .expect("the restart reaches the fencing boundary");
    assert_eq!(card.log, FULL);
    assert_eq!(
        restarted.session().target(),
        bumped,
        "the session of the acknowledged bump"
    );
    assert_eq!(
        Target::of(&shard_now(&store)),
        bumped,
        "the shard record after the bump"
    );
}

/// A self Preempt-and-Abort that succeeds while unregistering its caller leaves nobody holding. Report #2 and the
/// rerun's Report #1 each refuse `Unheld` with no flip and the bumped target as the recovery hint (NO-HOLDER-HOLD): a
/// registration that ended without a preempt of another pair shows no volume loss, so the retained volume stays
/// active; the rerun issues no preempt and no bump.
#[test]
fn a_rerun_after_an_unregistering_preempt_refuses_at_report_1() {
    let n = 4;
    let store = store(shard_record(n), volume_record());
    let mut card = Card::new();
    card.fault = Some(Fault::PreemptUnregisters);
    let bumped = Target {
        attempts: n + 1,
        ..Target::of(&shard_record(n))
    };
    let first = restart()
        .run(&mut client(&store), &sample(), &mut card)
        .expect_err("Report #2 refuses");
    assert_eq!(
        (first.check, first.flip, first.recovery),
        (Check::Unheld, None, Some(bumped))
    );
    card.log.clear();
    let rerun = restart()
        .run(&mut client(&store), &sample(), &mut card)
        .expect_err("Report #1 refuses");
    assert_eq!(
        (rerun.check, rerun.flip, rerun.recovery),
        (Check::Unheld, None, Some(bumped))
    );
    assert_eq!(card.log, FULL[..4]);
    assert_eq!(shard_now(&store).attempts, n + 1);
}

/// DEVICE-FAILURE-HOLD after NO-HOLDER-HOLD: a self preempt that unregisters its caller leaves Report #2 refusing
/// `Unheld`. Each rerun whose ready wait, host ID or Report #1 then fails, with no completion, a generic status or
/// unparseable bytes, holds with no flip and the bumped target as the hint, and leaves the shard and volume records at their versions,
/// so a transient fault on a rerun cannot turn the hold into a cold replacement. The next clean rerun refuses `Unheld`
/// again.
#[test]
fn an_unheld_hold_survives_a_rerun_whose_device_step_fails() {
    let n = 4;
    let store = store(shard_record(n), volume_record());
    let mut card = Card::new();
    card.fault = Some(Fault::PreemptUnregisters);
    let bumped = Target {
        attempts: n + 1,
        ..Target::of(&shard_record(n))
    };
    let first = restart()
        .run(&mut client(&store), &sample(), &mut card)
        .expect_err("Report #2 refuses");
    assert_eq!((first.check, first.flip), (Check::Unheld, None));
    let versions = |store: &Shared| {
        let mut reader = client(store);
        (
            reader
                .read::<ShardRecord>(Key::Shard(shard()))
                .unwrap()
                .version(),
            reader
                .read::<VolumeRecord>(Key::Volume(volume_id()))
                .unwrap()
                .version(),
        )
    };
    let held = versions(&store);
    let reruns: [(Option<Fault>, Option<usize>, Check); 5] = [
        (Some(Fault::Ready(None)), None, Check::Ready(Failed(None))),
        (Some(Fault::HostId), None, Check::HostId(Failed(None))),
        (None, Some(3), Check::FirstReport(Failed(None))),
        (
            Some(Fault::FirstReportFails),
            None,
            Check::FirstReport(Failed(Some(DeviceStatus::Nvme(0x02 << 1)))),
        ),
        (
            Some(Fault::ReportTruncated(1)),
            None,
            Check::NotHolding(NotSole::Unreadable),
        ),
    ];
    for (fault, stop_at, check) in reruns {
        (card.fault, card.stop_at) = (fault, stop_at);
        card.log.clear();
        let rerun = restart()
            .run(&mut client(&store), &sample(), &mut card)
            .expect_err("the rerun's device step fails");
        assert_eq!(
            (rerun.check, rerun.flip, rerun.recovery),
            (check.clone(), None, Some(bumped)),
            "{check:?}"
        );
        assert_eq!(versions(&store), held, "{check:?}: no record write");
    }
    (card.fault, card.stop_at) = (None, None);
    card.log.clear();
    let last = restart()
        .run(&mut client(&store), &sample(), &mut card)
        .expect_err("the clean rerun refuses at Report #1");
    assert_eq!(
        (last.check, last.flip, last.recovery),
        (Check::Unheld, None, Some(bumped))
    );
    assert_eq!(card.log, FULL[..4]);
    assert_eq!(versions(&store), held);
}

/// A hold on a transient device failure, a generic status or an unreadable Report, ends with the rerun once the fault
/// clears; `crash_at_each_step` covers the steps that end with no completion. A failure before the bump
/// consumes no `E`, so the rerun activates `2n + 2`; a failure after the bump consumed one, so the rerun takes the
/// next `E` through its own bump and activates `2(n + 1) + 2`, never the held attempt's session (NoEpochReuse).
#[test]
fn a_rerun_after_each_held_device_failure_reaches_fb() {
    let n = 4;
    let status = |code: u16| Failed(Some(DeviceStatus::Nvme(code << 1)));
    let faults: [(Option<Fault>, Option<usize>, Check, u32); 5] = [
        (
            Some(Fault::FirstReportFails),
            None,
            Check::FirstReport(status(0x02)),
            0,
        ),
        (
            Some(Fault::ReportTruncated(1)),
            None,
            Check::NotHolding(NotSole::Unreadable),
            0,
        ),
        (
            Some(Fault::Preempt(0x02)),
            None,
            Check::Preempt(status(0x02)),
            1,
        ),
        (
            Some(Fault::ReportStatus(2, 0x02)),
            None,
            Check::SecondReport(status(0x02)),
            1,
        ),
        (
            Some(Fault::ReportTruncated(2)),
            None,
            Check::NotSole(NotSole::Unreadable),
            1,
        ),
    ];
    for (fault, stop_at, check, consumed) in faults {
        let store = store(shard_record(n), volume_record());
        let mut card = Card::new();
        (card.fault, card.stop_at) = (fault, stop_at);
        let refused = restart()
            .run(&mut client(&store), &sample(), &mut card)
            .expect_err("the device step fails");
        let held = Target {
            attempts: n + consumed,
            ..Target::of(&shard_record(n))
        };
        assert_eq!(
            (refused.check, refused.flip, refused.recovery),
            (check.clone(), None, Some(held)),
            "{check:?}"
        );
        assert_eq!(shard_now(&store).attempts, n + consumed, "{check:?}");
        (card.fault, card.stop_at) = (None, None);
        let rerun = reach_fb(&store, &mut card, &sample());
        assert_eq!(
            rerun.session.epoch().get(),
            2 * (n + consumed) + 2,
            "{check:?}: the rerun's own bump"
        );
        assert_eq!(shard_now(&store).attempts, n + consumed + 1, "{check:?}");
    }
}

/// An unknown bump outcome and the rerun's bump that loses to its late commit each hold with no flip and the step-1
/// target as the hint (DEVICE-FAILURE-HOLD), and the next run activates the next epoch.
#[test]
fn a_late_commit_of_an_earlier_bump_refuses_the_rerun_and_the_next_run_takes_the_next_epoch() {
    let n = 4;
    let store = store(shard_record(n), volume_record());
    let read = Target::of(&shard_record(n));
    let mut card = Card::new();
    store.schedule(Arm::Pass);
    store.schedule(Arm::Pass);
    store.schedule(Arm::Pass);
    store.schedule(Arm::Hold);
    let first = restart()
        .run(&mut client(&store), &sample(), &mut card)
        .expect_err("the held bump has an unknown outcome");
    assert_eq!(
        (first.check, first.flip, first.recovery),
        (Check::Bump(StoreError::Unknown), None, Some(read))
    );
    assert_eq!(
        shard_now(&store).attempts,
        n,
        "the held bump has not applied"
    );
    card.log.clear();
    let releasing = store.clone();
    card.on_report = Some(Box::new(move || {
        releasing.release();
    }));
    let rerun = restart()
        .run(&mut client(&store), &sample(), &mut card)
        .expect_err("the rerun's bump loses to the late commit");
    assert_eq!(
        rerun.check,
        Check::Bump(StoreError::Refused(
            crate::storage::store::Refusal::Condition
        ))
    );
    assert_eq!((rerun.flip, rerun.recovery), (None, Some(read)));
    assert_eq!(shard_now(&store).attempts, n + 1);
    let third = reach_fb(&store, &mut card, &sample());
    assert_eq!(third.session.epoch().get(), 2 * (n + 1) + 2);
    assert_eq!(shard_now(&store).attempts, n + 2);
}

struct Skewed(Shared);

impl crate::storage::store::Store for Skewed {
    fn namespace(&self) -> crate::failover::records::Namespace {
        self.0.namespace()
    }

    fn read(
        &mut self,
        key: &Key,
    ) -> Result<Option<crate::storage::store::Item>, crate::storage::store::Unavailable> {
        self.0.read(key)
    }

    fn write(
        &mut self,
        key: &Key,
        write: &crate::storage::store::Write,
    ) -> crate::storage::store::Outcome {
        use crate::storage::store::Outcome;
        match (self.0.write(key, write), key) {
            (Outcome::Committed(version), Key::Shard(_)) => {
                Outcome::Committed(version.next().unwrap())
            }
            (outcome, _) => outcome,
        }
    }

    fn request_us(&self) -> Option<u64> {
        self.0.request_us()
    }
}

#[test]
fn a_bump_that_commits_at_an_unexpected_version_names_the_committed_value() {
    let n = 4;
    let shared = store(shard_record(n), volume_record());
    let mut card = Card::new();
    let mut skewed = Client::open(Skewed(shared.clone()), MemLog::default()).unwrap();
    let refused = restart()
        .run(&mut skewed, &sample(), &mut card)
        .expect_err("the regression refuses");
    assert_eq!(
        refused.check,
        Check::Bump(StoreError::Regression(
            crate::storage::store::Regression::Value(Key::Shard(shard()))
        ))
    );
    let target = Target {
        attempts: n + 1,
        ..Target::of(&shard_record(n))
    };
    assert_eq!(
        (refused.flip, refused.recovery),
        (None, Some(target)),
        "a regression after the commit holds and names the committed target"
    );
    assert_eq!(card.log, FULL[..4]);
    assert_eq!(Target::of(&shard_now(&shared)), target);
}

#[test]
fn restart_reads_no_assignment() {
    reaches_fb_with_the_assignment_and_host_key_absent(|lock, _| lock.local());
}

/// Control for `restart_reads_no_assignment`: a host-local source that reads the signed assignment beside the
/// local record, and refuses when it is absent, makes the restart depend on the assignment, and the restart's
/// reach to FB fails.
#[test]
#[should_panic(expected = "check: Local(Unreadable)")]
fn negative_control_a_local_source_that_reads_the_assignment_stops_the_restart() {
    reaches_fb_with_the_assignment_and_host_key_absent(|lock, state| {
        std::fs::read(state.join("assignment")).map_err(|_| Local::Unreadable)?;
        lock.local()
    });
}

/// A host-local source the restart reads at step 2: `local`, given the owner lock and the state directory.
struct Sourced<'a, F>(&'a crate::bind::OwnerLock, &'a std::path::Path, F);

impl<F: Fn(&crate::bind::OwnerLock, &std::path::Path) -> Result<LocalRecord, Local>> LocalSource
    for Sourced<'_, F>
{
    fn local(&self) -> Result<LocalRecord, Local> {
        (self.2)(self.0, self.1)
    }
}

/// Removes the assignment and the host key from a seeded state directory and checks that the restart, reading the
/// host-local record through `local`, reaches FB at `E = 1` and activates epoch 4.
fn reaches_fb_with_the_assignment_and_host_key_absent(
    local: impl Fn(&crate::bind::OwnerLock, &std::path::Path) -> Result<LocalRecord, Local>,
) {
    let setup = crate::bind::authority_tests::Setup::new();
    std::fs::remove_file(setup.state.join("assignment")).unwrap();
    std::fs::remove_file(setup.state.join("host.key")).unwrap();
    let store = store(shard_record(1), volume_record());
    let source = Sourced(&setup.lock, &setup.state, local);
    let restarted = reach_fb(&store, &mut Card::new(), &source);
    assert_eq!(restarted.session().epoch().get(), 4);
}

#[test]
fn restart_ignores_a_conflicting_assignment() {
    use crate::failover::assignment_tests::{HOST_KEY, sample as assignment};
    let setup = crate::bind::authority_tests::Setup::new();
    let mut other = assignment();
    other.volume = "vol-0fffffffffffffff0".into();
    other.incarnation = crate::failover::identity::Incarnation::new(7).unwrap();
    std::fs::write(
        setup.state.join("assignment"),
        other.sign(&HOST_KEY).unwrap(),
    )
    .unwrap();
    let store = store(shard_record(1), volume_record());
    let restarted = reach_fb(&store, &mut Card::new(), &setup.lock);
    assert_eq!(restarted.session().epoch().get(), 4);
}

#[test]
fn the_owner_lock_local_source_refuses_each_unusable_record() {
    use std::os::unix::fs::PermissionsExt;
    type Damage = fn(&std::path::Path);
    let rows: [(&str, Damage, Local); 4] = [
        (
            "absent",
            |state| std::fs::remove_file(state.join("authority")).unwrap(),
            Local::Absent,
        ),
        (
            "state directory open to others",
            |state| {
                std::fs::set_permissions(state, std::fs::Permissions::from_mode(0o755)).unwrap()
            },
            Local::Unreadable,
        ),
        (
            "record file open to others",
            |state| {
                std::fs::set_permissions(
                    state.join("authority"),
                    std::fs::Permissions::from_mode(0o644),
                )
                .unwrap()
            },
            Local::Unreadable,
        ),
        (
            "torn",
            |state| {
                std::fs::write(state.join("authority"), torn_bytes()).unwrap();
            },
            Local::Invalid(RecordError::Torn),
        ),
    ];
    for (name, edit, refusal) in rows {
        let setup = crate::bind::authority_tests::Setup::new();
        edit(&setup.state);
        let store = store(shard_record(1), volume_record());
        let mut card = Card::new();
        let refused = restart()
            .run(&mut client(&store), &setup.lock, &mut card)
            .unwrap_err();
        assert_eq!(refused.check, Check::Local(refusal), "{name}");
        assert!(card.log.is_empty(), "{name}");
        std::fs::set_permissions(&setup.state, std::fs::Permissions::from_mode(0o700)).unwrap();
    }
}

#[test]
fn fb_value_passes_the_attach_gate_without_a_gate_command() {
    use crate::failover::serving::State;
    use crate::storage::gate_fixture::{arena, attach_reserving, ticks};
    let store = store(shard_record(2), volume_record());
    let mut card = Card::new();
    let restarted = reach_fb(&store, &mut card, &sample());
    let expected = (
        restarted.session().generation(),
        restarted.session().epoch(),
    );
    let (authority, _) = crate::storage::ServingAuthority::restarted(
        restart().bounds,
        Box::new(ZeroClock),
        restarted,
    );
    let arena = arena();
    let storage = crate::storage::owner_fixture::storage(8);
    let (mut volume, control, registry) = attach_reserving(&storage, &arena, authority);
    {
        let mut registry = registry.borrow_mut();
        registry.entries.push(holder(own(), 10));
        registry.rtype = 2;
    }
    ticks(&mut volume, &control, 4);
    assert_eq!(
        (volume.authority_state(), volume.authority_withdrawal()),
        (State::Recovering, None)
    );
    let token = volume
        .serving_token()
        .expect("the crossing issues the token");
    assert_eq!((token.exhid, token.key), (own().exhid, own().key));
    assert_eq!((token.generation, token.epoch), expected);
    let log = registry.borrow().log.clone();
    assert!(
        !log.is_empty() && log.iter().all(|command| command.is_report()),
        "no Register, Acquire or Preempt-and-Abort at the gate; only the periodic Reports after the crossing: {log:?}"
    );
}

pub(crate) fn standby_host() -> Host {
    Host::new(host().get() + 100).unwrap()
}

pub(crate) fn standby_pair() -> Pair {
    Pair {
        exhid: Exhid::new([0x5a; 16]).unwrap(),
        key: crate::failover::identity::Key::decode((3 << 32) | 3).unwrap(),
    }
}

/// The owner's volume with a standby attached after it and both pairs enrolled.
pub(crate) fn with_standby() -> VolumeRecord {
    lineage(&[(standby_host(), standby_pair())])
}

fn shard_version(store: &Shared) -> crate::storage::store::Version {
    client(store)
        .read::<ShardRecord>(Key::Shard(shard()))
        .unwrap()
        .version()
}

/// Runs the restart over `volume` and `local` and asserts that it refused with `check` before any device command,
/// left the shard record's version, and requested `flip`.
fn refuses_before_commands(
    holder: Holder,
    volume: VolumeRecord,
    local: Result<LocalRecord, Local>,
    check: Check,
    flip: Option<Target>,
) {
    let store = store(shard_record(4), volume);
    let before = shard_version(&store);
    let mut card = Card::new();
    let refused = restart_of(shard(), holder)
        .run(&mut client(&store), &Stored(local), &mut card)
        .unwrap_err();
    assert_eq!((&refused.check, refused.flip), (&check, flip), "{check:?}");
    assert!(card.log.is_empty(), "{check:?}");
    assert_eq!(shard_version(&store), before, "{check:?}");
}

/// An own record the volume record does not enroll refuses before any device command and requests no flip, since
/// host-local state never retires a retained volume, as the absent, unreadable, torn and misbound rows of
/// `local_rows` also show; a re-attach of the own host whose pair pins its earlier attach refuses the same way, and a
/// retained refusal keeps its flip.
#[test]
fn a_missing_own_record_refuses_without_requesting_a_flip() {
    let stale = VolumeRecord {
        next: 3,
        events: vec![
            volume_record().events[0],
            AttachmentEvent {
                seq: 1,
                kind: EventKind::Detach,
                host: host(),
                era: ERA,
                instance: None,
            },
            AttachmentEvent {
                seq: 2,
                ..volume_record().events[0]
            },
        ],
        ..volume_record()
    };
    let unenrolled = VolumeRecord {
        pairs: Vec::new(),
        ..volume_record()
    };
    refuses_before_commands(
        restart_holder(),
        unenrolled,
        Ok(local_record()),
        Check::Local(Local::Unenrolled),
        None,
    );
    refuses_before_commands(
        restart_holder(),
        stale,
        Ok(local_record()),
        Check::Local(Local::Unenrolled),
        None,
    );
    refuses_before_commands(
        restart_holder(),
        volume_record(),
        Err(Local::Retained),
        Check::Local(Local::Retained),
        Some(Target::of(&shard_record(4))),
    );
}

/// A local record whose pair differs from the pair the volume record enrolls for this attach refuses before any
/// device command and requests no flip.
#[test]
fn an_altered_local_record_refuses_without_requesting_a_flip() {
    let altered = VolumeRecord {
        pairs: vec![RecordedPair {
            pair: Pair {
                key: foreign().key,
                ..own()
            },
            ..volume_record().pairs[0]
        }],
        ..volume_record()
    };
    refuses_before_commands(
        restart_holder(),
        altered,
        Ok(local_record()),
        Check::Local(Local::Altered),
        None,
    );
}

/// An enrolled standby's registration survives the self Preempt-and-Abort, which names the own pair, and the
/// restart reaches FB at `(g, 2E + 2)`. The serving authority built from it carries the recorded pairs, so its
/// periodic Reports list the standby as registered while the owner continues serving.
/// The authority retains ended attach pairs from the restart's volume record, so the registrant judgment returns
/// `Recorded` for a live standby and `Ended` for a detached one.
#[test]
fn an_enrolled_standby_registration_survives_the_restart() {
    use crate::failover::serving::State;
    use crate::storage::RegistrantJudgment;
    use crate::storage::gate_fixture::{arena, attach_reserving, ticks};
    let mut detached = with_standby();
    detached.push(EventKind::Detach, standby_host(), ERA);
    for (record, judgment) in [
        (with_standby(), RegistrantJudgment::Recorded),
        (detached, RegistrantJudgment::Ended),
    ] {
        let store = store(shard_record(4), record);
        let mut card = Card::new();
        card.entries.push(Registrant {
            holder: false,
            ..holder(standby_pair(), 2)
        });
        let restarted = reach_fb(&store, &mut card, &sample());
        assert_eq!(restarted.session().epoch().get(), 10);
        assert_eq!(restarted.session().generation(), shard_of().generation);
        assert_eq!(shard_now(&store).attempts, 5);
        let (authority, _) = crate::storage::ServingAuthority::restarted(
            restart().bounds,
            Box::new(ZeroClock),
            restarted,
        );
        let arena = arena();
        let storage = crate::storage::owner_fixture::storage(8);
        let (mut volume, control, registry) = attach_reserving(&storage, &arena, authority);
        {
            let mut registry = registry.borrow_mut();
            registry.rtype = 2;
            registry.entries.extend([
                holder(own(), 10),
                Registrant {
                    holder: false,
                    ..holder(standby_pair(), 11)
                },
            ]);
        }
        ticks(&mut volume, &control, 8);
        let reports = registry
            .borrow()
            .log
            .iter()
            .filter(|command| command.is_report())
            .count();
        assert!(reports > 0, "the serving authority evaluated a Report");
        let report = volume.authority_report();
        assert_eq!(report.state, State::Recovering);
        assert_eq!(report.own_records, Some(1));
        assert_eq!(
            (report.withdrawal, report.flip, report.pending),
            (None, None, false),
            "the restart's recorded pairs admit the standby"
        );
        assert_eq!(report.registrants, Some(judgment));
    }
}

/// OVER-BOUND-NO-FLIP: under `N_reg = 1`, Report #1 lists the own holder and the enrolled standby, so it is over the
/// bound with every registrant recorded. Under reservation limits wider than `N_reg` the parser reads the entries, and
/// the restart refuses after Report #1 with `Check::Unobserved`, no flip, no bump and no later device command. An
/// unrecorded second registrant under the same bound still refuses with `Excess` and the flip. Under limits equal to
/// `N_reg` the parser reads the one row above the bound, so the recorded standby beside the own holder refuses
/// `Unobserved` with no flip as well (FULL-ABOVE-HOLDS), and a count two above the bound refuses `Excess` with the
/// flip before the entries are read: over three recorded pairs that account for three rows, the wider limits read
/// the rows and refuse `Unobserved` with no flip, and limits equal to `N_reg` refuse `Excess` with the flip.
#[test]
fn an_enrolled_standby_over_a_narrow_bound_refuses_the_restart_without_a_flip() {
    let narrow = Restart {
        bounds: crate::failover::bounds::Bounds::new(1, 1, u64::MAX, 100, 100, 0).unwrap(),
        ..restart()
    };
    for (second, check, flip) in [
        (standby_pair(), Check::Unobserved, None),
        (
            crate::storage::gate_fixture::foreign(),
            Check::NotHolding(NotSole::Excess),
            Some(Target::of(&shard_record(4))),
        ),
    ] {
        let store = store(shard_record(4), with_standby());
        let mut card = Card::new();
        card.entries.push(Registrant {
            holder: false,
            ..holder(second, 2)
        });
        let refused = narrow
            .run(&mut client(&store), &sample(), &mut card)
            .unwrap_err();
        let hint = flip.is_none().then(|| Target::of(&shard_record(4)));
        assert_eq!(
            (refused.check, refused.flip, refused.recovery),
            (check, flip, hint)
        );
        assert_eq!(card.log, FULL[..4]);
        assert_eq!(shard_now(&store).attempts, 4, "no bump");
    }
    let store = self::store(shard_record(4), with_standby());
    let mut card = Card::new();
    card.entries.extend([
        Registrant {
            holder: false,
            ..holder(standby_pair(), 2)
        },
        Registrant {
            holder: false,
            ..holder(standby_pair(), 3)
        },
    ]);
    let refused = narrow
        .run(&mut client(&store), &sample(), &mut card)
        .unwrap_err();
    assert_eq!(
        (refused.check, refused.flip),
        (
            Check::NotHolding(NotSole::Excess),
            Some(Target::of(&shard_record(4)))
        ),
        "every listed pair recorded and a count above the recorded pairs"
    );
    let parsed = Restart {
        limits: crate::storage::ReservationLimits::new(1, 2, 100, 100).unwrap(),
        ..narrow
    };
    let store = self::store(shard_record(4), with_standby());
    let mut card = Card::new();
    card.entries.push(Registrant {
        holder: false,
        ..holder(standby_pair(), 2)
    });
    let refused = parsed
        .run(&mut client(&store), &sample(), &mut card)
        .unwrap_err();
    assert_eq!(
        (refused.check, refused.flip, refused.recovery),
        (Check::Unobserved, None, Some(Target::of(&shard_record(4)))),
        "a parser at N_reg reads the one row above the bound, so every listed pair is shown recorded"
    );
    assert_eq!(card.log, FULL[..4]);
    assert_eq!(shard_now(&store).attempts, 4, "no bump");
    let mut card = Card::new();
    card.entries.extend([
        Registrant {
            holder: false,
            ..holder(standby_pair(), 2)
        },
        Registrant {
            holder: false,
            ..holder(standby_pair(), 3)
        },
    ]);
    let refused = parsed
        .run(&mut client(&store), &sample(), &mut card)
        .unwrap_err();
    assert_eq!(
        (refused.check, refused.flip),
        (
            Check::NotHolding(NotSole::Excess),
            Some(Target::of(&shard_record(4)))
        ),
        "a count two above the bound requests the flip; these rows read Excess to a parser that lists them as well"
    );
    assert_eq!(card.log, FULL[..4]);
    // Three recorded pairs account for three rows, so the parse that lists the rows refuses `Unobserved`.
    let three = || {
        let store = self::store(
            shard_record(4),
            lineage(&[(standby_host(), standby_pair()), (b_host(), b_pair())]),
        );
        let mut card = Card::new();
        card.entries.extend([
            Registrant {
                holder: false,
                ..holder(standby_pair(), 2)
            },
            Registrant {
                holder: false,
                ..holder(b_pair(), 3)
            },
        ]);
        (store, card)
    };
    let (store, mut card) = three();
    let refused = narrow
        .run(&mut client(&store), &sample(), &mut card)
        .unwrap_err();
    assert_eq!(
        (refused.check, refused.flip, refused.recovery),
        (Check::Unobserved, None, Some(Target::of(&shard_record(4)))),
        "limits above N_reg list the three rows, and the three recorded pairs account for them"
    );
    let (store, mut card) = three();
    let refused = parsed
        .run(&mut client(&store), &sample(), &mut card)
        .unwrap_err();
    assert_eq!(
        (refused.check, refused.flip, refused.recovery),
        (
            Check::NotHolding(NotSole::Excess),
            Some(Target::of(&shard_record(4))),
            None
        ),
        "a parser at N_reg refuses a count two above the bound before reading the entries"
    );
    assert_eq!(card.log, FULL[..4]);
    assert_eq!(shard_now(&store).attempts, 4, "no bump");
}

/// A recorded pair listed on two controllers beside the own holder, one row above the bound: three rows over two
/// recorded pairs under `N_reg = 2`. Under reservation limits equal to `N_reg`, as attach requires, the restart
/// judges Report #1 under `N_reg + 1` (FULL-ABOVE-HOLDS): the count stands within that bound, where each row is
/// judged by its pair alone, so the restart refuses `Unobserved` with no flip, the step-1 target as the recovery
/// hint, no bump and no command after Report #1. Under limits wider than `N_reg` the Report stands over the bound
/// and its count exceeds the recorded pairs, a comparison that assumes one controller per pair, so the restart
/// refuses `Excess` with the flip. Under `N_reg = 3` the same rows stand within the bound, and the restart reaches
/// its fencing boundary over them.
#[test]
fn a_recorded_pair_on_two_controllers_one_above_the_bound_holds_under_limits_at_the_bound() {
    use crate::failover::bounds::Bounds;
    use crate::storage::ReservationLimits;
    let at = Target::of(&shard_record(4));
    let two_controllers = || {
        let mut card = Card::new();
        card.entries.extend([2, 3].map(|cntlid| Registrant {
            holder: false,
            ..holder(standby_pair(), cntlid)
        }));
        card
    };
    let over = |n_reg, limits| Restart {
        bounds: Bounds::new(n_reg, 1, u64::MAX, 100, 100, 0).unwrap(),
        limits,
        ..restart()
    };
    let at_the_bound = |n_reg| ReservationLimits::new(n_reg, 2, 100, 100).unwrap();
    let rows: [(&str, ReservationLimits, Check, Option<Target>); 2] = [
        (
            "limits equal to N_reg",
            at_the_bound(2),
            Check::Unobserved,
            None,
        ),
        (
            "limits wider than N_reg",
            limits(),
            Check::NotHolding(NotSole::Excess),
            Some(at),
        ),
    ];
    for (case, limits, check, flip) in rows {
        let store = store(shard_record(4), with_standby());
        let mut card = two_controllers();
        let refused = over(2, limits)
            .run(&mut client(&store), &sample(), &mut card)
            .unwrap_err();
        let hint = flip.is_none().then_some(at);
        assert_eq!(
            (&refused.check, refused.flip, refused.recovery),
            (&check, flip, hint),
            "{case}"
        );
        assert_eq!(card.log, FULL[..4], "{case}: no command after Report #1");
        assert_eq!(shard_now(&store), shard_record(4), "{case}: no bump");
    }
    let store = store(shard_record(4), with_standby());
    let mut card = two_controllers();
    let served = over(3, at_the_bound(3)).run(&mut client(&store), &sample(), &mut card);
    assert!(served.is_ok(), "within the bound: {:?}", served.err());
    assert_eq!(card.log, FULL, "the self preempt and Report #2");
    assert_eq!(shard_now(&store), shard_record(5), "the bump");
}

/// A standby in `peers` that attached before enrolling its pair lets the restart reach FB with only `own()` recorded;
/// the same attach without a matching peer refuses at step 1 with the flip, before any device command.
#[test]
fn a_bound_standby_attach_before_its_enrollment_keeps_the_restart() {
    let pending = VolumeRecord {
        pairs: volume_record().pairs,
        ..with_standby()
    };
    let peers = [Peer {
        host: standby_host(),
        instance: InstanceId::new("i-0bbbbbbbbbbbbbbb0").unwrap(),
    }];
    let store = store(shard_record(4), pending.clone());
    let mut card = Card::new();
    let restarted = Restart {
        peers: &peers,
        ..restart()
    }
    .run(&mut client(&store), &sample(), &mut card)
    .unwrap();
    assert_eq!(card.log, FULL);
    assert_eq!(shard_now(&store).attempts, 5);
    let parts = restarted.into_parts();
    assert_eq!((parts.recorded, parts.late), (vec![own()], 0));
    refuses_before_commands(
        restart_holder(),
        pending,
        Ok(local_record()),
        Check::Volume(Trigger::Events),
        Some(Target::of(&shard_record(4))),
    );
}

/// A format-2 detach preserves the standby's recorded pair. When that pair holds at Report #1, the owner's restart
/// holds with `RecordedHolder`, returns `None` for the flip, and preserves the shard record: the holder's host has no
/// live attach and no fence mark.
#[test]
fn a_holder_recorded_for_an_ended_attach_holds_the_lineage_arm() {
    for kind in [EventKind::Detach, EventKind::Force] {
        let mut detached = with_standby();
        detached.push(kind, standby_host(), ERA);
        holds_the_lineage_arm_over(detached);
    }
}

/// `standby_pair()` pins the standby host's ended entry; a different pair pins its later live attach. The owner's
/// restart stops at Report #1 with `Check::RecordedHolder`, preserving the holder and the shard record.
#[test]
fn a_holder_whose_pair_pins_an_ended_entry_beside_its_host_s_live_attach_holds_the_lineage_arm() {
    let two = attached_again(standby_attach_ended(None));
    assert!(two.live(standby_host()).is_some());
    holds_the_lineage_arm_over(two);
}

#[test]
fn a_holder_whose_pair_pins_an_entry_ahead_of_its_host_s_marked_one_holds_the_lineage_arm() {
    let first = instance_of(1);
    let ended = standby_attach_ended(Some(first));
    let at = ended.pinned_attach(standby_host(), standby_pair()).unwrap();
    let mut marked = ended.clone();
    marked.push(EventKind::Detach, standby_host(), ERA).unwrap();
    assert_eq!(marked.deposed(standby_host()), Some((at, first)));
    preempts_the_standby_through_the_arm(marked);

    let mut later = attached_again(ended);
    let again = later.live(standby_host()).unwrap();
    let entry = later.events.iter_mut().find(|event| event.seq == again);
    let entry = entry.unwrap();
    (entry.kind, entry.instance) = (EventKind::Ended, Some(instance_of(2)));
    later.push(EventKind::Detach, standby_host(), ERA).unwrap();
    assert_eq!(later.deposed(standby_host()), Some((again, instance_of(2))));
    holds_the_lineage_arm_over(later);
}

fn instance_of(number: u8) -> InstanceId {
    InstanceId::new(&format!("i-0bbbbbbbbbbbbbbb{number}")).unwrap()
}

fn standby_attach_ended(instance: Option<InstanceId>) -> VolumeRecord {
    let mut volume = with_standby();
    let at = volume.live(standby_host()).unwrap();
    let entry = volume.events.iter_mut().find(|event| event.seq == at);
    let entry = entry.unwrap();
    (entry.kind, entry.instance) = (EventKind::Ended, instance);
    volume
}

fn attached_again(mut volume: VolumeRecord) -> VolumeRecord {
    volume.push(EventKind::Attach, standby_host(), ERA);
    let again = Pair {
        exhid: Exhid::new([0x6b; 16]).unwrap(),
        key: volume.attach_key(standby_host()).unwrap(),
    };
    let bounds = crate::storage::gate_fixture::bounds_of(limits());
    let enrolled = volume.enroll(standby_host(), again, &bounds);
    enrolled.unwrap().unwrap()
}

fn holds_the_lineage_arm_over(volume: VolumeRecord) {
    let at = volume.pinned_attach(standby_host(), standby_pair());
    assert_ne!(volume.live(standby_host()), at);
    let store = self::store(shard_record(4), volume);
    let before = crate::storage::store_tests::stored(&store);
    let mut card = Card::new();
    card.entries = vec![
        Registrant {
            holder: false,
            ..holder(own(), 1)
        },
        holder(standby_pair(), 2),
    ];
    let held = restart()
        .run(&mut client(&store), &sample(), &mut card)
        .unwrap_err();
    assert_eq!((held.check, held.flip), (Check::RecordedHolder, None));
    assert_eq!(card.log, FULL[..4]);
    assert!(card.preempted.is_empty());
    assert_eq!(crate::storage::store_tests::stored(&store), before);
}

/// Runs the owner's restart over `volume` with `standby_pair()` holding at Report #1, and asserts that it takes the
/// lineage arm, preempts that pair's key and reaches FB at the bumped tenure with the shard record bumped once.
fn preempts_the_standby_through_the_arm(volume: VolumeRecord) {
    let store = self::store(shard_record(4), volume);
    let before = crate::storage::store_tests::stored(&store);
    let mut card = Card::new();
    card.entries = vec![
        Registrant {
            holder: false,
            ..holder(own(), 1)
        },
        holder(standby_pair(), 2),
    ];
    let restarted = restart()
        .run(&mut client(&store), &sample(), &mut card)
        .expect("a holder the volume record lists takes the lineage arm with no flip");
    assert!(restarted.lineage());
    assert_eq!(restarted.session().target(), Target::of(&shard_record(5)));
    assert_eq!(card.log, ARM);
    assert_eq!(card.preempted, [standby_pair().key]);
    let (version, record) = crate::storage::store_tests::stored(&store);
    let closed = before.0.next().and_then(|bumped| bumped.next());
    assert_eq!((Some(version), record), (closed, shard_record(5)));
}

/// The lineage arm requires the volume record to list the pair holding the reservation at Report #1: an unrecorded
/// holder refuses the restart with the flip.
#[test]
#[should_panic(expected = "a holder the volume record lists takes the lineage arm with no flip")]
fn negative_control_an_unrecorded_holder_fails_the_recorded_holder_refusal() {
    let mut unrecorded = lineage(&[]);
    unrecorded.push(EventKind::Attach, standby_host(), ERA);
    unrecorded.push(EventKind::Detach, standby_host(), ERA);
    preempts_the_standby_through_the_arm(unrecorded);
}

/// An enrolled standby takes no tenure: its restart and its fresh start are deposed before any device command with
/// flip set to None. While the shard record names the owner, the owner's restart preempts the live enrolled standby
/// through its lineage arm when Report #1 identifies it as holder, and refuses `RecordedHolder` with no flip and the
/// bumped target as the recovery hint when Report #2 does. It is deposed once the shard record names the standby's
/// host.
#[test]
fn an_enrolled_standby_takes_no_tenure() {
    use crate::failover::fresh::tests as fresh;
    let standby = Holder {
        host: standby_host(),
        instance: InstanceId::new("i-0bbbbbbbbbbbbbbb0").unwrap(),
        ..restart_holder()
    };
    refuses_before_commands(
        standby,
        with_standby(),
        Ok(local_record()),
        Check::Deposed,
        None,
    );
    let store = fresh::store(fresh::shard_record(0), with_standby());
    let before = shard_version(&store);
    let log = fresh::Log::default();
    let refused = fresh::fresh_of(shard(), standby)
        .run(
            &mut client(&store),
            &mut fresh::plane(),
            &mut fresh::records(&log),
            &mut fresh::Card::new(&log),
            &mut crate::failover::fresh::Refusals::default(),
        )
        .unwrap_err();
    assert_eq!(
        (refused.check, refused.flip),
        (crate::failover::fresh::Check::Deposed, None)
    );
    assert!(log.borrow().is_empty());
    assert_eq!(shard_version(&store), before);

    let store = self::store(shard_record(4), with_standby());
    let mut card = Card::new();
    card.entries = vec![
        Registrant {
            holder: false,
            ..holder(own(), 1)
        },
        holder(standby_pair(), 2),
    ];
    let restarted = restart()
        .run(&mut client(&store), &sample(), &mut card)
        .unwrap();
    assert!(restarted.lineage());
    assert_eq!(card.log, ARM);
    assert_eq!(card.preempted, [standby_pair().key]);
    assert_eq!(shard_now(&store).attempts, 5);

    let store = self::store(shard_record(4), with_standby());
    let mut card = Card::new();
    card.fault = Some(Fault::PreemptLeaves(|entries| {
        entries[0].holder = false;
        entries.push(holder(standby_pair(), 2));
    }));
    let refused = restart()
        .run(&mut client(&store), &sample(), &mut card)
        .unwrap_err();
    assert_eq!(
        refused,
        Refused {
            check: Check::RecordedHolder,
            flip: None,
            recovery: Some(Target::of(&shard_record(5))),
        }
    );
    assert_eq!(card.log, FULL);

    let spare_host = shard_of().spare.unwrap().1;
    let successor = lineage(&[(spare_host, standby_pair())]);
    let store = self::store(shard_record(4), successor);
    let mut card = Card::new();
    card.entries = vec![
        Registrant {
            holder: false,
            ..holder(own(), 1)
        },
        holder(standby_pair(), 2),
    ];
    let flipper = store.clone();
    card.on_report = Some(Box::new(move || {
        let mut writer = client(&flipper);
        let read = writer.read::<ShardRecord>(Key::Shard(shard())).unwrap();
        writer.flip(&read).unwrap();
    }));
    let refused = restart()
        .run(&mut client(&store), &sample(), &mut card)
        .unwrap_err();
    assert_eq!(
        (refused.check, refused.flip),
        (Check::Deposed, None),
        "a shard record naming the holder's host at a later tenure"
    );
    assert_eq!(card.log, FULL[..4]);
}

/// Report #1 names a standby whose pair the volume record enrolled after step 1 read it: the restart re-reads the
/// volume record and reaches FB. The restart refuses with a flip when the re-read volume record lacks a reported registrant.
#[test]
fn a_report_is_judged_against_a_volume_record_read_after_it() {
    let store = store(shard_record(4), volume_record());
    let mut card = Card::new();
    card.entries.push(Registrant {
        holder: false,
        ..holder(standby_pair(), 2)
    });
    let writer = store.clone();
    card.on_report = Some(Box::new(move || {
        let mut standby = client(&writer);
        let read = standby
            .read::<VolumeRecord>(Key::Volume(volume_id()))
            .unwrap();
        standby.replace(&read, with_standby()).unwrap();
    }));
    let restarted = reach_fb(&store, &mut card, &sample());
    assert_eq!(shard_now(&store).attempts, 5);
    assert_eq!(restarted.session().epoch().get(), 10);

    let store = self::store(shard_record(4), volume_record());
    let mut card = Card::new();
    card.entries.push(Registrant {
        holder: false,
        ..holder(standby_pair(), 2)
    });
    let refused = restart()
        .run(&mut client(&store), &sample(), &mut card)
        .unwrap_err();
    assert_eq!(
        (refused.check, refused.flip),
        (
            Check::NotHolding(NotSole::ForeignRegistrant),
            Some(Target::of(&shard_record(4)))
        )
    );
}

/// DEPOSE-ONLY-BY-SUCCESSOR needs the Report's holder to be the later owner's enrolled pair: under a shard record at a
/// later tenure naming the standby's host, a foreign holder refuses with `ForeignHolder` and the step-1 flip.
#[test]
fn a_later_tenure_deposes_only_through_its_owners_enrolled_holder() {
    let spare_host = shard_of().spare.unwrap().1;
    let successor = lineage(&[(spare_host, standby_pair())]);
    let store = self::store(shard_record(4), successor);
    let mut card = Card::new();
    card.entries = vec![
        Registrant {
            holder: false,
            ..holder(own(), 1)
        },
        holder(foreign(), 2),
    ];
    let flipper = store.clone();
    card.on_report = Some(Box::new(move || {
        let mut writer = client(&flipper);
        let read = writer.read::<ShardRecord>(Key::Shard(shard())).unwrap();
        writer.flip(&read).unwrap();
    }));
    let refused = restart()
        .run(&mut client(&store), &sample(), &mut card)
        .unwrap_err();
    assert_eq!(
        (refused.check, refused.flip),
        (
            Check::NotHolding(NotSole::ForeignHolder),
            Some(Target::of(&shard_record(4)))
        )
    );
    assert_eq!(card.log, FULL[..4]);
}

/// A standby that detached and re-attached keeps only its earlier attach's pair, which enrolls nothing for its live
/// attach: unbound, step 1 retires with `Events` and the flip before any device command; bound as a peer, its pending
/// enrollment lets the restart reach FB.
#[test]
fn a_reattached_standby_with_only_its_earlier_pair_needs_its_binding() {
    let mut reattached = with_standby();
    reattached.push(EventKind::Detach, standby_host(), ERA);
    reattached.push(EventKind::Attach, standby_host(), ERA);
    refuses_before_commands(
        restart_holder(),
        reattached.clone(),
        Ok(local_record()),
        Check::Volume(Trigger::Events),
        Some(Target::of(&shard_record(4))),
    );
    let peers = [Peer {
        host: standby_host(),
        instance: InstanceId::new("i-0bbbbbbbbbbbbbbb0").unwrap(),
    }];
    let store = store(shard_record(4), reattached);
    let mut card = Card::new();
    Restart {
        peers: &peers,
        ..restart()
    }
    .run(&mut client(&store), &sample(), &mut card)
    .unwrap();
    assert_eq!(card.log, FULL);
}

/// The volume record `admit` rereads after either Report passes step 1's checks again: a modification recorded with
/// the standby's enrollment refuses with `Modification` and the flip, and a reread that enrolls no pair or another
/// pair for the own attach refuses with `Unenrolled` or `Altered` and no flip. After Report #1 neither bumps; after
/// Report #2, whose unrecorded registrant the preempt leaves, the flip names the bumped tenure.
#[test]
fn the_reread_volume_record_passes_step_one_again() {
    type Edit = fn(VolumeRecord) -> VolumeRecord;
    let rows: [(Edit, Check, Option<Target>); 3] = [
        (
            |held| VolumeRecord {
                modification: Some(Modification::InProgress),
                ..held
            },
            Check::Volume(Trigger::Modification),
            Some(Target::of(&shard_record(4))),
        ),
        (
            |held| VolumeRecord {
                pairs: vec![held.pairs[1]],
                fence: (1 << 32) | 10,
                ..held
            },
            Check::Local(Local::Unenrolled),
            None,
        ),
        (
            |held| VolumeRecord {
                pairs: vec![
                    RecordedPair {
                        pair: Pair {
                            key: foreign().key,
                            ..own()
                        },
                        ..held.pairs[0]
                    },
                    held.pairs[1],
                ],
                fence: (1 << 32) | 10,
                ..held
            },
            Check::Local(Local::Altered),
            None,
        ),
    ];
    for &(edit, ref check, flip) in &rows {
        let store = store(shard_record(4), volume_record());
        let mut card = Card::new();
        card.entries.push(Registrant {
            holder: false,
            ..holder(standby_pair(), 2)
        });
        let writer = store.clone();
        card.on_report = Some(Box::new(move || {
            let mut standby = client(&writer);
            let read = standby
                .read::<VolumeRecord>(Key::Volume(volume_id()))
                .unwrap();
            standby.replace(&read, edit(with_standby())).unwrap();
        }));
        let refused = restart()
            .run(&mut client(&store), &sample(), &mut card)
            .unwrap_err();
        assert_eq!((&refused.check, refused.flip), (check, flip), "{check:?}");
        assert_eq!(card.log, FULL[..4], "{check:?}");
        assert_eq!(shard_now(&store).attempts, 4, "{check:?}");
    }
    for (edit, check, flip) in rows {
        let store = store(shard_record(4), volume_record());
        let mut card = Card::new();
        card.fault = Some(Fault::PreemptLeaves(|entries| {
            entries.push(Registrant {
                holder: false,
                ..holder(standby_pair(), 2)
            });
        }));
        let writer = store.clone();
        card.on_report_at = 2;
        card.on_report = Some(Box::new(move || {
            let mut standby = client(&writer);
            let read = standby
                .read::<VolumeRecord>(Key::Volume(volume_id()))
                .unwrap();
            standby.replace(&read, edit(with_standby())).unwrap();
        }));
        let refused = restart()
            .run(&mut client(&store), &sample(), &mut card)
            .unwrap_err();
        let flip = flip.map(|_| Target::of(&shard_record(5)));
        assert_eq!(
            (&refused.check, refused.flip),
            (&check, flip),
            "Report 2 {check:?}"
        );
        assert_eq!(card.log, FULL, "Report 2 {check:?}");
        assert_eq!(shard_now(&store).attempts, 5, "Report 2 {check:?}");
    }
}

/// `admit` reapplies step 1's volume checks after each clean Report because the volume record can change during
/// the Report. If a concurrent writer records an in-progress modification or an unbound live attach by another host
/// during the Report, `admit` rereads the volume record and returns `Check::Volume` with the flip target. At
/// Report #1 the restart stops before the bump. At Report #2 it stops after the bump and the self preempt, and the
/// flip names the bumped tenure.
#[test]
fn the_reread_after_a_clean_report_passes_step_one_again() {
    type Edit = fn(VolumeRecord) -> VolumeRecord;
    let rows: [(Edit, Trigger); 2] = [
        (
            |held| VolumeRecord {
                modification: Some(Modification::InProgress),
                ..held
            },
            Trigger::Modification,
        ),
        (
            |mut held| {
                held.push(EventKind::Attach, Host::new(host().get() + 7).unwrap(), ERA);
                held
            },
            Trigger::Events,
        ),
    ];
    for (edit, trigger) in rows {
        for at in [1, 2] {
            let store = store(shard_record(4), volume_record());
            let mut card = Card::new();
            card.on_report_at = at;
            let writer = store.clone();
            card.on_report = Some(Box::new(move || {
                let mut writer = client(&writer);
                let read = writer
                    .read::<VolumeRecord>(Key::Volume(volume_id()))
                    .unwrap();
                let next = edit(read.value().clone());
                writer.replace(&read, next).unwrap();
            }));
            let refused = restart()
                .run(&mut client(&store), &sample(), &mut card)
                .unwrap_err();
            let (log, attempts) = if at == 1 {
                (&FULL[..4], 4)
            } else {
                (&FULL[..], 5)
            };
            assert_eq!(
                (&refused.check, refused.flip),
                (
                    &Check::Volume(trigger.clone()),
                    Some(Target::of(&shard_record(attempts)))
                ),
                "Report #{at}, {trigger:?}"
            );
            assert_eq!(card.log, log, "Report #{at}, {trigger:?}");
            assert_eq!(
                shard_now(&store).attempts,
                attempts,
                "Report #{at}, {trigger:?}"
            );
        }
    }
}

/// A shard record at `E = 2` that names a checkpoint in `slot`, and a volume record of `slots` checkpoint slots
/// under the fixture's units, which the layout's floor admits for three slots and for four.
fn named_in(slot: u32, slots: u32) -> (ShardRecord, VolumeRecord) {
    use crate::failover::records::NamedCheckpoint;
    let session = crate::net::ownership::session_of(shard_of().generation.get() as u32, 4);
    let named = ShardRecord {
        checkpoint: Some(NamedCheckpoint {
            slot,
            session,
            capture: 3,
            units: 2,
        }),
        cut: 5,
        ..shard_record(2)
    };
    let mut volume = volume_record();
    volume.layout.slots = slots;
    assert_eq!(volume.layout.check_floor(), Ok(()));
    (named, volume)
}

/// The restart of [`named_in`] over a volume record that a writer outside the product replaces once the bytes
/// of Report `at` are taken: by a raw exact-version write, with `slots` checkpoint slots, a fence raised to a
/// session of the shard's generation, which a reread admits, and every other member kept. The result carries,
/// beside a refusal, what the restart hands its caller for a keep. The last member returned counts the write
/// requests the store received during the run, that writer's one among them.
fn restarted_under(
    (slot, admitted): (u32, u32),
    at: usize,
    slots: u32,
) -> (Result<Restarted, Refused>, Option<Kept>, Card, Shared, u64) {
    let (named, volume) = named_in(slot, admitted);
    let store = store(named, volume);
    let mut card = Card::new();
    card.on_report_at = at;
    let writer = store.clone();
    card.on_report = Some(Box::new(move || {
        rewrite_volume(&writer, |volume| {
            volume.layout.slots = slots;
            volume.fence = shard_of().generation.get() << 32 | 2;
        });
    }));
    let before = writes(&store);
    let (result, kept) = restart().run_kept(&mut client(&store), &sample(), &mut card);
    let sent = writes(&store) - before;
    (result, kept, card, store, sent)
}

/// The restart completes only under the layout that its step 1 admitted. Step 1 reads a volume record of four
/// checkpoint slots and a shard record that names a checkpoint in slot 3, the last of the four, which step 2
/// judges against them. A writer outside the product replaces the volume record during a Report with one of
/// three slots, which the layout's floor admits as well. A volume record keeps its layout
/// (`SuccessorRule::Layout`), so no writer of the product writes that record. The reread behind the Report turns
/// the restart down `Records` of `Successor(Layout)` and asks for the flip with no recovery hint. Behind Report #1
/// it stands ahead of
/// the bump and the preempt: the store receives no write but that writer's, the shard record keeps its `E`, and
/// the flip names the tenure that step 1 read. Behind Report #2 it stands behind both and names the
/// bumped tenure. Neither fences a coverage page. Beside the refusal the restart hands its caller what a keep
/// needs: the four slots step 1 admitted, with the record step 1 read ahead of the bump and the record the bump
/// committed behind it.
///
/// A reread that judges the layout by its floor alone goes on. The self preempt completes on the record its own
/// bump committed, which no check holds to the three slots, and hands its tenure a warm source of slot 3 under a
/// layout of three. It fails the first assertion.
#[test]
fn a_restart_refuses_a_volume_record_of_another_layout_read_behind_either_report() {
    use crate::failover::records::SuccessorRule;
    let runs = [1, 2].map(|at| restarted_under((3, 4), at, 3));
    let completed: Vec<usize> = (1..)
        .zip(&runs)
        .filter_map(|(at, (result, ..))| result.is_ok().then_some(at))
        .collect();
    assert!(
        completed.is_empty(),
        "the restart completed under a layout that step 1 did not admit, read behind Report {completed:?}"
    );
    let (named, admitted) = named_in(3, 4);
    for (at, (result, kept, card, store, sent)) in (1..).zip(runs) {
        assert_eq!(
            client(&store)
                .read::<VolumeRecord>(Key::Volume(volume_id()))
                .unwrap()
                .value()
                .layout
                .slots,
            3,
            "Report #{at}: the reread returns the replaced layout"
        );
        let refused = result.expect_err("the reread's layout is not the one step 1 admitted");
        // Behind Report #1 the tenure is the one step 1 read, and the one write is the outside writer's.
        let (log, attempts, writes) = if at == 1 {
            (&FULL[..4], named.attempts, 1)
        } else {
            (&FULL[..], named.attempts + 1, 2)
        };
        let asked = Target {
            attempts,
            ..Target::of(&named)
        };
        assert_eq!(
            (&refused.check, refused.flip, refused.recovery),
            (
                &Check::Records(StoreError::Successor(SuccessorRule::Layout)),
                Some(asked),
                None
            ),
            "Report #{at}"
        );
        assert_eq!(card.log, log, "Report #{at}: no command follows the reread");
        assert_eq!(sent, writes, "Report #{at}: the writes the store received");
        assert_eq!(shard_now(&store).attempts, attempts, "Report #{at}");
        let keep = Kept {
            record: ShardRecord { attempts, ..named },
            layout: admitted.layout,
        };
        assert_eq!(
            kept,
            Some(keep),
            "Report #{at}: the turn-down hands over the record of its tenure and the admitted layout"
        );
        assert_eq!(
            fences(&store),
            vec![0; usize::from(shard_of().pages.get())],
            "Report #{at}: no coverage page is fenced"
        );
    }
}

/// Control of the layout's comparison: the same restart over a volume record replaced during a Report with its
/// layout kept completes. Each reread behind the write returns a record at a later version that holds a raised
/// fence, and the restart reaches its fencing boundary under the four slots step 1 admitted, with the checkpoint
/// of slot 3 as its warm source. A comparison of the whole record, or of its version, refuses here.
#[test]
fn control_a_restart_completes_over_a_volume_record_replaced_with_its_layout_kept() {
    for at in [1, 2] {
        let (result, kept, card, store, _) = restarted_under((3, 4), at, 4);
        let restarted = result.expect("the reread's layout is the one step 1 admitted");
        assert_eq!(
            kept, None,
            "Report #{at}: a restart that completes hands nothing over"
        );
        assert_eq!(card.log, FULL, "Report #{at}");
        assert_eq!(restarted.layout().slots, 4, "Report #{at}");
        let slot = restarted.warm().map(|source| source.named().slot);
        assert_eq!(slot, Some(3), "Report #{at}: the warm source");
        let held = client(&store)
            .read::<VolumeRecord>(Key::Volume(volume_id()))
            .unwrap();
        assert_ne!(held.value().fence, 0, "Report #{at}: the replaced record");
    }
}

/// NOT KEPT: the restart's turn-down over another layout holds no later start of its host. Step 1 admits four
/// checkpoint slots with the shard record's checkpoint in slot 2, and a writer outside the product replaces the
/// volume record during a Report with one of three slots. The restart turns the reread down and asks for the
/// flip. It writes no marker, and this tree keeps the turn-down for no later process: the park that carries the
/// request ends with its process. The host's next process starts a restart over the same two records with the
/// same local record. Its first read of the volume record admits the three slots by the layout's floor, the
/// checkpoint in slot 2 fits them, its own pair holds, and it bumps and reaches its fencing boundary under the
/// replaced layout, with a warm source of slot 2 under a layout that no writer of the product wrote.
///
/// The case states what no start keeps: the four slots that the turn-down hands its caller (`Kept`) reach no
/// later process, so the second start is held to nothing that the first one admitted.
#[test]
fn not_kept_a_restart_behind_a_turn_down_over_another_layout_completes_under_that_layout() {
    for at in [1, 2] {
        let (result, kept, _, store, _) = restarted_under((2, 4), at, 3);
        let refused = result.expect_err("the reread's layout is not the one step 1 admitted");
        let turned = shard_now(&store);
        assert_eq!(
            (refused.flip, refused.recovery),
            (Some(Target::of(&turned)), None),
            "Report #{at}: the turn-down asks for the flip of the tenure the record holds"
        );
        assert_eq!(
            kept.map(|kept| kept.layout.slots),
            Some(4),
            "Report #{at}: what a keep would hold the next start to"
        );
        // The host's next process: the same local record, no marker beside it, and the own pair still holding.
        let mut card = Card::new();
        let restarted = restart()
            .run(&mut client(&store), &sample(), &mut card)
            .expect("nothing holds the second start to the admitted layout");
        assert_eq!(card.log, FULL, "Report #{at}: the second start");
        assert_eq!(
            restarted.layout().slots,
            3,
            "Report #{at}: the second start's tenure binds the replaced layout"
        );
        let slot = restarted.warm().map(|source| source.named().slot);
        assert_eq!(slot, Some(2), "Report #{at}: the warm source");
        assert_eq!(
            shard_now(&store).attempts,
            turned.attempts + 1,
            "Report #{at}: the second start's own bump"
        );
    }
}

/// NO-HOLDER-HOLD judges a Report with nobody holding against the volume record `admit` rereads after it, whichever
/// refusal sends the Report to the reread: `ForeignRegistrant` for a standby the step-1 record omits, `ReservationType`
/// under rtype 0, and `NotHolder` for a standby the step-1 record enrolls, at Report #1 and, for the type-2 cases, at
/// Report #2. A reread that enrolls the standby refuses `Unheld` with no flip and the Report's tenure as the recovery
/// hint; without an edit the step-1 record that omits the standby keeps the refusal and its flip, and a reread that
/// drops the step-1 record's standby pair refuses `ForeignRegistrant` with the flip. Each store edit runs
/// after the bytes of the Report it follows. The reread passes step 1's
/// checks first: a recorded modification refuses with the flip, an unenrolled or altered own pair refuses with no
/// flip, and a failed reread refuses `Records` with no flip.
#[test]
fn a_report_with_nobody_holding_is_judged_against_the_reread() {
    fn unheld(entries: &mut Vec<Registrant>) {
        entries[0].holder = false;
        entries.push(Registrant {
            holder: false,
            ..holder(standby_pair(), 2)
        });
    }
    type Edit = fn(VolumeRecord) -> VolumeRecord;
    let modified: Edit = |held| VolumeRecord {
        modification: Some(Modification::InProgress),
        ..held
    };
    let unenrolled: Edit = |held| VolumeRecord {
        pairs: vec![held.pairs[1]],
        fence: (1 << 32) | 10,
        ..held
    };
    let altered: Edit = |held| VolumeRecord {
        pairs: vec![
            RecordedPair {
                pair: Pair {
                    key: foreign().key,
                    ..own()
                },
                ..held.pairs[0]
            },
            held.pairs[1],
        ],
        fence: (1 << 32) | 10,
        ..held
    };
    let dropped: Edit = |mut held| {
        held.push(EventKind::Detach, standby_host(), ERA);
        held.pairs
            .retain(|recorded| recorded.host != standby_host());
        held.fence = (1 << 32) | 10;
        held
    };
    // (Report step, rtype, the step-1 record enrolls the standby, the refusal that sends the Report to the reread)
    let sources = [
        (ReportStep::First, 2, false, NotSole::ForeignRegistrant),
        (ReportStep::First, 0, false, NotSole::ReservationType),
        (ReportStep::First, 2, true, NotSole::NotHolder),
        (ReportStep::Second, 2, false, NotSole::ForeignRegistrant),
        (ReportStep::Second, 2, true, NotSole::NotHolder),
    ];
    for (step, rtype, seeded, first) in sources {
        let (read, issued, refusal): (u32, usize, fn(NotSole) -> Check) = match step {
            ReportStep::First => (4, 4, Check::NotHolding),
            ReportStep::Second => (5, 6, Check::NotSole),
        };
        let tenure = Some(Target::of(&shard_record(read)));
        // (reread edit of the enrolling record, or none for the step-1 record; refusal; flip; recovery hint)
        type Row = (Option<Edit>, Check, Option<Target>, Option<Target>);
        let mut rows: Vec<Row> = vec![
            (Some(|held| held), Check::Unheld, None, tenure),
            (
                Some(modified),
                Check::Volume(Trigger::Modification),
                tenure,
                None,
            ),
            (
                Some(unenrolled),
                Check::Local(Local::Unenrolled),
                None,
                None,
            ),
            (Some(altered), Check::Local(Local::Altered), None, None),
        ];
        if seeded {
            rows.push((
                Some(dropped),
                refusal(NotSole::ForeignRegistrant),
                tenure,
                None,
            ));
        } else {
            rows.push((None, refusal(first), tenure, None));
        }
        let card = |store: &Shared, edit: Option<Edit>| {
            let mut card = Card::new();
            card.rtype = rtype;
            match step {
                ReportStep::First => unheld(&mut card.entries),
                ReportStep::Second => {
                    card.fault = Some(Fault::PreemptLeaves(unheld));
                    card.on_report_at = 2;
                }
            }
            if let Some(edit) = edit {
                let writer = store.clone();
                card.on_report = Some(Box::new(move || {
                    let mut standby = client(&writer);
                    let read = standby
                        .read::<VolumeRecord>(Key::Volume(volume_id()))
                        .unwrap();
                    standby.replace(&read, edit(with_standby())).unwrap();
                }));
            }
            card
        };
        let seed = || {
            if seeded {
                with_standby()
            } else {
                volume_record()
            }
        };
        for (edit, check, flip, recovery) in rows {
            let store = store(shard_record(4), seed());
            let mut card = card(&store, edit);
            let refused = restart()
                .run(&mut client(&store), &sample(), &mut card)
                .unwrap_err();
            assert_eq!(
                (&refused.check, refused.flip, refused.recovery),
                (&check, flip, recovery),
                "{first:?} at {step:?}: {check:?}"
            );
            assert_eq!(card.log, FULL[..issued], "{first:?} at {step:?}: {check:?}");
            assert_eq!(
                shard_now(&store).attempts,
                read,
                "{first:?} at {step:?}: {check:?}"
            );
        }
        let store = self::store(shard_record(4), seed());
        let passes = match step {
            ReportStep::First => 2,
            ReportStep::Second => 4,
        };
        for _ in 0..passes {
            store.schedule(Arm::Pass);
        }
        store.schedule(Arm::Unavailable);
        let mut card = card(&store, None);
        let refused = restart()
            .run(&mut client(&store), &sample(), &mut card)
            .unwrap_err();
        assert_eq!(
            (refused.check, refused.flip),
            (Check::Records(StoreError::Unavailable), None),
            "{first:?}: a failed reread after {step:?}"
        );
        assert_eq!(
            card.log,
            FULL[..issued],
            "{first:?}: a failed reread after {step:?}"
        );
        assert_eq!(
            shard_now(&store).attempts,
            read,
            "{first:?}: a failed reread after {step:?}"
        );
    }
}

/// A failed volume reread after either Report refuses with `Records` and no flip, before the bump after Report #1 and
/// before FB after Report #2. A failed shard reread in `superseded` shows no successor, so the restart's lineage arm
/// preempts the validated recorded holder and reaches FB.
#[test]
fn failed_rereads_after_a_report_request_no_flip_or_show_no_successor() {
    let unrecorded = Registrant {
        holder: false,
        ..holder(standby_pair(), 2)
    };
    let store = self::store(shard_record(4), volume_record());
    for arm in [Arm::Pass, Arm::Pass, Arm::Unavailable] {
        store.schedule(arm);
    }
    let mut card = Card::new();
    card.entries.push(unrecorded);
    let refused = restart()
        .run(&mut client(&store), &sample(), &mut card)
        .unwrap_err();
    assert_eq!(
        (refused.check, refused.flip),
        (Check::Records(StoreError::Unavailable), None)
    );
    assert_eq!(card.log, FULL[..4]);
    assert_eq!(shard_now(&store).attempts, 4);

    let store = self::store(shard_record(4), volume_record());
    for arm in [Arm::Pass, Arm::Pass, Arm::Pass, Arm::Pass, Arm::Unavailable] {
        store.schedule(arm);
    }
    let mut card = Card::new();
    card.fault = Some(Fault::PreemptLeaves(|entries| {
        entries.push(Registrant {
            holder: false,
            ..holder(standby_pair(), 2)
        });
    }));
    let refused = restart()
        .run(&mut client(&store), &sample(), &mut card)
        .unwrap_err();
    assert_eq!(
        (refused.check, refused.flip),
        (Check::Records(StoreError::Unavailable), None)
    );
    assert_eq!(card.log, FULL);
    assert_eq!(shard_now(&store).attempts, 5);

    let store = self::store(shard_record(4), with_standby());
    for arm in [Arm::Pass, Arm::Pass, Arm::Pass, Arm::Unavailable] {
        store.schedule(arm);
    }
    let mut card = Card::new();
    card.entries = vec![
        Registrant {
            holder: false,
            ..holder(own(), 1)
        },
        holder(standby_pair(), 2),
    ];
    let restarted = restart()
        .run(&mut client(&store), &sample(), &mut card)
        .unwrap();
    assert!(restarted.lineage());
    assert_eq!(card.log, ARM);
    assert_eq!(shard_now(&store).attempts, 5);
}

/// A successor's takeover that also drops the own pair from the volume record, or also records a modification,
/// still reads as a deposition: the reread's successor check precedes its step-1 and enrollment checks.
#[test]
fn a_successor_that_drops_the_own_pair_deposes_the_restart() {
    let spare_host = shard_of().spare.unwrap().1;
    let successor = lineage(&[(spare_host, standby_pair())]);
    type Edit = fn(&VolumeRecord) -> VolumeRecord;
    let edits: [Edit; 2] = [
        |held| VolumeRecord {
            pairs: vec![held.pairs[1]],
            fence: (1 << 32) | 10,
            ..held.clone()
        },
        |held| VolumeRecord {
            modification: Some(Modification::InProgress),
            ..held.clone()
        },
    ];
    for edit in edits {
        let store = self::store(shard_record(4), successor.clone());
        let mut card = Card::new();
        card.entries = vec![
            Registrant {
                holder: false,
                ..holder(own(), 1)
            },
            holder(standby_pair(), 2),
        ];
        let flipper = store.clone();
        card.on_report = Some(Box::new(move || {
            let mut writer = client(&flipper);
            let read = writer.read::<ShardRecord>(Key::Shard(shard())).unwrap();
            writer.flip(&read).unwrap();
            let read = writer
                .read::<VolumeRecord>(Key::Volume(volume_id()))
                .unwrap();
            let next = edit(read.value());
            writer.replace(&read, next).unwrap();
        }));
        let refused = restart()
            .run(&mut client(&store), &sample(), &mut card)
            .unwrap_err();
        assert_eq!((refused.check, refused.flip), (Check::Deposed, None));
        assert_eq!(card.log, FULL[..4]);
    }
}

/// Report #2 is judged under the bumped tenure: a fence raise after the bump that enrolls a foreign pair for the own
/// host, which then holds, is no successor of the bumped tenure, so the reread refuses with `Altered` and no flip, or
/// with `Modification` and the bumped flip when it also records a modification. Under `N_reg = 1` and wider
/// reservation limits, a recorded standby that the preempt leaves registered makes Report #2 `Unobserved`, with no
/// flip after the bump.
#[test]
fn report_two_is_judged_under_the_bumped_tenure() {
    type Edit = fn(VolumeRecord) -> VolumeRecord;
    let rows: [(Edit, Check, Option<Target>); 2] = [
        (|held| held, Check::Local(Local::Altered), None),
        (
            |held| VolumeRecord {
                modification: Some(Modification::InProgress),
                ..held
            },
            Check::Volume(Trigger::Modification),
            Some(Target::of(&shard_record(5))),
        ),
    ];
    for (edit, check, flip) in rows {
        let store = self::store(shard_record(4), volume_record());
        let mut card = Card::new();
        card.fault = Some(Fault::PreemptLeaves(|entries| {
            entries[0].holder = false;
            entries.push(holder(foreign(), 2));
        }));
        let writer = store.clone();
        card.on_report_at = 2;
        card.on_report = Some(Box::new(move || {
            let mut other = client(&writer);
            let read = other
                .read::<VolumeRecord>(Key::Volume(volume_id()))
                .unwrap();
            let next = VolumeRecord {
                pairs: vec![RecordedPair {
                    pair: foreign(),
                    ..volume_record().pairs[0]
                }],
                fence: (1 << 32) | 10,
                ..read.value().clone()
            };
            other.replace(&read, edit(next)).unwrap();
        }));
        let refused = restart()
            .run(&mut client(&store), &sample(), &mut card)
            .unwrap_err();
        assert_eq!((&refused.check, refused.flip), (&check, flip), "{check:?}");
        assert_eq!(card.log, FULL, "{check:?}");
        assert_eq!(shard_now(&store).attempts, 5, "{check:?}");
    }
    let narrow = Restart {
        bounds: crate::failover::bounds::Bounds::new(1, 1, u64::MAX, 100, 100, 0).unwrap(),
        ..restart()
    };
    let store = self::store(shard_record(4), with_standby());
    let mut card = Card::new();
    card.fault = Some(Fault::PreemptLeaves(|entries| {
        entries.push(Registrant {
            holder: false,
            ..holder(standby_pair(), 2)
        });
    }));
    let refused = narrow
        .run(&mut client(&store), &sample(), &mut card)
        .unwrap_err();
    assert_eq!(
        (refused.check, refused.flip, refused.recovery),
        (Check::Unobserved, None, Some(Target::of(&shard_record(5))))
    );
    assert_eq!(card.log, FULL);
    assert_eq!(shard_now(&store).attempts, 5);
}

/// A restart fences every coverage page under its new session before its capability returns, and carries the warm
/// source its record names: a record naming a checkpoint yields the source under the volume record's layout, a record
/// naming none yields no source and the tenure starts cold, and so does a record whose page cap is the encoded empty
/// page, the lowest the fencing admits. A record whose page cap holds no page refuses `Coverage`
/// behind the local record's read with no flip, no bump, no device command and no page write, and its recovery hint
/// names the step-1 tenure. A record naming certified suffixes and no checkpoint refuses `SuffixOnly` at step 1 with
/// no flip, no bump and no device command.
#[test]
fn a_restart_fences_the_coverage_pages_and_carries_the_records_warm_source() {
    use crate::failover::records::NamedCheckpoint;
    let session = crate::net::ownership::session_of(shard_of().generation.get() as u32, 4);
    let named = NamedCheckpoint {
        slot: 1,
        session,
        capture: 3,
        units: 2,
    };
    let warm = ShardRecord {
        checkpoint: Some(named),
        cut: 5,
        ..shard_record(2)
    };
    // The passing sibling of the page cap's refusal: a cap at the encoded empty page, one byte above the refused
    // one, passes the check and the fence.
    let lowest = ShardRecord {
        page_cap: at_the_empty_page(),
        ..shard_record(2)
    };
    for (record, names) in [(warm, true), (shard_record(2), false), (lowest, false)] {
        let store = store(record, volume_record());
        let mut card = Card::new();
        let restarted = reach_fb(&store, &mut card, &sample());
        assert!(
            restarted.fencing().coverage().is_some(),
            "every page is fenced under the new session"
        );
        assert_eq!(restarted.fencing().session(), restarted.session().get());
        let bumped = shard_now(&store);
        for page in 0..bumped.pages.get() {
            let read = client(&store)
                .read::<crate::failover::records::CoveragePage>(Key::Page(shard(), page))
                .unwrap();
            assert_eq!(read.value().fence, restarted.session().get(), "page {page}");
        }
        assert_eq!(restarted.warm().is_some(), names);
        if let Some(source) = restarted.warm() {
            assert_eq!(*source.layout(), volume_record().layout);
            let fenced = restarted.fencing().shared().expect("every page is fenced");
            assert!(
                source.shares(fenced),
                "the source reads the fencing's own table"
            );
        }
    }
    a_page_cap_below_the_empty_page_refuses_before_any_command();
    // A record whose certified suffix carries the retained set with no checkpoint refuses at step 1, so the cold path
    // never overwrites the suffix: no bump, no device command, no flip.
    let suffix_only = ShardRecord {
        ancestry: crate::failover::records::Ancestry::new(&[crate::failover::records::Suffix {
            session,
            start: 0,
            certified: 3,
            end: 3,
        }])
        .unwrap(),
        ..shard_record(2)
    };
    let held = self::store(suffix_only, volume_record());
    let mut card = Card::new();
    let refused = restart()
        .run(&mut client(&held), &sample(), &mut card)
        .unwrap_err();
    assert_eq!(
        (refused.check, refused.flip, refused.recovery),
        (Check::SuffixOnly, None, None)
    );
    assert!(card.log.is_empty(), "no device command: {:?}", card.log);
    assert_eq!(shard_now(&held), suffix_only, "the record is unchanged");
}

/// The restart over a record whose page cap lies one byte below the encoded empty page refuses `Coverage` behind
/// its read of the local record, by the judgment its fencing makes of the cap: no flip, the step-1 tenure as the
/// recovery hint, no device command, no bump and no page write.
fn a_page_cap_below_the_empty_page_refuses_before_any_command() {
    let narrow = ShardRecord {
        page_cap: below_the_empty_page(),
        ..shard_record(2)
    };
    let store = store(narrow, volume_record());
    let unwritten = writes(&store);
    let mut card = Card::new();
    let refused = restart()
        .run(&mut client(&store), &sample(), &mut card)
        .unwrap_err();
    assert_eq!(
        refused.check,
        Check::Coverage(crate::storage::page_coverage::FenceRefused::Fencing(
            crate::storage::page_coverage::FencingRefusal::PageCap
        ))
    );
    assert_eq!(
        refused.flip, None,
        "a fencing refusal requests no replacement"
    );
    assert_eq!(
        refused.recovery,
        Some(Target::of(&narrow)),
        "the refusal holds at the step-1 tenure: no bump took an E"
    );
    assert!(card.log.is_empty(), "no device command: {:?}", card.log);
    assert_eq!(
        writes(&store),
        unwritten,
        "no bump and no page write is sent"
    );
}

pub(crate) fn past_limit(attempts: u32) -> PastLimit {
    PastLimit {
        shard: Shard::new(7).unwrap(),
        generation: crate::net::ownership::ShardGeneration::new(3).unwrap(),
        session: (3 << 32) | (2 * u64::from(attempts)),
        version: 5,
        limit: 0xFFFF_FFFE,
    }
}

#[test]
fn a_restart_over_a_chain_past_the_last_lsn_refuses_before_its_bump_and_any_device_command() {
    use crate::storage::store_tests::{
        NARROW_LIMIT as LSN_LIMIT, ending_at, narrow_writer, plant_chain,
    };
    let narrow = narrow_writer();
    let store = store(shard_record(2), volume_record());
    let past = ending_at(shard_record(2), LSN_LIMIT + 9);
    plant_chain(&store, &past);
    let unwritten = writes(&store);
    let mut card = Card::new();
    let refused = restart()
        .run(&mut client(&store), &sample(), &mut card)
        .unwrap_err();
    assert_eq!(
        (refused.check, refused.flip, refused.recovery),
        (Check::PastLimit(past_limit(2)), None, None)
    );
    assert!(card.log.is_empty(), "no device command: {:?}", card.log);
    assert_eq!(
        writes(&store),
        unwritten,
        "no bump and no page write is sent"
    );
    assert_eq!(shard_now(&store), past, "the record is unchanged");

    let elsewhere = ShardRecord {
        owner: crate::failover::sim::host(99),
        ..past
    };
    plant_chain(&store, &elsewhere);
    let unwritten = writes(&store);
    let refused = restart()
        .run(&mut client(&store), &sample(), &mut card)
        .unwrap_err();
    assert_eq!(
        (refused.check, refused.flip, refused.recovery),
        (Check::Deposed, None, None),
        "a chain past the last LSN under another owner refuses at the ownership check"
    );
    assert!(card.log.is_empty(), "no device command: {:?}", card.log);
    assert_eq!(writes(&store), unwritten);

    let at_the_bound = ending_at(shard_record(2), LSN_LIMIT + 1);
    plant_chain(&store, &at_the_bound);
    let restarted = reach_fb(&store, &mut card, &sample());
    assert_eq!(
        (
            shard_now(&store).attempts,
            restarted.session().target().attempts
        ),
        (3, 3),
        "a chain that ends at the last LSN's successor bumps and reaches the fencing boundary"
    );

    drop(narrow);
    let store = self::store(shard_record(2), volume_record());
    plant_chain(&store, &past);
    let restarted = reach_fb(&store, &mut Card::new(), &sample());
    let bumped = shard_now(&store);
    assert_eq!(
        (bumped.attempts, restarted.session().target().attempts),
        (3, 3),
        "this build bumps the same chain and reaches the fencing boundary"
    );
    assert_eq!(
        (bumped.version(), bumped.cut, bumped.ancestry),
        (5, past.cut, past.ancestry),
        "the bump stores the chain in the wide version of its length"
    );
}

#[test]
fn negative_control_a_restart_without_the_limit_check_sends_device_commands_and_holds_on_its_bump()
{
    use crate::failover::records::{CodecError, UNLIMITED};
    use crate::storage::store::StoreError;
    use crate::storage::store_tests::{
        NARROW_LIMIT as LSN_LIMIT, ending_at, narrow_writer, plant_chain,
    };
    let store = store(shard_record(2), volume_record());
    let _narrow = narrow_writer();
    plant_chain(&store, &ending_at(shard_record(2), LSN_LIMIT + 9));
    let mut card = Card::new();
    UNLIMITED.with(|plant| plant.set(true));
    let refused = restart()
        .run(&mut client(&store), &sample(), &mut card)
        .unwrap_err();
    UNLIMITED.with(|plant| plant.set(false));
    assert_eq!(
        (
            refused.check,
            refused.flip,
            refused.recovery.map(|target| target.attempts)
        ),
        (
            Check::Bump(StoreError::Codec(CodecError::Field)),
            None,
            Some(2)
        ),
        "the bump's codec names the state and the restart holds"
    );
    assert!(
        !card.log.is_empty(),
        "device commands precede the bump: {:?}",
        card.log
    );
}

/// A restart over a shard record whose named checkpoint lies at the volume layout's slot count, a slot the layout
/// does not hold, refuses `Named` behind its read of the local record: no bump, no device command and no page write,
/// with no flip and no recovery hint. The same checkpoint at slot 1 is the warm source of
/// `a_restart_fences_the_coverage_pages_and_carries_the_records_warm_source`. A record that also holds a page cap
/// below the empty page refuses `Named` the same way: the checkpoint's check stands ahead of the page cap's.
#[test]
fn a_restart_over_a_named_checkpoint_at_the_layouts_slot_count_refuses_before_its_bump() {
    let narrow = ShardRecord {
        page_cap: below_the_empty_page(),
        ..named_at_the_slot_count()
    };
    for outside in [named_at_the_slot_count(), narrow] {
        let store = store(outside, volume_record());
        let unwritten = writes(&store);
        let mut card = Card::new();
        let result = restart().run(&mut client(&store), &sample(), &mut card);
        assert!(
            card.log.is_empty(),
            "no device command over a checkpoint outside the layout: {:?}",
            card.log
        );
        assert_eq!(
            writes(&store),
            unwritten,
            "no bump and no page write is sent"
        );
        let refused = result.expect_err("the layout holds no slot of that number");
        assert_eq!(
            (refused.check, refused.flip, refused.recovery),
            (Check::Named, None, None)
        );
    }
}

/// The restart's record at `E = 2` with a named checkpoint at the volume layout's slot count, a slot the layout does
/// not hold.
pub(crate) fn named_at_the_slot_count() -> ShardRecord {
    let session = crate::net::ownership::session_of(shard_of().generation.get() as u32, 4);
    ShardRecord {
        checkpoint: Some(crate::failover::records::NamedCheckpoint {
            slot: volume_record().layout.slots,
            session,
            capture: 3,
            units: 2,
        }),
        cut: 5,
        ..shard_record(2)
    }
}

/// A restart whose host-local record retains a refusal reissues that refusal's flip over a shard record that one of
/// the two completion checks refuses, a named checkpoint at the layout's slot count or a page cap below the empty
/// page: step 2 reads the marker ahead of the two checks, so the restart refuses `Local::Retained` with the flip of
/// the read tenure, no device command and no write.
#[test]
fn a_restart_with_a_retained_refusal_reissues_its_flip_over_a_record_it_cannot_complete_on() {
    let narrow = ShardRecord {
        page_cap: below_the_empty_page(),
        ..shard_record(2)
    };
    for record in [named_at_the_slot_count(), narrow] {
        let store = store(record, volume_record());
        let unwritten = writes(&store);
        let mut card = Card::new();
        let refused = restart()
            .run(
                &mut client(&store),
                &Stored(Err(Local::Retained)),
                &mut card,
            )
            .unwrap_err();
        assert_eq!(
            (refused.check, refused.flip, refused.recovery),
            (
                Check::Local(Local::Retained),
                Some(Target::of(&record)),
                None
            )
        );
        assert!(card.log.is_empty(), "no device command: {:?}", card.log);
        assert_eq!(writes(&store), unwritten, "no write is sent");
    }
}

/// The marker of a retained refusal wins over a suffix beside no checkpoint. The shard record names this host at
/// `E = 2`, holds one suffix and names no checkpoint, the record a first acquisition's Confirm turns down as no
/// successor of its bump's, and the host-local record carries the marker that turn-down retained, bound to this
/// attachment and enrolled. Step 1 answers such a record `SuffixOnly`, which requests nothing; the restart reads
/// the local record ahead of that answer, refuses `Local::Retained` and requests the flip of the tenure it read,
/// with no device command and no write.
///
/// A restart that judges the suffix ahead of the marker parks `SuffixOnly` with no request. It fails the
/// assertion of the check.
#[test]
fn a_restart_with_a_retained_refusal_reissues_its_flip_over_a_record_with_a_suffix_and_no_checkpoint()
 {
    let record = with_a_suffix_alone(shard_record(2));
    let store = store(record, volume_record());
    let unwritten = writes(&store);
    let mut card = Card::new();
    let refused = restart()
        .run(&mut client(&store), &Marked(local_record()), &mut card)
        .unwrap_err();
    assert_eq!(
        (refused.check, refused.flip, refused.recovery),
        (
            Check::Local(Local::Retained),
            Some(Target::of(&record)),
            None
        )
    );
    assert!(card.log.is_empty(), "no device command: {:?}", card.log);
    assert_eq!(writes(&store), unwritten, "no write is sent");
    assert_eq!(
        shard_now(&store),
        record,
        "the record stands as it was read"
    );
}

/// Control of the marker's precedence: a marker that this attachment did not retain is not taken. Over the same
/// record with a suffix and no checkpoint, a marker stands beside a local record bound to another instance, beside
/// one bound to another volume, and beside one whose pair the volume record does not enroll for this host. The
/// source judges the binding and the enrollment ahead of the marker, so none reads as retained, and the restart
/// keeps step 1's answer: `SuffixOnly` with no flip, no recovery hint, no device command and no write.
///
/// A restart that takes any marker beside the local record requests the flip of a tenure that another attachment
/// or host refused. It fails the assertion of the check.
#[test]
fn control_a_marker_of_another_attachment_or_host_leaves_a_suffix_and_no_checkpoint_its_own_refusal()
 {
    let record = with_a_suffix_alone(shard_record(2));
    let elsewhere = bound(Binding {
        instance: "i-0fffffffffffffff0".into(),
        ..local_record().binding().clone()
    });
    let another_volume = bound(Binding {
        volume: "vol-0fffffffffffffff0".into(),
        ..local_record().binding().clone()
    });
    let unenrolled = VolumeRecord {
        pairs: Vec::new(),
        ..volume_record()
    };
    let rows = [
        ("another instance", elsewhere, volume_record()),
        ("another volume", another_volume, volume_record()),
        (
            "a pair the volume record does not enroll",
            local_record(),
            unenrolled,
        ),
    ];
    for (name, local, volume) in rows {
        let store = store(record, volume);
        let unwritten = writes(&store);
        let mut card = Card::new();
        let refused = restart()
            .run(&mut client(&store), &Marked(local), &mut card)
            .unwrap_err();
        assert_eq!(
            (refused.check, refused.flip, refused.recovery),
            (Check::SuffixOnly, None, None),
            "{name}: a marker that this attachment did not retain is not taken"
        );
        assert!(card.log.is_empty(), "{name}: no device command");
        assert_eq!(writes(&store), unwritten, "{name}: no write is sent");
    }
}

/// A restart for whose host the volume record enrolls no pair refuses `Local::Unenrolled` over a shard record that
/// one of the two completion checks would refuse, a named checkpoint at the layout's slot count or a page cap below
/// the empty page: step 2 judges the local record ahead of the two checks, so the refusal carries no flip and no
/// recovery hint, with no device command and no write.
#[test]
fn a_restart_with_an_unenrolled_local_record_refuses_it_ahead_of_a_record_it_cannot_complete_on() {
    let narrow = ShardRecord {
        page_cap: below_the_empty_page(),
        ..shard_record(2)
    };
    let unenrolled = VolumeRecord {
        pairs: Vec::new(),
        ..volume_record()
    };
    for record in [named_at_the_slot_count(), narrow] {
        let store = store(record, unenrolled.clone());
        let unwritten = writes(&store);
        let mut card = Card::new();
        let refused = restart()
            .run(&mut client(&store), &sample(), &mut card)
            .unwrap_err();
        assert_eq!(
            (refused.check, refused.flip, refused.recovery),
            (Check::Local(Local::Unenrolled), None, None)
        );
        assert!(card.log.is_empty(), "no device command: {:?}", card.log);
        assert_eq!(writes(&store), unwritten, "no write is sent");
    }
}

/// `layout_holds` bounds a named checkpoint's slot by the layout's slots and its unit count by one slot's units.
/// Under a layout of four slots of three units the last slot at a slot's full unit count holds, a slot at the slot
/// count refuses and a unit count one past a slot's units refuses. The two counts differ, so a function that read
/// one for the other answers a row wrongly. A record that names no checkpoint holds.
#[test]
fn the_layout_holds_a_named_checkpoint_by_its_own_slot_count_and_slot_units() {
    let fixture = volume_record().layout;
    let layout = Layout {
        slots: fixture.slot_units + 1,
        ..fixture
    };
    assert_eq!(layout.check_floor(), Ok(()), "the layout passes the floor");
    let (slots, slot_units) = (layout.slots, layout.slot_units);
    assert_ne!(slots, slot_units);
    let session = crate::net::ownership::session_of(shard_of().generation.get() as u32, 4);
    let named = |slot, units| ShardRecord {
        checkpoint: Some(crate::failover::records::NamedCheckpoint {
            slot,
            session,
            capture: 3,
            units,
        }),
        cut: 5,
        ..shard_record(2)
    };
    for ((slot, units), holds) in [
        ((slots - 1, slot_units), true),
        ((slots, 1), false),
        ((slots - 1, slot_units + 1), false),
    ] {
        assert_eq!(
            layout_holds(&named(slot, units), &layout),
            holds,
            "slot {slot}, {units} units under {slots} slots of {slot_units} units"
        );
    }
    assert!(layout_holds(&shard_record(2), &layout));
}

/// Control of step 2's two last checks, for the page cap: a restart that skips them (`Plant::NoPreflight`) bumps and
/// runs every device step before its fencing refuses the cap, so the recovery hint names the bumped tenure and the
/// case's assertion on the hint fails.
#[test]
#[should_panic(expected = "the refusal holds at the step-1 tenure: no bump took an E")]
fn negative_control_a_restart_that_skips_its_preflights_bumps_before_it_refuses_the_page_cap() {
    with_plant(
        Plant::NoPreflight,
        a_page_cap_below_the_empty_page_refuses_before_any_command,
    );
}

/// Control of step 2's two last checks, for the named checkpoint: a restart that skips them (`Plant::NoPreflight`)
/// runs every device step over a checkpoint at the layout's slot count and reaches FB, so the case's assertion of
/// the empty device log fails.
#[test]
#[should_panic(expected = "no device command over a checkpoint outside the layout")]
fn negative_control_a_restart_that_skips_its_preflights_takes_a_checkpoint_outside_the_layout() {
    with_plant(
        Plant::NoPreflight,
        a_restart_over_a_named_checkpoint_at_the_layouts_slot_count_refuses_before_its_bump,
    );
}

/// ENDED-GRANTS-NOTHING at the restart: an ended or gone own entry under a shard record that names this host refuses
/// `Local::Ended` before any device command, with no flip and no recovery hint. Control: a format-2 detach of the own
/// host, which the events rule judges, requests the flip.
#[test]
fn an_ended_own_entry_refuses_the_restart_with_no_flip() {
    let mut ended = volume_record();
    ended.events[0].kind = EventKind::Ended;
    refuses_before_commands(
        restart_holder(),
        ended.clone(),
        Ok(local_record()),
        Check::Local(Local::Ended),
        None,
    );
    let mut gone = ended;
    gone.pairs.clear();
    gone.fence = (shard_record(4).generation.get() << 32) | 2;
    gone.events[0].kind = EventKind::Gone;
    refuses_before_commands(
        restart_holder(),
        gone,
        Ok(local_record()),
        Check::Local(Local::Ended),
        None,
    );
    assert_eq!(
        disposition(&Check::Local(Local::Ended)),
        Disposition::Neither
    );
    let mut detached = volume_record();
    detached.push(EventKind::Detach, host(), ERA);
    refuses_before_commands(
        restart_holder(),
        detached,
        Ok(local_record()),
        Check::Volume(Trigger::Events),
        Some(Target::of(&shard_record(4))),
    );
}

/// The restart judges no history clause at `E > 0`: a record whose next number lies above its retained entries
/// reaches the fencing boundary.
#[test]
fn a_record_with_removed_entries_passes_the_restart() {
    let mut removed = volume_record();
    removed.events[0].seq = 4;
    removed.next = 5;
    removed.pairs[0].attach = 4;
    assert!(!removed.uncompacted());
    let store = store(shard_record(4), removed);
    let mut card = Card::new();
    restart()
        .run(&mut client(&store), &sample(), &mut card)
        .unwrap();
    assert_eq!(card.log, FULL);
}

/// ENDED-NEVER-RETIRES at the restart: a late Register under an ended entry's key beside the own holding passes both
/// Reports, and the tenure starts with that pair among its admitted pairs. Control: a registrant under a key no
/// ended entry carries refuses Report #1 with the flip.
#[test]
fn both_restart_reports_admit_a_registrant_under_an_ended_key() {
    let (ended, late) = with_ended_late();
    let store = store(shard_record(4), ended);
    let mut card = Card::new();
    card.entries.push(Registrant {
        cntlid: 2,
        pair: late,
        holder: false,
    });
    let restarted = restart()
        .run(&mut client(&store), &sample(), &mut card)
        .unwrap();
    assert_eq!(card.log, FULL);
    let parts = restarted.into_parts();
    assert_eq!((parts.recorded, parts.late), (vec![own(), late], 1));
    let stranger = Pair {
        key: crate::failover::records::attachment_key(3).unwrap(),
        ..late
    };
    let store = self::store(shard_record(4), volume_record());
    let mut card = Card::new();
    card.entries.push(Registrant {
        cntlid: 2,
        pair: stranger,
        holder: false,
    });
    let refused = restart()
        .run(&mut client(&store), &sample(), &mut card)
        .unwrap_err();
    assert_eq!(
        (refused.check, refused.flip),
        (
            Check::NotHolding(NotSole::ForeignRegistrant),
            Some(Target::of(&shard_record(4)))
        ),
        "control: a key past the record's next number"
    );
}

/// The own volume record with an ended entry of another host at entry 2 whose pair the record dropped, and the late
/// Register under that entry's key.
fn with_ended_late() -> (VolumeRecord, Pair) {
    let mut ended = volume_record();
    ended.next = 3;
    ended.events.push(AttachmentEvent {
        seq: 2,
        kind: EventKind::Ended,
        host: Host::new(host().get() + 7).unwrap(),
        era: ERA,
        instance: Some(InstanceId::new("i-0eeeeeeeeeeeeeee0").unwrap()),
    });
    let late = Pair {
        exhid: Exhid::new([0x77; 16]).unwrap(),
        key: crate::failover::records::attachment_key(2).unwrap(),
    };
    (ended, late)
}

/// The record of `with_ended_late` with that entry's pair still listed, and two pairs under the entry's key: the
/// listed pair and a second host ID.
fn with_ended_twin() -> (VolumeRecord, [Pair; 2]) {
    let (mut kept, late) = with_ended_late();
    kept.pairs.push(RecordedPair {
        host: Host::new(host().get() + 7).unwrap(),
        pair: late,
        attach: 2,
        limits: None,
    });
    let twin = Pair {
        exhid: Exhid::new([0x78; 16]).unwrap(),
        ..late
    };
    (kept, [late, twin])
}

/// The parse alone refuses the table of `Report #1 two host IDs under an ended key`: the record lists one of its two
/// pairs and classes the other `Registration::Ended`, and with either row alone beside the own holding the restart
/// passes both Reports and bumps the tenure once.
#[test]
fn each_host_id_under_an_ended_key_alone_passes_the_restart() {
    use crate::failover::records::Registration;
    let (record, [late, twin]) = with_ended_twin();
    assert_eq!(record.registrant(&late), Registration::Recorded);
    assert_eq!(record.registrant(&twin), Registration::Ended);
    for pair in [late, twin] {
        let store = store(shard_record(4), record.clone());
        let mut card = Card::new();
        card.entries.push(Registrant {
            holder: false,
            ..holder(pair, 2)
        });
        restart()
            .run(&mut client(&store), &sample(), &mut card)
            .expect("one host ID under the ended key");
        assert_eq!(card.log, FULL, "{pair:?}");
        assert_eq!(shard_now(&store).attempts, 5, "{pair:?}");
    }
}

/// Each row of `OUTSIDE_THE_CODEC` refuses for the identity value it names and for nothing else: the Report of the
/// own pair holding beside the late Register under an ended key parses, and the same bytes behind each edit refuse
/// the parse with that edit's identity error, an all-zero host ID, or the key's epoch or incarnation at 0 or at
/// the reserved `0xFFFF_FFFF`.
#[test]
fn each_row_outside_the_codec_refuses_the_parse_with_its_identity_error() {
    use crate::failover::identity::{Field, IdentityError};
    use crate::storage::ReportError;
    let (_, late) = with_ended_late();
    let table = [
        holder(own(), 1),
        Registrant {
            holder: false,
            ..holder(late, 2)
        },
    ];
    let errors = [
        IdentityError::ExhidZero,
        IdentityError::Zero(Field::Epoch),
        IdentityError::Reserved(Field::Epoch),
        IdentityError::Zero(Field::Incarnation),
        IdentityError::Reserved(Field::Incarnation),
    ];
    for ((name, raw), error) in OUTSIDE_THE_CODEC.into_iter().zip(errors) {
        let mut bytes = encode_report(2, &table);
        let mut entries = table;
        let parsed = parse_extended_report(&bytes, limits(), 0, &mut entries);
        assert_eq!(parsed.map(|report| report.regctl), Ok(2), "{name}");
        raw(&mut bytes);
        assert_eq!(
            parse_extended_report(&bytes, limits(), 0, &mut entries).err(),
            Some(ReportError::Identity(error)),
            "{name}"
        );
    }
}

/// NO-HOLDER-HOLD and the lineage arm at the restart beside a late Register under an ended key: nobody holding
/// refuses Report #1 `Unheld` with no flip and no further device command, and a recorded pair of another host's live
/// attach holding takes the lineage arm, which admits the late registrant beside it, bumps the tenure, preempts that
/// pair's key and reaches the fencing boundary. The same Reports with a registrant under a key past the record's next
/// number request the flip.
#[test]
fn the_restart_holds_admit_a_late_register_under_an_ended_key() {
    let (mut ended, late) = with_ended_late();
    let third_host = Host::new(host().get() + 9).unwrap();
    let at = ended.push(EventKind::Attach, third_host, ERA).unwrap();
    let third = Pair {
        exhid: Exhid::new([0x33; 16]).unwrap(),
        key: crate::failover::records::attachment_key(at).unwrap(),
    };
    ended.pairs.push(RecordedPair {
        host: third_host,
        pair: third,
        attach: at,
        limits: None,
    });
    ended.events.last_mut().unwrap().instance =
        Some(InstanceId::new("i-0333333333333333a").unwrap());
    assert_eq!(
        ended.registrant(&late),
        crate::failover::records::Registration::Ended
    );
    let stranger = Pair {
        key: crate::failover::records::attachment_key(9).unwrap(),
        ..late
    };
    let flip = Some(Target::of(&shard_record(4)));
    for (registrant, unheld, recorded_holder) in [
        (late, Some((Check::Unheld, None)), None),
        (
            stranger,
            Some((Check::NotHolding(NotSole::ForeignRegistrant), flip)),
            Some((Check::NotHolding(NotSole::ForeignHolder), flip)),
        ),
    ] {
        for (third_holds, expected) in [(false, unheld), (true, recorded_holder)] {
            let store = store(shard_record(4), ended.clone());
            let mut card = Card::new();
            card.entries = vec![
                Registrant {
                    cntlid: 1,
                    pair: own(),
                    holder: false,
                },
                Registrant {
                    cntlid: 2,
                    pair: registrant,
                    holder: false,
                },
                Registrant {
                    cntlid: 3,
                    pair: third,
                    holder: third_holds,
                },
            ];
            let result = restart().run(&mut client(&store), &sample(), &mut card);
            let Some(expected) = expected else {
                let restarted = result.expect("the lineage arm preempts the recorded holder");
                assert!(restarted.lineage(), "{registrant:?}");
                assert_eq!(card.log, ARM, "{registrant:?}");
                assert_eq!(card.preempted, [third.key], "{registrant:?}");
                assert_eq!(shard_now(&store).attempts, 5, "{registrant:?}");
                let admitted = restarted.into_parts().recorded;
                assert!(admitted.contains(&registrant), "{admitted:?}");
                continue;
            };
            let refused = result.unwrap_err();
            assert_eq!(
                (refused.check, refused.flip),
                expected,
                "{registrant:?} third holds {third_holds}"
            );
            assert_eq!(
                card.log,
                FULL[..4],
                "{registrant:?} third holds {third_holds}"
            );
            assert_eq!(shard_now(&store).attempts, 4);
        }
    }
}

/// ENDED-GRANTS-NOTHING on a volume reread: an end of the own entry committed after a Report's bytes refuses
/// `Local::Ended` with no flip at that Report's reread, on a Report the step-1 record accepts and on one whose unknown
/// registrant the reread judges. At Report #1 the refusal precedes the bump; at Report #2 it follows the bump and the
/// self preempt and returns no fencing capability.
#[test]
fn an_end_of_the_own_entry_seen_at_a_report_reread_refuses_with_no_flip() {
    let stranger = Pair {
        exhid: Exhid::new([0x77; 16]).unwrap(),
        key: crate::failover::records::attachment_key(9).unwrap(),
    };
    for (at, listed) in [(1, true), (1, false), (2, false)] {
        let store = store(shard_record(4), volume_record());
        let mut card = Card::new();
        if listed {
            card.entries.push(Registrant {
                cntlid: 2,
                pair: stranger,
                holder: false,
            });
        }
        card.on_report_at = at;
        let writer = store.clone();
        card.on_report = Some(Box::new(move || {
            let mut writer = client(&writer);
            let read = writer
                .read::<VolumeRecord>(Key::Volume(volume_id()))
                .unwrap();
            let mut next = read.value().clone();
            next.events[0].kind = EventKind::Ended;
            writer.replace(&read, next).unwrap();
        }));
        let refused = restart()
            .run(&mut client(&store), &sample(), &mut card)
            .unwrap_err();
        assert_eq!(
            (refused.check, refused.flip, refused.recovery),
            (Check::Local(Local::Ended), None, None),
            "Report #{at}, stranger listed: {listed}"
        );
        let (log, attempts) = if at == 1 {
            (&FULL[..4], 4)
        } else {
            (&FULL[..], 5)
        };
        assert_eq!(card.log, log, "Report #{at}, stranger listed: {listed}");
        assert_eq!(
            shard_now(&store).attempts,
            attempts,
            "Report #{at}, stranger listed: {listed}"
        );
    }
}

#[test]
fn a_second_own_record_keeps_its_flip_beside_an_end_of_the_own_entry_behind_the_report() {
    let store = store(shard_record(4), volume_record());
    let mut card = Card::new();
    card.entries.push(Registrant {
        cntlid: 2,
        pair: own(),
        holder: false,
    });
    let writer = store.clone();
    card.on_report = Some(Box::new(move || {
        let mut writer = client(&writer);
        let read = writer
            .read::<VolumeRecord>(Key::Volume(volume_id()))
            .unwrap();
        let mut next = read.value().clone();
        next.events[0].kind = EventKind::Ended;
        writer.replace(&read, next).unwrap();
    }));
    let refused = restart()
        .run(&mut client(&store), &sample(), &mut card)
        .unwrap_err();
    assert_eq!(
        (refused.check, refused.flip, refused.recovery),
        (
            Check::NotHolding(NotSole::DuplicateOwnRecord),
            Some(Target::of(&shard_record(4))),
            None
        )
    );
    assert_eq!(card.log, FULL[..4]);
    assert_eq!(shard_now(&store).attempts, 4);
}

/// OWNER-EVENTS at the restart over a live attach of another host with no enrolled pair and no caller-bound peer: an
/// entry that binds its instance passes and reaches the fencing boundary; the twin entry that binds none refuses
/// `Volume(Events)` with the flip before any device command.
#[test]
fn the_restart_admits_a_live_attach_that_binds_its_instance() {
    let mut bound = volume_record();
    bound.push(EventKind::Attach, Host::new(host().get() + 7).unwrap(), ERA);
    bound.events[1].instance = Some(InstanceId::new("i-0eeeeeeeeeeeeeee0").unwrap());
    let store = store(shard_record(4), bound.clone());
    let mut card = Card::new();
    restart()
        .run(&mut client(&store), &sample(), &mut card)
        .unwrap();
    assert_eq!(card.log, FULL);
    bound.events[1].instance = None;
    refuses_before_commands(
        restart_holder(),
        bound,
        Ok(local_record()),
        Check::Volume(Trigger::Events),
        Some(Target::of(&shard_record(4))),
    );
}

/// A host that attached again after its earlier entry went, with its pair pinning the new live attach, is no ended
/// host: its restart reaches the fencing boundary.
#[test]
fn a_host_attached_again_after_its_entry_went_restarts() {
    let mut returned = volume_record();
    returned.events[0].kind = EventKind::Gone;
    let at = returned.push(EventKind::Attach, host(), ERA).unwrap();
    returned.pairs[0].attach = at;
    assert!(!returned.ended(host()));
    let store = store(shard_record(4), returned);
    let mut card = Card::new();
    restart()
        .run(&mut client(&store), &sample(), &mut card)
        .unwrap();
    assert_eq!(card.log, FULL);
}

/// A holder under a dropped ended key at Report #1 refuses `NotHolding(ForeignHolder)` with the flip, as an unrecorded
/// holder does, and stops at Report #1 with no bump. A pair still recorded for a format-3 ended entry that holds is a
/// recorded pair of another host with neither a live attach nor a fence mark, so the restart holds at Report #1 with
/// `Unfenced`, returns `None` for the flip, and preserves the shard record.
#[test]
fn an_ended_key_holder_and_a_recorded_ended_holder_part_at_the_restart() {
    let (dropped, late) = with_ended_late();
    let mut kept = dropped.clone();
    kept.pairs.push(RecordedPair {
        host: Host::new(host().get() + 7).unwrap(),
        pair: late,
        attach: 2,
        limits: None,
    });
    let flip = Some(Target::of(&shard_record(4)));
    for (record, class, expected) in [
        (
            dropped,
            crate::failover::records::Registration::Ended,
            Some((Check::NotHolding(NotSole::ForeignHolder), flip)),
        ),
        (
            kept,
            crate::failover::records::Registration::Recorded,
            Some((Check::Unfenced, None)),
        ),
    ] {
        assert_eq!(record.registrant(&late), class);
        let store = store(shard_record(4), record);
        let mut card = Card::new();
        card.entries = vec![
            Registrant {
                cntlid: 1,
                pair: own(),
                holder: false,
            },
            holder(late, 2),
        ];
        let result = restart().run(&mut client(&store), &sample(), &mut card);
        let Some(expected) = expected else {
            let restarted =
                result.expect("the lineage arm preempts the ended entry's recorded pair");
            assert!(restarted.lineage(), "{class:?}");
            assert_eq!(card.log, ARM, "{class:?}");
            assert_eq!(card.preempted, [late.key], "{class:?}");
            assert_eq!(shard_now(&store).attempts, 5, "{class:?}");
            let ended = restarted.into_parts().ended;
            assert_eq!(&ended[..], [late], "{class:?}");
            continue;
        };
        let refused = result.unwrap_err();
        assert_eq!((refused.check, refused.flip), expected, "{class:?}");
        assert_eq!(card.log, FULL[..4], "{class:?}");
        assert_eq!(shard_now(&store).attempts, 4, "{class:?}");
    }
}

#[test]
fn a_restart_refused_unfenced_preempts_its_holder_once_the_fence_has_marked_it() {
    let (mut kept, late) = with_ended_late();
    let holding = Host::new(host().get() + 7).unwrap();
    kept.pairs.push(RecordedPair {
        host: holding,
        pair: late,
        attach: 2,
        limits: None,
    });
    let store = store(shard_record(4), kept);
    let entries = vec![
        Registrant {
            cntlid: 1,
            pair: own(),
            holder: false,
        },
        holder(late, 2),
    ];
    let mut card = Card::new();
    card.entries = entries.clone();
    let refused = restart()
        .run(&mut client(&store), &sample(), &mut card)
        .unwrap_err();
    let read = Some(Target::of(&shard_record(4)));
    assert_eq!(
        (refused.check, refused.flip, refused.recovery),
        (Check::Unfenced, None, read)
    );
    assert_eq!(card.log, FULL[..4]);
    assert!(card.preempted.is_empty());
    assert_eq!(shard_now(&store).attempts, 4);
    crate::failover::takeover::tests::rewrite_volume(&store, |volume| {
        volume.push(EventKind::Detach, holding, ERA).unwrap();
    });
    let mut card = Card::new();
    card.entries = entries;
    let restarted = restart()
        .run(&mut client(&store), &sample(), &mut card)
        .expect("the lineage arm preempts the marked holder");
    assert!(restarted.lineage());
    assert_eq!(card.preempted, [late.key]);
    assert_eq!(shard_now(&store).attempts, 5);
}

#[test]
fn a_recorded_ended_holder_that_report_2_shows_refuses_recorded_holder_at_the_bumped_target() {
    let (mut kept, late) = with_ended_late();
    let holding = Host::new(host().get() + 7).unwrap();
    kept.pairs.push(RecordedPair {
        host: holding,
        pair: late,
        attach: 2,
        limits: None,
    });
    let store = store(shard_record(4), kept);
    let mut card = Card::new();
    card.fault = Some(Fault::PreemptLeaves(|entries| {
        let (_, late) = with_ended_late();
        entries.iter_mut().for_each(|entry| entry.holder = false);
        entries.push(holder(late, 2));
    }));
    let refused = restart()
        .run(&mut client(&store), &sample(), &mut card)
        .unwrap_err();
    let bumped = Some(Target::of(&shard_now(&store)));
    assert_eq!(
        (refused.check, refused.flip, refused.recovery),
        (Check::RecordedHolder, None, bumped)
    );
    assert_eq!(card.log, FULL);
    assert_eq!(shard_now(&store).attempts, 5);
}

/// Under `N_reg` below the reservation limits, a Report #1 whose count the own pair and a late Register under an ended
/// key account for is no observation with no flip and no bump; a registrant under a key past the record's next number
/// in its place refuses `Excess` with the flip.
#[test]
fn an_over_bound_restart_report_counts_a_late_register_under_an_ended_key() {
    let narrow = Restart {
        bounds: crate::failover::bounds::Bounds::new(1, 1, u64::MAX, 100, 100, 0).unwrap(),
        limits: crate::storage::ReservationLimits::new(2, 2, 100, 100).unwrap(),
        ..restart()
    };
    let (ended, late) = with_ended_late();
    let stranger = Pair {
        key: crate::failover::records::attachment_key(9).unwrap(),
        ..late
    };
    for (second, check, flip) in [
        (late, Check::Unobserved, None),
        (
            stranger,
            Check::NotHolding(NotSole::Excess),
            Some(Target::of(&shard_record(4))),
        ),
    ] {
        let store = store(shard_record(4), ended.clone());
        let mut card = Card::new();
        card.entries.push(Registrant {
            cntlid: 2,
            pair: second,
            holder: false,
        });
        let refused = narrow
            .run(&mut client(&store), &sample(), &mut card)
            .unwrap_err();
        assert_eq!((refused.check, refused.flip), (check, flip), "{second:?}");
        assert_eq!(card.log, FULL[..4]);
        assert_eq!(shard_now(&store).attempts, 4, "no bump");
    }
}

/// The restart reads the row above its reservation limits only under limits within `N_reg`; the table is the own
/// registration beside the recorded standby on two controllers, three rows over two recorded pairs. Under limits
/// above `N_reg` the count refuses `Excess` with the flip before the rows are read: read as the own Register beside
/// a full table, the Report counts the two standby rows against the two recorded pairs and refuses `Unobserved`
/// with no flip. Under limits below `N_reg` the rows are read, so the own pair holding beside the recorded rows
/// refuses `Unobserved` with no flip, where the plain parse refuses the count `Excess` with the flip. Each
/// refusal issues no bump and no later device command.
#[test]
fn the_row_above_the_limits_is_read_only_under_limits_within_the_bound() {
    let limits = crate::storage::ReservationLimits::new(2, 2, 100, 100).unwrap();
    let below = crate::failover::bounds::Bounds::new(1, 1, u64::MAX, 100, 100, 0).unwrap();
    let at = Target::of(&shard_record(4));
    for (case, bounds, own_holds, check, flip) in [
        (
            "limits above the bound",
            below,
            false,
            Check::NotHolding(NotSole::Excess),
            Some(at),
        ),
        (
            "limits below the bound",
            restart().bounds,
            true,
            Check::Unobserved,
            None,
        ),
    ] {
        assert_ne!(limits.registrants(), bounds.registrant_max(), "{case}");
        let narrow = Restart {
            bounds,
            limits,
            ..restart()
        };
        let store = store(shard_record(4), with_standby());
        let mut card = Card::new();
        card.entries = vec![
            Registrant {
                holder: own_holds,
                ..holder(own(), 1)
            },
            Registrant {
                holder: !own_holds,
                ..holder(standby_pair(), 2)
            },
            Registrant {
                holder: false,
                ..holder(standby_pair(), 3)
            },
        ];
        let refused = narrow
            .run(&mut client(&store), &sample(), &mut card)
            .unwrap_err();
        let hint = flip.is_none().then_some(at);
        assert_eq!(
            (refused.check, refused.flip, refused.recovery),
            (check, flip, hint),
            "{case}"
        );
        assert_eq!(card.log, FULL[..4], "{case}");
        assert_eq!(shard_now(&store).attempts, 4, "{case}: no bump");
    }
}

/// Another instance than any test host's.
pub(crate) const OTHER_INSTANCE: &str = "i-0aaaaaaaaaaaaaaa0";

/// The owner's volume with its live entry bound to `instance`.
fn owner_bound_to(instance: &str) -> VolumeRecord {
    let mut volume = volume_record();
    volume.events[0].instance = Some(InstanceId::new(instance).unwrap());
    volume
}

/// Binds `host`'s stored live entry, which binds no instance, to [`OTHER_INSTANCE`] by an exact-version write, as a
/// standby attach write that names that instance for the unbound entry would.
pub(crate) fn bind_entry(store: &Shared, host: Host) {
    let mut writer = client(store);
    let read = writer
        .read::<VolumeRecord>(Key::Volume(volume_id()))
        .unwrap();
    let mut bound = read.value().clone();
    let live = bound.live(host).unwrap();
    bound
        .events
        .iter_mut()
        .find(|event| event.seq == live)
        .unwrap()
        .instance = Some(InstanceId::new(OTHER_INSTANCE).unwrap());
    writer.replace(&read, bound).unwrap();
}

/// INSTANCE-BOUND at the restart: an own live entry bound to another instance than the holder's refuses
/// `Local(Binding)` at step 2 with no flip and no device command, though the local record binds the holder's
/// instance and the record enrolls its pair; the entry bound to the holder's own instance reaches the fencing
/// boundary; an unbound entry that a write binds to another instance during Report #1 refuses at the reread after it,
/// before the bump, and one that a write binds during Report #2 refuses at the reread after that Report, after the
/// bump and the preempt; each refusal carries no flip, no recovery hint and no capability.
#[test]
fn a_restart_whose_attach_entry_binds_another_instance_refuses_with_no_flip() {
    refuses_before_commands(
        restart_holder(),
        owner_bound_to(OTHER_INSTANCE),
        Ok(local_record()),
        Check::Local(Local::Binding),
        None,
    );
    let own = store(
        shard_record(4),
        owner_bound_to(restart_holder().instance.as_str()),
    );
    let mut card = Card::new();
    restart()
        .run(&mut client(&own), &sample(), &mut card)
        .unwrap();
    assert_eq!(card.log, FULL);

    for (at, commands, attempts) in [(1, 4, 4), (2, 6, 5)] {
        let store = store(shard_record(4), volume_record());
        let mut card = Card::new();
        let writer = store.clone();
        card.on_report = Some(Box::new(move || bind_entry(&writer, host())));
        card.on_report_at = at;
        let refused = restart()
            .run(&mut client(&store), &sample(), &mut card)
            .unwrap_err();
        assert_eq!(
            (refused.check, refused.flip, refused.recovery),
            (Check::Local(Local::Binding), None, None),
            "Report #{at}"
        );
        assert_eq!(card.log, FULL[..commands], "Report #{at}");
        assert_eq!(
            shard_now(&store).attempts,
            attempts,
            "Report #{at}: the bump follows Report #1 only"
        );
    }
}

/// Step 2 as it stood before INSTANCE-BOUND: the local record's binding and the enrolled pair, with no look at the
/// instance the live entry binds.
pub(crate) fn unbound_step_2(
    holder: &Holder,
    record: &LocalRecord,
    volume: &VolumeRecord,
) -> Result<Pair, Local> {
    if !holder.binds(record.binding()) {
        return Err(Local::Binding);
    }
    match volume.enrolled(holder.host) {
        None => Err(Local::Unenrolled),
        Some(enrolled) if enrolled != record.pair() => Err(Local::Altered),
        Some(enrolled) => Ok(enrolled),
    }
}

/// Step 2's result `own`, or under [`Plant::UnboundStep2`] the result of [`unbound_step_2`] over the same holder,
/// local record and volume record.
pub(crate) fn step_two(
    own: Result<Pair, Local>,
    holder: &Holder,
    source: &impl LocalSource,
    volume: &VolumeRecord,
) -> Result<Pair, Local> {
    if !planted(Plant::UnboundStep2) {
        return own;
    }
    unbound_step_2(holder, &source.local()?, volume)
}

/// Control for INSTANCE-BOUND at the restart: with step 2 reading no instance of the live entry, the holder passes
/// step 1's record checks and step 2 over its entry bound to another instance and takes the restart through
/// Report #1, starting the driver, setting its host ID and reading the reservation, where `bound` refuses `Binding`
/// before any device command. The reread after Report #1 still compares the instance and refuses before the bump.
#[test]
fn negative_control_a_restart_step_2_without_the_entry_instance_admits_another_instances_attach() {
    let volume = owner_bound_to(OTHER_INSTANCE);
    assert_eq!(
        unbound_step_2(&restart_holder(), &local_record(), &volume),
        Ok(own())
    );
    assert_eq!(
        super::bound(&restart_holder(), &sample(), &volume),
        Err(Local::Binding)
    );
    let store = store(shard_record(4), volume);
    let mut card = Card::new();
    let refused = with_plant(Plant::UnboundStep2, || {
        restart().run(&mut client(&store), &sample(), &mut card)
    })
    .unwrap_err();
    assert_eq!(
        card.log,
        FULL[..4],
        "a holder on another instance than its attach entry's takes the restart"
    );
    assert_eq!(
        (refused.check, refused.flip, refused.recovery),
        (Check::Local(Local::Binding), None, None)
    );
    assert_eq!(
        shard_now(&store).attempts,
        4,
        "the reread refuses before the bump"
    );
}

/// One recovery run over a recording store: the store requests it issued with each write's whole value, traced in
/// order with its device commands, the names of those commands, its result, the shard record it left, every log write
/// in order, the watermark its log holds and the client's alarm after it. A run that reached its capability carries
/// the session target, whether a warm source came with it and the success value's `Debug` rendering; a refused run
/// carries the typed refusal.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Run<R> {
    requests: Vec<crate::storage::store::sim::Request>,
    pub(crate) commands: Vec<&'static str>,
    result: Result<(Target, bool, String), R>,
    record: ShardRecord,
    writes: Vec<crate::storage::store::sim::Entry>,
    held: crate::storage::store::Watermark,
    alarm: crate::storage::store::Alarm,
}

/// The recording client, store and log of one run, with the tally preloaded when asked and the planted read issued.
pub(crate) struct Recording {
    pub(crate) client:
        Client<crate::storage::store::sim::Recorder, crate::storage::store::sim::Journal>,
    pub(crate) recorder: crate::storage::store::sim::Recorder,
    journal: crate::storage::store::sim::Journal,
    store: Shared,
}

impl Recording {
    /// Opens a client over `store` through a recorder and a journal. `preload` tallies outcomes on the client with
    /// [`crate::storage::store::tally_tests::preloaded`], whose requests and log writes stay out of the run, and
    /// `plant` issues one extra shard read through the client as the run's first request, the planted-read control.
    pub(crate) fn open(store: &Shared, preload: bool, plant: bool) -> Self {
        let recorder = crate::storage::store::sim::Recorder::new(store);
        let journal = crate::storage::store::sim::Journal::default();
        let mut client = Client::open(recorder.clone(), journal.clone()).unwrap();
        if preload {
            crate::storage::store::tally_tests::preloaded(&mut client, store);
        }
        recorder.take();
        journal.take();
        if plant {
            client.read::<ShardRecord>(Key::Shard(shard())).unwrap();
        }
        Self {
            client,
            recorder,
            journal,
            store: store.clone(),
        }
    }

    /// Collects the run that issued `commands` and returned `result`. An admitted client's watermark is the one its
    /// log holds (WATERMARK).
    pub(crate) fn finish<R>(
        self,
        commands: Vec<&'static str>,
        result: Result<Restarted, R>,
    ) -> Run<R> {
        let alarm = self.client.alarm();
        let held = self.journal.log.held();
        if alarm == crate::storage::store::Alarm::Clear {
            assert_eq!(&held, self.client.watermark(), "the log holds the mark");
        }
        Run {
            requests: self.recorder.take(),
            commands,
            result: result.map(|reached| {
                (
                    reached.session().target(),
                    reached.warm().is_some(),
                    without_fencing_ids(&format!("{reached:?}")),
                )
            }),
            record: crate::storage::store_tests::stored(&self.store).1,
            writes: self.journal.take(),
            held,
            alarm,
        }
    }
}

/// `debug` with each fencing's process-unique `id` replaced by `_`, so two runs that fenced alike compare equal.
fn without_fencing_ids(debug: &str) -> String {
    const FIELD: &str = " id: ";
    let mut blanked = String::with_capacity(debug.len());
    let mut rest = debug;
    while let Some(at) = rest.find(FIELD) {
        let (head, tail) = rest.split_at(at + FIELD.len());
        blanked.push_str(head);
        let digits = tail.bytes().take_while(u8::is_ascii_digit).count();
        if digits > 0 {
            blanked.push('_');
        }
        rest = &tail[digits..];
    }
    blanked.push_str(rest);
    blanked
}

/// Monitors observe: equal records, device double and faults give equal runs whether the client's tally is zero or
/// preloaded by [`crate::storage::store::tally_tests::preloaded`], for a run that reaches `target`, with a warm
/// source exactly when `warm`, and for one whose write after `passes` passing requests ends with `unknown`, which
/// `refused` names; returns the zero-tally run of that unknown outcome. `run(arms, preload, plant)` schedules `arms`
/// over a [`Recording`]. The log cells of the tally and a withdrawn alarm are never preloaded, since either withdraws
/// the client before the run.
///
/// Three in-test controls show what the comparison sees. The planted read, one extra shard read in one of two runs
/// over equal tallies, makes the runs differ, and removing that one request makes them equal. A trace with one
/// store request moved across one device command differs while the two lists it interleaves stay equal. A journal
/// with one log write dropped differs.
pub(crate) fn same_runs_whatever_the_tally<R: Clone + PartialEq + std::fmt::Debug>(
    run: impl Fn(&[Arm], bool, bool) -> Run<R>,
    (passes, unknown): (usize, Arm),
    target: Target,
    warm: bool,
    refused: impl Fn(&R) -> bool,
) -> Run<R> {
    let reached = run(&[], false, false);
    assert_eq!(
        reached,
        run(&[], true, false),
        "a run that reaches its capability"
    );
    let Ok((at, warmed, _)) = &reached.result else {
        panic!("the clean run refused: {:?}", reached.result);
    };
    assert_eq!((at, *warmed), (&target, warm));
    assert_eq!(reached.alarm, crate::storage::store::Alarm::Clear);
    assert!(!reached.writes.is_empty(), "the run wrote the log");

    let mut arms = vec![Arm::Pass; passes];
    arms.push(unknown);
    let lost = run(&arms, false, false);
    assert_eq!(lost, run(&arms, true, false), "{unknown:?}");
    assert!(!lost.requests.is_empty(), "{unknown:?}");
    assert_eq!(
        lost.alarm,
        crate::storage::store::Alarm::Clear,
        "{unknown:?}"
    );
    match &lost.result {
        Err(refusal) => assert!(refused(refusal), "{refusal:?}"),
        Ok(_) => panic!("the {unknown:?} run reached its capability"),
    }

    let mut planted = run(&[], true, true);
    assert_ne!(
        planted, reached,
        "the planted read is invisible to the comparison"
    );
    assert_eq!(
        planted.requests.remove(0),
        crate::storage::store::sim::Request::Read(Key::Shard(shard()))
    );
    assert_eq!(planted, reached, "the planted read is the only difference");

    let device = |request: &crate::storage::store::sim::Request| {
        matches!(request, crate::storage::store::sim::Request::Device(_))
    };
    let at = (1..reached.requests.len())
        .find(|&at| device(&reached.requests[at]) != device(&reached.requests[at - 1]))
        .expect("the run interleaves store requests and device commands");
    let mut moved = reached.clone();
    moved.requests.swap(at - 1, at);
    let split = |run: &Run<R>| -> (Vec<_>, Vec<_>) {
        run.requests
            .iter()
            .cloned()
            .partition(|request| device(request))
    };
    assert_eq!(split(&moved), split(&reached));
    assert_ne!(
        moved, reached,
        "the order of store requests and device commands is invisible"
    );

    let mut dropped = reached.clone();
    dropped.writes.remove(0);
    assert_ne!(dropped, reached, "a dropped log write is invisible");
    lost
}

/// One restart from `record`: see [`Recording::open`] for `preload` and `plant`.
fn restart_over_a_tally(
    record: ShardRecord,
    arms: &[Arm],
    preload: bool,
    plant: bool,
) -> Run<Refused> {
    let store = self::store(record, volume_record());
    let mut recording = Recording::open(&store, preload, plant);
    for arm in arms {
        store.schedule(*arm);
    }
    let mut card = Card::new();
    card.trace = Some(recording.recorder.clone());
    let result = restart().run(&mut recording.client, &sample(), &mut card);
    recording.finish(card.log, result)
}

/// Monitors observe for the restart: a cold restart that reaches FB, one whose bump ends with an unknown outcome after
/// its device commands, and a warm restart whose record names a checkpoint issue the same requests and commands,
/// return the same result and leave the same record, log writes and alarm whatever the tally holds.
#[test]
fn a_restart_issues_the_same_requests_and_commands_whatever_the_tally_holds() {
    let cold = shard_record(4);
    assert_eq!(cold.checkpoint, None);
    let lost = same_runs_whatever_the_tally(
        |arms, preload, plant| restart_over_a_tally(cold, arms, preload, plant),
        // The volume read, the shard read and the volume reread after Report #1 precede the bump.
        (3, Arm::Timeout { commit: false }),
        Target::of(&shard_record(5)),
        false,
        |refused| refused.check == Check::Bump(StoreError::Unknown),
    );
    assert!(
        !lost.commands.is_empty(),
        "the unknown bump follows device commands"
    );

    let warm = ShardRecord {
        checkpoint: Some(crate::failover::records::NamedCheckpoint {
            slot: 1,
            session: crate::net::ownership::session_of(shard_of().generation.get() as u32, 4),
            capture: 3,
            units: 2,
        }),
        cut: 5,
        ..cold
    };
    let reached = restart_over_a_tally(warm, &[], false, false);
    assert_eq!(reached, restart_over_a_tally(warm, &[], true, false));
    assert!(
        matches!(reached.result, Ok((at, true, _)) if at == Target::of(&ShardRecord { attempts: 5, ..warm })),
        "{:?}",
        reached.result
    );
}

#[test]
fn a_restart_of_a_record_with_no_checkpoint_takes_its_tenure_from_a_second_write_of_its_own() {
    let named = crate::failover::records::NamedCheckpoint {
        slot: 1,
        session: crate::net::ownership::session_of(shard_of().generation.get() as u32, 4),
        capture: 3,
        units: 2,
    };
    for (checkpoint, writes) in [(None, 2), (Some(named), 1)] {
        let record = ShardRecord {
            checkpoint,
            ..shard_record(4)
        };
        let store = store(record, volume_record());
        let commits = || store.0.borrow().commit_count(&Key::Shard(shard()));
        let seeded = commits();
        let restarted = (restart().run(&mut client(&store), &sample(), &mut Card::new())).unwrap();
        assert_eq!(commits() - seeded, writes, "{checkpoint:?}");
        let stored = client(&store).read(Key::Shard(shard())).unwrap();
        let bumped = ShardRecord {
            attempts: 5,
            ..record
        };
        assert_eq!(stored.value(), &bumped, "{checkpoint:?}");
        assert_eq!(restarted.read(), &stored, "{checkpoint:?}");
    }
}

/// `Plant::StartBeforeRecords` adds one start and takes none away. On passing records the unarmed restart starts its
/// device behind its volume read and its shard read, and the armed restart issues one start ahead of both reads
/// and then every request and command of the unarmed restart in their order, its start behind the reads among
/// them, with the unarmed restart's result, shard record and log writes.
#[test]
fn the_planted_early_start_precedes_the_record_reads_and_the_whole_unarmed_restart() {
    use crate::storage::store::sim::Request;
    let run = || restart_over_a_tally(shard_record(4), &[], false, false);
    let unarmed = run();
    let armed = with_plant(Plant::StartBeforeRecords, run);
    assert!(unarmed.result.is_ok(), "{:?}", unarmed.result);
    let start = Request::Device("start");
    assert_eq!(
        unarmed.requests[..3],
        [
            Request::Read(Key::Volume(volume_id())),
            Request::Read(Key::Shard(shard())),
            start.clone(),
        ],
        "the unarmed restart starts its device behind its volume read and its shard read"
    );
    assert_eq!(unarmed.commands, FULL);
    let mut expected = unarmed;
    expected.requests.insert(0, start);
    expected.commands.insert(0, "start");
    assert_eq!(
        armed, expected,
        "the armed restart is one start and then the unarmed restart"
    );
}

/// The record `volume_record` becomes once the own entry 0 ended, its pair dropped, the entry went gone and another
/// host attached at entry 1 with its instance bound, the history a successor's tenure writes; with `shed` the gone
/// entry has also left the record. Each step is a successor of the one before.
fn own_entry_gone(shed: bool) -> VolumeRecord {
    let mut record = volume_record();
    let mut steps: Vec<VolumeRecord> = vec![record.clone()];
    record.events[0].kind = EventKind::Ended;
    steps.push(record.clone());
    record.pairs.clear();
    steps.push(record.clone());
    record.events[0].kind = EventKind::Gone;
    steps.push(record.clone());
    record.push(EventKind::Attach, standby_host(), ERA);
    record.events[1].instance = Some(InstanceId::new("i-0eeeeeeeeeeeeeee0").unwrap());
    steps.push(record.clone());
    if shed {
        record.events.remove(0);
        steps.push(record.clone());
    }
    for pair in steps.windows(2) {
        assert_eq!(
            crate::failover::records::Record::succeeds(&pair[1], &pair[0]),
            Ok(()),
            "{:?}",
            pair[1]
        );
    }
    record
}

/// Writes each step of [`own_entry_gone`] from `volume_record` to `store` in order.
fn write_own_entry_gone(store: &Shared, shed: bool) {
    let mut writer = client(store);
    let last = own_entry_gone(shed);
    let mut record = volume_record();
    let mut apply = |next: VolumeRecord| {
        let read = writer
            .read::<VolumeRecord>(Key::Volume(volume_id()))
            .unwrap();
        writer.replace(&read, next).unwrap();
    };
    record.events[0].kind = EventKind::Ended;
    apply(record.clone());
    record.pairs.clear();
    apply(record.clone());
    record.events[0].kind = EventKind::Gone;
    apply(record.clone());
    apply(VolumeRecord {
        events: last.events.clone(),
        next: last.next,
        ..record.clone()
    });
    if shed {
        apply(last);
    }
}

/// ENDED-GRANTS-NOTHING on a volume reread after the own entry left the record: an end of the own entry committed
/// after Report #1's bytes, followed by the pair drop, the gone mark and the gone entry's removal beside another
/// host's bound attach, refuses `Local::Ended` with no flip at the Report #1 reread, as the retained gone entry does.
/// The restart judges the reread by the entry step 1's record enrolled the own pair for, so the removal leaves no
/// `Volume(Events)` refusal with the flip.
#[test]
fn a_removed_own_entry_seen_at_a_report_reread_refuses_with_no_flip() {
    for shed in [false, true] {
        let store = store(shard_record(4), volume_record());
        let mut card = Card::new();
        card.on_report_at = 1;
        let writer = store.clone();
        card.on_report = Some(Box::new(move || write_own_entry_gone(&writer, shed)));
        let refused = restart()
            .run(&mut client(&store), &sample(), &mut card)
            .unwrap_err();
        assert_eq!(
            (refused.check, refused.flip, refused.recovery),
            (Check::Local(Local::Ended), None, None),
            "gone entry removed: {shed}"
        );
        assert_eq!(card.log, FULL[..4], "gone entry removed: {shed}");
        assert_eq!(shard_now(&store).attempts, 4, "gone entry removed: {shed}");
    }
}

/// ENDED-GRANTS-NOTHING on a volume reread that enrolls the own pair for a later attach of its host.
#[test]
fn an_own_pair_enrolled_again_seen_at_a_report_reread_refuses_with_no_flip() {
    let store = store(shard_record(4), volume_record());
    let mut card = Card::new();
    card.on_report_at = 1;
    let st = store.clone();
    card.on_report = Some(Box::new(move || {
        let mut writer = client(&st);
        let mut step = |edit: &dyn Fn(&VolumeRecord) -> VolumeRecord| {
            let read = writer
                .read::<VolumeRecord>(Key::Volume(volume_id()))
                .unwrap();
            let next = edit(read.value());
            writer.replace(&read, next).unwrap();
        };
        step(&|prior| {
            let mut next = prior.clone();
            next.events[0].kind = EventKind::Ended;
            next
        });
        step(&|prior| {
            let mut next = prior.clone();
            next.pairs.clear();
            next
        });
        step(&|prior| {
            let mut next = prior.clone();
            next.push(EventKind::Attach, host(), ERA).unwrap();
            next
        });
        step(&|prior| {
            (prior.enroll(host(), own(), &restart().bounds))
                .unwrap()
                .unwrap()
        });
    }));
    let refused = restart()
        .run(&mut client(&store), &sample(), &mut card)
        .unwrap_err();
    assert_eq!(
        (refused.check, refused.flip, refused.recovery),
        (Check::Local(Local::Ended), None, None)
    );
    assert_eq!(card.log, FULL[..4]);
    assert_eq!(shard_now(&store).attempts, 4);
}

/// The owner's poll by the serving authority a restart over `admitted` built: at the restart's target, with an
/// unreadable Report, no listing, the volume record `record` and the shard record `shard` when one was read.
fn served_poll(
    admitted: VolumeRecord,
    record: &VolumeRecord,
    shard: Option<&ShardRecord>,
) -> crate::failover::poll::Verdict {
    use crate::storage::gate_fixture::{arena, attach_reserving};
    let store = store(shard_record(2), admitted);
    let restarted = reach_fb(&store, &mut Card::new(), &sample());
    let target = restarted.session().target();
    let (authority, _) = crate::storage::ServingAuthority::restarted(
        restart().bounds,
        Box::new(ZeroClock),
        restarted,
    );
    let arena = arena();
    let storage = crate::storage::owner_fixture::storage(8);
    let (mut volume, _control, _registry) = attach_reserving(&storage, &arena, authority);
    let reads = crate::failover::poll::Reads {
        shard,
        volume: Some(record),
        listed: None,
        peers: &[],
    };
    let sent_at = volume.serving_sample();
    volume.owner_poll(
        &restart_holder(),
        target,
        own(),
        Err(crate::storage::PolledRefusal::UNREADABLE),
        &reads,
        sent_at,
    )
}

/// ENDED-GRANTS-NOTHING at the serving poll after the own entry left the record: a tenure the restart admitted at
/// entry 0 withdraws with no request on a record whose gone entry 0 left beside another host's bound attach, as on
/// the record that retains the gone entry. The poll judges the entry the admission's record enrolled the own pair
/// for, so the removal leaves no `Retire(Events)` at the deposed target.
#[test]
fn a_served_poll_withdraws_once_the_own_gone_entry_left_the_record() {
    use crate::failover::poll::Verdict;
    for shed in [false, true] {
        assert_eq!(
            served_poll(volume_record(), &own_entry_gone(shed), None),
            Verdict::Withdraw,
            "gone entry removed: {shed}"
        );
    }
}

/// ENDED-GRANTS-NOTHING at the serving poll for an own pair whose key no entry of its host derives: a tenure the
/// restart admitted at entry 0 under the key of entry 1, as `volume_record` enrolls it, withdraws on a record that
/// ended entry 0, dropped the own pair and enrolls another pair for the host's later live attach at entry 1, with or
/// without the shard read that names its target.
#[test]
fn a_served_poll_withdraws_an_underived_own_pair_beside_a_later_attach() {
    use crate::failover::poll::Verdict;
    let admitted = volume_record();
    assert_eq!(admitted.pairs[0].attach, 0);
    assert_eq!(crate::failover::records::attachment_seq(own().key), Some(1));
    let mut later = admitted.clone();
    later.events[0].kind = EventKind::Ended;
    later.pairs.clear();
    let at = later.push(EventKind::Attach, host(), ERA).unwrap();
    later.pairs = vec![RecordedPair {
        host: host(),
        pair: Pair {
            exhid: Exhid::new([0x33; 16]).unwrap(),
            key: crate::failover::records::attachment_key(at).unwrap(),
        },
        attach: at,
        limits: None,
    }];
    let named = shard_record(3);
    for shard in [Some(&named), None] {
        assert_eq!(
            served_poll(admitted.clone(), &later, shard),
            Verdict::Withdraw,
            "shard read {}",
            shard.is_some()
        );
    }
}

/// ENDED-GRANTS-NOTHING applies to the entry that admitted the tenure.
#[test]
fn a_served_poll_withdraws_an_own_pair_enrolled_again_for_a_later_attach() {
    use crate::failover::poll::Verdict;
    use crate::failover::records::Record;
    let admitted = volume_record();
    assert_eq!(admitted.pinned_attach(host(), own()), Some(0));
    let mut ended = admitted.clone();
    ended.events[0].kind = EventKind::Ended;
    let mut dropped = ended.clone();
    dropped.pairs.clear();
    let mut attached = dropped.clone();
    let at = attached.push(EventKind::Attach, host(), ERA).unwrap();
    let later = attached
        .enroll(host(), own(), &restart().bounds)
        .unwrap()
        .unwrap();
    for (next, prior) in [
        (&ended, &admitted),
        (&dropped, &ended),
        (&attached, &dropped),
        (&later, &attached),
    ] {
        assert_eq!(next.succeeds(prior), Ok(()));
    }
    assert_eq!(
        (later.pinned_attach(host(), own()), later.live(host())),
        (Some(at), Some(at))
    );
    let named = shard_record(3);
    for shard in [Some(&named), None] {
        assert_eq!(
            served_poll(admitted.clone(), &later, shard),
            Verdict::Withdraw,
            "shard read {}",
            shard.is_some()
        );
    }
    assert_eq!(
        served_poll(later.clone(), &later, None),
        Verdict::Unobserved,
        "admitted at the live entry"
    );
}

/// The owner's poll infers no own entry from the own pair's key: a tenure the restart admitted at its live entry 4
/// of a format-2 record, under the key of entry 1, another host's attach, is not withdrawn once entries 0 to 3 left
/// as a legacy prefix, a fence dropped the own pair and another host's bound attach made the record format 3. With
/// entry 4 still live, the volume record shows no end of the own attach, and the poll without the shard read is
/// unobserved.
#[test]
fn a_served_poll_reads_no_own_entry_from_a_key_after_a_legacy_prefix_left() {
    use crate::failover::poll::Verdict;
    let third = Host::new(host().get() + 9).unwrap();
    let fourth = Host::new(host().get() + 10).unwrap();
    let mut admitted = volume_record();
    admitted.events.clear();
    admitted.next = 0;
    admitted.push(EventKind::Attach, third, ERA);
    admitted.push(EventKind::Attach, fourth, ERA);
    admitted.push(EventKind::Detach, fourth, ERA);
    admitted.push(EventKind::Detach, third, ERA);
    let live = admitted.push(EventKind::Attach, host(), ERA).unwrap();
    admitted.pairs = vec![RecordedPair {
        host: host(),
        pair: own(),
        attach: live,
        limits: None,
    }];
    assert_eq!(crate::failover::records::attachment_seq(own().key), Some(1));
    let mut later = admitted.clone();
    later.events.drain(..4);
    later.pairs.clear();
    later.fence = (u64::from(shard_record(3).generation.get() as u32) << 32) | 2;
    later.push(EventKind::Attach, standby_host(), ERA);
    later.events[1].instance = Some(InstanceId::new("i-0eeeeeeeeeeeeeee0").unwrap());
    assert_eq!(
        crate::failover::records::Record::succeeds(&later, &admitted),
        Ok(())
    );
    assert_eq!(served_poll(admitted, &later, None), Verdict::Unobserved);
}
