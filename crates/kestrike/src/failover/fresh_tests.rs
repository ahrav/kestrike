use std::cell::RefCell;
use std::collections::BTreeMap;
use std::rc::Rc;

use super::*;
use crate::failover::attachments::{InstanceId, Mismatch};
use crate::failover::evidence::RESERVATION_CONFLICT;
use crate::failover::poll_tests::volume as volume_of;
use crate::failover::reconcile::{OperatorRelease, ReconcileError, Reconciler, StandbyGate};
use crate::failover::record::LocalRecord;
use crate::failover::records::{
    CoveragePage, ERA, EventKind, Host, RecordedPair, VolumeId, VolumeState,
};
use crate::failover::restart::{self, Restarted};
use crate::failover::retire::{Retirement, Role, Stale};
use crate::failover::sim::{FOREIGN, Plane};
use crate::storage::DeviceStatus;
use crate::storage::activation::{Activation, Damage};
use crate::storage::gate_fixture::{bounds_of, encode_report, foreign, limits};
use crate::storage::store::sim::{Arm, AsProvisioner, MemLog, Shared};
use crate::storage::store_tests::{SPARE, client, record as shard_of, shard};

pub(crate) type Log = Rc<RefCell<Vec<&'static str>>>;

/// The fresh path's local record: the binding and host ID of [`assignment_tests::record`] under the key of the
/// owner's attach, entry 0 of the fresh volume (KEY-PER-ATTACH).
///
/// [`assignment_tests::record`]: crate::failover::assignment_tests::record
pub(crate) fn local_record() -> LocalRecord {
    let issued = crate::failover::assignment_tests::record();
    LocalRecord::fresh(
        issued.binding().clone(),
        crate::failover::records::attachment_key(0).unwrap(),
        || Some(issued.pair().exhid.bytes()),
    )
    .unwrap()
}

fn volume_id() -> VolumeId {
    VolumeId::new(&local_record().binding().volume).unwrap()
}

fn host() -> Host {
    shard_of().owner
}

/// The fresh path's pair, the pair of [`local_record`].
pub(crate) fn own() -> Pair {
    local_record().pair()
}

pub(crate) fn holder() -> Holder {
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
    VolumeRecord {
        volume: volume_id(),
        ..volume_of(VolumeState::Active, host())
    }
}

/// A store that holds `shard`, `volume` and the record of the spare [`shard_of`] names: fresh, attached to `SPARE`
/// and naming `shard`'s shard, as a create under that shard's replacement receipt leaves it, so a flip of the shard
/// activates it (NAME-UNDER-NAMED-SHARD in `failover::reconcile`).
pub(crate) fn store(shard: ShardRecord, volume: VolumeRecord) -> Shared {
    store_naming(shard, volume, Some(shard.shard))
}

/// [`store`] with the spare's record naming `named`: another shard, or none.
pub(crate) fn store_naming(
    shard: ShardRecord,
    volume: VolumeRecord,
    named: Option<crate::net::ownership::Shard>,
) -> Shared {
    let store = Shared::new();
    crate::storage::store_tests::seed_shard(&store, shard);
    let mut seed = client(&store);
    seed.create(Key::Volume(volume.volume), volume).unwrap();
    let spare = VolumeRecord {
        volume: spare_id(),
        shard: named,
        ..volume_of(VolumeState::Fresh, Host::new(SPARE).unwrap())
    };
    seed.create(Key::Volume(spare.volume), spare).unwrap();
    store
}

pub(crate) fn lose_first_bump(store: &Shared, bump: Arm) {
    store.schedule(bump);
    (0..SETTLE_ROUNDS).for_each(|_| store.schedule(Arm::Unavailable));
}

fn spare_id() -> VolumeId {
    shard_of().spare.unwrap().0
}

/// The shard's record that `store` holds, by one request of its own. A record whose bytes are those of the last call on this
/// thread is that call's: the scripts of a tenure ask each round, and decode a value once.
pub(crate) fn shard_now(store: &Shared) -> ShardRecord {
    use crate::failover::records::Record;
    use crate::storage::store::Store;
    thread_local! {
        static LAST: RefCell<Option<(Vec<u8>, ShardRecord)>> = const { RefCell::new(None) };
    }
    let item = store.clone().read(&Key::Shard(shard())).unwrap();
    let value = item.expect("the store holds the record").value;
    LAST.with_borrow_mut(|last| match last {
        Some((held, record)) if *held == value => *record,
        _ => {
            let record = ShardRecord::decode(&value).unwrap();
            last.insert((value, record)).1
        }
    })
}

pub(crate) fn plane() -> Plane {
    plane_of(&holder())
}

pub(crate) fn plane_of(holder: &Holder) -> Plane {
    Plane {
        listed: BTreeMap::from([(holder.volume, vec![holder.instance.as_str().to_owned()])]),
        down: 0,
    }
}

pub(crate) fn fresh_of(shard: Shard, holder: Holder) -> Fresh {
    Fresh {
        shard,
        holder,
        bounds: bounds_of(limits()),
        limits: limits(),
        intervals: 4,
    }
}

fn fresh() -> Fresh {
    fresh_of(shard(), holder())
}

pub(crate) fn registrant(pair: Pair, cntlid: u16, holder: bool) -> Registrant {
    Registrant {
        cntlid,
        pair,
        holder,
    }
}

pub(crate) struct Records {
    log: Log,
    record: Option<LocalRecord>,
    crash: bool,
    pub(crate) refused: bool,
    /// What the restart's step-2 read of the record returns in place of the record.
    refusal: Option<Local>,
    retain_fails: bool,
    after_bump: Option<Box<dyn FnOnce()>>,
}

impl restart::LocalSource for Records {
    fn local(&self) -> Result<LocalRecord, Local> {
        if let Some(refusal) = self.refusal {
            return Err(refusal);
        }
        if self.refused {
            return Err(Local::Retained);
        }
        self.record.clone().ok_or(Local::Absent)
    }
}

impl LocalRecords for Records {
    fn persist(
        &mut self,
        holder: &Holder,
        attempt: u32,
        key: ReservationKey,
    ) -> Result<LocalRecord, AdmissionError> {
        if self.refused {
            return Err(AdmissionError::Retained);
        }
        if let Some(record) = &self.record
            && (record.binding().instance != holder.instance.as_str()
                || record.binding().volume != holder.volume.as_str())
        {
            return Err(AdmissionError::Binding);
        }
        if attempt > 0 {
            return Err(AdmissionError::AttemptConsumed);
        }
        if self.record.clone().unwrap_or_else(local_record).pair().key != key {
            return Err(AdmissionError::Key);
        }
        self.log.borrow_mut().push("record");
        self.record.get_or_insert_with(local_record);
        if self.crash {
            return Err(AdmissionError::UNWRITTEN);
        }
        Ok(self.record.clone().unwrap())
    }

    fn retain_refusal(&mut self, record: &LocalRecord) -> Result<(), AdmissionError> {
        assert_eq!(record.binding(), self.record.as_ref().unwrap().binding());
        assert_eq!(
            record.pair().key.incarnation(),
            self.record.as_ref().unwrap().pair().key.incarnation()
        );
        if self.retain_fails {
            self.record = None;
            return Err(AdmissionError::UNWRITTEN);
        }
        self.refused = true;
        Ok(())
    }
}

pub(crate) struct Card {
    pub(crate) log: Log,
    entries: Vec<Registrant>,
    rtype: u8,
    unit0: Option<Vec<u8>>,
    /// A predecessor's delayed activation-unit write, landing after the own write and before its read-back.
    landed: Option<Vec<u8>>,
    pub(crate) stop_at: Option<usize>,
    pub(crate) fail: Option<&'static str>,
    pub(crate) loss: Option<&'static str>,
    pub(crate) torn: u32,
    pub(crate) read_status: Option<DeviceStatus>,
    pub(crate) write_status: Option<DeviceStatus>,
    pub(crate) held: Option<Unwritten>,
    pub(crate) look_status: Option<DeviceStatus>,
    pub(crate) report_override: Option<Vec<u8>>,
    pub(crate) on: Option<OnCommand>,
    pub(crate) skip: usize,
    pub(crate) landing: Option<(&'static str, Pair)>,
    pub(crate) delivered: Option<bool>,
    /// The pair the activation-unit write and read must carry: [`own`] by default, or with `None` the pair last registered.
    pub(crate) own: Option<Pair>,
    registered: Option<Pair>,
}

/// A command name and the hook that runs when the card issues that command.
pub(crate) type OnCommand = (&'static str, Box<dyn FnOnce()>);

impl Card {
    pub(crate) fn new(log: &Log) -> Self {
        Self {
            log: log.clone(),
            entries: Vec::new(),
            rtype: 0,
            unit0: None,
            landed: None,
            stop_at: None,
            fail: None,
            loss: None,
            torn: 0,
            read_status: None,
            write_status: None,
            held: None,
            look_status: None,
            report_override: None,
            on: None,
            skip: 0,
            landing: None,
            delivered: None,
            own: Some(own()),
            registered: None,
        }
    }

    fn command(&mut self, name: &'static str) -> Result<(), Failed> {
        self.log.borrow_mut().push(name);
        if self.on.as_ref().is_some_and(|(at, _)| *at == name) {
            match self.skip {
                0 => (self.on.take().unwrap().1)(),
                _ => self.skip -= 1,
            }
        }
        if let Some((_, pair)) = self.landing.take_if(|(at, _)| *at == name) {
            let registered = self.entries.iter().any(|entry| entry.pair == pair);
            let other = (self.entries.iter()).any(|entry| entry.holder && entry.pair != pair);
            self.delivered = Some(registered && !other);
            if registered && !other {
                for entry in &mut self.entries {
                    entry.holder = entry.pair == pair;
                }
                self.rtype = 2;
            }
        }
        let stopped = self.stop_at.is_some_and(|at| self.log.borrow().len() > at);
        if stopped || self.fail == Some(name) {
            return Err(Failed(None));
        }
        Ok(())
    }

    fn after(&mut self, name: &'static str) {
        if self.loss == Some(name) {
            self.entries = vec![registrant(foreign(), 9, true)];
            self.rtype = 2;
        }
    }
}

impl Device for Card {
    fn set_host_id(&mut self, _: Exhid) -> Result<(), Failed> {
        self.command("host")?;
        self.after("host");
        Ok(())
    }

    fn register(&mut self, own: Pair) -> Result<(), Failed> {
        self.command("register")?;
        self.registered = Some(own);
        if self.entries.iter().all(|entry| entry.pair != own) {
            self.entries.push(registrant(own, 1, false));
        }
        self.after("register");
        Ok(())
    }

    fn acquire(&mut self, own: Pair) -> Result<(), Failed> {
        self.command("acquire")?;
        if self
            .entries
            .iter()
            .any(|entry| entry.holder && entry.pair != own)
        {
            return Err(Failed(Some(DeviceStatus::Nvme(RESERVATION_CONFLICT << 1))));
        }
        for entry in &mut self.entries {
            entry.holder = entry.pair == own;
        }
        self.rtype = 2;
        self.after("acquire");
        Ok(())
    }

    fn report(&mut self) -> Result<Vec<u8>, Failed> {
        self.command("report")?;
        Ok(self
            .report_override
            .clone()
            .unwrap_or_else(|| encode_report(self.rtype, &self.entries)))
    }

    fn look(&mut self, fenced: &Fenced, _: u64, _: &Session) -> Result<Option<Unwritten>, Failed> {
        assert_eq!(Some(fenced.own()), self.own.or(self.registered));
        self.command("look")?;
        match self.look_status.take() {
            Some(status) => Err(Failed(Some(status))),
            None => Ok(self.held),
        }
    }

    fn write(
        &mut self,
        fenced: &Fenced,
        unit: u64,
        bytes: &[u8; RECORD_LEN],
    ) -> Result<(), Failed> {
        assert_eq!(Some(fenced.own()), self.own.or(self.registered));
        self.command("write")?;
        assert_eq!(unit, crate::storage::activation::UNIT);
        if let Some(status) = self.write_status.take() {
            return Err(Failed(Some(status)));
        }
        self.unit0 = Some(self.landed.take().unwrap_or_else(|| bytes.to_vec()));
        Ok(())
    }

    fn read(&mut self, fenced: &Fenced, unit: u64) -> Result<Vec<u8>, Failed> {
        assert_eq!(Some(fenced.own()), self.own.or(self.registered));
        self.command("read")?;
        assert_eq!(unit, crate::storage::activation::UNIT);
        if let Some(status) = self.read_status.take() {
            return Err(Failed(Some(status)));
        }
        if self.torn > 0 {
            self.torn -= 1;
            return Ok(vec![0; RECORD_LEN]);
        }
        self.unit0.clone().ok_or(Failed(None))
    }
}

impl restart::Device for Card {
    fn start(&mut self) -> Result<(), restart::Driver> {
        self.command("start")
            .map_err(|_| restart::Driver::LiveQueues)
    }

    fn ready(&mut self) -> Result<(), Failed> {
        self.command("ready")
    }

    fn set_host_id(&mut self, exhid: Exhid) -> Result<(), Failed> {
        Device::set_host_id(self, exhid)
    }

    fn report(&mut self) -> Result<Vec<u8>, Failed> {
        Device::report(self)
    }

    fn preempt(&mut self, preempt: crate::storage::SelfPreempt) -> Result<(), Failed> {
        assert_eq!(preempt.pair(), own());
        self.command("preempt")
    }

    fn register(&mut self, _: Pair) -> Result<(), Failed> {
        unreachable!("the fresh path's records name no recorded holder of another host")
    }

    fn preempt_lineage(&mut self, _: crate::storage::LineagePreempt) -> Result<(), Failed> {
        unreachable!("the fresh path's records name no recorded holder of another host")
    }
}

pub(crate) fn records(log: &Log) -> Records {
    Records {
        log: log.clone(),
        record: None,
        crash: false,
        refused: false,
        refusal: None,
        retain_fails: false,
        after_bump: None,
    }
}

/// [`records`] holding `record`, as a restart finds it.
pub(crate) fn holding(log: &Log, record: LocalRecord) -> Records {
    Records {
        record: Some(record),
        ..records(log)
    }
}

/// [`holding`] `record` behind a step-2 read that returns `refusal`.
pub(crate) fn refusing(log: &Log, record: LocalRecord, refusal: Local) -> Records {
    Records {
        refusal: Some(refusal),
        ..holding(log, record)
    }
}

fn run(
    store: &Shared,
    plane: &mut Plane,
    local: &mut Records,
    card: &mut Card,
) -> Result<Activated, Refused> {
    run_with(store, plane, local, card, &mut Refusals::default())
}

fn run_with(
    store: &Shared,
    plane: &mut Plane,
    local: &mut Records,
    card: &mut Card,
    refusals: &mut Refusals,
) -> Result<Activated, Refused> {
    let mut client = fresh_client(store, local);
    fresh().run(&mut client, plane, local, card, refusals)
}

fn restart_run(
    store: &Shared,
    local: &Records,
    card: &mut Card,
) -> Result<Restarted, restart::Refused> {
    restart::tests::restart_of(shard(), holder()).run(&mut client(store), local, card)
}

const FULL: [&str; 9] = [
    "record", "bump", "host", "register", "acquire", "report", "look", "write", "read",
];

/// A refused coverage fence refuses the fresh attempt with no flip, whatever its cause: a page past the tenure's
/// interval bound, entry bytes short of one entry, or a page record that does not decode. A replacement volume
/// reads the same pages, so nothing is retained, no retirement is requested and the bump committed `E = 1`. The
/// next start takes the restart sequence on the same volume, which holds at its coverage check with the bumped
/// tenure as its recovery hint, and the page stays as it was.
#[test]
fn a_refused_coverage_fence_requests_no_replacement() {
    use crate::failover::records::CodecError;
    use crate::storage::CacheVersion;
    use crate::storage::page_coverage::{FenceRefused, Interval, encode_entries};
    use crate::storage::store::{Outcome, Store, Write};
    let one = |version| Interval::new(CacheVersion(version), CacheVersion(version)).unwrap();
    let past_bound = encode_entries(&[1, 3, 5, 7, 9].map(|version| ([0; 32], one(version))));
    assert!(past_bound.len() / crate::storage::page_coverage::ENTRY_LEN > fresh().intervals);
    let malformed = Withdraw::Malformed { page: 0 };
    let undecodable = Withdraw::Store(StoreError::Codec(CodecError::Length));
    // Each case seeds page 0 with entry bytes through the client, or with a whole record through the store.
    let cases = [
        (past_bound, false, malformed),
        (vec![0; 7], false, malformed),
        (vec![0; 3], true, undecodable),
    ];
    for (bytes, record, withdraw) in cases {
        let store = store(shard_record(0), volume_record());
        let key = Key::Page(shard(), 0);
        let stored = || store.0.borrow().current(&key).cloned().unwrap();
        if record {
            let write = Write::Exact {
                expect: stored().version,
                value: bytes,
            };
            let written = Store::write(&mut store.clone(), &key, &write);
            assert!(matches!(written, Outcome::Committed(_)));
        } else {
            let mut seed = client(&store);
            let page = seed.read::<CoveragePage>(key).unwrap();
            let seeded = CoveragePage {
                entries: bytes,
                ..page.value().clone()
            };
            seed.replace(&page, seeded).unwrap();
        }
        let seeded = stored();
        let log = Log::default();
        let mut card = Card::new(&log);
        let mut local = records(&log);
        let refused = run(&store, &mut plane(), &mut local, &mut card).unwrap_err();
        assert_eq!(
            (refused.check.clone(), refused.flip),
            (Check::Fence(withdraw), None)
        );
        assert_eq!(
            refused.retirement(shard(), volume_id()),
            None,
            "{withdraw:?}: no replacement is requested"
        );
        assert!(!local.refused, "{withdraw:?}: nothing is retained");
        assert_eq!(shard_now(&store).attempts, 1);
        let held = restart_run(&store, &local, &mut card).unwrap_err();
        assert_eq!(
            (held.check, held.flip),
            (
                restart::Check::Coverage(FenceRefused::Fence(withdraw)),
                None
            )
        );
        assert_eq!(
            held.recovery.map(|target| target.attempts),
            Some(2),
            "{withdraw:?}: the restart holds with its bumped tenure as the recovery hint"
        );
        let kept = stored();
        assert_eq!(
            (kept.version, kept.value),
            (seeded.version, seeded.value),
            "{withdraw:?}: the page is unchanged"
        );
    }
}

/// A predecessor's activation record or another volume's landing over the own activation-unit write, a crc-valid record that
/// `encode` never writes, or two torn read-backs, refuse the attempt with no flip: nothing is retained, no
/// retirement is requested, the bump committed `E = 1`, and the next start takes the restart sequence on the same
/// volume, which activates at `E = 2` with no activation-unit command and leaves the volume active.
#[test]
fn a_foreign_activation_read_back_requests_no_replacement() {
    let encoded = |activation: Activation| {
        let mut landed = [0; crate::storage::activation::RECORD_LEN];
        activation.encode(crate::storage::Crc32c::detect(), &mut landed);
        landed.to_vec()
    };
    let predecessor = Activation::of(volume_id(), &crate::storage::session_at(3, 2));
    let other = Activation::of(
        VolumeId::new("vol-0fedcba9876543210").unwrap(),
        &crate::storage::session_at(3, 2),
    );
    // A record whose magic byte differs, resealed under the crc at bytes 48..52.
    let mut invalid = encoded(predecessor);
    invalid[0] ^= 1;
    invalid[48..52].fill(0);
    let sum = crate::storage::Crc32c::detect().checksum(&invalid);
    invalid[48..52].copy_from_slice(&sum.to_le_bytes());
    let cases = [
        (Some(encoded(predecessor)), Fault::Foreign(predecessor)),
        (Some(encoded(other)), Fault::Foreign(other)),
        (Some(invalid), Fault::Damaged(Damage::Invalid)),
        (None, Fault::Damaged(Damage::Torn)),
    ];
    for (landed, fault) in cases {
        let store = store(shard_record(0), volume_record());
        let log = Log::default();
        let mut card = Card::new(&log);
        match landed {
            Some(landed) => card.landed = Some(landed),
            None => card.torn = 2,
        }
        let mut local = records(&log);
        let refused = run(&store, &mut plane(), &mut local, &mut card).unwrap_err();
        assert_eq!(
            (refused.check.clone(), refused.flip),
            (Check::Activation(fault), None)
        );
        assert_eq!(
            refused.retirement(shard(), volume_id()),
            None,
            "no replacement is requested"
        );
        assert!(!local.refused, "nothing is retained");
        assert_eq!(shard_now(&store).attempts, 1);
        assert_eq!(
            run(&store, &mut plane(), &mut local, &mut card)
                .unwrap_err()
                .check,
            Check::Restart
        );
        log.borrow_mut().clear();
        let restarted = restart_run(&store, &local, &mut card).expect("the restart activates");
        assert_eq!(
            *log.borrow(),
            ["start", "ready", "host", "report", "preempt", "report"],
            "{fault:?}: the restart issues no activation-unit command"
        );
        assert_eq!(
            (
                restarted.session().epoch().get(),
                shard_now(&store).attempts
            ),
            (4, 2),
            "{fault:?}: the restart's own bump activates E = 2"
        );
        assert_eq!(
            client(&store)
                .read::<VolumeRecord>(Key::Volume(volume_id()))
                .unwrap()
                .value()
                .state,
            VolumeState::Active
        );
    }
}

#[test]
fn a_status_outside_the_tenure_ending_set_keeps_the_own_target() {
    let status = DeviceStatus::Nvme(0x02 << 1);
    let store = store(shard_record(0), volume_record());
    let log = Log::default();
    let mut card = Card::new(&log);
    card.write_status = Some(status);
    let mut local = records(&log);
    let refused = run(&store, &mut plane(), &mut local, &mut card).unwrap_err();
    assert_eq!(refused.check, Check::Write(Failed(Some(status))));
    assert_eq!(refused.flip, Some(own_target()));
    assert!(local.refused);
    let store = self::store(shard_record(0), volume_record());
    let log = Log::default();
    let mut card = Card::new(&log);
    card.read_status = Some(status);
    run(&store, &mut plane(), &mut records(&log), &mut card)
        .expect("the read-back takes the failed read as torn and reads again");
    assert_eq!(
        log.borrow()
            .iter()
            .filter(|command| **command == "read")
            .count(),
        2
    );
}

#[test]
fn terminal_read_status_stops_before_confirm_and_page_fencing() {
    for (on_write, code) in [false, true]
        .into_iter()
        .flat_map(|on_write| [0x83, 0x1b, 0x07, 0x08].map(|code| (on_write, code)))
    {
        let store = store(shard_record(0), volume_record());
        let log = Log::default();
        let mut card = Card::new(&log);
        let status = DeviceStatus::Nvme(code << 1);
        if on_write {
            card.write_status = Some(status);
        } else {
            card.read_status = Some(status);
        }
        let mut local = records(&log);
        let refused = run(&store, &mut plane(), &mut local, &mut card).unwrap_err();
        let check = if on_write {
            Check::Write(Failed(Some(status)))
        } else {
            Check::Read(Failed(Some(status)))
        };
        assert_eq!(refused.check, check);
        assert_eq!(
            refused.flip, None,
            "{code:#x} ends the tenure without a retirement"
        );
        assert!(!local.refused, "{code:#x} leaves the restart sequence open");
        assert_eq!(
            log.borrow().as_slice(),
            &FULL[..FULL.len() - usize::from(on_write)]
        );
        assert_eq!(store.0.borrow().commit_count(&Key::Shard(shard())), 2);
        for page in 0..shard_record(0).pages.get() {
            assert_eq!(store.0.borrow().commit_count(&Key::Page(shard(), page)), 1);
        }
    }
}

#[test]
fn activation_requires_every_page_fenced_and_retries_transient_outcomes() {
    for arm in [
        Arm::Unavailable,
        Arm::Timeout { commit: false },
        Arm::Timeout { commit: true },
    ] {
        let store = store(shard_record(0), volume_record());
        let pages = usize::from(shard_record(0).pages.get());
        let passes = if arm == Arm::Unavailable {
            5
        } else {
            5 + pages
        };
        for _ in 0..passes {
            store.schedule(Arm::Pass);
        }
        store.schedule(arm);
        let log = Log::default();
        let activated = run(
            &store,
            &mut plane(),
            &mut records(&log),
            &mut Card::new(&log),
        )
        .unwrap();
        assert!(activated.fencing().coverage().is_some(), "{arm:?}");
        for page in 0..shard_record(0).pages.get() {
            let read = client(&store)
                .read::<CoveragePage>(Key::Page(shard(), page))
                .unwrap();
            assert_eq!(read.value().fence, activated.session().get());
        }
    }
    let store = store(shard_record(0), volume_record());
    for _ in 0..5 {
        store.schedule(Arm::Pass);
    }
    for arm in [Arm::Unavailable, Arm::Pass, Arm::Pass] {
        store.schedule(arm);
    }
    for _ in 2..FENCE_ROUNDS {
        store.schedule(Arm::Unavailable);
    }
    let log = Log::default();
    run(
        &store,
        &mut plane(),
        &mut records(&log),
        &mut Card::new(&log),
    )
    .expect("the last of page 0's fence steps succeeds");
    let store = self::store(shard_record(0), volume_record());
    for _ in 0..5 {
        store.schedule(Arm::Pass);
    }
    for arm in [Arm::Unavailable, Arm::Pass, Arm::Pass] {
        store.schedule(arm);
    }
    for _ in 1..FENCE_ROUNDS {
        store.schedule(Arm::Unavailable);
    }
    let log = Log::default();
    let mut local = records(&log);
    let refused = run(&store, &mut plane(), &mut local, &mut Card::new(&log)).unwrap_err();
    assert_eq!(refused.check, Check::UnresolvedPage { page: 0 });
    assert_eq!(refused.flip, None, "an unavailable read observes nothing");
    assert!(!local.refused);
    assert_eq!(store.0.borrow().commit_count(&Key::Page(shard(), 0)), 1);
    assert_eq!(
        store.0.borrow().commit_count(&Key::Page(shard(), 1)),
        2,
        "page 1 is fenced while page 0 stays unresolved, and activation still refuses"
    );
}

#[test]
fn a_retained_refusal_prevents_fresh_rerun_and_restart_activation() {
    for (after_fb, committed) in [(true, true), (false, false), (false, true)] {
        let store = store(shard_record(0), volume_record());
        let log = Log::default();
        let mut local = records(&log);
        let mut card = Card::new(&log);
        if after_fb {
            card.fail = Some("write");
        } else {
            (0..3).for_each(|_| store.schedule(Arm::Pass));
            lose_first_bump(&store, Arm::Timeout { commit: committed });
        }
        let refused = run(&store, &mut plane(), &mut local, &mut card).unwrap_err();
        assert!(local.refused);
        let before = log.borrow().clone();
        let rerun = run(&store, &mut plane(), &mut local, &mut card).unwrap_err();
        if committed {
            assert_eq!(rerun.check, Check::Restart);
            assert_eq!(
                restart_run(&store, &local, &mut card).unwrap_err().check,
                restart::Check::Local(Local::Retained)
            );
        } else {
            assert_eq!(rerun.check, Check::Persist(AdmissionError::Retained));
            assert_eq!(shard_now(&store).attempts, 0);
            assert_eq!(
                rerun.retirement(shard(), volume_id()),
                Retirement::recovering(
                    shard(),
                    volume_id(),
                    rerun.flip.unwrap(),
                    Trigger::Activation
                ),
                "the bump behind the marker may still commit"
            );
        }
        assert_eq!(*log.borrow(), before);
        reconcile(&store, refused.retirement(shard(), volume_id()));
        assert_eq!(
            client(&store)
                .read::<VolumeRecord>(Key::Volume(volume_id()))
                .unwrap()
                .value()
                .state,
            VolumeState::Retired
        );
    }
}

#[test]
fn a_restart_after_a_retained_refusal_retires_the_spare_and_after_a_failed_retention_requests_nothing()
 {
    for (after_fb, retain_fails) in [(true, false), (false, false), (true, true), (false, true)] {
        let store = store(shard_record(0), volume_record());
        let log = Log::default();
        let mut local = records(&log);
        local.retain_fails = retain_fails;
        let mut card = Card::new(&log);
        if after_fb {
            card.fail = Some("write");
        } else {
            (0..3).for_each(|_| store.schedule(Arm::Pass));
            lose_first_bump(&store, Arm::Hold);
        }
        let refused = run(&store, &mut plane(), &mut local, &mut card).unwrap_err();
        store.release();
        assert_eq!(local.refused, !retain_fails);
        if retain_fails {
            let Check::Retention { original, error } = &refused.check else {
                panic!("{:?}", refused.check);
            };
            assert_eq!(*error, AdmissionError::UNWRITTEN);
            let refusing = match after_fb {
                true => Check::Write(Failed(None)),
                false => Check::Bump(StoreError::Unknown),
            };
            assert_eq!(original.as_ref(), &refusing);
            assert_eq!(
                log.borrow().contains(&"write"),
                after_fb,
                "the retention follows the refusal it retains"
            );
            let request = refused.retirement(shard(), volume_id()).unwrap();
            assert_eq!(
                request.admit(&shard_now(&store)).is_err(),
                !after_fb,
                "a failed retention requests the exact target"
            );
        }
        let before = log.borrow().clone();
        let restarted = restart_run(&store, &local, &mut card).unwrap_err();
        assert_eq!(*log.borrow(), before);
        if retain_fails {
            assert_eq!(restarted.check, restart::Check::Local(Local::Absent));
            assert_eq!(restarted.flip, None);
            continue;
        }
        assert_eq!(restarted.check, restart::Check::Local(Local::Retained));
        reconcile(
            &store,
            Retirement::new(
                shard(),
                volume_id(),
                Role::Active,
                restarted.flip.unwrap(),
                Trigger::Activation,
            ),
        );
        assert_eq!(
            client(&store)
                .read::<VolumeRecord>(Key::Volume(volume_id()))
                .unwrap()
                .value()
                .state,
            VolumeState::Retired
        );
    }
}

#[test]
fn a_restart_behind_a_first_bump_that_landed_at_once_finds_no_retention_and_nobody_holding() {
    for retain_fails in [false, true] {
        let store = store(shard_record(0), volume_record());
        let log = Log::default();
        let mut local = records(&log);
        local.retain_fails = retain_fails;
        let mut card = Card::new(&log);
        (0..3).for_each(|_| store.schedule(Arm::Pass));
        store.schedule(Arm::Timeout { commit: true });
        let refused = run(&store, &mut plane(), &mut local, &mut card).unwrap_err();
        assert_eq!((refused.check, refused.flip), (Check::Restart, None));
        assert!(!local.refused);
        assert_eq!(shard_now(&store), shard_record(1));
        let restarted = restart_run(&store, &local, &mut card).unwrap_err();
        assert_eq!(
            (restarted.check, restarted.flip),
            (restart::Check::Unheld, None)
        );
    }
}

#[test]
fn fresh_activation_preserves_inherited_coverage_and_saturation() {
    use crate::storage::CacheVersion;
    use crate::storage::page_coverage::{Interval, encode_entries, keys_on, page_of};
    // A key with its last bit flipped: a second key that agrees with the first in every other bit.
    let twin = |key: &[u8; 32]| {
        let mut other = *key;
        other[31] ^= 1;
        other
    };
    // An inherited page holds an activated predecessor's session: the first attempt of the generation before.
    let inherited = crate::storage::session_at(2, 0).get();
    for saturated in [false, true] {
        let store = store(shard_record(0), volume_record());
        let mut originals = Vec::new();
        let pages = shard_record(0).pages;
        for page in 0..pages.get() {
            let key = keys_on(page, pages)
                .find(|key| page_of(&twin(key), pages) == page)
                .unwrap();
            let original = CoveragePage {
                fence: inherited,
                saturated: saturated && page == 1,
                entries: if saturated && page == 1 {
                    Vec::new()
                } else {
                    encode_entries(&[(
                        key,
                        Interval::new(CacheVersion(5), CacheVersion(9)).unwrap(),
                    )])
                },
                ..CoveragePage::default()
            };
            let mut client = client(&store);
            let read = client
                .read::<CoveragePage>(Key::Page(shard(), page))
                .unwrap();
            client.replace(&read, original.clone()).unwrap();
            originals.push((key, original));
        }
        let log = Log::default();
        let activated = run(
            &store,
            &mut plane(),
            &mut records(&log),
            &mut Card::new(&log),
        )
        .unwrap();
        let coverage = activated.fencing().shared().unwrap();
        for (page, (key, original)) in originals.into_iter().enumerate() {
            let read = client(&store)
                .read::<CoveragePage>(Key::Page(shard(), page as u16))
                .unwrap();
            assert_eq!(
                read.value(),
                &CoveragePage {
                    fence: activated.session().get(),
                    ..original.clone()
                }
            );
            for version in [5, 7, 9] {
                assert!(coverage.covers(&key, CacheVersion(version)));
            }
            assert_eq!(coverage.covers(&key, CacheVersion(4)), original.saturated);
            assert_eq!(coverage.covers(&key, CacheVersion(10)), original.saturated);
            // The key's twin lies on its page and no entry names it, so only the page's saturation covers it.
            let other = twin(&key);
            assert_eq!(coverage.covers(&other, CacheVersion(7)), original.saturated);
        }
    }
}

#[test]
fn flip_for_refuses_spare_roles_and_recognizes_completed_flips() {
    let store = store(shard_record(0), volume_record());
    let target = Target::of(&shard_record(0));
    let spare = Retirement::new(
        shard(),
        spare_id(),
        Role::Spare,
        target,
        Trigger::Activation,
    )
    .unwrap();
    let mut reconciler = Reconciler::new(client(&store));
    assert_eq!(
        reconciler.flip_for(&OperatorRelease::diagnosed(), shard(), &spare),
        Err(ReconcileError::Conflict)
    );
    assert_eq!(shard_now(&store), shard_record(0));
    let active = Retirement::new(
        shard(),
        volume_id(),
        Role::Active,
        target,
        Trigger::Activation,
    )
    .unwrap();
    assert!(matches!(
        reconciler.flip_for(&OperatorRelease::diagnosed(), shard(), &active),
        Ok(crate::failover::reconcile::Flip::Flipped(_))
    ));
    assert_eq!(
        reconciler.flip_for(&OperatorRelease::diagnosed(), shard(), &active),
        Ok(crate::failover::reconcile::Flip::Past)
    );
    let mut record = shard_record(0);
    record.attempts = u32::MAX;
    let target = Target::of(&record);
    assert!(
        Retirement::new(
            shard(),
            volume_id(),
            Role::Active,
            target,
            Trigger::Activation
        )
        .unwrap()
        .admit(&record)
        .is_ok()
    );
    assert!(
        Retirement::recovering(shard(), volume_id(), target, Trigger::Activation)
            .unwrap()
            .admit(&record)
            .is_ok()
    );
}

#[test]
fn fresh_report_refusals_preserve_observed_trigger_evidence() {
    let own = own();
    let alias = Pair {
        key: crate::failover::identity::Key::attachment(
            crate::failover::identity::Incarnation::new(900).unwrap(),
        ),
        ..own
    };
    let reports = [
        (
            encode_report(2, &[registrant(own, 1, true), registrant(alias, 2, false)]),
            NotSole::DuplicateOwnRecord,
        ),
        (
            encode_report(
                2,
                &[registrant(own, 1, true), registrant(foreign(), 2, false)],
            ),
            NotSole::ForeignRegistrant,
        ),
        (
            encode_report(0, &[registrant(own, 1, true)]),
            NotSole::ReservationType,
        ),
        (Vec::new(), NotSole::Unreadable),
    ];
    for (report, check) in reports {
        let store = store(shard_record(0), volume_record());
        let log = Log::default();
        let mut card = Card::new(&log);
        card.report_override = Some(report);
        let refused = run(&store, &mut plane(), &mut records(&log), &mut card).unwrap_err();
        assert_eq!(refused.check, Check::NotSole(check));
        assert_eq!(log.borrow().as_slice(), &FULL[..6]);
        let retirement = refused.retirement(shard(), volume_id()).unwrap();
        assert_eq!(retirement.target, own_target());
        assert_eq!(
            retirement.trigger(),
            &if check.observed() {
                Trigger::Report(check)
            } else {
                Trigger::Activation
            }
        );
    }
}

#[test]
fn successor_before_confirm_refuses_without_a_retirement_or_page_write() {
    let store = store(shard_record(0), volume_record());
    let log = Log::default();
    let racing = store.clone();
    let mut local = Records {
        after_bump: Some(Box::new(move || {
            Reconciler::new(client(&racing))
                .flip(&StandbyGate::qualified(), shard(), own_target())
                .unwrap();
        })),
        ..records(&log)
    };
    let refused = run(&store, &mut plane(), &mut local, &mut Card::new(&log)).unwrap_err();
    assert_eq!(
        refused,
        Refused {
            check: Check::Superseded,
            flip: None
        }
    );
    assert_eq!(refused.retirement(shard(), volume_id()), None);
    assert!(!refused.check.restarts());
    assert_eq!(log.borrow().as_slice(), FULL);
    assert_eq!(store.0.borrow().commit_count(&Key::Shard(shard())), 3);
    for page in 0..shard_record(0).pages.get() {
        assert_eq!(store.0.borrow().commit_count(&Key::Page(shard(), page)), 1);
    }
}

#[test]
fn the_confirm_writes_on_the_bumped_version_without_a_read() {
    let store = store(shard_record(0), unactivated_record());
    let recorder = crate::storage::store::sim::Recorder::new(&store);
    let mut client = Client::open(recorder.clone(), MemLog::default()).unwrap();
    let log = Log::default();
    let activated = fresh()
        .run(
            &mut client,
            &mut plane(),
            &mut records(&log),
            &mut Card::new(&log),
            &mut Refusals::default(),
        )
        .unwrap();
    assert!(activated.fencing().coverage().is_some());
    let page = |page| Key::Page(shard(), page);
    let calls: Vec<(bool, Key)> = recorder
        .take()
        .into_iter()
        .filter_map(|request| match request {
            crate::storage::store::sim::Request::Read(key) => Some((false, key)),
            crate::storage::store::sim::Request::Write(key, _) => Some((true, key)),
            crate::storage::store::sim::Request::Device(_) => None,
        })
        .collect();
    assert_eq!(
        calls,
        [
            (false, Key::Volume(volume_id())),
            (false, Key::Shard(shard())),
            (true, Key::Volume(volume_id())),
            (true, Key::Shard(shard())),
            (true, Key::Shard(shard())),
            (false, page(0)),
            (false, page(1)),
            (true, page(0)),
            (true, page(1)),
            (false, page(2)),
            (true, Key::Shard(shard())),
        ]
    );
    let confirmed = shard_now(&store);
    assert_eq!(Target::of(&confirmed), own_target());
    assert_eq!(store.0.borrow().commit_count(&Key::Shard(shard())), 4);
}

/// A write that keeps the own `(g, owner, E)` between the bump and the Confirm fails the Confirm's condition on the
/// bumped version; the Confirm then reads the record and confirms on the read version, and an unavailable read
/// refuses with `flip: None`.
#[test]
fn a_write_after_the_bump_moves_the_confirm_to_the_read_version() {
    for unavailable in [false, true] {
        let store = store(shard_record(0), volume_record());
        let log = Log::default();
        let racing = store.clone();
        let mut local = Records {
            after_bump: Some(Box::new(move || {
                let mut other = client(&racing);
                let read = other.read::<ShardRecord>(Key::Shard(shard())).unwrap();
                let dropped = ShardRecord {
                    spare: None,
                    ..*read.value()
                };
                other.replace(&read, dropped).unwrap();
                if unavailable {
                    racing.schedule(Arm::Pass);
                    racing.schedule(Arm::Unavailable);
                }
            })),
            ..records(&log)
        };
        let result = run(&store, &mut plane(), &mut local, &mut Card::new(&log));
        assert_eq!(log.borrow().as_slice(), FULL, "{unavailable}");
        let confirmed = shard_now(&store);
        assert_eq!(confirmed.spare, None);
        assert_eq!(Target::of(&confirmed), own_target());
        if unavailable {
            assert_eq!(
                result.unwrap_err(),
                Refused {
                    check: Check::Confirm(StoreError::Unavailable),
                    flip: None,
                }
            );
            assert_eq!(store.0.borrow().commit_count(&Key::Shard(shard())), 3);
        } else {
            assert!(result.unwrap().fencing().coverage().is_some());
            assert_eq!(
                store.0.borrow().commit_count(&Key::Shard(shard())),
                5,
                "the creation, the bump, the other write, the Confirm and the close"
            );
        }
    }
}

#[test]
fn flip_for_exhaustion_is_retryable_after_four_version_losses() {
    struct Contended {
        inner: Shared,
        losses: Rc<std::cell::Cell<usize>>,
        reads: Rc<std::cell::Cell<usize>>,
    }
    impl Store for Contended {
        fn namespace(&self) -> crate::failover::records::Namespace {
            self.inner.namespace()
        }

        fn read(
            &mut self,
            key: &Key,
        ) -> Result<Option<crate::storage::store::Item>, crate::storage::store::Unavailable>
        {
            if matches!(key, Key::Shard(_)) {
                self.reads.set(self.reads.get() + 1);
            }
            self.inner.read(key)
        }
        fn write(
            &mut self,
            key: &Key,
            write: &crate::storage::store::Write,
        ) -> crate::storage::store::Outcome {
            if *key == Key::Volume(spare_id()) && self.losses.get() < 4 {
                self.losses.set(self.losses.get() + 1);
                let mut other = client(&self.inner);
                let read = other.read::<VolumeRecord>(*key).unwrap();
                other.replace(&read, read.value().clone()).unwrap();
            }
            self.inner.write(key, write)
        }

        fn request_us(&self) -> Option<u64> {
            self.inner.request_us()
        }
    }
    let store = store(shard_record(0), volume_record());
    let losses = Rc::new(std::cell::Cell::new(0));
    let reads = Rc::new(std::cell::Cell::new(0));
    let request = Retirement::new(
        shard(),
        volume_id(),
        Role::Active,
        Target::of(&shard_record(0)),
        Trigger::Activation,
    )
    .unwrap();
    let client = Client::open(
        Contended {
            inner: store.clone(),
            losses: losses.clone(),
            reads: reads.clone(),
        },
        MemLog::default(),
    )
    .unwrap();
    let mut reconciler = Reconciler::new(client);
    assert_eq!(
        reconciler.flip_for(&OperatorRelease::diagnosed(), shard(), &request),
        Err(ReconcileError::Retry)
    );
    assert_eq!((losses.get(), reads.get()), (4, 4));
    assert_eq!(shard_now(&store), shard_record(0));
    assert!(matches!(
        reconciler.flip_for(&OperatorRelease::diagnosed(), shard(), &request),
        Ok(crate::failover::reconcile::Flip::Flipped(_))
    ));
    assert_eq!(shard_now(&store).active, spare_id());
}

#[test]
fn record_only_routing_issues_no_attachment_listing() {
    struct Counting {
        calls: usize,
    }
    impl ControlPlane for Counting {
        fn attachments(
            &mut self,
            _: &VolumeId,
        ) -> Result<Vec<String>, crate::failover::attachments::Unlisted> {
            self.calls += 1;
            Ok(vec![holder().instance.as_str().to_owned()])
        }
    }
    for (record, expected) in [
        (shard_record(1), Check::Restart),
        (
            ShardRecord {
                owner: Host::new(99).unwrap(),
                ..shard_record(0)
            },
            Check::Deposed,
        ),
    ] {
        let store = store(record, volume_record());
        let log = Log::default();
        let mut plane = Counting { calls: 0 };
        let refused = fresh()
            .run(
                &mut client(&store),
                &mut plane,
                &mut records(&log),
                &mut Card::new(&log),
                &mut Refusals::default(),
            )
            .unwrap_err();
        assert_eq!(
            refused,
            Refused {
                check: expected,
                flip: None
            }
        );
        assert_eq!(plane.calls, 0);
        assert!(log.borrow().is_empty());
    }
}

#[test]
fn reaches_the_boundary_then_activates_in_order() {
    let store = store(shard_record(0), unactivated_record());
    let log = Log::default();
    let mut card = Card::new(&log);
    let activated = run(&store, &mut plane(), &mut records(&log), &mut card).unwrap();
    assert_eq!(log.borrow().as_slice(), FULL);
    let session = activated.session();
    assert_eq!(session.epoch().get(), 2);
    assert_eq!(session.target(), Target::of(&shard_record(1)));
    assert_eq!(shard_now(&store), shard_record(1));
    assert_eq!(
        store.0.borrow().commit_count(&Key::Shard(shard())),
        4,
        "the creation, the bump, the Confirm and the close"
    );
    assert_eq!(
        Activation::decode(Crc32c::detect(), card.unit0.as_deref().unwrap()),
        Ok(Activation::of(volume_id(), session))
    );
    assert!(activated.fencing().coverage().is_some());
    for page in 0..shard_record(0).pages.get() {
        let read = client(&store)
            .read::<CoveragePage>(Key::Page(shard(), page))
            .unwrap();
        assert_eq!(read.value().fence, session.get(), "page {page}");
    }
    let held = client(&store)
        .read::<VolumeRecord>(Key::Volume(volume_id()))
        .unwrap();
    assert_eq!(
        (held.value().state, held.value().enrolled(host())),
        (VolumeState::Fresh, Some(own())),
        "the enrollment is the fresh path's one volume-record change"
    );
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Flip {
    None,
    Read,
    Own,
}

struct Case {
    name: &'static str,
    shard: ShardRecord,
    volume: VolumeRecord,
    plane: Plane,
    arms: Vec<Arm>,
    card: fn(&mut Card),
    fence: Option<u64>,
    check: Check,
    flip: Flip,
    log: Vec<&'static str>,
}

fn case(name: &'static str, check: Check, flip: Flip, issued: usize) -> Case {
    let log = FULL.iter().chain(&["read"]).take(issued).copied().collect();
    Case {
        name,
        shard: shard_record(0),
        volume: unactivated_record(),
        plane: plane(),
        arms: Vec::new(),
        card: |_| {},
        fence: None,
        check,
        flip,
        log,
    }
}

fn cases() -> Vec<Case> {
    let failed = Failed(None);
    let mut force = volume_record();
    force.push(EventKind::Force, host(), ERA);
    let mut listed = plane();
    listed
        .listed
        .get_mut(&volume_id())
        .unwrap()
        .push(FOREIGN.to_owned());
    vec![
        Case {
            arms: vec![Arm::Unavailable],
            ..case(
                "unavailable records",
                Check::Records(StoreError::Unavailable),
                Flip::None,
                0,
            )
        },
        Case {
            shard: ShardRecord {
                generation: crate::net::ownership::ShardGeneration::new(u64::from(u32::MAX))
                    .unwrap(),
                ..shard_record(0)
            },
            ..case(
                "exhausted generation",
                Check::Exhausted(SessionRefusal::GenerationExhausted),
                Flip::Read,
                0,
            )
        },
        Case {
            shard: ShardRecord {
                checkpoint: Some(crate::failover::records::NamedCheckpoint {
                    slot: 0,
                    session: (3 << 32) | 2,
                    capture: 1,
                    units: 1,
                }),
                ..shard_record(0)
            },
            ..case("named checkpoint", Check::Named, Flip::Own, 9)
        },
        Case {
            shard: ShardRecord {
                page_cap: restart::tests::below_the_empty_page(),
                ..shard_record(0)
            },
            ..case("page cap", Check::PageCap, Flip::None, 0)
        },
        // The page cap's check stands behind the last standing record check, whose refusal requests the flip.
        Case {
            shard: ShardRecord {
                generation: crate::net::ownership::ShardGeneration::new(u64::from(u32::MAX))
                    .unwrap(),
                page_cap: restart::tests::below_the_empty_page(),
                ..shard_record(0)
            },
            ..case(
                "exhausted generation over a page cap below the empty page",
                Check::Exhausted(SessionRefusal::GenerationExhausted),
                Flip::Read,
                0,
            )
        },
        // The passing sibling of the page cap's refusal: a cap at the encoded empty page passes the record checks,
        // so the sequence lays its local record and sends its bump.
        Case {
            shard: ShardRecord {
                page_cap: restart::tests::at_the_empty_page(),
                ..shard_record(0)
            },
            arms: vec![Arm::Pass, Arm::Pass, Arm::Pass, Arm::Unsent],
            ..case(
                "a bump that returns Unsent over a page cap at the empty page",
                Check::Bump(StoreError::Refused(Refusal::Unsent)),
                Flip::None,
                1,
            )
        },
        Case {
            arms: vec![
                Arm::Pass,
                Arm::Pass,
                Arm::Pass,
                Arm::Pass,
                Arm::Timeout { commit: false },
            ],
            ..case(
                "unknown Confirm",
                Check::Confirm(StoreError::Unknown),
                Flip::None,
                9,
            )
        },
        Case {
            arms: vec![
                Arm::Pass,
                Arm::Pass,
                Arm::Pass,
                Arm::Pass,
                Arm::Pass,
                Arm::Pass,
                Arm::Pass,
                Arm::Timeout { commit: false },
                Arm::Pass,
                Arm::Unavailable,
                Arm::Unavailable,
                Arm::Unavailable,
            ],
            ..case(
                "fence timeout retried",
                Check::UnresolvedPage { page: 0 },
                Flip::None,
                9,
            )
        },
        Case {
            shard: shard_record(1),
            ..case("E > 0", Check::Restart, Flip::None, 0)
        },
        Case {
            shard: ShardRecord {
                owner: Host::new(99).unwrap(),
                ..shard_record(0)
            },
            ..case("another owner", Check::Deposed, Flip::None, 0)
        },
        Case {
            plane: Plane { down: 1, ..plane() },
            ..case("no listing", Check::Unobserved, Flip::None, 0)
        },
        Case {
            plane: listed,
            ..case(
                "a foreign attachment",
                Check::Volume(Trigger::Attachment(Mismatch::Foreign(FOREIGN.to_owned()))),
                Flip::Read,
                0,
            )
        },
        Case {
            volume: force,
            ..case(
                "a force detach",
                Check::Volume(Trigger::Events),
                Flip::Read,
                0,
            )
        },
        Case {
            volume: VolumeRecord {
                source: CreationSource::Foreign,
                ..volume_record()
            },
            ..case("a foreign creation", Check::Origin, Flip::Read, 0)
        },
        Case {
            volume: VolumeRecord {
                lineage: Lineage::Snapshot,
                ..volume_record()
            },
            ..case("snapshot lineage", Check::Origin, Flip::Read, 0)
        },
        Case {
            arms: vec![
                Arm::Pass,
                Arm::Pass,
                Arm::Pass,
                Arm::Timeout { commit: true },
            ],
            ..case(
                "a bump that landed behind its lost reply",
                Check::Restart,
                Flip::None,
                1,
            )
        },
        Case {
            arms: [Arm::Pass; 3]
                .into_iter()
                .chain([Arm::Timeout { commit: false }])
                .chain([Arm::Unavailable; SETTLE_ROUNDS])
                .collect(),
            ..case(
                "a bump of unknown outcome behind which the store gives no answer",
                Check::Bump(StoreError::Unknown),
                Flip::Read,
                1,
            )
        },
        Case {
            card: |card| card.fail = Some("host"),
            ..case("host ID", Check::HostId(failed), Flip::Own, 3)
        },
        Case {
            card: |card| card.fail = Some("register"),
            ..case("Register", Check::Register(failed), Flip::Own, 4)
        },
        Case {
            card: |card| card.fail = Some("acquire"),
            ..case("Acquire", Check::Acquire(failed), Flip::Own, 5)
        },
        Case {
            card: |card| card.fail = Some("report"),
            ..case("the fresh Report", Check::Report(failed), Flip::Own, 6)
        },
        Case {
            card: |card| card.loss = Some("acquire"),
            ..case(
                "a foreign holder",
                Check::NotSole(NotSole::ForeignHolder),
                Flip::Own,
                6,
            )
        },
        Case {
            card: |card| card.held = Some(Unwritten::Guard(crate::storage::HeldBack::Signature)),
            ..case(
                "a look that holds",
                Check::Activation(Fault::Held(Unwritten::Guard(
                    crate::storage::HeldBack::Signature,
                ))),
                Flip::None,
                7,
            )
        },
        Case {
            card: |card| card.look_status = Some(DeviceStatus::Nvme(0x02 << 1)),
            ..case(
                "a failed root slot read of the look",
                Check::Read(Failed(Some(DeviceStatus::Nvme(0x02 << 1)))),
                Flip::None,
                7,
            )
        },
        Case {
            card: |card| card.fail = Some("write"),
            ..case("the activation write", Check::Write(failed), Flip::Own, 8)
        },
        Case {
            card: |card| card.torn = 2,
            ..case(
                "two torn read-backs",
                Check::Activation(Fault::Damaged(Damage::Torn)),
                Flip::None,
                10,
            )
        },
        Case {
            arms: vec![Arm::Pass, Arm::Pass, Arm::Pass, Arm::Pass, Arm::Unavailable],
            ..case(
                "an unavailable Confirm write",
                Check::Confirm(StoreError::Unknown),
                Flip::None,
                9,
            )
        },
        Case {
            arms: vec![Arm::Pass, Arm::Pass, Arm::Pass, Arm::Pass, Arm::Unsent],
            ..case(
                "a Confirm write that returns Unsent",
                Check::Confirm(StoreError::Refused(Refusal::Unsent)),
                Flip::None,
                9,
            )
        },
        Case {
            arms: vec![Arm::Pass, Arm::Pass, Arm::Pass, Arm::Unsent],
            ..case(
                "a bump that returns Unsent",
                Check::Bump(StoreError::Refused(Refusal::Unsent)),
                Flip::None,
                1,
            )
        },
        Case {
            fence: Some(u64::MAX),
            ..case(
                "a newer fence",
                Check::Fence(Withdraw::NewerFence {
                    page: 0,
                    fence: u64::MAX,
                }),
                Flip::None,
                9,
            )
        },
    ]
}

#[test]
fn refuses_at_each_check_with_no_later_command() {
    for mut case in cases() {
        let store = store(case.shard, case.volume.clone());
        if let Some(fence) = case.fence {
            let mut seed = client(&store);
            let page = seed.read::<CoveragePage>(Key::Page(shard(), 0)).unwrap();
            seed.replace(
                &page,
                CoveragePage {
                    fence,
                    ..page.value().clone()
                },
            )
            .unwrap();
        }
        for arm in case.arms.drain(..) {
            store.schedule(arm);
        }
        let log = Log::default();
        let mut card = Card::new(&log);
        (case.card)(&mut card);
        let mut monitor = Refusals::default();
        let mut local = records(&log);
        let mut traced = fresh_client(&store, &mut local);
        let seeded = restart::tests::writes(&store);
        let refused = fresh()
            .run(
                &mut traced,
                &mut case.plane,
                &mut local,
                &mut card,
                &mut monitor,
            )
            .expect_err(case.name);
        let read = Target::of(&case.shard);
        let flip = match case.flip {
            Flip::None => None,
            Flip::Read => Some(read),
            Flip::Own => Some(Target {
                attempts: 1,
                ..read
            }),
        };
        assert_eq!(
            (refused.check.clone(), refused.flip),
            (case.check, flip),
            "{}",
            case.name
        );
        assert_eq!(*log.borrow(), case.log, "{}", case.name);
        let retirement = refused.retirement(shard(), volume_id());
        assert_eq!(
            retirement.as_ref().map(|request| request.target),
            flip,
            "{}",
            case.name
        );
        if let Some(retirement) = retirement {
            assert!(
                retirement.admit(&shard_now(&store)).is_ok(),
                "{}",
                case.name
            );
        }
        if case.log.is_empty() {
            assert_eq!(
                restart::tests::writes(&store),
                seeded,
                "{}: no enrollment, no bump and no page write",
                case.name
            );
        }
        let retained = case.flip == Flip::Own && case.log.len() > 7
            || refused.check == Check::Bump(StoreError::Unknown);
        assert_eq!(local.refused, retained, "{}", case.name);
        let phase = match case.log.len() {
            0..=2 => (1, 0, 0),
            3..=6 => (0, 1, 0),
            _ => (0, 0, 1),
        };
        assert_eq!(
            (monitor.before_commands, monitor.before_fb, monitor.after_fb),
            phase,
            "{}",
            case.name
        );
        assert_eq!(
            monitor.flip_requests,
            u64::from(flip.is_some()),
            "{}",
            case.name
        );
    }
}

fn own_target() -> Target {
    Target::of(&shard_record(1))
}

#[test]
fn a_fresh_acquisition_over_a_cut_past_the_last_lsn_refuses_before_the_listing_and_any_write() {
    use crate::storage::store_tests::{
        NARROW_LIMIT as LSN_LIMIT, ending_at, narrow_writer, plant_chain,
    };
    let narrow = narrow_writer();
    let store = store(shard_record(0), volume_record());
    let past = ending_at(shard_record(0), LSN_LIMIT + 2);
    plant_chain(&store, &past);
    let seeded = restart::tests::writes(&store);
    let log = Log::default();
    let mut card = Card::new(&log);
    let mut monitor = Refusals::default();
    let mut local = records(&log);
    let mut unlisted = Plane { down: 1, ..plane() };
    let refused = run_with(&store, &mut unlisted, &mut local, &mut card, &mut monitor).unwrap_err();
    assert_eq!(
        (refused.check.clone(), refused.flip),
        (Check::PastLimit(restart::tests::past_limit(0)), None)
    );
    assert_eq!(refused.retirement(shard(), volume_id()), None);
    assert_eq!(unlisted.down, 1, "the control plane's listing was not read");
    assert!(
        log.borrow().is_empty(),
        "no local record, no bump and no device command: {:?}",
        log.borrow()
    );
    assert_eq!(
        restart::tests::writes(&store),
        seeded,
        "no enrollment, no bump and no page write"
    );
    assert_eq!(shard_now(&store), past, "the record is unchanged");
    assert_eq!(
        (monitor.before_commands, monitor.flip_requests),
        (1, 0),
        "the refusal counts ahead of the device commands and requests no flip"
    );

    let elsewhere = ShardRecord {
        owner: crate::failover::sim::host(99),
        ..past
    };
    plant_chain(&store, &elsewhere);
    let seeded = restart::tests::writes(&store);
    let refused = run(&store, &mut plane(), &mut local, &mut card).unwrap_err();
    assert_eq!(
        (refused.check, refused.flip),
        (Check::Deposed, None),
        "a cut past the last LSN under another owner refuses at the ownership check"
    );
    assert!(log.borrow().is_empty(), "{:?}", log.borrow());
    assert_eq!(restart::tests::writes(&store), seeded);

    plant_chain(&store, &ending_at(shard_record(0), LSN_LIMIT + 1));
    let refused = run(&store, &mut plane(), &mut local, &mut card).unwrap_err();
    assert_eq!(
        (refused.check, shard_now(&store).attempts),
        (Check::Named, 1),
        "a cut at the last LSN's successor passes the record checks, and the bump commits"
    );

    drop(narrow);
    let store = self::store(shard_record(0), volume_record());
    plant_chain(&store, &past);
    let log = Log::default();
    let (mut local, mut card) = (records(&log), Card::new(&log));
    let refused = run(&store, &mut plane(), &mut local, &mut card).unwrap_err();
    let bumped = shard_now(&store);
    assert_eq!(
        (refused.check, bumped.attempts),
        (Check::Named, 1),
        "this build passes the same cut through the record checks, and the bump commits"
    );
    assert_eq!(
        (bumped.version(), bumped.cut),
        (5, past.cut),
        "the bump stores the cut in the wide version of its length"
    );
}

fn reconcile(store: &Shared, request: Option<Retirement>) {
    let Some(request) = request else {
        return;
    };
    let mut reconciler = Reconciler::new(client(store));
    retire_through(&mut reconciler, &request);
}

fn retire_through<S: Store, L: WatermarkLog>(
    reconciler: &mut Reconciler<S, L>,
    request: &Retirement,
) {
    match reconciler.flip_for(&OperatorRelease::diagnosed(), shard(), request) {
        Ok(_) => {
            reconciler.retire(shard(), request.volume).unwrap();
        }
        Err(ReconcileError::Stale) => {}
        Err(error) => panic!("the reconciler's flip failed: {error:?}"),
    }
}

type Hook = Box<dyn FnOnce(&Shared)>;

struct Racing {
    inner: Shared,
    before_shard_write: Option<Hook>,
    after_shard_write: Option<Box<dyn FnOnce()>>,
    bump_log: Option<Log>,
}

impl Store for Racing {
    fn namespace(&self) -> crate::failover::records::Namespace {
        self.inner.namespace()
    }

    fn read(
        &mut self,
        key: &Key,
    ) -> Result<Option<crate::storage::store::Item>, crate::storage::store::Unavailable> {
        self.inner.read(key)
    }

    fn write(
        &mut self,
        key: &Key,
        write: &crate::storage::store::Write,
    ) -> crate::storage::store::Outcome {
        if matches!(key, Key::Shard(_))
            && let Some(hook) = self.before_shard_write.take()
        {
            hook(&self.inner);
        }
        let outcome = self.inner.write(key, write);
        if matches!(key, Key::Shard(_)) {
            if matches!(outcome, crate::storage::store::Outcome::Committed(_))
                && let Some(log) = self.bump_log.take()
            {
                log.borrow_mut().push("bump");
            }
            if let Some(hook) = self.after_shard_write.take() {
                hook();
            }
        }
        outcome
    }

    fn request_us(&self) -> Option<u64> {
        self.inner.request_us()
    }
}

fn fresh_client(store: &Shared, local: &mut Records) -> Client<Racing, MemLog> {
    Client::open(
        Racing {
            inner: store.clone(),
            before_shard_write: None,
            after_shard_write: local.after_bump.take(),
            bump_log: Some(local.log.clone()),
        },
        MemLog::default(),
    )
    .unwrap()
}

fn racing(store: &Shared, hook: impl FnOnce(&Shared) + 'static) -> Reconciler<Racing, MemLog> {
    Reconciler::new(
        Client::open(
            Racing {
                inner: store.clone(),
                before_shard_write: Some(Box::new(hook)),
                after_shard_write: None,
                bump_log: None,
            },
            MemLog::default(),
        )
        .unwrap(),
    )
}

fn replaced(store: &Shared, local: &Records, card: &mut Card) -> Result<(), String> {
    let state = client(store)
        .read::<VolumeRecord>(Key::Volume(volume_id()))
        .unwrap()
        .value()
        .state;
    if state != VolumeState::Retired {
        return Err(format!("the refused volume is {state:?}"));
    }
    let now = shard_now(store);
    if now.active != spare_id() || now.generation <= shard_of().generation {
        return Err(format!(
            "the shard names {:?} at {:?}",
            now.active, now.generation
        ));
    }
    let before = card.log.borrow().clone();
    let mut rerun = Records {
        record: local.record.clone(),
        ..records(&card.log)
    };
    let fresh = run(store, &mut plane(), &mut rerun, card).map(drop);
    let restart = restart_run(store, local, card).map(drop);
    if *card.log.borrow() != before {
        return Err(format!(
            "the refused volume received {:?}",
            card.log.borrow()
        ));
    }
    if fresh.is_ok() || restart.is_ok() {
        return Err("a later start activated the refused volume".to_owned());
    }
    Ok(())
}

struct Answering(AdmissionError);

impl LocalRecords for Answering {
    fn persist(
        &mut self,
        _: &Holder,
        _: u32,
        _: ReservationKey,
    ) -> Result<LocalRecord, AdmissionError> {
        Err(self.0)
    }

    fn retain_refusal(&mut self, _: &LocalRecord) -> Result<(), AdmissionError> {
        panic!("a refusal at the local-record step retains no marker")
    }
}

#[test]
fn a_failed_local_write_no_metadata_answer_and_a_500_or_a_503_alone_of_the_persist_errors_ask_for_no_flip()
 {
    use crate::failover::admission::{IoCause, LocalEntry, LocalStep, MetadataFault, Unwritten};
    use crate::failover::assignment::AssignmentError;
    use crate::failover::record::RecordError;
    use std::io::ErrorKind;
    let full = |entry, step| {
        AdmissionError::DurableWrite(Unwritten {
            entry,
            step,
            cause: IoCause::Os(28),
        })
    };
    let metadata = AdmissionError::Metadata;
    let read = Some(Target::of(&shard_record(0)));
    let timed_out = IoCause::Kind(ErrorKind::TimedOut);
    let malformed = IoCause::Kind(ErrorKind::InvalidData);
    for (error, flip) in [
        (full(LocalEntry::Authority, LocalStep::Write), None),
        (full(LocalEntry::Authority, LocalStep::Sync), None),
        (full(LocalEntry::Authority, LocalStep::Rename), None),
        (full(LocalEntry::Authority, LocalStep::Removal), read),
        (full(LocalEntry::Staged, LocalStep::Write), read),
        (full(LocalEntry::Replaced, LocalStep::Rename), read),
        (full(LocalEntry::Refusal, LocalStep::Write), read),
        (full(LocalEntry::Unconfirmed, LocalStep::Write), read),
        (metadata(MetadataFault::NoAnswer(timed_out)), None),
        (metadata(MetadataFault::NoAnswer(IoCause::Os(111))), None),
        (metadata(MetadataFault::Status(400)), read),
        (metadata(MetadataFault::Status(401)), read),
        (metadata(MetadataFault::Status(403)), read),
        (metadata(MetadataFault::Status(404)), read),
        (metadata(MetadataFault::Status(405)), read),
        (metadata(MetadataFault::Status(499)), read),
        (metadata(MetadataFault::Status(500)), None),
        (metadata(MetadataFault::Status(501)), read),
        (metadata(MetadataFault::Status(502)), read),
        (metadata(MetadataFault::Status(503)), None),
        (metadata(MetadataFault::Status(504)), read),
        (metadata(MetadataFault::Status(505)), read),
        (metadata(MetadataFault::Status(599)), read),
        (metadata(MetadataFault::NotUnderstood(malformed)), read),
        (AdmissionError::Instance, read),
        (AdmissionError::Record, read),
        (AdmissionError::Volume, read),
        (AdmissionError::DeleteOnTermination, read),
        (AdmissionError::Az, read),
        (AdmissionError::Binding, read),
        (AdmissionError::Key, read),
        (AdmissionError::Retained, read),
        (AdmissionError::AttemptConsumed, read),
        (AdmissionError::Entropy, read),
        (AdmissionError::StateDirectory, read),
        (AdmissionError::OverflowUser, read),
        (AdmissionError::HostKey, read),
        (AdmissionError::Assignment(AssignmentError::Tag), read),
        (AdmissionError::RecordCodec(RecordError::Length), read),
        (AdmissionError::Unattached, read),
    ] {
        let store = store(shard_record(0), volume_record());
        let received = store.0.borrow().received();
        let log = Log::default();
        let mut monitor = Refusals::default();
        let refused = fresh()
            .run(
                &mut client(&store),
                &mut plane(),
                &mut Answering(error),
                &mut Card::new(&log),
                &mut monitor,
            )
            .unwrap_err();
        let check = Check::Persist(error);
        assert_eq!(refused, Refused { check, flip });
        assert_eq!(
            (monitor.before_commands, monitor.flip_requests),
            (1, u64::from(flip.is_some())),
            "{error:?}"
        );
        assert!(!refused.check.restarts(), "{error:?}");
        assert_eq!(
            (log.borrow().len(), store.0.borrow().received()),
            (0, received),
            "{error:?}: (device commands, store writes)"
        );
        assert_eq!(shard_now(&store), shard_record(0), "{error:?}");
    }
}

#[test]
fn fresh_crash_after_the_local_record_reruns_fresh() {
    let store = store(shard_record(0), volume_record());
    let log = Log::default();
    let mut card = Card::new(&log);
    let mut local = Records {
        crash: true,
        ..records(&log)
    };
    run(&store, &mut plane(), &mut local, &mut card).expect_err("the process stops");
    assert_eq!(*log.borrow(), ["record"]);
    assert_eq!(shard_now(&store), shard_record(0));
    let landed = local.record.clone().unwrap();
    log.borrow_mut().clear();
    local.crash = false;
    let activated = run(&store, &mut plane(), &mut local, &mut card).unwrap();
    assert_eq!(*log.borrow(), FULL);
    assert_eq!(activated.session().epoch().get(), 2);
    assert_eq!(
        local.record,
        Some(landed),
        "the rerun keeps the landed host ID"
    );
}

/// A fresh path that stops after its bump, before Register at `stop_at` 2 or before Acquire at 4, leaves the shard
/// record at `E = 1` with nobody holding beside its own pair. The fresh rerun requests nothing at `E = 1`, and each
/// restart refuses `Unheld` at Report #1 (NO-HOLDER-HOLD) with no self preempt, no flip and the own target as the
/// recovery hint: a Report with nobody holding shows no volume loss, so the volume stays active for the fresh-host
/// attach and the shard record and volume record stay as the crash left them.
fn retained_after_a_crash_after_the_bump(stop_at: usize) {
    let store = store(shard_record(0), volume_record());
    let log = Log::default();
    let mut card = Card {
        stop_at: Some(stop_at),
        ..Card::new(&log)
    };
    let mut local = records(&log);
    run(&store, &mut plane(), &mut local, &mut card).expect_err("the process stops");
    assert_eq!(*log.borrow(), FULL[..=stop_at]);
    assert_eq!(shard_now(&store), shard_record(1));
    assert_eq!(
        run(&store, &mut plane(), &mut local, &mut card).map(drop),
        Err(Refused {
            check: Check::Restart,
            flip: None
        }),
        "at E = 1 the fresh path requests nothing"
    );
    card.stop_at = None;
    let crashed = client(&store)
        .read::<VolumeRecord>(Key::Volume(volume_id()))
        .unwrap()
        .value()
        .clone();
    assert_eq!(crashed.state, VolumeState::Active);
    for attempt in ["restart", "rerun"] {
        log.borrow_mut().clear();
        let refused = restart_run(&store, &local, &mut card).expect_err("nobody holds");
        assert_eq!(
            (refused.check, refused.flip, refused.recovery),
            (restart::Check::Unheld, None, Some(own_target())),
            "{attempt}"
        );
        assert_eq!(
            *log.borrow(),
            ["start", "ready", "host", "report"],
            "{attempt}: no self preempt"
        );
        assert_eq!(shard_now(&store), shard_record(1), "{attempt}: no bump");
        assert_eq!(
            client(&store)
                .read::<VolumeRecord>(Key::Volume(volume_id()))
                .unwrap()
                .value(),
            &crashed,
            "{attempt}: the volume stays active"
        );
    }
}

#[test]
fn fresh_crash_after_the_bump_holds_the_volume_at_restart() {
    retained_after_a_crash_after_the_bump(2);
}

#[test]
fn fresh_crash_after_register_holds_the_volume_at_restart_without_a_self_preempt() {
    retained_after_a_crash_after_the_bump(4);
}

/// The replacement oracle rejects a refusal whose requested retirement never ran and one whose flip ran without the
/// volume's retirement: a reservation loss at the fresh Acquire requests the retirement.
#[test]
fn the_replacement_oracle_refuses_a_suppressed_retirement() {
    let store = store(shard_record(0), volume_record());
    let log = Log::default();
    let mut card = Card {
        loss: Some("acquire"),
        ..Card::new(&log)
    };
    let mut local = records(&log);
    let refused = run(&store, &mut plane(), &mut local, &mut card).expect_err("the loss refuses");
    assert!(refused.retirement(shard(), volume_id()).is_some());
    card.loss = None;
    let unretired = replaced(&store, &local, &mut card);
    assert!(
        unretired.is_err(),
        "the oracle passed a refused volume left active or unretired: {unretired:?}"
    );
    let flipped_only = store.clone();
    Reconciler::new(client(&flipped_only))
        .flip(&StandbyGate::qualified(), shard(), own_target())
        .unwrap();
    let unrecorded = replaced(&flipped_only, &local, &mut card);
    assert!(
        unrecorded.is_err(),
        "the oracle passed a refused volume left active or unretired: {unrecorded:?}"
    );
}

#[test]
fn fresh_crash_after_acquire_restarts_at_epoch_four() {
    let store = store(shard_record(0), volume_record());
    let log = Log::default();
    let mut card = Card {
        stop_at: Some(5),
        ..Card::new(&log)
    };
    let mut local = records(&log);
    run(&store, &mut plane(), &mut local, &mut card).expect_err("the process stops");
    assert_eq!(*log.borrow(), FULL[..6]);
    assert!(
        card.unit0.is_none(),
        "no medium command before the fresh Report"
    );
    log.borrow_mut().clear();
    card.stop_at = None;
    let restarted = restart_run(&store, &local, &mut card).unwrap();
    assert_eq!(
        *log.borrow(),
        ["start", "ready", "host", "report", "preempt", "report"]
    );
    assert_eq!(restarted.session().epoch().get(), 4);
    assert_eq!(shard_now(&store), shard_record(2));
}

/// An Acquire that ends with no device status refuses the fresh attempt with the own target as its flip, and a step
/// with no completion by its deadline ends the same way, so the refusal does not say whether the card took the
/// command. With the reservation as the refusal left it nobody holds, and the restart refuses `Unheld` at its
/// Report #1 with no flip and no self preempt (NO-HOLDER-HOLD). With the own pair the holder, as the card leaves it
/// when it takes the Acquire after the deadline, the restart's Report #1 admits the own pair, and its self preempt
/// and Report #2 follow.
#[test]
fn an_acquire_that_ends_with_no_status_holds_at_restart_unless_the_card_took_it() {
    for taken in [false, true] {
        let store = store(shard_record(0), volume_record());
        let log = Log::default();
        let mut card = Card {
            fail: Some("acquire"),
            ..Card::new(&log)
        };
        let mut local = records(&log);
        assert_eq!(
            run(&store, &mut plane(), &mut local, &mut card).map(drop),
            Err(Refused {
                check: Check::Acquire(Failed(None)),
                flip: Some(own_target()),
            }),
            "taken {taken}: the refusal carries no device status"
        );
        assert_eq!(*log.borrow(), FULL[..5], "taken {taken}");
        assert_eq!(shard_now(&store), shard_record(1), "taken {taken}");
        if taken {
            for entry in &mut card.entries {
                entry.holder = entry.pair == own();
            }
            card.rtype = 2;
        }
        card.fail = None;
        log.borrow_mut().clear();
        let restarted = restart_run(&store, &local, &mut card);
        if taken {
            let restarted = restarted.expect("the own pair holds");
            assert_eq!(
                *log.borrow(),
                ["start", "ready", "host", "report", "preempt", "report"]
            );
            assert_eq!(restarted.session().epoch().get(), 4);
            assert_eq!(shard_now(&store), shard_record(2));
        } else {
            let refused = restarted.expect_err("nobody holds");
            assert_eq!(
                (refused.check, refused.flip, refused.recovery),
                (restart::Check::Unheld, None, Some(own_target()))
            );
            assert_eq!(
                *log.borrow(),
                ["start", "ready", "host", "report"],
                "no self preempt"
            );
            assert_eq!(shard_now(&store), shard_record(1), "no bump");
        }
    }
}

/// Runs the fresh path with a pair of another host taking the reservation behind the `loss` step and the `fail` step,
/// when given, ending with no status, and requires the refusal `check` with the own target as its flip. The restart
/// that follows must refuse `NotHolding(ForeignHolder)` with the same flip after its Report #1, with no self preempt
/// and no bump.
fn asked_again_behind_another_holder(loss: &'static str, fail: Option<&'static str>, check: Check) {
    let store = store(shard_record(0), volume_record());
    let log = Log::default();
    let mut card = Card {
        loss: Some(loss),
        fail,
        ..Card::new(&log)
    };
    let mut local = records(&log);
    assert_eq!(
        run(&store, &mut plane(), &mut local, &mut card).map(drop),
        Err(Refused {
            check,
            flip: Some(own_target()),
        }),
        "{loss}"
    );
    card.loss = None;
    card.fail = None;
    log.borrow_mut().clear();
    let refused = restart_run(&store, &local, &mut card).expect_err("another pair holds");
    assert_eq!(
        (refused.check, refused.flip, refused.recovery),
        (
            restart::Check::NotHolding(NotSole::ForeignHolder),
            Some(own_target()),
            None
        ),
        "{loss}"
    );
    assert_eq!(
        *log.borrow(),
        ["start", "ready", "host", "report"],
        "{loss}: no self preempt"
    );
    assert_eq!(shard_now(&store), shard_record(1), "{loss}: no bump");
}

/// An Acquire that ends in a Reservation Conflict leaves another pair the holder: a pair of another host took the
/// reservation behind the fresh path's host ID or its Register. The fresh path refuses `Acquire` with that status and
/// the own target as its flip. The restart's Report #1 then shows the unrecorded holder, so the restart refuses
/// `NotHolding(ForeignHolder)` with the same flip and no self preempt: it repeats the request while the holder
/// stands.
#[test]
fn an_acquire_that_met_another_holder_is_asked_again_by_the_restart() {
    let conflict = Check::Acquire(Failed(Some(DeviceStatus::Nvme(RESERVATION_CONFLICT << 1))));
    for step in ["host", "register"] {
        asked_again_behind_another_holder(step, None, conflict.clone());
    }
}

/// A Register that ends with no status, behind a host ID step after which a pair of another host took the
/// reservation, refuses the fresh attempt as `Register` with the own target as its flip: the refusal does not say that
/// another pair holds. The restart's Report #1 shows that holder and repeats the request, as after an Acquire that
/// met it.
#[test]
fn a_register_refused_behind_another_holder_is_asked_again_by_the_restart() {
    asked_again_behind_another_holder("host", Some("register"), Check::Register(Failed(None)));
}

#[test]
fn fresh_reservation_loss_before_the_boundary_refuses_and_retires() {
    let conflict = Check::Acquire(Failed(Some(DeviceStatus::Nvme(RESERVATION_CONFLICT << 1))));
    for (step, check) in [
        ("host", conflict.clone()),
        ("register", conflict),
        ("acquire", Check::NotSole(NotSole::ForeignHolder)),
    ] {
        let store = store(shard_record(0), volume_record());
        let log = Log::default();
        let mut card = Card {
            loss: Some(step),
            ..Card::new(&log)
        };
        let mut local = records(&log);
        let refused = run(&store, &mut plane(), &mut local, &mut card).expect_err(step);
        assert_eq!(
            (refused.check.clone(), refused.flip),
            (check, Some(own_target())),
            "{step}"
        );
        assert!(
            !log.borrow()
                .iter()
                .any(|command| ["write", "read"].contains(command)),
            "{step}: no medium command"
        );
        reconcile(&store, refused.retirement(shard(), volume_id()));
        replaced(&store, &local, &mut card).unwrap_or_else(|error| panic!("{step}: {error}"));
    }
}

#[test]
fn a_first_bump_still_unknown_behind_its_settlement_retires_the_spare_in_both_arms() {
    for commit in [false, true] {
        let store = store(shard_record(0), volume_record());
        (0..3).for_each(|_| store.schedule(Arm::Pass));
        lose_first_bump(&store, Arm::Timeout { commit });
        let log = Log::default();
        let mut card = Card::new(&log);
        let mut local = records(&log);
        let refused = run(&store, &mut plane(), &mut local, &mut card).expect_err("unknown bump");
        assert_eq!(
            (refused.check.clone(), refused.flip),
            (
                Check::Bump(StoreError::Unknown),
                Some(Target::of(&shard_record(0)))
            ),
            "commit {commit}"
        );
        assert_eq!(
            *log.borrow(),
            ["record"],
            "commit {commit}: no device command"
        );
        reconcile(&store, refused.retirement(shard(), volume_id()));
        replaced(&store, &local, &mut card)
            .unwrap_or_else(|error| panic!("commit {commit}: {error}"));
    }
}

fn held_bump(log: &Log) -> (Shared, Records, Card, Refused) {
    let store = store(shard_record(0), volume_record());
    (0..3).for_each(|_| store.schedule(Arm::Pass));
    lose_first_bump(&store, Arm::Hold);
    let mut card = Card::new(log);
    let mut local = records(log);
    let refused = run(&store, &mut plane(), &mut local, &mut card).expect_err("held bump");
    assert_eq!(
        (refused.check.clone(), refused.flip),
        (
            Check::Bump(StoreError::Unknown),
            Some(Target::of(&shard_record(0)))
        )
    );
    assert_eq!(*log.borrow(), ["record"], "no device command");
    assert_eq!(shard_now(&store), shard_record(0), "the bump is held");
    (store, local, card, refused)
}

#[test]
fn fresh_held_bump_released_after_the_refusal_retires_and_replaces() {
    let log = Log::default();
    let (store, local, mut card, refused) = held_bump(&log);
    store.release();
    assert_eq!(
        shard_now(&store),
        shard_record(1),
        "the held bump commits after Fresh returned"
    );
    let exact = Retirement::new(
        shard(),
        volume_id(),
        Role::Active,
        Target::of(&shard_record(0)),
        Trigger::Activation,
    )
    .unwrap();
    assert_eq!(
        exact.admit(&shard_now(&store)),
        Err(Stale::Target),
        "an exact request stays stale"
    );
    assert_eq!(
        run(&store, &mut plane(), &mut records(&log), &mut card).map(drop),
        Err(Refused {
            check: Check::Restart,
            flip: None
        })
    );
    reconcile(&store, refused.retirement(shard(), volume_id()));
    replaced(&store, &local, &mut card).unwrap();
}

#[test]
fn fresh_held_bump_is_resolved_after_a_stale_manual_flip() {
    let log = Log::default();
    let (store, local, mut card, refused) = held_bump(&log);
    let request = refused.retirement(shard(), volume_id()).unwrap();
    let now = shard_now(&store);
    request.admit(&now).unwrap();
    let target = Target::of(&now);
    assert_eq!(target, Target::of(&shard_record(0)));
    store.release();
    assert_eq!(
        Reconciler::new(client(&store)).flip(&StandbyGate::qualified(), shard(), target),
        Err(ReconcileError::Stale),
        "the competing bump won"
    );
    reconcile(&store, Some(request));
    replaced(&store, &local, &mut card).unwrap();
}

#[test]
fn a_held_bump_released_between_the_flip_read_and_its_write_is_retried() {
    let log = Log::default();
    let (store, _, _, refused) = held_bump(&log);
    let request = refused.retirement(shard(), volume_id()).unwrap();
    let now = shard_now(&store);
    request.admit(&now).unwrap();
    let target = Target::of(&now);
    assert_eq!(
        racing(&store, |inner| drop(inner.release())).flip(
            &StandbyGate::qualified(),
            shard(),
            target
        ),
        Err(ReconcileError::Store(StoreError::Refused(
            crate::storage::store::Refusal::Condition
        ))),
        "the held bump commits after the flip's read, so its write fails its version condition"
    );
    assert_eq!(shard_now(&store), shard_record(1));

    let log = Log::default();
    let (store, local, mut card, refused) = held_bump(&log);
    let request = refused.retirement(shard(), volume_id()).unwrap();
    let mut reconciler = racing(&store, |inner| drop(inner.release()));
    retire_through(&mut reconciler, &request);
    log.borrow_mut().clear();
    replaced(&store, &local, &mut card).unwrap();
}

#[test]
fn a_successor_between_the_flip_read_and_its_write_is_not_retired() {
    let log = Log::default();
    let (store, _, _, refused) = held_bump(&log);
    let request = refused.retirement(shard(), volume_id()).unwrap();
    let mut reconciler = racing(&store, |inner| {
        let now = *client(inner)
            .read::<ShardRecord>(Key::Shard(shard()))
            .unwrap()
            .value();
        Reconciler::new(client(inner))
            .flip(&StandbyGate::qualified(), shard(), Target::of(&now))
            .unwrap();
    });
    assert_eq!(
        reconciler.flip_for(&OperatorRelease::diagnosed(), shard(), &request),
        Ok(crate::failover::reconcile::Flip::Past)
    );
    store.release();
    let successor = shard_now(&store);
    assert_eq!(successor.active, spare_id());
    assert_eq!(successor.generation.get(), shard_of().generation.get() + 1);
    assert_eq!(request.admit(&successor), Err(Stale::Target));
}

#[test]
fn flip_for_refuses_a_retry_read_that_names_another_spare() {
    let log = Log::default();
    let (store, _, _, refused) = held_bump(&log);
    let request = refused.retirement(shard(), volume_id()).unwrap();
    let replacement = VolumeId::new("vol-ee").unwrap();
    let mut reconciler = racing(&store, move |inner| {
        let mut writer = client(inner);
        let read = writer.read::<ShardRecord>(Key::Shard(shard())).unwrap();
        let mut swapped = *read.value();
        swapped.spare = Some((replacement, Host::new(SPARE).unwrap()));
        writer.replace(&read, swapped).unwrap();
    });
    assert_eq!(
        reconciler.flip_for(&OperatorRelease::diagnosed(), shard(), &request),
        Err(ReconcileError::Conflict)
    );
    let now = shard_now(&store);
    assert_eq!(now.active, volume_id());
    assert_eq!(now.generation, shard_of().generation);
    assert_eq!(now.spare.unwrap().0, replacement);
}

#[test]
fn a_held_bump_without_recovery_leaves_the_spare_unretired() {
    let log = Log::default();
    let (store, local, mut card, refused) = held_bump(&log);
    store.release();
    let exact = Retirement::new(
        shard(),
        volume_id(),
        Role::Active,
        refused.flip.unwrap(),
        Trigger::Activation,
    );
    reconcile(&store, exact);
    let unretired = replaced(&store, &local, &mut card);
    assert!(
        unretired.is_err(),
        "the oracle passed a refused volume left active or unretired: {unretired:?}"
    );
}

#[test]
fn a_bump_that_loses_its_version_condition_to_a_same_tenure_write_requests_nothing() {
    let store = store(shard_record(0), volume_record());
    let log = Log::default();
    let mut card = Card::new(&log);
    let mut local = records(&log);
    let mut client = Client::open(
        Racing {
            inner: store.clone(),
            before_shard_write: Some(Box::new(|inner| {
                let mut writer = client(inner);
                let read = writer.read::<ShardRecord>(Key::Shard(shard())).unwrap();
                writer.replace(&read, *read.value()).unwrap();
            })),
            after_shard_write: None,
            bump_log: Some(log.clone()),
        },
        MemLog::default(),
    )
    .unwrap();
    let mut refusals = Refusals::default();
    let refused = fresh()
        .run(
            &mut client,
            &mut plane(),
            &mut local,
            &mut card,
            &mut refusals,
        )
        .expect_err("the bump lost its version condition");
    assert_eq!(
        refused.check,
        Check::Bump(StoreError::Refused(
            crate::storage::store::Refusal::Condition
        ))
    );
    assert_eq!(refused.flip, None, "a failed condition committed nothing");
    assert_eq!(refused.retirement(shard(), volume_id()), None);
    assert_eq!(*log.borrow(), vec!["record"]);
    assert!(!local.refused);
    assert_eq!(refusals.flip_requests, 0);
    assert_eq!(shard_now(&store), shard_record(0));
    log.borrow_mut().clear();
    run(&store, &mut plane(), &mut local, &mut card).expect("the rerun activates");
    assert_eq!(shard_now(&store), shard_record(1));
}

#[test]
fn a_bump_that_returns_unsent_requests_nothing_and_the_rerun_activates() {
    let store = store(shard_record(0), volume_record());
    for arm in [Arm::Pass, Arm::Pass, Arm::Pass, Arm::Unsent] {
        store.schedule(arm);
    }
    let log = Log::default();
    let mut card = Card::new(&log);
    let mut local = records(&log);
    let mut refusals = Refusals::default();
    let refused = run_with(&store, &mut plane(), &mut local, &mut card, &mut refusals)
        .expect_err("the bump returned Unsent");
    assert_eq!(
        refused.check,
        Check::Bump(StoreError::Refused(Refusal::Unsent))
    );
    assert_eq!(refused.flip, None);
    assert_eq!(refused.retirement(shard(), volume_id()), None);
    assert_eq!(*log.borrow(), vec!["record"]);
    assert!(!local.refused);
    assert_eq!(refusals.flip_requests, 0);
    assert_eq!(shard_now(&store), shard_record(0));
    log.borrow_mut().clear();
    run(&store, &mut plane(), &mut local, &mut card).expect("the rerun activates");
    assert_eq!(shard_now(&store), shard_record(1));
}

#[test]
fn fresh_unknown_bump_after_a_successor_retires_nothing() {
    for arm in [
        Arm::Timeout { commit: false },
        Arm::Timeout { commit: true },
        Arm::Hold,
    ] {
        let store = store(shard_record(0), volume_record());
        for arm in [Arm::Pass, Arm::Pass, Arm::Pass, arm] {
            store.schedule(arm);
        }
        let log = Log::default();
        let mut card = Card::new(&log);
        let racing = store.clone();
        let mut local = Records {
            after_bump: Some(Box::new(move || {
                let now = shard_now(&racing);
                Reconciler::new(client(&racing))
                    .flip(&StandbyGate::qualified(), shard(), Target::of(&now))
                    .unwrap();
            })),
            ..records(&log)
        };
        let refused = run(&store, &mut plane(), &mut local, &mut card).expect_err("unknown bump");
        assert_eq!(refused.check, Check::Bump(StoreError::Unknown), "{arm:?}");
        store.release();
        let successor = shard_now(&store);
        assert_eq!(successor.active, spare_id(), "{arm:?}");
        let request = refused.retirement(shard(), volume_id()).unwrap();
        assert_eq!(request.admit(&successor), Err(Stale::Target), "{arm:?}");
        reconcile(&store, Some(request));
        assert_eq!(shard_now(&store), successor, "{arm:?}: the successor stays");
        assert_eq!(*log.borrow(), ["record"]);
    }
}

#[test]
fn the_monitored_entry_records_each_refusal_once() {
    let mut monitor = Refusals::default();
    let log = Log::default();
    let activating = store(shard_record(0), volume_record());
    run_with(
        &activating,
        &mut plane(),
        &mut records(&log),
        &mut Card::new(&log),
        &mut monitor,
    )
    .unwrap();
    assert_eq!(
        monitor,
        Refusals::default(),
        "an activation records nothing"
    );
    let mut listed = plane();
    listed
        .listed
        .get_mut(&volume_id())
        .unwrap()
        .push(FOREIGN.to_owned());
    let failing = |name| {
        let log = Log::default();
        let card = Card {
            fail: Some(name),
            ..Card::new(&log)
        };
        (log, card)
    };
    let read = Target::of(&shard_record(0));
    let runs: [(Plane, &str, Option<Target>); 3] = [
        (listed, "none", Some(read)),
        (plane(), "acquire", Some(own_target())),
        (plane(), "write", Some(own_target())),
    ];
    let mut checks = Vec::new();
    for (mut listing, fail, flip) in runs {
        let store = store(shard_record(0), volume_record());
        let (log, mut card) = failing(fail);
        let refused = run_with(
            &store,
            &mut listing,
            &mut records(&log),
            &mut card,
            &mut monitor,
        )
        .expect_err(fail);
        assert_eq!(
            refused.flip, flip,
            "{fail}: the monitor leaves the flip as it was"
        );
        checks.push(refused.check);
    }
    assert_eq!(
        checks,
        [
            Check::Volume(Trigger::Attachment(Mismatch::Foreign(FOREIGN.to_owned()))),
            Check::Acquire(Failed(None)),
            Check::Write(Failed(None)),
        ]
    );
    assert_eq!(
        monitor,
        Refusals {
            before_commands: 1,
            before_fb: 1,
            after_fb: 1,
            flip_requests: 3,
            last: Some(Check::Write(Failed(None))),
            kept: None,
        }
    );
}

/// The first tenure's checkpoint units and suffix blocks take their address from the volume record's layout, so a
/// fresh activation carries the layout of its enrollment's volume record, and the serving authority built from
/// it binds that layout at its cold attach. The stored layout differs from the fixture's in every field.
#[test]
fn a_fresh_activation_carries_its_volume_records_layout_to_its_attach() {
    use crate::failover::records::Layout;
    use crate::storage::gate_fixture::ZeroClock;
    let stored = Layout {
        units: 96,
        slots: 4,
        slot_units: 4,
        entries: 100,
    };
    assert_eq!(stored.check_floor(), Ok(()), "premise: a valid layout");
    let fixture = volume_record().layout;
    assert!(
        (stored.units != fixture.units && stored.slots != fixture.slots)
            && (stored.slot_units != fixture.slot_units && stored.entries != fixture.entries),
        "premise: {fixture:?} differs in every field"
    );
    let log = Log::default();
    let volume = VolumeRecord {
        layout: stored,
        ..volume_record()
    };
    let store = store(shard_record(0), volume);
    let activated = run(
        &store,
        &mut plane(),
        &mut records(&log),
        &mut Card::new(&log),
    )
    .unwrap();
    assert_eq!(activated.layout(), stored, "the capability's layout");
    let (authority, _) = crate::storage::ServingAuthority::activated(
        bounds_of(limits()),
        Box::new(ZeroClock),
        activated,
    );
    assert_eq!(
        authority.bound_layout(),
        Some(stored),
        "the layout the authority binds at its attach"
    );
}

/// ENDED-GRANTS-NOTHING at the serving poll of a fresh activation's authority.
#[test]
fn a_served_poll_after_a_fresh_activation_withdraws_once_the_own_entry_left_the_record() {
    use crate::failover::poll::{Reads, Verdict};
    use crate::storage::gate_fixture::{ZeroClock, arena, attach_reserving};
    let log = Log::default();
    let store = store(shard_record(0), volume_record());
    let activated = run(
        &store,
        &mut plane(),
        &mut records(&log),
        &mut Card::new(&log),
    )
    .unwrap();
    let target = activated.session().target();
    let (authority, _) = crate::storage::ServingAuthority::activated(
        bounds_of(limits()),
        Box::new(ZeroClock),
        activated,
    );
    let mut record = client(&store)
        .read::<VolumeRecord>(Key::Volume(volume_id()))
        .unwrap()
        .value()
        .clone();
    assert_eq!(record.pinned_attach(host(), own()), Some(0));
    record.pairs.clear();
    record.events.clear();
    let arena = arena();
    let storage = crate::storage::owner_fixture::storage(8);
    let (mut volume, _control, _registry) = attach_reserving(&storage, &arena, authority);
    let reads = Reads {
        shard: None,
        volume: Some(&record),
        listed: None,
        peers: &[],
    };
    let sent_at = volume.serving_sample();
    assert_eq!(
        volume.owner_poll(
            &holder(),
            target,
            own(),
            Err(crate::storage::PolledRefusal::UNREADABLE),
            &reads,
            sent_at
        ),
        Verdict::Withdraw
    );
}

pub(crate) fn activate(log: &Log) -> (Activated, Pair) {
    let store = store(shard_record(0), volume_record());
    let activated = run(&store, &mut plane(), &mut records(log), &mut Card::new(log)).unwrap();
    (activated, own())
}

/// A local record whose pair differs from the pair the volume record enrolls for this attach refuses before any
/// device command and requests the empty spare's retirement. A key mismatch refuses before the local record's write;
/// a host ID mismatch under the recorded key refuses at the enrollment. Neither row sends the store a write: the
/// enrollment write, the path's one store write ahead of the bump, stands behind both refusals, so each row leaves
/// the store's count of received writes as the seeding left it.
#[test]
fn an_altered_local_record_refuses_before_any_device_command() {
    let altered = |pair| VolumeRecord {
        pairs: vec![RecordedPair {
            host: host(),
            pair,
            attach: 0,
            limits: None,
        }],
        ..volume_record()
    };
    let other_key = Pair {
        key: foreign().key,
        ..own()
    };
    let other_exhid = Pair {
        exhid: foreign().exhid,
        ..own()
    };
    for (recorded, check, written) in [
        (other_key, Check::Persist(AdmissionError::Key), &[][..]),
        (
            other_exhid,
            Check::EnrollRefused(Enrollment::Altered),
            &["record"][..],
        ),
    ] {
        let store = store(shard_record(0), altered(recorded));
        let received = store.0.borrow().received();
        let log = Log::default();
        let refused = run(
            &store,
            &mut plane(),
            &mut records(&log),
            &mut Card::new(&log),
        )
        .unwrap_err();
        assert_eq!(refused.check, check);
        assert_eq!(refused.flip, Some(Target::of(&shard_record(0))));
        assert_eq!(*log.borrow(), written);
        assert_eq!(shard_now(&store).attempts, 0);
        assert_eq!(
            store.0.borrow().received(),
            received,
            "{check:?}: no enrollment write, the store received no write behind its seeding"
        );
    }
}

/// The defensive check behind `persist`: a record that binds another instance than the holder's refuses
/// `Local(Binding)` with the read target's flip, behind the local record's write and ahead of the enrollment write,
/// the bump and every device command. Only a double reaches the check. [`Records`], which holds no record at the
/// start, writes and returns its fixture's record whatever instance the holder names; the native writer, the
/// `persist` of `bind::authority`'s `FreshRecords`, refuses a holder its binding does not name with
/// `AdmissionError::Binding` before it returns a record.
#[test]
fn a_persisted_record_bound_to_another_instance_refuses_local_binding_ahead_of_the_enrollment() {
    let other = InstanceId::new(FOREIGN).unwrap();
    let holder = Holder {
        instance: other,
        ..holder()
    };
    assert!(
        !holder.binds(local_record().binding()),
        "premise: the fixture's record binds another instance than the holder's"
    );
    let mut listed = Plane {
        listed: BTreeMap::from([(volume_id(), vec![other.as_str().to_owned()])]),
        down: 0,
    };
    let store = store(shard_record(0), unactivated_record());
    let received = store.0.borrow().received();
    let log = Log::default();
    let mut local = records(&log);
    let mut traced = fresh_client(&store, &mut local);
    let mut monitor = Refusals::default();
    let run = fresh_of(shard(), holder).run(
        &mut traced,
        &mut listed,
        &mut local,
        &mut Card::new(&log),
        &mut monitor,
    );
    assert_eq!(
        run.map(drop),
        Err(Refused {
            check: Check::Local(Local::Binding),
            flip: Some(Target::of(&shard_record(0))),
        })
    );
    assert_eq!(
        *log.borrow(),
        ["record"],
        "the local record's write, with no bump and no device command behind it"
    );
    assert_eq!(local.record, Some(local_record()));
    assert!(!local.refused, "the refusal retains no marker");
    assert_eq!(shard_now(&store).attempts, 0);
    assert_eq!(
        store.0.borrow().received(),
        received,
        "no enrollment write: the store received no write behind its seeding"
    );
    assert_eq!(
        monitor,
        Refusals {
            before_commands: 1,
            flip_requests: 1,
            last: Some(Check::Local(Local::Binding)),
            ..Refusals::default()
        },
        "the monitored entry counts the refusal ahead of the device commands, with its flip request"
    );
}

/// The contract of [`LocalRecords::persist`], held as one table of calls against three implementations: the double
/// [`Records`] of this module, the double `Locals` of `failover::single_reach`'s cases, and the native writer,
/// `bind::authority`'s `FreshRecords`. The other doubles that implement [`LocalRecords`] stand outside this table,
/// and it says nothing of what each compares. Each call gives `persist`'s answer and the record that the
/// implementation's `LocalSource` reads behind it.
///
/// - A consumed attempt over no stored record answers `AttemptConsumed` and leaves no record: the attempt is judged
///   ahead of the write (LOCAL-RECORD-ONCE of `failover::admission`).
/// - A stored record under the handed key is returned, and stays stored.
/// - A stored record under another full key than the handed one answers `AdmissionError::Key`, and stays stored.
/// - Another full key than the handed one over no stored record answers `AdmissionError::Key` and leaves no record:
///   the key is judged ahead of the write.
///
/// `Records` and the native writer keep all four parts. `Locals` keeps the first two and leaves the last two to its
/// callers: it compares no key, over a stored record or over none, returns the record it holds or stores and keeps
/// the key it was handed in `key`, so a case that runs a sequence over it seeds the record that the sequence's key
/// admits, or reads `key`. The table states that limit in the row of `Locals`; an implementation whose row states
/// none is held to the trait's answer.
///
/// The table does not read the trait's clause on a retained refusal, and `Locals` does not keep it: its
/// `retain_refusal` only counts.
#[test]
fn persist_keeps_its_contract_in_three_implementations_or_the_double_states_its_limit() {
    use crate::bind::authority_tests::{owner_records, owner_setup};
    use crate::failover::restart::LocalSource;
    use crate::failover::single_reach::tests::Locals;
    type Answers = (
        Result<LocalRecord, AdmissionError>,
        Result<LocalRecord, Local>,
    );
    type Persist<'a> = &'a dyn Fn(bool, u32, ReservationKey) -> Answers;
    let stored = local_record();
    let (handed, other) = (stored.pair().key, foreign().key);
    assert_ne!(handed, other, "premise: the two keys differ");
    // Each implementation answers one `persist` over the stored record, or over none.
    let of_records = |held: bool, attempt, key| {
        let log = Log::default();
        let mut local = match held {
            true => holding(&log, local_record()),
            false => records(&log),
        };
        (local.persist(&holder(), attempt, key), local.local())
    };
    let of_locals = |held: bool, attempt, key| {
        let mut local = match held {
            true => Locals::holding(local_record(), false),
            false => Locals::default(),
        };
        let answer = local.persist(&holder(), attempt, key);
        assert_eq!(
            local.key,
            Some(key),
            "`Locals` keeps the key it was handed, whatever it answers"
        );
        (answer, local.local())
    };
    let of_native = |held: bool, attempt, key| {
        let setup = owner_setup();
        if !held {
            std::fs::remove_file(setup.state.join("authority")).unwrap();
        }
        let mut local = owner_records(&setup);
        (local.persist(&holder(), attempt, key), local.local())
    };
    let kept = (Ok(stored.clone()), Ok(stored.clone()));
    let refused = (Err(AdmissionError::Key), Ok(stored));
    // The third member states whether the implementation compares the key of the record it would write or keep
    // with the handed one.
    let implementations: [(&str, Persist, bool); 3] = [
        ("Records", &of_records, true),
        ("Locals", &of_locals, false),
        ("FreshRecords", &of_native, true),
    ];
    for (name, persist, compares_key) in implementations {
        assert_eq!(
            persist(false, 1, handed),
            (Err(AdmissionError::AttemptConsumed), Err(Local::Absent)),
            "{name}: a consumed attempt, with no record stored"
        );
        assert_eq!(
            persist(true, 0, handed),
            kept,
            "{name}: a stored record under the handed key"
        );
        match compares_key {
            true => assert_eq!(
                persist(true, 0, other),
                refused,
                "{name}: a stored record under another key than the handed one"
            ),
            false => assert_eq!(
                persist(true, 0, other),
                kept,
                "{name}, which compares no key: the stored record, under another key than the handed one"
            ),
        }
        match compares_key {
            true => assert_eq!(
                persist(false, 0, other),
                (Err(AdmissionError::Key), Err(Local::Absent)),
                "{name}: another key than the handed one, with no record stored"
            ),
            false => assert_eq!(
                persist(false, 0, other),
                kept,
                "{name}, which compares no key: the record it stores, under another key than the handed one"
            ),
        }
    }
}

/// A store that logs each committed write of the volume and shard records into the card's log.
struct Ordered {
    inner: Shared,
    log: Log,
}

impl Store for Ordered {
    fn namespace(&self) -> crate::failover::records::Namespace {
        self.inner.namespace()
    }

    fn read(
        &mut self,
        key: &Key,
    ) -> Result<Option<crate::storage::store::Item>, crate::storage::store::Unavailable> {
        self.inner.read(key)
    }

    fn write(
        &mut self,
        key: &Key,
        write: &crate::storage::store::Write,
    ) -> crate::storage::store::Outcome {
        let outcome = self.inner.write(key, write);
        if matches!(outcome, crate::storage::store::Outcome::Committed(_)) {
            match key {
                Key::Volume(_) => self.log.borrow_mut().push("volume"),
                Key::Shard(_) => self.log.borrow_mut().push("shard"),
                _ => {}
            }
        }
        outcome
    }

    fn request_us(&self) -> Option<u64> {
        self.inner.request_us()
    }
}

#[test]
fn the_fresh_path_enrolls_its_pair_after_the_local_record_and_before_the_bump() {
    let store = store(shard_record(0), unactivated_record());
    let log = Log::default();
    let mut local = records(&log);
    let mut ordered = Client::open(
        Ordered {
            inner: store.clone(),
            log: log.clone(),
        },
        MemLog::default(),
    )
    .unwrap();
    let activated = fresh()
        .run(
            &mut ordered,
            &mut plane(),
            &mut local,
            &mut Card::new(&log),
            &mut Refusals::default(),
        )
        .unwrap();
    let parts = activated.into_parts();
    assert_eq!((parts.recorded, parts.ended), (vec![own()], Vec::new()));
    assert_eq!(log.borrow()[..4], ["record", "volume", "shard", "host"]);
    assert_eq!(
        log.borrow()
            .iter()
            .filter(|&&step| step == "volume")
            .count(),
        1,
        "the enrollment is the one volume-record write"
    );
    assert!(!local.refused, "the activation retains no marker");
    let enrolled = |store: &Shared| {
        client(store)
            .read::<VolumeRecord>(Key::Volume(volume_id()))
            .unwrap()
            .value()
            .clone()
    };
    assert_eq!(enrolled(&store).enrolled(host()), Some(own()));
    let issued = crate::failover::assignment_tests::record();
    let store = self::store(shard_record(0), unactivated_record());
    let log = Log::default();
    let mut local = Records {
        record: Some(issued.clone()),
        ..records(&log)
    };
    let requests = crate::storage::store::sim::Requests::default();
    let mut counted = Client::open(
        crate::storage::store::sim::Counting {
            store: store.clone(),
            requests: requests.clone(),
        },
        MemLog::default(),
    )
    .unwrap();
    let refused = fresh()
        .run(
            &mut counted,
            &mut plane(),
            &mut local,
            &mut Card::new(&log),
            &mut Refusals::default(),
        )
        .unwrap_err();
    assert_eq!(
        (refused.check, refused.flip),
        (
            Check::Persist(AdmissionError::Key),
            Some(Target::of(&shard_record(0)))
        ),
        "a local record under another key than the owner's attach entry's (KEY-PER-ATTACH)"
    );
    assert_ne!(
        Some(issued.pair().key),
        unactivated_record().attach_key(host())
    );
    assert_eq!(
        (log.borrow().len(), requests.seen().1),
        (0, 0),
        "no local-record write, store write request or device command"
    );
    assert_eq!(enrolled(&store), unactivated_record());
    assert_eq!(shard_now(&store).attempts, 0);
    let replayed = VolumeRecord {
        pairs: vec![RecordedPair {
            host: host(),
            pair: issued.pair(),
            attach: 0,
            limits: None,
        }],
        ..volume_record()
    };
    let store = self::store(shard_record(0), replayed);
    // The writes the store received, and the commits of the shard record and of its coverage pages.
    let pages = shard_record(0).pages.get();
    let written = |store: &Shared| {
        let sim = store.0.borrow();
        let commits: usize = std::iter::once(Key::Shard(shard()))
            .chain((0..pages).map(|page| Key::Page(shard(), page)))
            .map(|key| sim.commit_count(&key))
            .sum();
        (sim.received(), commits)
    };
    let seeded = written(&store);
    let log = Log::default();
    let mut local = Records {
        record: Some(issued.clone()),
        ..records(&log)
    };
    let mut card = Card::new(&log);
    card.own = Some(issued.pair());
    run(&store, &mut plane(), &mut local, &mut card).unwrap();
    assert_eq!(
        log.borrow()[..2],
        ["record", "bump"],
        "a pair recorded under a key no entry derives replays with no enrollment write"
    );
    let (received, commits) = written(&store);
    assert_eq!(
        (received - seeded.0, commits - seeded.1),
        (3 + u64::from(pages), 3 + usize::from(pages)),
        "the bump, the Confirm, one a coverage page and the close: each write that the store received behind the \
         seeding is a commit of the shard record or of a coverage page, and none is a write of the volume record"
    );
    for commit in [false, true] {
        let store = self::store(shard_record(0), volume_record());
        for arm in [Arm::Pass, Arm::Pass, Arm::Timeout { commit }] {
            store.schedule(arm);
        }
        let log = Log::default();
        let mut local = records(&log);
        let refused = run(&store, &mut plane(), &mut local, &mut Card::new(&log)).unwrap_err();
        assert_eq!(
            (refused.check, refused.flip),
            (Check::EnrollWrite(StoreError::Unknown), None),
            "{commit}: an enrollment write of unknown outcome requests nothing"
        );
        assert_eq!(*log.borrow(), ["record"], "{commit}");
        assert_eq!(shard_now(&store).attempts, 0, "{commit}");
        run(&store, &mut plane(), &mut local, &mut Card::new(&log)).unwrap();
        assert_eq!(
            enrolled(&store).pairs,
            vec![RecordedPair {
                host: host(),
                pair: own(),
                attach: 0,
                limits: None,
            }],
            "{commit}"
        );
    }
}

#[test]
fn a_confirm_asks_for_a_flip_on_ten_of_the_fourteen_store_answers() {
    use crate::failover::flip::FlipRefusal;
    use crate::failover::records::{CodecError, SuccessorRule};
    use crate::storage::store::Regression;
    let answers = [
        (StoreError::Unavailable, false),
        (StoreError::Refused(Refusal::Condition), false),
        (StoreError::Refused(Refusal::Rejected), false),
        (StoreError::Refused(Refusal::Denied), false),
        (StoreError::Refused(Refusal::Unsent), false),
        (StoreError::Unknown, false),
        (StoreError::Throttled, true),
        (StoreError::Absent, true),
        (StoreError::Codec(CodecError::Length), true),
        (StoreError::Successor(SuccessorRule::Identity), true),
        (StoreError::Flip(FlipRefusal::NoSpare), true),
        (StoreError::Stale(Stale::Target), true),
        (StoreError::AttemptsExhausted, true),
        (
            StoreError::Regression(Regression::Checkpoint(shard())),
            true,
        ),
        (StoreError::Withdrawn, true),
        (StoreError::Namespace, true),
        (StoreError::Log, false),
    ];
    let variants: std::collections::HashSet<_> = (answers.iter())
        .map(|(error, _)| std::mem::discriminant(error))
        .collect();
    assert_eq!(variants.len(), 14, "one row at least for each store answer");
    for (error, flip) in answers {
        assert_eq!(confirm_flips(&error), flip, "{error:?}");
    }
}

/// A checkpoint named after the bump fails the Confirm's condition; the Confirm's read then finds it and refuses
/// with the own target's flip.
#[test]
fn a_checkpoint_named_after_the_bump_refuses_the_confirm() {
    let store = store(shard_record(0), volume_record());
    let log = Log::default();
    let racing = store.clone();
    let mut local = Records {
        after_bump: Some(Box::new(move || {
            let mut writer = client(&racing);
            let read = writer.read::<ShardRecord>(Key::Shard(shard())).unwrap();
            let next = ShardRecord {
                checkpoint: Some(crate::failover::records::NamedCheckpoint {
                    slot: 0,
                    session: (3 << 32) | 2,
                    capture: 1,
                    units: 1,
                }),
                ..*read.value()
            };
            writer.replace(&read, next).unwrap();
        })),
        ..records(&log)
    };
    let refused = run(&store, &mut plane(), &mut local, &mut Card::new(&log)).unwrap_err();
    assert_eq!(
        (refused.check, refused.flip),
        (Check::Named, Some(own_target()))
    );
    for page in 0..shard_record(0).pages.get() {
        assert_eq!(store.0.borrow().commit_count(&Key::Page(shard(), page)), 1);
    }
}

/// The first acquisition of the fixture's shard over a record that a writer outside the host replaces once the
/// bump's write has committed: a raw exact-version write of `replace` of the bumped record, at the bumped
/// tenure, so the Confirm's write on the bumped version loses its condition and the Confirm reads the record.
/// The last member returned is what the acquisition hands its caller for a keep beside a refusal.
fn confirmed_over(
    replace: fn(ShardRecord) -> ShardRecord,
) -> (Result<Activated, Refused>, Log, Shared, Option<Kept>, bool) {
    use crate::failover::takeover::tests::rewrite;
    let store = store(shard_record(0), volume_record());
    let log = Log::default();
    let racing = store.clone();
    let mut local = Records {
        after_bump: Some(Box::new(move || rewrite(&racing, replace))),
        ..records(&log)
    };
    let mut refusals = Refusals::default();
    let mut card = Card::new(&log);
    let result = run_with(&store, &mut plane(), &mut local, &mut card, &mut refusals);
    (result, log, store, refusals.kept, local.refused)
}

/// The commits of each coverage page of the fixture's shard: one for a page that stands as its creation left it.
fn page_commits(store: &Shared) -> Vec<usize> {
    (0..shard_record(0).pages.get())
        .map(|page| store.0.borrow().commit_count(&Key::Page(shard(), page)))
        .collect()
}

/// What a first acquisition of the fixture's shard hands its caller for a keep: the record its bump committed and
/// the layout of the fixture's volume record.
fn bumped_and_admitted() -> Kept {
    Kept {
        record: shard_record(1),
        layout: volume_record().layout,
    }
}

/// The Confirm accepts only a successor of the record its own bump committed. A writer outside the product
/// replaces the bumped record, at its tenure, with one that counts a page fewer, and in a second row with one
/// whose page cap stands one byte higher; each keeps every other member. A shard record keeps its page count
/// and its page cap from creation (`SuccessorRule::Pages`, `SuccessorRule::PageCap`), so no writer of the
/// product writes either record. The Confirm's read turns the acquisition down `Confirm` of that rule, asks for
/// the flip of its own tenure and retains the turn-down by its marker, behind every device command and with no
/// coverage page fenced: each page stands at its creation commit. It hands the caller what a keep
/// needs: the record the bump committed and the admitted layout. No tenure has fenced the shard, so the page one
/// past the lower count stands at its first version and the fence passes that count.
///
/// A Confirm that holds the read record to its tenure, its active volume and its named checkpoint alone writes
/// the read record over itself, fences the pages it counts under the cap it states and activates. It fails the
/// first assertion, and so does, in the row it leaves out, a comparison of the page count alone or of the page
/// cap alone.
#[test]
fn a_confirm_refuses_a_record_with_a_page_fewer_or_another_page_cap_put_behind_the_bump() {
    use crate::failover::records::SuccessorRule;
    let wider: fn(ShardRecord) -> ShardRecord = |record| ShardRecord {
        page_cap: record.page_cap.checked_add(1).unwrap(),
        ..record
    };
    let rows = [
        (
            restart::tests::a_page_fewer as fn(_) -> _,
            SuccessorRule::Pages,
        ),
        (wider, SuccessorRule::PageCap),
    ];
    let runs = rows.map(|(replace, _)| confirmed_over(replace));
    let activated: Vec<SuccessorRule> = (rows.iter().zip(&runs))
        .filter_map(|((_, rule), (result, ..))| result.is_ok().then_some(*rule))
        .collect();
    assert!(
        activated.is_empty(),
        "the acquisition activated on a record that breaks a rule against its bump's: {activated:?}"
    );
    for ((replace, rule), (result, log, store, kept, marked)) in rows.into_iter().zip(runs) {
        assert_eq!(shard_now(&store), replace(shard_record(1)), "{rule:?}");
        let refused = result.expect_err("the read record is no successor of the bumped one");
        assert_eq!(
            (refused.check.clone(), refused.flip),
            (
                Check::Confirm(StoreError::Successor(rule)),
                Some(own_target())
            ),
            "{rule:?}"
        );
        let request = refused.retirement(shard(), volume_id());
        assert_eq!(
            request.map(|request| request.target),
            Some(own_target()),
            "{rule:?}: the retirement request"
        );
        assert!(marked, "{rule:?}: the marker of a retained turn-down");
        assert_eq!(log.borrow().as_slice(), FULL, "{rule:?}");
        assert_eq!(page_commits(&store), [1, 1], "{rule:?}: no page is fenced");
        assert_eq!(
            kept,
            Some(bumped_and_admitted()),
            "{rule:?}: what a keep needs"
        );
    }
}

/// Controls of the Confirm's comparison. A designation that names a standby at the bumped tenure between the
/// bump and the Confirm still confirms: the reconciler writes it under an unchanged `(g, owner, E)`, and the
/// comparison sets the read's standby aside. So does a write-back of the bumped value, the plain lost condition
/// over an equal record. Each acquisition activates with both pages fenced under its session, and the confirmed
/// record keeps the standby the designation named. A comparison by equality refuses the designation, and one
/// that refuses every record it reads refuses both.
#[test]
fn control_a_confirm_confirms_a_designated_record_and_an_equal_one_put_behind_the_bump() {
    use crate::failover::takeover::tests::c_host;
    let designated: fn(ShardRecord) -> ShardRecord = |record| ShardRecord {
        standby: Some(c_host()),
        ..record
    };
    let equal: fn(ShardRecord) -> ShardRecord = |record| record;
    for (name, replace) in [("a designation", designated), ("an equal record", equal)] {
        let (result, log, store, kept, marked) = confirmed_over(replace);
        let activated = result.unwrap_or_else(|refused| panic!("{name}: {refused:?}"));
        assert_eq!(log.borrow().as_slice(), FULL, "{name}");
        assert_eq!(activated.session().target(), own_target(), "{name}");
        assert!(activated.fencing().coverage().is_some(), "{name}");
        assert_eq!(shard_now(&store), replace(shard_record(1)), "{name}");
        assert_eq!(
            page_commits(&store),
            [2, 2],
            "{name}: both pages are fenced"
        );
        assert_eq!(
            kept, None,
            "{name}: an acquisition that activates hands nothing over"
        );
        assert!(
            !marked,
            "{name}: an acquisition that activates retains nothing"
        );
    }
}

/// A record that holds a suffix and names no checkpoint, put behind the bump. A writer outside the product
/// replaces the bumped record, at its tenure, with one that appends one suffix of the bumped session and names no
/// checkpoint. The record names no checkpoint, so the check of the named checkpoint passes it, and the
/// comparison behind that check turns the acquisition down: `Confirm` of `Successor(Ancestry)`, since a
/// successor that names no checkpoint keeps the ancestry it found or holds no suffix. The turn-down asks for the
/// flip of the own tenure and writes its marker, every
/// device command stands behind it, no coverage page is fenced, and the caller is handed what a keep needs. A
/// check of the order that answers ahead of the comparison shows here as another check.
///
/// A Confirm that takes such a record writes it over itself, fences both pages and activates cold on a record
/// whose suffix no warm read replays. It fails the `expect_err`.
#[test]
fn a_confirm_turns_down_a_record_with_a_suffix_and_no_checkpoint_put_behind_the_bump() {
    use crate::failover::records::SuccessorRule;
    let (result, log, store, kept, marked) = confirmed_over(restart::tests::with_a_suffix_alone);
    assert!(!shard_now(&store).ancestry.as_slice().is_empty());
    let refused = result.expect_err("the read record holds a suffix and names no checkpoint");
    assert_eq!(
        (refused.check, refused.flip),
        (
            Check::Confirm(StoreError::Successor(SuccessorRule::Ancestry)),
            Some(own_target())
        )
    );
    assert_eq!(log.borrow().as_slice(), FULL);
    assert_eq!(page_commits(&store), [1, 1], "no page is fenced");
    assert!(marked, "the marker of a retained turn-down");
    assert_eq!(kept, Some(bumped_and_admitted()), "what a keep needs");
}

/// The starts behind a Confirm's turn-down end at its marker and serve nothing. The Confirm turns the acquisition
/// down over a record that counts a page fewer, over one with another page cap and over one that holds a suffix
/// and names no checkpoint, asks for the flip of its own tenure and retains the turn-down. The fixture's local
/// record carries the marker that this acquisition wrote, and the two records stand as the turn-down left them:
/// the shard record at `E = 1`, replaced, and the volume record. The second start of the host is a restart. It
/// refuses `Local::Retained` at its local record and requests the flip of the same tenure, and the third start
/// does the same; a fresh rerun ends `Restart` ahead of its local record. No start issues a device command,
/// writes the record or fences a page. Over the suffix the restart's step 1 would answer `SuffixOnly` with no
/// request, and the marker stands ahead of that answer.
///
/// A Confirm that retains nothing leaves the second start a restart that finds its own pair holding, bumps and
/// completes on the record that was turned down. It fails the assertion on the marker. A restart that judges
/// the suffix ahead of the marker parks with no request in the third row, and fails the assertion on its check.
#[test]
fn the_starts_behind_a_confirm_s_turn_down_end_at_its_marker_and_serve_nothing() {
    use crate::failover::takeover::tests::rewrite;
    type Replace = fn(ShardRecord) -> ShardRecord;
    let wider: Replace = |record| ShardRecord {
        page_cap: record.page_cap.checked_add(1).unwrap(),
        ..record
    };
    let rows: [(&str, Replace); 3] = [
        ("a page fewer", restart::tests::a_page_fewer),
        ("another page cap", wider),
        (
            "a suffix and no checkpoint",
            restart::tests::with_a_suffix_alone,
        ),
    ];
    for (name, replace) in rows {
        let store = store(shard_record(0), volume_record());
        let log = Log::default();
        let racing = store.clone();
        let mut local = Records {
            after_bump: Some(Box::new(move || rewrite(&racing, replace))),
            ..records(&log)
        };
        let mut card = Card::new(&log);
        let turned = run(&store, &mut plane(), &mut local, &mut card).unwrap_err();
        assert_eq!(
            turned.flip,
            Some(own_target()),
            "{name}: the turn-down asks for the flip"
        );
        assert!(local.refused, "{name}: the turn-down is retained");
        let replaced = shard_now(&store);
        assert_eq!(replaced, replace(shard_record(1)), "{name}");
        let before = log.borrow().clone();
        for start in ["the second start", "the third start"] {
            let restarted = restart_run(&store, &local, &mut card).unwrap_err();
            assert_eq!(
                (restarted.check, restarted.flip, restarted.recovery),
                (
                    restart::Check::Local(Local::Retained),
                    Some(own_target()),
                    None
                ),
                "{name}, {start}"
            );
        }
        let rerun = run(&store, &mut plane(), &mut local, &mut card).unwrap_err();
        assert_eq!(
            (rerun.check, rerun.flip),
            (Check::Restart, None),
            "{name}: a fresh rerun ends ahead of its local record"
        );
        assert_eq!(*log.borrow(), before, "{name}: no start issues a command");
        assert_eq!(shard_now(&store), replaced, "{name}: no start writes");
        assert_eq!(page_commits(&store), [1, 1], "{name}: no page is fenced");
    }
}

/// A turn-down whose marker could not be written still asks for the flip and still hands over what a keep needs.
/// The Confirm turns the acquisition down over a record that counts a page fewer, and the write of the refusal
/// marker fails. The refusal wraps the turn-down (`Check::Retention`) and keeps the flip of the own tenure; no
/// marker stands, so no later start is held by one, and the caller is handed the record the bump committed and
/// the admitted layout all the same.
///
/// An acquisition that hands the keep over only beside the bare turn-down drops it here, where no marker holds
/// the next start. It fails the last assertion.
#[test]
fn a_confirm_s_turn_down_whose_retention_fails_still_hands_over_what_a_keep_needs() {
    use crate::failover::records::SuccessorRule;
    use crate::failover::takeover::tests::rewrite;
    let store = store(shard_record(0), volume_record());
    let log = Log::default();
    let racing = store.clone();
    let mut local = Records {
        after_bump: Some(Box::new(move || {
            rewrite(&racing, restart::tests::a_page_fewer);
        })),
        retain_fails: true,
        ..records(&log)
    };
    let mut refusals = Refusals::default();
    let mut card = Card::new(&log);
    let refused = run_with(&store, &mut plane(), &mut local, &mut card, &mut refusals).unwrap_err();
    let Check::Retention { original, .. } = &refused.check else {
        panic!("{:?}", refused.check);
    };
    assert_eq!(
        original.as_ref(),
        &Check::Confirm(StoreError::Successor(SuccessorRule::Pages))
    );
    assert_eq!(refused.flip, Some(own_target()), "the request stands");
    assert!(!local.refused, "no marker stands");
    assert_eq!(
        refusals.kept,
        Some(bumped_and_admitted()),
        "what a keep needs"
    );
}

/// The refusal names the lowest page still unfenced after its fence steps, here page 1 after page 0 fenced in the
/// first round.
#[test]
fn an_unresolved_page_after_its_fence_steps_names_that_page() {
    let store = store(shard_record(0), volume_record());
    for arm in [Arm::Pass; 5] {
        store.schedule(arm);
    }
    for arm in [Arm::Pass, Arm::Unavailable, Arm::Pass] {
        store.schedule(arm);
    }
    for _ in 1..FENCE_ROUNDS {
        store.schedule(Arm::Unavailable);
    }
    let log = Log::default();
    let refused = run(
        &store,
        &mut plane(),
        &mut records(&log),
        &mut Card::new(&log),
    )
    .unwrap_err();
    assert_eq!(
        (refused.check, refused.flip),
        (Check::UnresolvedPage { page: 1 }, None)
    );
    assert_eq!(store.0.borrow().commit_count(&Key::Page(shard(), 0)), 2);
    assert_eq!(store.0.borrow().commit_count(&Key::Page(shard(), 1)), 1);
}

/// The active volume as the flip leaves it: the owner's spare record in its fresh state.
fn unactivated_record() -> VolumeRecord {
    VolumeRecord {
        state: VolumeState::Fresh,
        ..volume_record()
    }
}

#[test]
fn a_standby_waits_for_the_fresh_owners_activation() {
    use crate::failover::reconcile::{StandbyRefusal, enroll_standby};
    let store = store(shard_record(0), unactivated_record());
    let standby = Holder {
        host: Host::new(SPARE).unwrap(),
        instance: InstanceId::new("i-0bbbbbbbbbbbbbbb0").unwrap(),
        ..holder()
    };
    let volume = Key::Volume(volume_id());
    let log = Log::default();
    let mut card = Card::new(&log);
    let raced = store.clone();
    let checked = Rc::new(std::cell::Cell::new(false));
    let seen = Rc::clone(&checked);
    card.on = Some((
        "register",
        Box::new(move || {
            let gate = StandbyGate::qualified();
            assert_eq!(shard_now(&raced).attempts, 1, "the bump committed");
            let before = raced.0.borrow().commit_count(&volume);
            assert_eq!(
                Reconciler::new(client(&raced)).record_standby(
                    &gate,
                    shard(),
                    volume_id(),
                    standby.host,
                    2,
                    &bounds_of(limits()),
                    &crate::failover::sim::binding(standby.host)
                ),
                Err(ReconcileError::Conflict)
            );
            assert_eq!(
                enroll_standby(
                    &gate,
                    shard(),
                    &standby,
                    &bounds_of(limits()),
                    &mut client(&raced),
                    |_| panic!("the standby persists nothing before the owner's activation")
                ),
                Err(StandbyRefusal::Tenure)
            );
            assert_eq!(raced.0.borrow().commit_count(&volume), before);
            seen.set(true);
        }),
    ));
    run(&store, &mut plane(), &mut records(&log), &mut card).unwrap();
    assert!(
        checked.get(),
        "the standby ran between the bump and the fresh Report"
    );
    let page = client(&store)
        .read::<CoveragePage>(Key::Page(shard(), 0))
        .unwrap();
    assert_eq!(page.value().fence >> 32, shard_record(0).generation.get());
    Reconciler::new(client(&store))
        .record_standby(
            &StandbyGate::qualified(),
            shard(),
            volume_id(),
            standby.host,
            2,
            &bounds_of(limits()),
            &crate::failover::reconcile::Binding {
                instance: standby.instance,
                unbound: &[crate::failover::attachments::Peer {
                    host: holder().host,
                    instance: holder().instance,
                }],
                listing: None,
                stated: &[],
            },
        )
        .unwrap();
    let held = client(&store)
        .read::<VolumeRecord>(volume)
        .unwrap()
        .value()
        .clone();
    let bound = |h: Host| held.latest(h).and_then(|(_, event)| event.instance);
    assert_eq!(
        (bound(holder().host), bound(standby.host)),
        (Some(holder().instance), Some(standby.instance)),
        "the attach binds the owner's and the standby's own instances"
    );
}

/// After the drop clears generation 3's checkpoint, the flip writes an unnamed generation 4 record at `E = 0`.
/// `replace` and `replace_all` refuse a replacement that names the dropped checkpoint before issuing a store
/// request, and the record stays unnamed. The fresh acquisition of that record confirms it, fences every page under
/// its session and activates, and the tenure of the confirmed record opens cold.
#[test]
fn a_flipped_record_stays_unnamed_behind_a_refused_foreign_name_and_its_fresh_acquisition_activates()
 {
    use crate::failover::records::{Ancestry, NamedCheckpoint, SuccessorRule, Suffix};
    let named = NamedCheckpoint {
        slot: 1,
        session: (3 << 32) | 2,
        capture: 1,
        units: 4,
    };
    let created = ShardRecord {
        owner: Host::new(SPARE).unwrap(),
        spare: Some((volume_id(), host())),
        ..shard_of()
    };
    let store = Shared::new();
    let mut seed = client(&store);
    seed.create_shard(created).unwrap();
    seed.create(Key::Volume(volume_id()), unactivated_record())
        .unwrap();
    let suffix = Suffix {
        session: named.session,
        start: 5,
        certified: 6,
        end: 7,
    };
    crate::failover::takeover::tests::rewrite(&store, |_| ShardRecord {
        attempts: 1,
        checkpoint: Some(named),
        cut: 5,
        ancestry: Ancestry::new(&[suffix]).unwrap(),
        ..created
    });
    let key = Key::Shard(shard());
    let mut owner = client(&store);
    let read = owner.read::<ShardRecord>(key).unwrap();
    let bumped = owner.bump(&read).unwrap();
    let committed = bumped.committed().clone();
    let session = crate::storage::Session::activate(bumped).unwrap();
    let dropped = owner.drop_checkpoint(&committed, &session, named).unwrap();
    owner.flip(&dropped).unwrap();
    let unnamed = ShardRecord {
        generation: crate::net::ownership::ShardGeneration::new(4).unwrap(),
        spare: None,
        ..shard_record(0)
    };
    assert_eq!(shard_now(&store), unnamed);
    let naming = ShardRecord {
        checkpoint: Some(named),
        ..unnamed
    };
    let flipped = owner.read::<ShardRecord>(key).unwrap();
    let mut second = client(&store);
    let reread = second.read::<ShardRecord>(key).unwrap();
    let refused = Err(StoreError::Successor(SuccessorRule::Checkpoint));
    let requests = store.0.borrow().requests(&key);
    for (writer, read) in [(&mut owner, &flipped), (&mut second, &reread)] {
        assert_eq!(writer.replace(read, naming).map(drop), refused);
        let all = writer.replace_all([(read, naming)]);
        assert_eq!(all.len(), 1);
        assert_eq!(all.into_iter().next().unwrap().map(drop), refused);
    }
    assert_eq!(
        store.0.borrow().requests(&key),
        requests,
        "each refusal comes before any request"
    );
    assert_eq!(shard_now(&store), unnamed);
    let log = Log::default();
    let mut local = records(&log);
    let activated = run(&store, &mut plane(), &mut local, &mut Card::new(&log)).unwrap();
    assert_eq!(*log.borrow(), FULL);
    assert_eq!(activated.session().get(), (4 << 32) | 2);
    assert!(!local.refused, "the activation retains nothing");
    let confirmed = ShardRecord {
        attempts: 1,
        ..unnamed
    };
    assert_eq!(shard_now(&store), confirmed);
    for page in 0..unnamed.pages.get() {
        let read = client(&store)
            .read::<CoveragePage>(Key::Page(shard(), page))
            .unwrap();
        assert_eq!(read.value().fence, activated.session().get());
    }
    let coverage = activated.fencing().shared().unwrap();
    let layout = unactivated_record().layout;
    let warm = crate::storage::WarmSource::new(&confirmed, layout, activated.session(), coverage);
    assert!(warm.is_none(), "the tenure of an unnamed record opens cold");
}

#[test]
fn a_fresh_acquisition_refuses_a_volume_whose_record_names_another_shard_or_none_before_its_enrollment()
 {
    let another = Shard::new(shard().get() + 1).unwrap();
    for (named, activates) in [(None, false), (Some(shard()), true), (Some(another), false)] {
        let held = VolumeRecord {
            shard: named,
            ..unactivated_record()
        };
        let store = store(shard_record(0), held.clone());
        let log = Log::default();
        let mut local = records(&log);
        let ran = run(&store, &mut plane(), &mut local, &mut Card::new(&log));
        let stored = client(&store)
            .read::<VolumeRecord>(Key::Volume(volume_id()))
            .unwrap()
            .into_value();
        if activates {
            let activated = ran.unwrap_or_else(|refused| panic!("naming {named:?}: {refused:?}"));
            assert_eq!(*log.borrow(), FULL, "naming {named:?}");
            assert_eq!(
                activated.session().target(),
                Target::of(&shard_record(1)),
                "naming {named:?}"
            );
            assert_eq!(
                (stored.shard, stored.enrolled(host())),
                (named, Some(own())),
                "naming {named:?}: the enrollment keeps the name"
            );
            continue;
        }
        let refused = ran.unwrap_err();
        let expected = match named {
            None => (Check::Deposed, None),
            Some(_) => (
                Check::Volume(Trigger::VolumeState),
                Some(Target::of(&shard_record(0))),
            ),
        };
        assert_eq!((refused.check, refused.flip), expected, "naming {named:?}");
        assert!(
            log.borrow().is_empty(),
            "no local record, bump or device command: {:?}",
            log.borrow()
        );
        assert_eq!(stored, held, "the volume record takes no enrollment");
        let commits = |key| store.0.borrow().commit_count(&key);
        assert_eq!(
            (
                commits(Key::Volume(volume_id())),
                commits(Key::Shard(shard()))
            ),
            (1, 1),
            "neither record takes a write"
        );
    }
}

/// The record `Reconciler::create_shard` takes for [`shard`] on [`volume_id`].
fn created() -> ShardRecord {
    ShardRecord {
        spare: None,
        ..shard_record(0)
    }
}

/// `one_host` returns a store in which the reconciler created [`shard`] on [`volume_id`] and recorded the owner's
/// attach. `one_host` also returns the next shard's record, which names the same owner and active volume.
fn one_host(named: Option<InstanceId>) -> (Shared, ShardRecord) {
    let store = Shared::new();
    let made = provisioner(&store).create_first(created(), volume_record().layout, ERA, named);
    assert_eq!(made.map(|read| *read.value()), Ok(created()));
    let theirs = ShardRecord {
        shard: Shard::new(shard().get() + 1).unwrap(),
        ..created()
    };
    (store, theirs)
}

fn provisioner(store: &Shared) -> Reconciler<AsProvisioner<Shared>, MemLog> {
    Reconciler::new(Client::open(AsProvisioner(store.clone()), MemLog::default()).unwrap())
}

#[test]
fn a_second_shard_s_act_over_a_volume_that_serves_writes_nothing_and_the_owner_s_poll_continues() {
    for named in [None, Some(holder().instance)] {
        a_second_act_over_a_served_volume(named);
    }
}

fn a_second_act_over_a_served_volume(named: Option<InstanceId>) {
    use crate::failover::poll::{Reads, Verdict, poll};
    let (store, theirs) = one_host(named);
    let log = Log::default();
    let (mut local, mut card) = (records(&log), Card::new(&log));
    let activated = run(&store, &mut plane(), &mut local, &mut card).expect("shard 7 serves");
    let held = || {
        let sim = store.0.borrow();
        let item = |key: &Key| (*key, sim.current(key).cloned());
        sim.keys().map(item).collect::<Vec<_>>()
    };
    let before = held();
    let refused = provisioner(&store).create_first(theirs, volume_record().layout, ERA, named);
    assert_eq!(
        refused.map(drop),
        Err(ReconcileError::VolumeRecorded(volume_id()))
    );
    assert_eq!(held(), before, "no record of either shard takes a write");
    let tenure = shard_now(&store);
    let volume = client(&store).read::<VolumeRecord>(Key::Volume(volume_id()));
    let volume = volume.unwrap();
    let listed = vec![holder().instance.as_str().to_owned()];
    let reads = Reads {
        shard: Some(&tenure),
        volume: Some(volume.value()),
        listed: Some(&listed),
        peers: &[],
    };
    let entries = [registrant(own(), 1, true)];
    let report = crate::failover::poll_tests::report_of(&entries);
    let target = activated.session().target();
    let bounds = bounds_of(limits());
    let verdict = poll(
        &holder(),
        (shard(), target),
        own(),
        Some(0),
        Ok(&report),
        &reads,
        &bounds,
    );
    assert_eq!(verdict, Verdict::Continue, "{named:?}");
}

#[test]
fn a_first_attach_bound_to_another_instance_refuses_the_start_ahead_of_every_write_and_command() {
    let other = InstanceId::new("i-0000beef").unwrap();
    let (store, _) = one_host(Some(other));
    let received = store.0.borrow().received();
    let log = Log::default();
    let mut local = records(&log);
    let refused = run(&store, &mut plane(), &mut local, &mut Card::new(&log));
    let binding = Refused {
        check: Check::Local(Local::Binding),
        flip: None,
    };
    assert_eq!(refused.map(drop), Err(binding));
    assert_eq!(*log.borrow(), [""; 0], "no local record and no command");
    assert_eq!(store.0.borrow().received(), received, "no write");
}

#[test]
fn a_second_shard_of_one_host_takes_no_tenure_on_the_volume_its_first_shard_was_created_on() {
    let (store, theirs) = one_host(None);
    let over = Reconciler::new(client(&store)).provision_first(
        theirs.shard,
        theirs.active,
        volume_record().layout,
        (theirs.owner, ERA),
        theirs.reach,
        None,
    );
    assert_eq!(over.map(drop), Err(ReconcileError::Conflict));
    let absent = client(&store).read::<ShardRecord>(Key::Shard(theirs.shard));
    assert_eq!(absent.map(drop), Err(StoreError::Absent));
    client(&store).create_shard(theirs).unwrap();
    let log = Log::default();
    let mut card = Card::new(&log);
    let mut local = records(&log);
    run(&store, &mut plane(), &mut local, &mut card).expect("shard 7 activates");
    assert_eq!(*log.borrow(), FULL);
    log.borrow_mut().clear();
    let commits = crate::failover::restart::tests::commits(&store);
    let mut second = fresh_client(&store, &mut local);
    let refused = fresh_of(theirs.shard, holder())
        .run(
            &mut second,
            &mut plane(),
            &mut local,
            &mut card,
            &mut Refusals::default(),
        )
        .unwrap_err();
    drop(second);
    let asked = Some(Target::of(&theirs));
    assert_eq!(
        (refused.check, refused.flip),
        (Check::Volume(Trigger::VolumeState), asked)
    );
    assert!(log.borrow().is_empty(), "{:?}", log.borrow());
    assert!(!local.refused);
    assert_eq!(crate::failover::restart::tests::commits(&store), commits);
    assert!(restart_run(&store, &local, &mut card).is_ok());
}

/// The two starts of an owner process: the fresh first acquisition and the same-host restart.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Start {
    Fresh,
    Restart,
}

/// Each start of each shard, keyed by the shard's index in [`served`].
const STARTS: [(usize, Start); 4] = [
    (0, Start::Fresh),
    (0, Start::Restart),
    (1, Start::Fresh),
    (1, Start::Restart),
];

/// `served` runs `starts` in order over one local record and one device, for [`shard`] at index 0 and `theirs` at
/// index 1. A shard holds a right to serve after a step while the stored shard record names the `(g, owner, E)`
/// of the last session that a start of the shard returned. `served` returns whether [`shard`] held a right after
/// some step, and whether both shards held one after the same step.
fn served(store: &Shared, theirs: Shard, starts: &[(usize, Start)]) -> (bool, bool) {
    let shards = [shard(), theirs];
    let log = Log::default();
    let mut card = Card::new(&log);
    let mut local = records(&log);
    let mut sessions = [None, None];
    let (mut first, mut both) = (false, false);
    for &(at, start) in starts {
        let granted = match start {
            Start::Fresh => {
                let mut client = fresh_client(store, &mut local);
                let ran = fresh_of(shards[at], holder()).run(
                    &mut client,
                    &mut plane(),
                    &mut local,
                    &mut card,
                    &mut Refusals::default(),
                );
                ran.ok().map(|activated| activated.session().target())
            }
            Start::Restart => {
                let ran = restart::tests::restart_of(shards[at], holder()).run(
                    &mut client(store),
                    &local,
                    &mut card,
                );
                ran.ok().map(|restarted| restarted.session().target())
            }
        };
        if granted.is_some() {
            sessions[at] = granted;
        }
        let serves = [0, 1].map(|at| {
            let stored = restart::tests::shard_now_of(store, shards[at]);
            sessions[at] == Some(Target::of(&stored))
        });
        first |= serves[0];
        both |= serves[0] && serves[1];
    }
    (first, both)
}

/// The 5,460 sequences of one to six starts of two shards of one host, `4 + 16 + 64 + 256 + 1024 + 4096`, run
/// over the store of [`one_host`] after a store writer that reads only shard records created shard 8's record.
/// Both shards hold a right to serve after the same step in 0 sequences. Shard 7 holds a right in the 4,368
/// sequences that contain its fresh acquisition: 5,460 less the `3 + 9 + 27 + 81 + 243 + 729 = 1,092` sequences
/// over the three other starts.
#[test]
fn no_sequence_of_starts_of_two_shards_of_one_host_leaves_both_a_right_to_serve_one_volume() {
    let (mut sequences, mut first, mut both) = (0, 0, 0);
    for length in 1..=6 {
        for code in 0..4_usize.pow(length) {
            let starts: Vec<_> = (0..length)
                .map(|step| STARTS[code / 4_usize.pow(step) % 4])
                .collect();
            let (store, theirs) = one_host(None);
            client(&store).create_shard(theirs).unwrap();
            let (served_first, served_both) = served(&store, theirs.shard, &starts);
            sequences += 1;
            first += usize::from(served_first);
            both += usize::from(served_both);
        }
    }
    assert_eq!((sequences, both, first), (5_460, 0, 4_368));
}

#[path = "fresh_resume_tests.rs"]
pub(crate) mod resume;
#[path = "fresh_twin_tests.rs"]
pub(crate) mod twin;
