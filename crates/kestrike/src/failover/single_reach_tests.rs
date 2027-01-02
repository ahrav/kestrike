use std::cell::{Cell, RefCell};

use super::*;
use crate::bind::{DeviceKind, identity_reach};
use crate::failover::fresh::tests as fresh_fixture;
use crate::failover::record::LocalRecord;
use crate::failover::records::{ATTEMPTS_MAX, CoveragePage, Label, NamedCheckpoint, VolumeState};
use crate::failover::restart::tests as restart_fixture;
use crate::failover::restart::tests::fences;
use crate::storage::gate_fixture::{bounds_with, limits};
use crate::storage::store::sim::{Arm, Asking, MemLog, Shared};
use crate::storage::store_tests::{client, shard};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Plant {
    MintWithoutBump,
    AcceptsUnready,
    ConnectBeforeBump,
    RetainsMarker,
    SkipsHold,
    IgnoresHold,
    IgnoresHoldAndCommittedCheck,
}

thread_local! {
    static PLANTED: Cell<Option<Plant>> = const { Cell::new(None) };
}

pub(crate) fn planted(plant: Plant) -> bool {
    PLANTED.with(Cell::get) == Some(plant)
}

pub(crate) fn with_plant<T>(plant: Plant, f: impl FnOnce() -> T) -> T {
    PLANTED.with(|cell| cell.set(Some(plant)));
    let out = f();
    PLANTED.with(|cell| cell.set(None));
    out
}

pub(crate) fn instance() -> Reach {
    identity_reach(DeviceKind::Nvme, (0x1d0f, 0xcd01))
}

pub(crate) fn execution_bytes() -> Execution {
    execution(b"incarnation-7")
}

pub(crate) fn rerun_execution() -> Execution {
    execution(b"incarnation-8")
}

pub(crate) fn single(record: ShardRecord, reach: Reach) -> ShardRecord {
    ShardRecord {
        reach,
        spare: None,
        standby: None,
        ..record
    }
}

pub(crate) fn first_generation(record: ShardRecord) -> ShardRecord {
    ShardRecord {
        generation: crate::net::ownership::ShardGeneration::new(1).unwrap(),
        ..record
    }
}

type Hook = (&'static str, Box<dyn FnOnce()>);

pub(crate) struct Script {
    pub(crate) log: RefCell<Vec<&'static str>>,
    pub(crate) built: Statement,
    pub(crate) statement: Cell<Statement>,
    pub(crate) mapped: Reach,
    pub(crate) own: Pair,
    pub(crate) stop: Option<&'static str>,
    pub(crate) gone_after_ready: bool,
    pub(crate) hook: RefCell<Option<Hook>>,
    pub(crate) admission: Option<SpdkAttachError>,
}

impl Script {
    pub(crate) fn new(own: Pair) -> Self {
        Self {
            log: RefCell::default(),
            built: Statement::SingleReach,
            statement: Cell::new(Statement::SingleReach),
            mapped: instance(),
            own,
            stop: None,
            gone_after_ready: false,
            hook: RefCell::new(None),
            admission: None,
        }
    }

    pub(crate) fn on(self, at: &'static str, hook: impl FnOnce() + 'static) -> Self {
        *self.hook.borrow_mut() = Some((at, Box::new(hook)));
        self
    }

    fn call(&self, name: &'static str) -> bool {
        self.log.borrow_mut().push(name);
        self.fire(name);
        self.stop != Some(name)
    }

    fn fire(&self, name: &'static str) {
        let due = self
            .hook
            .borrow()
            .as_ref()
            .is_some_and(|(at, _)| *at == name);
        if due {
            let (_, hook) = self.hook.borrow_mut().take().unwrap();
            hook();
        }
    }

    pub(crate) fn calls(&self) -> Vec<&'static str> {
        self.log.borrow().clone()
    }
}

impl Device for Script {
    fn built(&self) -> Statement {
        self.built
    }

    fn admit(&mut self, _: Pair, _: Reach) -> Result<(), Start> {
        self.fire("admit");
        self.admission
            .clone()
            .map_or(Ok(()), |error| Err(Start::Attach(error)))
    }

    fn start(&mut self, _: Reach) -> Result<(), Start> {
        match self.call("start") {
            true => Ok(()),
            false => Err(Start::Driver(Driver::LiveQueues)),
        }
    }

    fn ready(&mut self, own: Pair) -> Result<(Statement, Option<Reach>), Failed> {
        if !self.call("ready") {
            return Err(Failed(None));
        }
        let stated = match (self.statement.get(), own == self.own) {
            (Statement::SingleReach, false) => Statement::Neither,
            (stated, _) => stated,
        };
        if self.gone_after_ready {
            self.statement.set(Statement::Neither);
        }
        let mapped = (stated == Statement::SingleReach).then_some(self.mapped);
        Ok((stated, mapped))
    }

    fn mint(&self, _: &Session, own: Pair, reach: Reach) -> Option<Fenced> {
        let stated = self.call("mint") && self.statement.get() == Statement::SingleReach;
        (stated && own == self.own && reach == self.mapped).then(|| Fenced::assumed_for(own))
    }
}

/// `Locals` models the host-local record and a hold that keeps the whole record it was written with. `hold`, `held`
/// and both release methods compare the supplied record with the stored record over all of `LocalRecord`, and `held`
/// and both release methods compare it with the hold's record too while the hold stands. On either mismatch, `held`
/// returns `Local::Binding` and both release methods return `AdmissionError::Binding`; `hold` returns
/// `AdmissionError::Binding` on a stored-record mismatch. With no stored record, `held` returns `Local::Absent`, and
/// `hold` and both release methods return `AdmissionError::Record`.
#[derive(Default)]
pub(crate) struct Locals {
    pub(crate) record: Option<LocalRecord>,
    pub(crate) fail_persist: bool,
    pub(crate) persists: usize,
    /// The key the last `persist` was handed.
    pub(crate) key: Option<crate::failover::identity::Key>,
    pub(crate) markers: usize,
    standing: RefCell<Option<LocalRecord>>,
    pub(crate) fail_hold: bool,
    pub(crate) fail_release: bool,
    pub(crate) fail_held: bool,
}

impl Locals {
    pub(crate) fn holding(record: LocalRecord, held: bool) -> Self {
        Self {
            standing: RefCell::new(held.then(|| record.clone())),
            record: Some(record),
            ..Self::default()
        }
    }

    pub(crate) fn stands(&self) -> bool {
        self.standing.borrow().is_some()
    }

    pub(crate) fn set_standing(&self, stands: bool) {
        *self.standing.borrow_mut() = self.record.clone().filter(|_| stands);
    }

    fn stored(&self, record: &LocalRecord) -> Result<(), AdmissionError> {
        let stored = self.record.as_ref().ok_or(AdmissionError::Record)?;
        match stored == record {
            true => Ok(()),
            false => Err(AdmissionError::Binding),
        }
    }

    /// `judged` succeeds only when `record` equals the stored record and, for a standing hold, the hold's record, and
    /// returns whether the hold stands.
    fn judged(&self, record: &LocalRecord) -> Result<bool, AdmissionError> {
        self.stored(record)?;
        match self.standing.borrow().as_ref() {
            Some(held) if held != record => Err(AdmissionError::Binding),
            standing => Ok(standing.is_some()),
        }
    }

    fn release(&self, record: &LocalRecord) -> Result<(), AdmissionError> {
        self.judged(record)?;
        if self.fail_release {
            return Err(AdmissionError::UNWRITTEN);
        }
        *self.standing.borrow_mut() = None;
        Ok(())
    }
}

impl LocalSource for Locals {
    fn local(&self) -> Result<LocalRecord, Local> {
        self.record.clone().ok_or(Local::Absent)
    }
}

impl HoldSource for Locals {
    fn held(&self, record: &LocalRecord) -> Result<bool, Local> {
        let stands = self.judged(record).map_err(|error| match error {
            AdmissionError::Binding => Local::Binding,
            _ => Local::Absent,
        })?;
        if self.fail_held {
            return Err(Local::Unreadable);
        }
        Ok(stands)
    }

    fn release_held(&self, record: &LocalRecord) -> Result<(), AdmissionError> {
        self.release(record)
    }
}

impl LocalRecords for Locals {
    fn persist(
        &mut self,
        _: &Holder,
        attempt: u32,
        key: crate::failover::identity::Key,
    ) -> Result<LocalRecord, AdmissionError> {
        self.key = Some(key);
        if attempt > 0 {
            return Err(AdmissionError::AttemptConsumed);
        }
        self.persists += 1;
        self.record.get_or_insert_with(fresh_fixture::local_record);
        if self.fail_persist {
            return Err(AdmissionError::UNWRITTEN);
        }
        Ok(self.record.clone().unwrap())
    }

    fn retain_refusal(&mut self, _: &LocalRecord) -> Result<(), AdmissionError> {
        self.markers += 1;
        Ok(())
    }
}

impl HoldRecords for Locals {
    fn hold(&mut self, record: &LocalRecord) -> Result<(), AdmissionError> {
        self.stored(record)?;
        if self.fail_hold {
            return Err(AdmissionError::UNWRITTEN);
        }
        *self.standing.get_mut() = Some(record.clone());
        Ok(())
    }

    fn release_hold(&mut self, record: &LocalRecord) -> Result<(), AdmissionError> {
        self.release(record)
    }
}

impl HoldSource for restart_fixture::Stored {
    fn held(&self, _: &LocalRecord) -> Result<bool, Local> {
        Ok(false)
    }

    fn release_held(&self, _: &LocalRecord) -> Result<(), AdmissionError> {
        Ok(())
    }
}

impl HoldSource for fresh_fixture::Records {
    fn held(&self, _: &LocalRecord) -> Result<bool, Local> {
        Ok(false)
    }

    fn release_held(&self, _: &LocalRecord) -> Result<(), AdmissionError> {
        Ok(())
    }
}

impl HoldRecords for fresh_fixture::Records {
    fn hold(&mut self, _: &LocalRecord) -> Result<(), AdmissionError> {
        Ok(())
    }

    fn release_hold(&mut self, _: &LocalRecord) -> Result<(), AdmissionError> {
        Ok(())
    }
}

pub(crate) fn restart_for(holder: Holder, reach: Reach) -> Restart<'static> {
    Restart {
        shard: shard(),
        holder,
        reach,
        execution: execution_bytes(),
        peers: &[],
        bounds: bounds_with(limits(), WINDOW_MAX_US, 0),
        intervals: 4,
    }
}

pub(crate) fn fresh_for(reach: Reach) -> Fresh {
    Fresh {
        shard: shard(),
        holder: fresh_fixture::holder(),
        reach,
        execution: execution_bytes(),
        bounds: bounds_with(limits(), WINDOW_MAX_US, 0),
        intervals: 4,
    }
}

fn restart_holder() -> Holder {
    restart_fixture::restart().holder
}

pub(crate) fn created(record: ShardRecord, build: impl FnOnce(ShardRecord) -> Shared) -> Shared {
    let store = build(ShardRecord {
        reach: Reach::Shared,
        label: None,
        binding: None,
        ..record
    });
    crate::failover::takeover::tests::rewrite(&store, |_| record);
    store
}

pub(crate) fn restart_store(record: ShardRecord) -> Shared {
    created(record, |shared| {
        restart_fixture::store(shared, restart_fixture::volume_record())
    })
}

pub(crate) fn fresh_store(record: ShardRecord) -> Shared {
    created(record, |shared| {
        fresh_fixture::store(shared, fresh_fixture::volume_record())
    })
}

fn shard_now(store: &Shared) -> ShardRecord {
    restart_fixture::shard_now(store)
}

fn shard_version(store: &Shared) -> usize {
    store.0.borrow().commit_count(&Key::Shard(shard()))
}

fn restarted(
    store: &Shared,
    script: &mut Script,
) -> Result<(Acquired<Restarted>, Option<Label>), Refused> {
    restart_for(restart_holder(), instance())
        .run(&mut client(store), &restart_fixture::sample(), script)
        .map(|(acquired, read)| (acquired, read.read().value().label))
}

fn activated(
    store: &Shared,
    local: &mut Locals,
    script: &mut Script,
) -> Result<(Acquired<Activated>, Option<Label>), Refused> {
    fresh_for(instance())
        .run(&mut client(store), local, script)
        .map(|(acquired, read)| (acquired, read.read().value().label))
}

fn restart_script() -> Script {
    Script::new(restart_fixture::own())
}

fn fresh_script() -> Script {
    Script::new(fresh_fixture::own())
}

impl Script {
    pub(crate) fn mapping(self, mapped: Reach) -> Self {
        Self { mapped, ..self }
    }
}

pub(crate) fn fenced_under(store: &Shared, session: &Session) -> bool {
    let pages = shard_now(store).pages.get();
    (0..pages).all(|page| {
        client(store)
            .read::<CoveragePage>(Key::Page(shard(), page))
            .is_ok_and(|read| read.value().fence == session.get())
    })
}

fn restart_mints_behind_its_bump() {
    let store = restart_store(single(restart_fixture::shard_record(3), instance()));
    let before = shard_version(&store);
    let seen = store.clone();
    let at_mint = std::rc::Rc::new(Cell::new(0));
    let read = std::rc::Rc::clone(&at_mint);
    let mut script = restart_script().on("mint", move || read.set(shard_now(&seen).attempts));
    let (restarted, label) = restarted(&store, &mut script).expect("the restart reaches FB");
    assert_eq!(script.calls(), ["start", "ready", "mint"]);
    assert_eq!(at_mint.get(), 4, "the bump committed before the mint");
    let after = shard_now(&store);
    assert_eq!(after.attempts, 4, "the bump raised E once");
    assert_eq!(shard_version(&store), before + 1, "one shard write");
    assert_eq!(
        after.binding,
        Some(TenureBinding {
            instance: restart_holder().instance,
            execution: execution_bytes(),
        }),
        "the committed bump holds the caller's binding"
    );
    assert_eq!(restarted.session().target(), Target::of(&after));
    assert_eq!(label, None);
    assert!(fenced_under(&store, restarted.session()));
    assert_eq!(restarted.fenced().own(), restart_fixture::own());
}

fn fresh_bumps_before_its_connect() {
    let store = fresh_store(single(fresh_fixture::shard_record(0), instance()));
    let mut local = Locals::default();
    let seen = store.clone();
    let at_start = std::rc::Rc::new(Cell::new(0));
    let read = std::rc::Rc::clone(&at_start);
    let mut script = fresh_script().on("start", move || read.set(shard_now(&seen).attempts));
    let (activated, label) = activated(&store, &mut local, &mut script).expect("activates");
    assert_eq!(at_start.get(), 1, "the bump committed before the connect");
    assert_eq!(script.calls(), ["start", "ready", "mint"]);
    assert_eq!(local.persists, 1);
    assert_eq!(local.markers, 0, "no retention marker");
    assert!(
        !local.stands(),
        "the hold is released behind the confirming write"
    );
    assert_eq!(label, None);
    assert_eq!(
        shard_now(&store).binding.map(|binding| binding.execution),
        Some(execution_bytes())
    );
    assert!(fenced_under(&store, activated.session()));
    let volume = client(&store)
        .read::<VolumeRecord>(Key::Volume(fresh_fixture::holder().volume))
        .unwrap();
    assert_eq!(
        volume.value().enrolled(fresh_fixture::holder().host),
        Some(fresh_fixture::own()),
        "the pair is enrolled"
    );
    assert_eq!(
        activated.layout(),
        volume.value().layout,
        "the capability carries the enrolled volume record's layout to the attach"
    );
}

#[test]
fn a_single_reach_fresh_activation_carries_a_volume_records_layout_that_differs_from_the_fixtures()
{
    use crate::failover::records::Layout;
    let stored = Layout {
        units: 96,
        slots: 4,
        slot_units: 4,
        entries: 100,
    };
    assert_eq!(stored.check_floor(), Ok(()), "premise: a valid layout");
    let fixture = fresh_fixture::volume_record().layout;
    assert!(
        (stored.units != fixture.units && stored.slots != fixture.slots)
            && (stored.slot_units != fixture.slot_units && stored.entries != fixture.entries),
        "premise: {fixture:?} differs in every field"
    );
    let volume = VolumeRecord {
        layout: stored,
        ..fresh_fixture::volume_record()
    };
    let record = single(fresh_fixture::shard_record(0), instance());
    let store = created(record, |shared| fresh_fixture::store(shared, volume));
    let mut local = Locals::default();
    let (activated, _) = activated(&store, &mut local, &mut fresh_script()).expect("activates");
    assert_eq!(
        activated.layout(),
        stored,
        "the capability carries the stored layout"
    );
}

#[test]
fn a_cut_creation_s_shard_is_created_under_a_new_volume_name_and_its_fresh_start_activates() {
    use crate::failover::reconcile::{ReconcileError, Reconciler};
    use crate::failover::records::{ERA, VolumeId};
    use crate::storage::store::sim::{AsProvisioner, MemLog};
    for reach in [Reach::Instance, Reach::Attached] {
        let store = Shared::new();
        let record = ShardRecord {
            generation: crate::net::ownership::ShardGeneration::new(1).unwrap(),
            ..single(fresh_fixture::shard_record(0), reach)
        };
        let cut = ShardRecord {
            active: VolumeId::new("vol-0dead").unwrap(),
            ..record
        };
        let act = |record| {
            let principal = AsProvisioner(store.clone());
            let client = Client::open(principal, MemLog::default()).unwrap();
            let layout = fresh_fixture::volume_record().layout;
            Reconciler::new(client).create_first(
                record,
                layout,
                ERA,
                Some(fresh_fixture::holder().instance),
            )
        };
        let stored = || store.0.borrow().current(&Key::Volume(cut.active)).cloned();
        for arm in [Arm::Pass, Arm::Pass, Arm::Unavailable] {
            store.schedule(arm);
        }
        let stopped = act(cut).map(drop);
        let left = stored();
        let rerun = act(cut).map(drop);
        let renamed = act(record).map(|read| *read.value());
        let (mut local, mut script) = (Locals::default(), fresh_script().mapping(reach));
        let started = fresh_for(reach).run(&mut client(&store), &mut local, &mut script);

        let unavailable = ReconcileError::Store(StoreError::Unavailable);
        assert_eq!(stopped, Err(unavailable), "{reach:?}: the cut");
        assert_eq!(
            (rerun, renamed),
            (Err(ReconcileError::VolumeRecorded(cut.active)), Ok(record)),
            "{reach:?}: the rerun, then the act under the new name"
        );
        assert!(started.is_ok(), "{reach:?}: {:?}", started.err());
        assert_eq!(shard_now(&store).attempts, 1, "{reach:?}");
        assert!(
            left.is_some(),
            "{reach:?}: the cut left the volume's record"
        );
        assert_eq!(stored(), left, "{reach:?}: the left record keeps its bytes");
    }
}

pub(crate) fn reaches() -> [Reach; 3] {
    [
        instance(),
        identity_reach(DeviceKind::Hdd, (0x1d0f, 0xcd02)),
        identity_reach(DeviceKind::Hdd, (0x1d0f, 0x8061)),
    ]
}

#[derive(Clone)]
struct FailingPage(Shared, u16);

impl Store for FailingPage {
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
        match *key == Key::Page(shard(), self.1) {
            true => crate::storage::store::Outcome::Unknown,
            false => self.0.write(key, write),
        }
    }

    fn namespace(&self) -> crate::failover::records::Namespace {
        self.0.namespace()
    }

    fn request_us(&self) -> Option<u64> {
        self.0.request_us()
    }
}

fn failing_page(store: &Shared) -> Client<FailingPage, crate::storage::store::sim::MemLog> {
    Client::open(FailingPage(store.clone(), 1), Default::default()).unwrap()
}

fn page_fence(store: &Shared, page: u16) -> u64 {
    client(store)
        .read::<CoveragePage>(Key::Page(shard(), page))
        .unwrap()
        .value()
        .fence
}

/// The stopped attempt's fence stands on page 0 and page 1 keeps the fence it held before the run.
fn assert_partial_fence(store: &Shared, refused: &Refused, seeded: u64) {
    let target = refused
        .recovery
        .expect("a coverage refusal names its session");
    let read = target
        .attempts
        .checked_sub(1)
        .expect("the stopped attempt bumped");
    let stopped = crate::storage::session_at(target.generation.get(), read).get();
    assert_eq!(
        page_fence(store, 0),
        stopped,
        "page 0 holds the stopped fence"
    );
    assert_eq!(page_fence(store, 1), seeded, "page 1 keeps its fence");
}

/// Whether the hold of `local`'s own record stands.
fn hold_of(local: &impl HoldSource) -> Result<bool, Local> {
    local.held(&local.local()?)
}

fn reruns(refused: &Refused, role: crate::host::Role) -> bool {
    !crate::host::recover::single_exit(refused, role).0.parks()
}

fn bound_by(holder: &Holder, execution: Execution) -> Option<TenureBinding> {
    Some(TenureBinding {
        instance: holder.instance,
        execution,
    })
}

#[derive(Debug, Clone, Copy)]
enum RestartCrash {
    Local,
    Connect,
    Ready,
    Bump(Arm),
    Mint,
    PartialFence,
    Release,
}

/// Each row runs with the hold absent and standing. The hold stands behind a stop ahead of the acknowledged bump,
/// and the rerun, whose record names nothing, releases it behind its own bump.
fn restart_crash_table(reach: Reach, held: bool) {
    let rows = [
        RestartCrash::Local,
        RestartCrash::Connect,
        RestartCrash::Ready,
        RestartCrash::Bump(Arm::Unavailable),
        RestartCrash::Bump(Arm::Timeout { commit: false }),
        RestartCrash::Bump(Arm::Timeout { commit: true }),
        RestartCrash::Bump(Arm::Failure { commit: true }),
        RestartCrash::Bump(Arm::Delay),
        RestartCrash::Bump(Arm::Hold),
        RestartCrash::Mint,
        RestartCrash::PartialFence,
        RestartCrash::Release,
    ];
    let n = 3;
    let holder = restart_holder();
    for row in rows {
        // A restart with no hold runs no release, so the release's row needs one.
        if matches!(row, RestartCrash::Release) && !held {
            continue;
        }
        let store = restart_store(single(restart_fixture::shard_record(n), reach));
        let seeded = page_fence(&store, 1);
        let mut script = restart_script().mapping(reach);
        let sequence = restart_for(holder, reach);
        let mut sample = Locals::holding(restart_fixture::sample().0.unwrap(), held);
        sample.fail_release = matches!(row, RestartCrash::Release);
        let first = match row {
            RestartCrash::Local => sequence.run(
                &mut client(&store),
                &restart_fixture::Stored(Err(Local::Unreadable)),
                &mut script,
            ),
            RestartCrash::Connect | RestartCrash::Ready | RestartCrash::Mint => {
                script.stop = Some(match row {
                    RestartCrash::Connect => "start",
                    RestartCrash::Ready => "ready",
                    _ => "mint",
                });
                sequence.run(&mut client(&store), &sample, &mut script)
            }
            RestartCrash::Bump(arm) => {
                store.schedule(Arm::Pass);
                store.schedule(Arm::Pass);
                store.schedule(arm);
                sequence.run(&mut client(&store), &sample, &mut script)
            }
            RestartCrash::PartialFence => {
                sequence.run(&mut failing_page(&store), &sample, &mut script)
            }
            RestartCrash::Release => sequence.run(&mut client(&store), &sample, &mut script),
        };
        let refused = first.map(drop).expect_err("the crash ends the run");
        sample.fail_release = false;
        let check_matches = match row {
            RestartCrash::Local => refused.check == SingleReachCheck::Local(Local::Unreadable),
            RestartCrash::Connect => refused.check == SingleReachCheck::Driver(Driver::LiveQueues),
            RestartCrash::Ready => refused.check == SingleReachCheck::Ready(Failed(None)),
            RestartCrash::Bump(_) => refused.check == SingleReachCheck::Bump(StoreError::Unknown),
            RestartCrash::Mint => refused.check == SingleReachCheck::Mint,
            RestartCrash::PartialFence => {
                refused.check == SingleReachCheck::Coverage(FenceRefused::Unresolved { page: 1 })
            }
            RestartCrash::Release => {
                refused.check == SingleReachCheck::Release(AdmissionError::UNWRITTEN)
            }
        };
        if matches!(row, RestartCrash::Release) {
            assert_eq!(
                crate::host::recover::single_exit(&refused, crate::host::Role::Restart).0,
                crate::host::Exit::Held {
                    recovery: Target::of(&shard_now(&store))
                },
                "a failed release holds behind its own acknowledged bump"
            );
            assert_eq!(page_fence(&store, 1), seeded, "no page is fenced");
        }
        assert_eq!(
            sample.stands(),
            held && !matches!(row, RestartCrash::Mint | RestartCrash::PartialFence),
            "{row:?}: the hold stands until the release behind the acknowledged bump"
        );
        if matches!(row, RestartCrash::PartialFence) {
            assert_partial_fence(&store, &refused, seeded);
        }
        assert!(
            check_matches,
            "{row:?}: the run stopped at its step: {refused:?}"
        );
        assert!(
            reruns(&refused, crate::host::Role::Restart),
            "{row:?}: the incarnation ends with no operator"
        );
        let committed = shard_now(&store).attempts - n;
        let expected = match row {
            RestartCrash::Local | RestartCrash::Connect | RestartCrash::Ready => 0,
            RestartCrash::Bump(Arm::Timeout { commit } | Arm::Failure { commit }) => {
                u32::from(commit)
            }
            RestartCrash::Bump(Arm::Delay) => 1,
            RestartCrash::Bump(_) => 0,
            RestartCrash::Mint | RestartCrash::PartialFence | RestartCrash::Release => 1,
        };
        assert_eq!(committed, expected, "{row:?}: E after the crash");
        assert_eq!(
            shard_now(&store).binding,
            (committed == 1)
                .then(|| bound_by(&holder, execution_bytes()))
                .flatten(),
            "{row:?}: a committed bump holds the stopped run's binding"
        );
        let minted = matches!(row, RestartCrash::Mint | RestartCrash::PartialFence);
        assert_eq!(
            script.calls().contains(&"mint"),
            minted,
            "{row:?}: a mint call only behind the acknowledged bump"
        );
        let read = shard_now(&store);
        let mut rerun = restart_script().mapping(reach);
        let again = Restart {
            execution: rerun_execution(),
            ..sequence
        };
        let (restarted, _) = again
            .run(&mut client(&store), &sample, &mut rerun)
            .expect("the rerun reaches FB");
        if matches!(row, RestartCrash::Bump(Arm::Hold)) {
            let released = store.release();
            assert!(
                matches!(
                    released.as_slice(),
                    [crate::storage::store::Outcome::NotCommitted(
                        Refusal::Condition
                    )]
                ),
                "{row:?}: the one held bump loses its version condition to the rerun's: {released:?}"
            );
        }
        assert_eq!(
            restarted.session().target().attempts,
            read.attempts + 1,
            "{row:?}: the rerun bumps from the E it reads"
        );
        assert_eq!(
            Target::of(&shard_now(&store)),
            restarted.session().target(),
            "{row:?}: the rerun's own bump committed"
        );
        assert_eq!(
            shard_now(&store).binding,
            bound_by(&holder, rerun_execution()),
            "{row:?}: the rerun's bump records the rerun's execution"
        );
        assert!(
            fenced_under(&store, restarted.session()),
            "{row:?}: the rerun fences every page under its own session"
        );
        assert!(
            !sample.stands(),
            "{row:?}: the rerun releases the hold behind its own bump"
        );
    }
}

#[test]
fn the_restart_crash_table_reaches_fb_again_from_the_e_it_reads() {
    for reach in reaches() {
        for held in [false, true] {
            restart_crash_table(reach, held);
        }
    }
}

/// A record of `attempts` that names a checkpoint a session of `epoch` captured, which the restart's predicate
/// admits for every even `epoch` in `2..=2 * attempts`.
fn naming(attempts: u32, epoch: u32) -> ShardRecord {
    let base = single(restart_fixture::shard_record(attempts), instance());
    ShardRecord {
        checkpoint: Some(NamedCheckpoint {
            slot: 1,
            session: crate::net::ownership::session_of(base.generation.get() as u32, epoch),
            capture: 1,
            units: 2,
        }),
        cut: 5,
        ..base
    }
}

/// While the hold stands no tenure of the attachment has confirmed a record that names nothing, so a restart at any
/// `E` refuses a name of any epoch before its connect. The same record with the hold released is the warm source.
#[test]
fn single_reach_check_unconfirmed_on_a_raced_name_under_the_hold() {
    use crate::failover::report::{RecoveryNext, RecoveryRefusal};
    use crate::host::{Exit, Refusal as HostRefusal, Role};
    let record = restart_fixture::sample().0.unwrap();
    for (attempts, epoch) in [(1, 2), (2, 2), (2, 4)] {
        let store = restart_store(naming(attempts, epoch));
        let (before, version) = (shard_now(&store), shard_version(&store));
        let fenced = fences(&store);
        let local = Locals::holding(record.clone(), true);
        let (refused, calls) = restart_refuses(&store, &local);
        assert_eq!(
            refused.check,
            SingleReachCheck::Unconfirmed,
            "E = {attempts}, a name of epoch {epoch}"
        );
        assert!(calls.is_empty(), "no device call: {calls:?}");
        assert_eq!(
            (shard_now(&store), shard_version(&store)),
            (before, version),
            "no bump"
        );
        assert_eq!(fences(&store), fenced, "every page keeps its fence");
        assert!(local.stands(), "the refusal leaves the hold");
        let (exit, report) = crate::host::recover::single_exit(&refused, Role::Restart);
        assert_eq!(
            exit,
            Exit::Refused(HostRefusal::SingleReach(SingleReachCheck::Unconfirmed)),
            "the incarnation parks"
        );
        let named = Refused {
            check: SingleReachCheck::Named,
            recovery: refused.recovery,
        };
        assert_eq!(
            report,
            Some(RecoveryRefusal::of_single_reach(&named, RecoveryNext::Stop)),
            "the report reads the named label and no next start"
        );
        let mut released = Locals::holding(record.clone(), false);
        released.fail_release = true;
        let (restarted, _) = restart_for(restart_holder(), instance())
            .run(&mut client(&store), &released, &mut restart_script())
            .expect("the name a served tenure published opens");
        assert!(
            restarted.warm().is_some(),
            "warm on the record's name, with no release behind a record that names one"
        );
        assert_eq!(shard_now(&store).attempts, attempts + 1);
    }
}

#[test]
fn a_restart_under_the_hold_whose_bump_committed_a_named_record_refuses_unconfirmed_and_mints_nothing()
 {
    committed_name_under_the_hold(Plant::IgnoresHold);
}

#[test]
#[should_panic(expected = "a bump of a named record under the hold returns no tenure")]
fn negative_control_a_restart_that_skips_the_check_of_its_committed_record_under_the_hold() {
    committed_name_under_the_hold(Plant::IgnoresHoldAndCommittedCheck);
}

/// `IgnoresHold` lets a restart under the hold bump a record that names a checkpoint, so the run reaches the check of
/// its committed record. `IgnoresHoldAndCommittedCheck` lets the bump proceed when `record.checkpoint` is `Some` and
/// makes `committed_names` return `false`.
fn committed_name_under_the_hold(plant: Plant) {
    use crate::host::{Exit, Refusal as HostRefusal, Role};
    let store = restart_store(naming(1, 2));
    let fenced = fences(&store);
    let local = Locals::holding(restart_fixture::sample().0.unwrap(), true);
    let mut script = restart_script();
    let run = with_plant(plant, || {
        restart_for(restart_holder(), instance())
            .run(&mut client(&store), &local, &mut script)
            .map(drop)
    });
    let calls = script.calls();
    assert!(
        calls.starts_with(&["start", "ready"]),
        "the restart connects and its ready wait passes: {calls:?}"
    );
    assert_eq!(shard_now(&store).attempts, 2, "the bump committed");
    let refused = run.expect_err("a bump of a named record under the hold returns no tenure");
    assert_eq!(calls, ["start", "ready"], "no mint behind the ready wait");
    assert_eq!(refused.check, SingleReachCheck::Unconfirmed);
    assert_eq!(
        refused.recovery,
        Some(Target::of(&shard_now(&store))),
        "the refusal names the bumped tenure"
    );
    assert_eq!(fences(&store), fenced, "every page keeps its fence");
    assert!(local.stands(), "the hold stands");
    assert_eq!(
        crate::host::recover::single_exit(&refused, Role::Restart).0,
        Exit::Refused(HostRefusal::SingleReach(SingleReachCheck::Unconfirmed)),
        "the incarnation parks"
    );
}

/// A hold whose presence cannot be read is no absent hold: the restart over a named record ends `Local(Unreadable)`
/// before its connect, and the next incarnation reads its role again.
#[test]
fn a_restart_whose_read_of_the_hold_fails_refuses_unreadable_before_its_connect() {
    use crate::host::{Exit, Rerun, Role};
    let store = restart_store(naming(1, 2));
    let (before, version) = (shard_now(&store), shard_version(&store));
    let mut local = Locals::holding(restart_fixture::sample().0.unwrap(), false);
    local.fail_held = true;
    let (refused, calls) = restart_refuses(&store, &local);
    assert_eq!(refused.check, SingleReachCheck::Local(Local::Unreadable));
    assert!(calls.is_empty(), "no device call: {calls:?}");
    assert_eq!(
        (shard_now(&store), shard_version(&store)),
        (before, version),
        "no bump"
    );
    assert_eq!(
        crate::host::recover::single_exit(&refused, Role::Restart).0,
        Exit::Rerun(Rerun::Records)
    );

    // The read stands at the local-record step for every record: a record that names nothing refuses there too,
    // with E unchanged and no attempt spent.
    let empty = restart_store(single(restart_fixture::shard_record(1), instance()));
    let version = shard_version(&empty);
    let (refused, calls) = restart_refuses(&empty, &local);
    assert_eq!(refused.check, SingleReachCheck::Local(Local::Unreadable));
    assert!(calls.is_empty(), "no device call: {calls:?}");
    assert_eq!(shard_version(&empty), version, "no bump");

    lands(&empty, Lands::Suffix);
    local.set_standing(true);
    let before = (shard_now(&empty), shard_version(&empty));
    assert!(before.0.checkpoint.is_none() && !before.0.ancestry.as_slice().is_empty());
    let (refused, calls) = restart_refuses(&empty, &local);
    assert_eq!(
        refused.check,
        SingleReachCheck::SuffixOnly,
        "ancestry alone refuses ahead of the hold's read, which fails"
    );
    assert!(calls.is_empty(), "no device call: {calls:?}");
    assert_eq!(
        (shard_now(&empty), shard_version(&empty)),
        before,
        "no bump"
    );
    assert!(local.stands(), "the hold stays as it stood");
    assert_eq!(
        crate::host::recover::single_exit(&refused, Role::Restart).0,
        Exit::Refused(crate::host::Refusal::SingleReach(
            SingleReachCheck::SuffixOnly
        ))
    );
    let other = crate::failover::assignment_tests::other_record();
    assert_eq!(
        local.held(&other),
        Err(Local::Binding),
        "another binding refuses ahead of the failed probe"
    );
    let unstored = Locals {
        fail_held: true,
        ..Locals::default()
    };
    assert_eq!(
        unstored.held(&restart_fixture::sample().0.unwrap()),
        Err(Local::Absent),
        "a missing stored record refuses ahead of the failed probe"
    );

    // The read stands behind the `Named` refusal: a name the predicate refuses ends `Named` whatever the hold
    // reads, a failed read and a standing hold alike.
    let impossible = restart_store(naming(1, 4));
    for local in [
        local,
        Locals::holding(restart_fixture::sample().0.unwrap(), true),
    ] {
        let (refused, calls) = restart_refuses(&impossible, &local);
        assert_eq!(refused.check, SingleReachCheck::Named);
        assert!(calls.is_empty());
    }
}

#[test]
fn single_reach_check_hold_on_a_failed_hold_write() {
    use crate::host::{Exit, Rerun, Role};
    let store = fresh_store(single(fresh_fixture::shard_record(0), instance()));
    let volume = |store: &Shared| {
        client(store)
            .read::<VolumeRecord>(Key::Volume(fresh_fixture::holder().volume))
            .unwrap()
            .value()
            .clone()
    };
    let (shard, enrolled) = (shard_now(&store), volume(&store));
    let mut local = Locals {
        fail_hold: true,
        ..Locals::default()
    };
    let mut script = fresh_script();
    let refused = fresh_refuses(&store, &mut local, &mut script);
    assert_eq!(
        refused.check,
        SingleReachCheck::Hold(AdmissionError::UNWRITTEN)
    );
    assert!(script.calls().is_empty(), "no device call");
    assert_eq!(shard_now(&store), shard, "E stays 0");
    assert_eq!(volume(&store), enrolled, "no enrollment write");
    assert_eq!(
        (local.persists, local.record.is_some(), local.stands()),
        (1, true, false),
        "the host-local record stays and no hold stands"
    );
    assert_eq!(
        crate::host::recover::single_exit(&refused, Role::Fresh).0,
        Exit::Rerun(Rerun::Unactivated)
    );
    local.fail_hold = false;
    activated(&store, &mut local, &mut fresh_script()).expect("the rerun activates");
    assert!(!local.stands());
}

/// A failed release ends each sequence behind its own acknowledged write with no page fenced and no fencing value
/// returned, and the hold as the release left it.
#[test]
fn single_reach_check_release_on_a_failed_release() {
    use crate::failover::report::{RecoveryNext, RecoveryRefusal};
    use crate::host::{Exit, Rerun, Role};
    let failed = SingleReachCheck::Release(AdmissionError::UNWRITTEN);
    let store = fresh_store(single(fresh_fixture::shard_record(0), instance()));
    let fenced = fences(&store);
    let (initial, version) = (shard_now(&store), shard_version(&store));
    let mut local = Locals {
        fail_release: true,
        ..Locals::default()
    };
    let mut script = fresh_script();
    let refused = fresh_refuses(&store, &mut local, &mut script);
    assert_eq!(refused.check, failed);
    assert_eq!(
        shard_version(&store),
        version + 2,
        "the bump and the confirming write committed ahead of the failed release"
    );
    assert_eq!(
        shard_now(&store),
        ShardRecord {
            attempts: 1,
            binding: bound_by(&fresh_fixture::holder(), execution_bytes()),
            ..initial
        },
        "the record the confirming write committed is the bumped record"
    );
    assert_eq!(fences(&store), fenced, "no page is fenced");
    assert!(local.stands(), "the hold stands");
    let (exit, report) = crate::host::recover::single_exit(&refused, Role::Fresh);
    assert_eq!(exit, Exit::Rerun(Rerun::Unactivated));
    assert_eq!(
        report,
        Some(RecoveryRefusal::of_single_reach(
            &refused,
            RecoveryNext::Restart
        )),
        "the next incarnation runs the restart at E = 1"
    );

    let store = restart_store(single(restart_fixture::shard_record(3), instance()));
    let fenced = fences(&store);
    let mut local = Locals::holding(restart_fixture::sample().0.unwrap(), true);
    local.fail_release = true;
    let (refused, calls) = restart_refuses(&store, &local);
    assert_eq!(refused.check, failed);
    assert_eq!(calls, ["start", "ready"], "no mint behind a failed release");
    assert_eq!(shard_now(&store).attempts, 4, "behind its own bump");
    assert_eq!(fences(&store), fenced, "no page is fenced");
    assert!(local.stands(), "the hold stands");
    let (exit, report) = crate::host::recover::single_exit(&refused, Role::Restart);
    assert_eq!(
        exit,
        Exit::Held {
            recovery: Target::of(&shard_now(&store))
        }
    );
    assert_eq!(
        report,
        Some(RecoveryRefusal::of_single_reach(
            &refused,
            RecoveryNext::Hold
        ))
    );

    let store = restart_store(single(restart_fixture::shard_record(3), instance()));
    let mut local = Locals::holding(restart_fixture::sample().0.unwrap(), false);
    local.fail_release = true;
    let mut script = restart_script();
    let cold = restart_for(restart_holder(), instance())
        .run(&mut client(&store), &local, &mut script)
        .map(drop);
    assert_eq!(
        cold.map_err(|refused| refused.check),
        Ok(()),
        "a restart that read the hold as absent runs no release"
    );
    assert_eq!(shard_now(&store).attempts, 4);
}

/// `Locals` compares the whole `LocalRecord`, host ID and key epoch included, with its stored record and with the
/// record its hold was written with.
#[test]
fn the_host_local_double_refuses_a_read_or_release_of_another_record_than_its_hold_s() {
    use crate::failover::identity::{Epoch, Key as Reservation};
    let written = restart_fixture::sample().0.unwrap();
    let (binding, pair) = (written.binding().clone(), written.pair());
    let host = LocalRecord::fresh(binding.clone(), pair.key, || Some([0x77; 16])).unwrap();
    let epoch = Epoch::new(pair.key.epoch().get() + 1).unwrap();
    let key = Reservation::new(epoch, pair.key.incarnation());
    let epoch = LocalRecord::fresh(binding, key, || Some(pair.exhid.bytes())).unwrap();
    for other in [host, epoch] {
        assert_ne!(other, written);
        let mut unheld = Locals::holding(written.clone(), false);
        assert_eq!(unheld.held(&other), Err(Local::Binding));
        assert_eq!(unheld.release_held(&other), Err(AdmissionError::Binding));
        assert_eq!(unheld.release_hold(&other), Err(AdmissionError::Binding));
        assert_eq!(unheld.hold(&other), Err(AdmissionError::Binding));
        assert!(!unheld.stands(), "no hold is written for another record");

        let mut local = Locals::holding(written.clone(), true);
        local.record = Some(other.clone());
        assert_eq!(local.held(&other), Err(Local::Binding));
        assert_eq!(local.release_held(&other), Err(AdmissionError::Binding));
        assert_eq!(local.release_hold(&other), Err(AdmissionError::Binding));
        assert_eq!(local.held(&written), Err(Local::Binding));
        assert_eq!(local.release_held(&written), Err(AdmissionError::Binding));
        assert_eq!(local.release_hold(&written), Err(AdmissionError::Binding));
        assert_eq!(
            local.standing.borrow().as_ref(),
            Some(&written),
            "the hold keeps the record it was written with"
        );
    }
}

/// The release's rule reads a record that names nothing: a checkpoint, ancestry or both keep the hold. The codec
/// refuses a suffix at `E = 0`, so the fresh sequence's own confirmed record reaches the rule with ancestry only
/// from a store that returns one, and the rule is read here on values.
#[test]
fn a_record_names_nothing_only_without_a_checkpoint_and_without_ancestry() {
    use crate::failover::records::{Ancestry, Suffix};
    let base = single(restart_fixture::shard_record(1), instance());
    let named = naming(1, 2);
    let suffix = Suffix {
        session: named.checkpoint.unwrap().session,
        start: 0,
        certified: 3,
        end: 3,
    };
    let ancestry = Ancestry::new(&[suffix]).unwrap();
    let suffixed = ShardRecord { ancestry, ..base };
    let both = ShardRecord { ancestry, ..named };
    assert_eq!(
        [base, named, suffixed, both].map(|record| names_nothing(&record)),
        [true, false, false, false]
    );
}

#[derive(Debug, Clone, Copy)]
enum FreshCrash {
    Persist,
    Enroll(Arm),
    Bump(Arm),
    Connect,
    Confirm(Arm),
    PartialFence,
    Hold,
    Release,
    Named,
}

/// What another writer puts into the shard record between a stop and the next start.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Lands {
    Nothing,
    Checkpoint,
    Suffix,
    Both,
}

const LANDS: [Lands; 4] = [
    Lands::Nothing,
    Lands::Checkpoint,
    Lands::Suffix,
    Lands::Both,
];

/// Names in the shard record a checkpoint or a suffix of the session its attempt counter gives, by another client.
fn lands(store: &Shared, landed: Lands) {
    use crate::failover::records::{Ancestry, Suffix};
    let mut other = client(store);
    let read = other.read::<ShardRecord>(Key::Shard(shard())).unwrap();
    let held = *read.value();
    let session =
        crate::net::ownership::session_of(held.generation.get() as u32, 2 * held.attempts);
    let checkpoint = NamedCheckpoint {
        slot: 1,
        session,
        capture: 1,
        units: 2,
    };
    let ancestry = Ancestry::new(&[Suffix {
        session,
        start: 0,
        certified: 3,
        end: 3,
    }])
    .unwrap();
    let next = match landed {
        Lands::Nothing => return,
        Lands::Checkpoint => ShardRecord {
            checkpoint: Some(checkpoint),
            cut: 5,
            ..held
        },
        Lands::Suffix => ShardRecord { ancestry, ..held },
        Lands::Both => ShardRecord {
            checkpoint: Some(checkpoint),
            ancestry,
            ..held
        },
    };
    if landed == Lands::Suffix {
        assert!(matches!(
            other.replace(&read, next),
            Err(crate::storage::store::StoreError::Successor(
                crate::failover::records::SuccessorRule::Ancestry
            ))
        ));
        return crate::storage::store_tests::overwrite(store, &read, &next);
    }
    other.replace(&read, next).unwrap();
}

/// `E` behind the stop of `row`.
fn fresh_e_behind(row: FreshCrash) -> u32 {
    match row {
        FreshCrash::Persist | FreshCrash::Enroll(_) | FreshCrash::Hold => 0,
        FreshCrash::Bump(Arm::Timeout { commit }) => u32::from(commit),
        FreshCrash::Bump(Arm::Delay) => 1,
        FreshCrash::Bump(_) => 0,
        FreshCrash::Connect
        | FreshCrash::Confirm(_)
        | FreshCrash::PartialFence
        | FreshCrash::Release
        | FreshCrash::Named => 1,
    }
}

/// Whether the hold stands behind the stop of `row`: from its write, behind the host-local record's, to its release,
/// behind the acknowledged confirming write.
fn hold_behind(row: FreshCrash) -> bool {
    match row {
        FreshCrash::Persist | FreshCrash::Hold | FreshCrash::PartialFence => false,
        FreshCrash::Enroll(_)
        | FreshCrash::Bump(_)
        | FreshCrash::Connect
        | FreshCrash::Confirm(_)
        | FreshCrash::Release
        | FreshCrash::Named => true,
    }
}

/// Whether the next start refuses under the hold and leaves it standing: a restart at `E = 1` whose record names a
/// checkpoint or ancestry that no tenure of the attachment judged.
fn hold_stays(row: FreshCrash, landed: Lands) -> bool {
    let named = landed != Lands::Nothing || matches!(row, FreshCrash::Named);
    named && fresh_e_behind(row) == 1 && hold_behind(row)
}

/// The rows and landings the table runs: a name lands only behind a bump, and the `Named` row brings its own.
fn fresh_cases() -> impl Iterator<Item = (FreshCrash, Lands)> {
    FRESH_ROWS
        .into_iter()
        .flat_map(|row| LANDS.map(|landed| (row, landed)))
        .filter(|(row, landed)| {
            *landed == Lands::Nothing
                || (fresh_e_behind(*row) == 1 && !matches!(row, FreshCrash::Named))
        })
}

const FRESH_ROWS: [FreshCrash; 16] = [
    FreshCrash::Persist,
    FreshCrash::Enroll(Arm::Timeout { commit: false }),
    FreshCrash::Enroll(Arm::Timeout { commit: true }),
    FreshCrash::Bump(Arm::Timeout { commit: false }),
    FreshCrash::Bump(Arm::Timeout { commit: true }),
    FreshCrash::Bump(Arm::Hold),
    FreshCrash::Bump(Arm::Delay),
    FreshCrash::Connect,
    FreshCrash::Confirm(Arm::Unavailable),
    FreshCrash::Confirm(Arm::Timeout { commit: false }),
    FreshCrash::Confirm(Arm::Timeout { commit: true }),
    FreshCrash::PartialFence,
    FreshCrash::Bump(Arm::Unavailable),
    FreshCrash::Hold,
    FreshCrash::Release,
    FreshCrash::Named,
];

/// The second return value is true when `refused.check` matches the check expected for `row`.
fn fresh_stop<L: HoldRecords>(
    store: &Shared,
    reach: Reach,
    row: FreshCrash,
    local: &mut L,
) -> (Refused, bool) {
    let passes = match row {
        FreshCrash::Persist
        | FreshCrash::Connect
        | FreshCrash::PartialFence
        | FreshCrash::Hold
        | FreshCrash::Release
        | FreshCrash::Named => 0,
        FreshCrash::Enroll(_) => 2,
        FreshCrash::Bump(_) => 3,
        FreshCrash::Confirm(_) => 4,
    };
    let seeded = page_fence(store, 1);
    let version = shard_version(store);
    for _ in 0..passes {
        store.schedule(Arm::Pass);
    }
    let mut script = fresh_script().mapping(reach);
    match row {
        FreshCrash::Enroll(arm) | FreshCrash::Bump(arm) | FreshCrash::Confirm(arm) => {
            store.schedule(arm)
        }
        FreshCrash::Connect => script.stop = Some("start"),
        FreshCrash::Named => {
            let writer = store.clone();
            script = script.on("mint", move || lands(&writer, Lands::Checkpoint));
        }
        FreshCrash::Persist | FreshCrash::PartialFence | FreshCrash::Hold | FreshCrash::Release => {
        }
    }
    let sequence = fresh_for(reach);
    let first = match row {
        FreshCrash::PartialFence => sequence.run(&mut failing_page(store), local, &mut script),
        _ => sequence.run(&mut client(store), local, &mut script),
    };
    let refused = first.map(drop).expect_err("the crash ends the run");
    let unknown = |check: &SingleReachCheck| match row {
        FreshCrash::Enroll(_) => *check == SingleReachCheck::EnrollWrite(StoreError::Unknown),
        _ => *check == SingleReachCheck::Bump(StoreError::Unknown),
    };
    let matches = match row {
        FreshCrash::Persist => {
            refused.check == SingleReachCheck::Persist(AdmissionError::UNWRITTEN)
        }
        FreshCrash::Enroll(_) | FreshCrash::Bump(_) => unknown(&refused.check),
        FreshCrash::Connect => refused.check == SingleReachCheck::Driver(Driver::LiveQueues),
        FreshCrash::Confirm(_) => refused.check == SingleReachCheck::Confirm(StoreError::Unknown),
        FreshCrash::PartialFence => {
            refused.check == SingleReachCheck::Coverage(FenceRefused::Unresolved { page: 1 })
        }
        FreshCrash::Hold => matches!(
            refused.check,
            SingleReachCheck::Hold(AdmissionError::DurableWrite(_))
        ),
        FreshCrash::Release => matches!(
            refused.check,
            SingleReachCheck::Release(AdmissionError::DurableWrite(_))
        ),
        FreshCrash::Named => refused.check == SingleReachCheck::Named,
    };
    if matches!(row, FreshCrash::PartialFence) {
        assert_partial_fence(store, &refused, seeded);
    }
    if matches!(row, FreshCrash::Release | FreshCrash::Named) {
        let stopped = crate::storage::session_at(shard_now(store).generation.get(), 0).get();
        let pages = shard_now(store).pages.get();
        assert!(
            (0..pages).all(|page| page_fence(store, page) != stopped),
            "{row:?}: no page holds the fence of a session whose hold stands"
        );
    }
    if matches!(row, FreshCrash::Release) {
        assert_eq!(
            shard_version(store),
            version + 2,
            "{row:?}: the bump and the confirming write committed ahead of the failed release"
        );
    }
    if let FreshCrash::Confirm(arm) = row {
        let stopped = crate::storage::session_at(shard_now(store).generation.get(), 0).get();
        let pages = shard_now(store).pages.get();
        assert!(
            (0..pages).all(|page| page_fence(store, page) != stopped),
            "{row:?}: no page holds the fence of a session whose confirming write has no acknowledgment"
        );
        let writes = 1 + usize::from(arm == Arm::Timeout { commit: true });
        assert_eq!(
            shard_version(store),
            version + writes,
            "{row:?}: the bump, and the confirming write only where it committed"
        );
    }
    let bumped = matches!(
        row,
        FreshCrash::Connect
            | FreshCrash::Confirm(_)
            | FreshCrash::PartialFence
            | FreshCrash::Release
            | FreshCrash::Named
    );
    assert!(
        bumped || script.calls().is_empty(),
        "{row:?}: no device call behind a bump with no acknowledgment: {:?}",
        script.calls()
    );
    assert!(
        !script.calls().contains(&"start") || shard_now(store).attempts == 1,
        "{row:?}: no connect at E = 0"
    );
    (refused, matches)
}

fn fresh_next_start<L: HoldRecords + HoldSource>(
    store: &Shared,
    reach: Reach,
    row: FreshCrash,
    local: &mut L,
    landed: Lands,
) {
    let after = shard_now(store).attempts;
    assert_eq!(after, fresh_e_behind(row), "{row:?}: E after the stop");
    let holder = fresh_fixture::holder();
    assert_eq!(
        shard_now(store).binding,
        (after == 1)
            .then(|| bound_by(&holder, execution_bytes()))
            .flatten(),
        "{row:?}: a committed bump holds the stopped run's binding"
    );
    lands(store, landed);
    let record = shard_now(store);
    assert_eq!(
        (
            record.checkpoint.is_some(),
            !record.ancestry.as_slice().is_empty()
        ),
        (
            matches!(landed, Lands::Checkpoint | Lands::Both) || matches!(row, FreshCrash::Named),
            matches!(landed, Lands::Suffix | Lands::Both)
        ),
        "{row:?}, {landed:?}: the record holds what landed"
    );
    if !names_nothing(&record) {
        return fresh_next_start_over_a_name(store, reach, row, &*local);
    }
    let again = Fresh {
        execution: rerun_execution(),
        ..fresh_for(reach)
    };
    let restart = Restart {
        execution: rerun_execution(),
        ..restart_for(holder, reach)
    };
    let (target, fenced) = match after {
        0 => {
            let (activated, _) = again
                .run(
                    &mut client(store),
                    local,
                    &mut fresh_script().mapping(reach),
                )
                .expect("the fresh sequence runs again");
            let fenced = fenced_under(store, activated.session());
            (activated.session().target(), fenced)
        }
        _ => {
            let (restarted, _) = restart
                .run(
                    &mut client(store),
                    &*local,
                    &mut fresh_script().mapping(reach),
                )
                .expect("the restart runs at E = 1");
            assert!(
                restarted.warm().is_none(),
                "{row:?}: a record that names nothing opens cold"
            );
            let fenced = fenced_under(store, restarted.session());
            (restarted.session().target(), fenced)
        }
    };
    if matches!(row, FreshCrash::Bump(Arm::Hold)) {
        let released = store.release();
        assert!(
            matches!(
                released.as_slice(),
                [crate::storage::store::Outcome::NotCommitted(
                    Refusal::Condition
                )]
            ),
            "{row:?}: the one held bump loses its version condition to the rerun's: {released:?}"
        );
    }
    assert_eq!(target.attempts, after + 1, "{row:?}");
    assert_eq!(
        Target::of(&shard_now(store)),
        target,
        "{row:?}: its own bump committed"
    );
    assert_eq!(
        shard_now(store).binding,
        bound_by(&holder, rerun_execution()),
        "{row:?}: the next start's bump records its own execution"
    );
    assert!(fenced, "{row:?}: every page fenced again");
    assert_eq!(
        hold_of(local),
        Ok(false),
        "{row:?}: the hold is released at the fencing boundary"
    );
    lands(store, Lands::Checkpoint);
    let served = shard_now(store);
    let (reopened, _) = Restart {
        execution: third_execution(),
        ..restart
    }
    .run(
        &mut client(store),
        &*local,
        &mut fresh_script().mapping(reach),
    )
    .expect("the restart runs over the name a served tenure published");
    assert!(
        reopened.warm().is_some(),
        "{row:?}: a served tenure's own name is the next restart's warm source"
    );
    assert_eq!(reopened.session().target().attempts, served.attempts + 1);
}

/// The next start at `E = 1` over a record that names a checkpoint or ancestry. Under the hold a checkpoint refuses
/// `Unconfirmed` and ancestry alone `SuffixOnly`, each before the connect and with the record as it stood. Behind a
/// release the checkpoint is the restart's warm source.
fn fresh_next_start_over_a_name(
    store: &Shared,
    reach: Reach,
    row: FreshCrash,
    local: &impl HoldSource,
) {
    let (before, version) = (shard_now(store), shard_version(store));
    let held = hold_of(local);
    assert_eq!(
        held,
        Ok(hold_behind(row)),
        "{row:?}: the hold the next start reads is the one the stop left"
    );
    let mut script = fresh_script().mapping(reach);
    let run = Restart {
        execution: rerun_execution(),
        ..restart_for(fresh_fixture::holder(), reach)
    }
    .run(&mut client(store), local, &mut script);
    if before.checkpoint.is_some() && !hold_behind(row) {
        let (restarted, _) = run.expect("the restart runs behind a release");
        assert!(
            restarted.warm().is_some(),
            "{row:?}: a name that lands behind the release is the restart's warm source"
        );
        return;
    }
    let refused = run
        .map(drop)
        .expect_err("a name no tenure judged is refused");
    let expected = match before.checkpoint {
        Some(_) => SingleReachCheck::Unconfirmed,
        None => SingleReachCheck::SuffixOnly,
    };
    assert_eq!(refused.check, expected, "{row:?}");
    assert!(
        script.calls().is_empty(),
        "{row:?}: the refusal precedes the connect: {:?}",
        script.calls()
    );
    assert_eq!(
        (shard_now(store), shard_version(store)),
        (before, version),
        "{row:?}: no bump"
    );
    assert!(
        !reruns(&refused, crate::host::Role::Restart),
        "{row:?}: the incarnation parks"
    );
    assert_eq!(hold_of(local), held, "{row:?}: the refusal leaves the hold");
}

fn fresh_crash_table() {
    for reach in reaches() {
        for (row, landed) in fresh_cases() {
            let store = fresh_store(single(fresh_fixture::shard_record(0), reach));
            let mut local = Locals {
                fail_persist: matches!(row, FreshCrash::Persist),
                fail_hold: matches!(row, FreshCrash::Hold),
                fail_release: matches!(row, FreshCrash::Release),
                ..Locals::default()
            };
            let (refused, matches) = fresh_stop(&store, reach, row, &mut local);
            assert!(matches, "{row:?}: the run stopped at its step: {refused:?}");
            assert_eq!(
                reruns(&refused, crate::host::Role::Fresh),
                !matches!(row, FreshCrash::Named),
                "{row:?}: the incarnation ends with no operator, and a raced name parks"
            );
            assert_eq!(
                local.stands(),
                hold_behind(row),
                "{row:?}: the hold stands behind the stop"
            );
            (local.fail_persist, local.fail_hold, local.fail_release) = (false, false, false);
            fresh_next_start(&store, reach, row, &mut local, landed);
            assert_eq!(local.markers, 0, "{row:?}: no retention marker");
            assert_eq!(
                local.stands(),
                hold_stays(row, landed),
                "{row:?}, {landed:?}: the hold behind the next start"
            );
        }
    }
}

#[test]
fn the_fresh_crash_table_runs_fresh_at_e_zero_and_the_restart_at_e_one_with_no_marker() {
    fresh_crash_table();
}

#[test]
#[should_panic(expected = "no retention marker")]
fn negative_control_a_fresh_sequence_that_writes_a_retention_marker() {
    with_plant(Plant::RetainsMarker, fresh_crash_table);
}

#[test]
#[should_panic(expected = "the hold stands behind the stop")]
fn negative_control_a_fresh_sequence_that_skips_the_hold_s_write() {
    with_plant(Plant::SkipsHold, fresh_crash_table);
}

#[test]
#[should_panic(expected = "the refusal precedes the connect")]
fn negative_control_a_restart_that_ignores_the_hold() {
    with_plant(Plant::IgnoresHold, fresh_crash_table);
}

fn fresh_crash_table_over_files() {
    use crate::bind::authority_tests::{hold_files, marker_files, owner_records, owner_setup};
    use crate::bind::record_step::{RecordStep, SCRIPT, Script, Scripted};
    for (row, landed) in fresh_cases() {
        if matches!(row, FreshCrash::Persist) {
            continue;
        }
        let setup = owner_setup();
        let store = fresh_store(single(fresh_fixture::shard_record(0), instance()));
        // The hold's write is the second record write of the run, and its release the run's one removal.
        let outcomes = match row {
            FreshCrash::Hold => vec![
                (RecordStep::Create, Scripted::Pass),
                (RecordStep::Create, Scripted::Errno(libc::EIO)),
            ],
            FreshCrash::Release => vec![(RecordStep::Unlink, Scripted::Errno(libc::EIO))],
            _ => vec![],
        };
        SCRIPT.set(Some(Script {
            outcomes,
            reached: vec![],
            observe: Box::new(|_| {}),
        }));
        let (refused, matches) = fresh_stop(&store, instance(), row, &mut owner_records(&setup));
        SCRIPT.take().unwrap();
        assert!(matches, "{row:?}: {refused:?}");
        assert_eq!(marker_files(&setup), 0, "{row:?}: no marker file");
        assert_eq!(
            hold_files(&setup),
            usize::from(hold_behind(row)),
            "{row:?}: the hold's file behind the stop"
        );
        fresh_next_start(&store, instance(), row, &mut owner_records(&setup), landed);
        assert_eq!(marker_files(&setup), 0, "{row:?}: no marker file");
        assert_eq!(
            hold_files(&setup),
            usize::from(hold_stays(row, landed)),
            "{row:?}, {landed:?}: the hold's file behind the next start"
        );
    }
}

#[test]
fn the_fresh_crash_table_leaves_no_marker_file_in_the_state_directory() {
    fresh_crash_table_over_files();
}

#[test]
#[should_panic(expected = "no marker file")]
fn negative_control_a_fresh_sequence_that_writes_a_marker_file() {
    with_plant(Plant::RetainsMarker, fresh_crash_table_over_files);
}

#[test]
fn a_single_reach_restart_mints_behind_its_bound_bump_and_fences_every_page() {
    restart_mints_behind_its_bump();
}

#[test]
#[should_panic(expected = "the bump committed before the mint")]
fn negative_control_a_restart_that_mints_from_its_first_read_with_no_bump() {
    with_plant(Plant::MintWithoutBump, restart_mints_behind_its_bump);
}

#[test]
fn a_single_reach_restart_whose_bump_is_answered_throttled_once_mints_behind_its_one_commit() {
    use crate::storage::store::Ask;
    let store = restart_store(single(restart_fixture::shard_record(3), instance()));
    let before = shard_version(&store);
    let asking = Asking::over(&store).clocked();
    asking
        .record
        .borrow_mut()
        .push_back(Arm::Throttled { commit: false });
    let mut client = Client::open(asking.clone(), MemLog::default()).unwrap();
    let mut script = restart_script();
    let (restarted, _) = restart_for(restart_holder(), instance())
        .run(&mut client, &restart_fixture::sample(), &mut script)
        .expect("the second ask of the bound bump commits");
    assert_eq!(script.calls(), ["start", "ready", "mint"]);
    let after = shard_now(&store);
    assert_eq!(after.attempts, 4, "the bump raised E once");
    assert_eq!(shard_version(&store), before + 1, "one shard write");
    assert_eq!(
        after.binding,
        Some(TenureBinding {
            instance: restart_holder().instance,
            execution: execution_bytes(),
        })
    );
    assert_eq!(restarted.session().target(), Target::of(&after));
    let asks: Vec<Ask> = (asking.asks.borrow().iter())
        .map(|&(_, ask, _)| ask)
        .collect();
    assert_eq!(asks, [Ask::Full, Ask::Rest]);
    let leads = asking.leads.borrow();
    assert_eq!(leads[0], leads[1]);
}

#[test]
fn a_single_reach_fresh_sequence_bumps_before_its_connect_and_keeps_no_marker() {
    fresh_bumps_before_its_connect();
}

#[test]
#[should_panic(expected = "the bump committed before the connect")]
fn negative_control_a_fresh_sequence_that_connects_before_its_bump() {
    with_plant(Plant::ConnectBeforeBump, fresh_bumps_before_its_connect);
}

fn unready_restart_ends_with_its_code() {
    let record = single(restart_fixture::shard_record(3), instance());
    let store = restart_store(record);
    let mut script = restart_script();
    script.stop = Some("ready");
    let refused = restarted(&store, &mut script).map(drop);
    assert_eq!(
        refused.map_err(|refused| refused.check),
        Err(SingleReachCheck::Ready(Failed(None))),
        "a failed ready wait ends the run with its code"
    );
    assert_eq!(shard_now(&store), record, "no bump");
    assert_eq!(script.calls(), ["start", "ready"]);
}

#[test]
fn single_reach_check_ready_on_a_failed_ready_wait() {
    unready_restart_ends_with_its_code();
}

#[test]
#[should_panic(expected = "a failed ready wait ends the run with its code")]
fn negative_control_a_sequence_that_accepts_a_driver_whose_ready_wait_failed() {
    with_plant(Plant::AcceptsUnready, unready_restart_ends_with_its_code);
}

#[test]
fn each_pair_of_reach_and_statement_ends_with_the_sequences_code() {
    for statement in [Statement::Limits, Statement::Neither, Statement::Both] {
        let record = single(restart_fixture::shard_record(3), instance());
        let store = restart_store(record);
        let mut script = restart_script();
        script.statement.set(statement);
        let refused = restarted(&store, &mut script).map(drop).unwrap_err();
        assert_eq!(refused.check, SingleReachCheck::Statement(statement));
        assert_eq!(
            shard_now(&store),
            record,
            "{statement:?}: the restart refuses ahead of its bump"
        );
        assert_eq!(script.calls(), ["start", "ready"], "{statement:?}");
        let fresh = single(fresh_fixture::shard_record(0), instance());
        let built = fresh_store(fresh);
        let mut script = fresh_script();
        script.built = statement;
        let refused = activated(&built, &mut Locals::default(), &mut script)
            .map(drop)
            .unwrap_err();
        assert_eq!(refused.check, SingleReachCheck::Statement(statement));
        assert_eq!(
            shard_now(&built).attempts,
            0,
            "{statement:?}: the seam's build refuses at E = 0"
        );
        assert!(script.calls().is_empty(), "{statement:?}");
        let live = fresh_store(fresh);
        let mut script = fresh_script();
        script.statement.set(statement);
        let refused = activated(&live, &mut Locals::default(), &mut script)
            .map(drop)
            .unwrap_err();
        assert_eq!(refused.check, SingleReachCheck::Statement(statement));
        assert_eq!(
            shard_now(&live).attempts,
            1,
            "{statement:?}: the live statement refuses at E = 1"
        );
        assert_eq!(script.calls(), ["start", "ready"], "{statement:?}");
    }
}

struct Unmapped<'s>(&'s mut Script);

impl Device for Unmapped<'_> {
    fn built(&self) -> Statement {
        self.0.built()
    }

    fn admit(&mut self, own: Pair, reach: Reach) -> Result<(), Start> {
        self.0.admit(own, reach)
    }

    fn start(&mut self, reach: Reach) -> Result<(), Start> {
        self.0.start(reach)
    }

    fn ready(&mut self, own: Pair) -> Result<(Statement, Option<Reach>), Failed> {
        let (statement, _) = self.0.ready(own)?;
        Ok((statement, None))
    }

    fn mint(&self, session: &Session, own: Pair, reach: Reach) -> Option<Fenced> {
        self.0.mint(session, own, reach)
    }
}

#[test]
fn a_single_reach_statement_that_maps_no_reach_ends_each_sequence_with_neither() {
    let neither = SingleReachCheck::Statement(Statement::Neither);
    let record = single(restart_fixture::shard_record(3), instance());
    let store = restart_store(record);
    let mut script = restart_script();
    let refused = restart_for(restart_holder(), instance())
        .run(
            &mut client(&store),
            &restart_fixture::sample(),
            &mut Unmapped(&mut script),
        )
        .map(drop)
        .unwrap_err();
    assert_eq!(refused.check, neither);
    assert_eq!(
        shard_now(&store),
        record,
        "the restart refuses ahead of its bump"
    );
    assert_eq!(script.calls(), ["start", "ready"]);
    let live = fresh_store(single(fresh_fixture::shard_record(0), instance()));
    let mut script = fresh_script();
    let refused = fresh_for(instance())
        .run(
            &mut client(&live),
            &mut Locals::default(),
            &mut Unmapped(&mut script),
        )
        .map(drop)
        .unwrap_err();
    assert_eq!(refused.check, neither);
    assert_eq!(
        shard_now(&live).attempts,
        1,
        "the live statement refuses at E = 1"
    );
    assert_eq!(script.calls(), ["start", "ready"]);
}

pub(crate) fn restart_refuses(
    store: &Shared,
    local: &impl HoldSource,
) -> (Refused, Vec<&'static str>) {
    let mut script = restart_script();
    let refused = restart_for(restart_holder(), instance())
        .run(&mut client(store), local, &mut script)
        .map(drop)
        .unwrap_err();
    (refused, script.calls())
}

fn refused_before_device(record: ShardRecord, volume: VolumeRecord) -> SingleReachCheck {
    let store = created(record, |shared| restart_fixture::store(shared, volume));
    let (refused, calls) = restart_refuses(&store, &restart_fixture::sample());
    assert!(calls.is_empty(), "{:?}: no device call", refused.check);
    assert_eq!(shard_now(&store), record, "{:?}: no write", refused.check);
    refused.check
}

#[test]
fn a_restart_over_a_local_record_of_another_binding_refuses_before_its_connect() {
    let record = single(restart_fixture::shard_record(3), instance());
    let store = restart_store(record);
    let other = crate::failover::assignment_tests::other_record();
    assert!(!restart_holder().binds(other.binding()));
    let local = Locals::holding(other, true);
    let (refused, calls) = restart_refuses(&store, &local);
    assert_eq!(refused.check, SingleReachCheck::Local(Local::Binding));
    assert!(calls.is_empty(), "no device call");
    assert_eq!(shard_now(&store), record, "no bump");
    assert!(local.stands(), "the hold stands");
}

#[test]
fn single_reach_check_records_reruns_on_an_unread_record() {
    let store = restart_store(single(restart_fixture::shard_record(3), instance()));
    store.schedule(Arm::Unavailable);
    let (refused, calls) = restart_refuses(&store, &restart_fixture::sample());
    assert_eq!(
        refused.check,
        SingleReachCheck::Records(StoreError::Unavailable)
    );
    assert!(calls.is_empty());
}

#[test]
fn single_reach_check_deposed_on_another_owner() {
    let record = ShardRecord {
        owner: crate::failover::records::Host::new(99).unwrap(),
        ..single(restart_fixture::shard_record(3), instance())
    };
    let check = refused_before_device(record, restart_fixture::volume_record());
    assert_eq!(check, SingleReachCheck::Deposed);
}

#[test]
fn single_reach_check_reach_on_a_record_of_another_reach() {
    let record = single(restart_fixture::shard_record(3), Reach::Shared);
    let check = refused_before_device(record, restart_fixture::volume_record());
    assert_eq!(check, SingleReachCheck::Reach(Reach::Shared));
    let attached = single(restart_fixture::shard_record(3), Reach::Attached);
    let check = refused_before_device(attached, restart_fixture::volume_record());
    assert_eq!(check, SingleReachCheck::Reach(Reach::Attached));
}

#[test]
fn single_reach_check_fresh_at_e_zero() {
    let record = single(restart_fixture::shard_record(0), instance());
    let check = refused_before_device(record, restart_fixture::volume_record());
    assert_eq!(check, SingleReachCheck::Fresh);
}

#[test]
fn single_reach_check_restart_above_e_zero() {
    let record = single(fresh_fixture::shard_record(1), instance());
    let store = fresh_store(record);
    let mut local = Locals::default();
    let mut script = fresh_script();
    let refused = activated(&store, &mut local, &mut script)
        .map(drop)
        .unwrap_err();
    assert_eq!(refused.check, SingleReachCheck::Restart);
    assert_eq!(local.persists, 0);
    assert!(script.calls().is_empty());
}

#[test]
fn single_reach_check_volume_on_a_retired_volume() {
    let record = single(restart_fixture::shard_record(3), instance());
    let volume = VolumeRecord {
        state: VolumeState::Retired,
        ..restart_fixture::volume_record()
    };
    let check = refused_before_device(record, volume);
    assert!(matches!(check, SingleReachCheck::Volume(_)), "{check:?}");
}

#[test]
fn single_reach_check_attach_pending_reruns_until_the_first_attach_lands() {
    let record = single(fresh_fixture::shard_record(0), instance());
    let attached = fresh_fixture::volume_record();
    let pending = VolumeRecord {
        events: Vec::new(),
        next: 0,
        pairs: Vec::new(),
        ..attached.clone()
    };
    let store = created(record, |shared| fresh_fixture::store(shared, pending));
    let (mut local, mut script) = (Locals::default(), fresh_script());
    let refused = fresh_refuses(&store, &mut local, &mut script);
    assert_eq!(refused.check, SingleReachCheck::AttachPending);
    assert!(reruns(&refused, crate::host::Role::Fresh), "{refused:?}");
    assert_eq!((local.persists, local.markers), (0, 0));
    assert!(script.calls().is_empty());
    assert_eq!(shard_now(&store), record, "no bump");
    let mut writer = client(&store);
    let read = writer
        .read::<VolumeRecord>(Key::Volume(attached.volume))
        .unwrap();
    writer.replace(&read, attached).unwrap();
    let mut local = Locals::default();
    activated(&store, &mut local, &mut fresh_script()).expect("the next start activates");
    assert_eq!(shard_now(&store).attempts, 1);
    assert_eq!(shard_now(&store).owner, record.owner);
}

#[test]
fn a_named_checkpoint_under_a_pending_attach_reruns_and_refuses_named_once_the_attach_lands() {
    let record = ShardRecord {
        checkpoint: Some(named_checkpoint()),
        cut: 5,
        ..single(fresh_fixture::shard_record(0), instance())
    };
    let attached = fresh_fixture::volume_record();
    let pending = VolumeRecord {
        events: Vec::new(),
        next: 0,
        pairs: Vec::new(),
        ..attached.clone()
    };
    let store = created(record, |shared| fresh_fixture::store(shared, pending));
    let (mut local, mut script) = (Locals::default(), fresh_script());
    let refused = fresh_refuses(&store, &mut local, &mut script);
    assert_eq!(
        refused.check,
        SingleReachCheck::AttachPending,
        "the pending attach is read ahead of the record's checkpoint"
    );
    assert!(reruns(&refused, crate::host::Role::Fresh));
    assert_eq!(local.persists, 0);
    let mut writer = client(&store);
    let read = writer
        .read::<VolumeRecord>(Key::Volume(attached.volume))
        .unwrap();
    writer.replace(&read, attached).unwrap();
    let (mut local, mut script) = (Locals::default(), fresh_script());
    let refused = fresh_refuses(&store, &mut local, &mut script);
    assert_eq!(
        refused.check,
        SingleReachCheck::Named,
        "the start behind the first attach refuses the named checkpoint"
    );
    assert!(!reruns(&refused, crate::host::Role::Fresh), "Named parks");
    assert_eq!((local.persists, local.markers), (0, 0));
    assert!(script.calls().is_empty());
    assert_eq!(shard_now(&store), record, "no bump");
}

#[test]
fn single_reach_check_exhausted_at_attempts_max() {
    let record = single(restart_fixture::shard_record(ATTEMPTS_MAX), instance());
    let check = refused_before_device(record, restart_fixture::volume_record());
    assert_eq!(
        check,
        SingleReachCheck::Exhausted(SessionRefusal::AttemptsExhausted)
    );
}

#[test]
fn single_reach_check_suffix_only_without_a_checkpoint() {
    let session = crate::storage::session_at(3, 1).get();
    let record = ShardRecord {
        ancestry: crate::failover::records::Ancestry::new(&[crate::failover::records::Suffix {
            session,
            start: 0,
            certified: 3,
            end: 3,
        }])
        .unwrap(),
        ..single(restart_fixture::shard_record(2), instance())
    };
    let check = refused_before_device(record, restart_fixture::volume_record());
    assert_eq!(check, SingleReachCheck::SuffixOnly);
}

#[test]
fn a_restart_over_a_checkpoint_no_session_of_its_record_captured_refuses_before_its_connect() {
    use crate::net::ownership::session_of;
    let base = single(restart_fixture::shard_record(3), instance());
    let generation = base.generation.get() as u32;
    let named = |session| ShardRecord {
        checkpoint: Some(crate::failover::records::NamedCheckpoint {
            session,
            ..named_checkpoint()
        }),
        cut: 5,
        ..base
    };
    for session in [
        session_of(generation + 1, 2),
        session_of(generation, 3),
        session_of(generation, 0),
        session_of(generation, 8),
    ] {
        let record = named(session);
        let check = refused_before_device(record, restart_fixture::volume_record());
        assert_eq!(check, SingleReachCheck::Named, "{session:#x}");
    }
    for session in [session_of(generation, 2), session_of(generation, 6)] {
        let store = restart_store(named(session));
        let mut script = restart_script();
        let (restarted, _) = restarted(&store, &mut script)
            .unwrap_or_else(|refused| panic!("{session:#x}: {refused:?}"));
        assert_eq!(script.calls(), ["start", "ready", "mint"], "{session:#x}");
        assert_eq!(shard_now(&store).attempts, 4, "{session:#x}: the bump ran");
        assert!(
            restarted.warm().is_some(),
            "{session:#x}: a checkpoint of the record's own tenures is the warm source"
        );
        assert!(fenced_under(&store, restarted.session()), "{session:#x}");
    }
    let store = restart_store(base);
    let (cold, _) = restarted(&store, &mut restart_script()).expect("the restart reaches FB");
    assert!(
        cold.warm().is_none(),
        "a record that names no checkpoint starts cold"
    );
}

#[test]
fn the_start_admission_refuses_the_checkpoints_and_the_driver_limits_that_the_restart_refuses() {
    use crate::net::ownership::session_of;
    use crate::storage::StartRefusal;
    let base = single(restart_fixture::shard_record(3), instance());
    let ceiling = bounds_with(limits(), WINDOW_MAX_US, 0);
    assert_eq!(
        base.attempts, 3,
        "the epochs a session of the record holds are 2, 4 and 6"
    );
    let generation = base.generation.get() as u32;
    let named = |session, capture| ShardRecord {
        checkpoint: Some(NamedCheckpoint {
            session,
            capture,
            ..named_checkpoint()
        }),
        cut: 5,
        ..base
    };
    for (session, capture) in [
        (session_of(generation + 1, 2), 3),
        (session_of(generation, 3), 3),
        (session_of(generation, 0), 3),
        (session_of(generation, 8), 3),
        (session_of(generation, 2), 0),
    ] {
        let record = named(session, capture);
        let check = refused_before_device(record, restart_fixture::volume_record());
        assert_eq!(check, SingleReachCheck::Named, "{session:#x} {capture}");
        let admitted = admits(&record, &ceiling, None);
        assert_eq!(admitted, Err(StartRefusal::Named), "{session:#x} {capture}");
    }
    for session in [session_of(generation, 2), session_of(generation, 6)] {
        let admitted = admits(&named(session, 3), &ceiling, None);
        assert_eq!(admitted, Ok(()), "{session:#x}");
    }
    assert_eq!(
        admits(&base, &ceiling, None),
        Ok(()),
        "a record that names no checkpoint"
    );
    let reserved = StartRefusal::Reserved { driver: limits() };
    assert_eq!(reserved.stage(), "ready");
    assert_eq!(StartRefusal::Named.stage(), "shard-record");
    for record in [base, named(session_of(generation, 2), 3)] {
        assert_eq!(admits(&record, &ceiling, Some(limits())), Err(reserved));
    }
}

/// The session `(g, 2)` is one a record at `E = 3` can have captured under, so the unit count alone decides each row.
#[test]
fn a_restart_over_a_named_checkpoint_of_zero_units_refuses_before_its_connect() {
    use crate::net::ownership::session_of;
    let base = single(restart_fixture::shard_record(3), instance());
    let generation = base.generation.get() as u32;
    let named = |units| ShardRecord {
        checkpoint: Some(crate::failover::records::NamedCheckpoint {
            session: session_of(generation, 2),
            units,
            ..named_checkpoint()
        }),
        cut: 5,
        ..base
    };
    let check = refused_before_device(named(0), restart_fixture::volume_record());
    assert_eq!(check, SingleReachCheck::Named, "zero units");
    let store = restart_store(named(1));
    let mut script = restart_script();
    let (restarted, _) =
        restarted(&store, &mut script).expect("one unit under the same session reaches FB");
    assert_eq!(script.calls(), ["start", "ready", "mint"]);
    assert_eq!(shard_now(&store).attempts, 4, "the bump ran");
    assert!(
        restarted.warm().is_some(),
        "the checkpoint is the warm source"
    );
}

#[test]
fn a_restart_over_a_named_checkpoint_outside_the_volume_layout_refuses_before_its_connect() {
    use crate::net::ownership::session_of;
    let base = single(restart_fixture::shard_record(3), instance());
    let layout = restart_fixture::volume_record().layout;
    let generation = base.generation.get() as u32;
    let named = |base: ShardRecord, slot, units| ShardRecord {
        checkpoint: Some(crate::failover::records::NamedCheckpoint {
            slot,
            units,
            session: session_of(generation, 2),
            ..named_checkpoint()
        }),
        cut: 5,
        ..base
    };
    for (slot, units) in [(layout.slots, 1), (layout.slots - 1, layout.slot_units + 1)] {
        let at = format!("slot {slot}, {units} units");
        let check =
            refused_before_device(named(base, slot, units), restart_fixture::volume_record());
        assert_eq!(check, SingleReachCheck::Named, "{at}");
        let shared = named(restart_fixture::shard_record(3), slot, units);
        let store = restart_fixture::store(shared, restart_fixture::volume_record());
        let unwritten = restart_fixture::writes(&store);
        let mut card = restart_fixture::Card::new();
        let reserved = restart_fixture::restart().run(
            &mut client(&store),
            &restart_fixture::sample(),
            &mut card,
        );
        assert!(
            card.log.is_empty(),
            "{at}: no device command of the reservation restart: {:?}",
            card.log
        );
        assert_eq!(
            restart_fixture::writes(&store),
            unwritten,
            "{at}: no bump of the reservation restart"
        );
        let refused = reserved.expect_err(&at);
        assert_eq!(
            (refused.check, refused.flip, refused.recovery),
            (restart::Check::Named, None, None),
            "{at}"
        );
    }
    let (slot, units) = (layout.slots - 1, layout.slot_units);
    let store = restart_store(named(base, slot, units));
    let mut script = restart_script();
    let (restarted, _) =
        restarted(&store, &mut script).expect("the last slot at the slot's unit count reaches FB");
    assert_eq!(script.calls(), ["start", "ready", "mint"]);
    assert_eq!(shard_now(&store).attempts, 4, "the bump ran");
    assert!(
        restarted.warm().is_some(),
        "the checkpoint is the warm source"
    );
}

#[test]
fn a_restart_over_a_layout_whose_units_no_device_byte_range_holds_refuses_before_its_connect() {
    use crate::net::ownership::session_of;
    let base = single(restart_fixture::shard_record(3), instance());
    let named = ShardRecord {
        checkpoint: Some(crate::failover::records::NamedCheckpoint {
            session: session_of(base.generation.get() as u32, 2),
            ..named_checkpoint()
        }),
        cut: 5,
        ..base
    };
    let unit = crate::storage::IO_UNIT as u64;
    let volume = |units: u64| {
        let fixture = restart_fixture::volume_record();
        VolumeRecord {
            layout: crate::failover::records::Layout {
                units,
                ..fixture.layout
            },
            ..fixture
        }
    };
    let last = (u64::MAX - crate::storage::checkpoint::READ_LEN) / unit;
    let check = refused_before_device(named, volume(last + 1));
    assert_eq!(
        check,
        SingleReachCheck::Named,
        "one unit past the last layout whose end leaves a read window inside u64"
    );
    let store = created(named, |shared| restart_fixture::store(shared, volume(last)));
    let mut script = restart_script();
    let (restarted, _) = restarted(&store, &mut script).expect("the last such layout reaches FB");
    assert_eq!(shard_now(&store).attempts, 4, "the bump ran");
    assert!(restarted.warm().is_some());
}

#[test]
fn a_restart_over_a_named_checkpoint_of_capture_zero_refuses_before_its_connect() {
    use crate::net::ownership::session_of;
    let base = single(restart_fixture::shard_record(3), instance());
    let generation = base.generation.get() as u32;
    let named = |capture| ShardRecord {
        checkpoint: Some(crate::failover::records::NamedCheckpoint {
            session: session_of(generation, 2),
            capture,
            ..named_checkpoint()
        }),
        cut: 5,
        ..base
    };
    let check = refused_before_device(named(0), restart_fixture::volume_record());
    assert_eq!(check, SingleReachCheck::Named, "capture 0");
    let store = restart_store(named(1));
    let mut script = restart_script();
    let (restarted, _) =
        restarted(&store, &mut script).expect("capture 1 under the same session reaches FB");
    assert_eq!(script.calls(), ["start", "ready", "mint"]);
    assert_eq!(shard_now(&store).attempts, 4, "the bump ran");
    assert!(
        restarted.warm().is_some(),
        "the checkpoint is the warm source"
    );
}

#[test]
fn an_admission_refused_ahead_of_the_fresh_bump_leaves_e_at_zero_and_a_later_restart_takes_no_tenure()
 {
    let record = single(fresh_fixture::shard_record(0), instance());
    let store = fresh_store(record);
    let refusal = SpdkAttachError::Authority(AdmissionError::Binding);
    for _ in 0..2 {
        let before = shard_version(&store);
        let mut script = fresh_script();
        script.admission = Some(refusal.clone());
        let refused = activated(&store, &mut Locals::default(), &mut script)
            .map(drop)
            .unwrap_err();
        assert_eq!(refused.check, SingleReachCheck::Attach(refusal.clone()));
        assert_eq!(refused.recovery, Some(Target::of(&record)));
        assert_eq!(script.calls(), Vec::<&str>::new(), "no device call");
        assert_eq!(shard_now(&store).attempts, 0, "no bump");
        assert_eq!(shard_version(&store), before, "no shard write");
    }
    let mut script = restart_script();
    let refused = restart_for(restart_holder(), instance())
        .run(&mut client(&store), &restart_fixture::sample(), &mut script)
        .map(drop)
        .unwrap_err();
    assert_eq!(refused.check, SingleReachCheck::Fresh, "no tenure at E = 0");
    assert_eq!(script.calls(), Vec::<&str>::new());
    activated(&store, &mut Locals::default(), &mut fresh_script())
        .expect("an admitted attach activates");
}

#[test]
fn single_reach_check_local_on_an_absent_local_record() {
    let record = single(restart_fixture::shard_record(3), instance());
    let store = restart_store(record);
    let (refused, calls) = restart_refuses(&store, &restart_fixture::Stored(Err(Local::Absent)));
    assert_eq!(refused.check, SingleReachCheck::Local(Local::Absent));
    assert!(calls.is_empty());
    assert_eq!(shard_now(&store), record);
}

fn fresh_refuses(store: &Shared, local: &mut Locals, script: &mut Script) -> Refused {
    activated(store, local, script).map(drop).unwrap_err()
}

/// A new execution inherits `store` and `local` from the refused fresh start.
fn next_start(
    store: &Shared,
    local: &Locals,
) -> (Result<bool, SingleReachCheck>, Vec<&'static str>) {
    let holder = fresh_fixture::holder();
    assert_eq!(
        crate::host::recover::role(&mut client(store), shard(), &holder),
        Ok(crate::host::Role::Restart),
        "the record the stop left names this host's tenure"
    );
    let mut script = fresh_script();
    let restart = Restart {
        execution: rerun_execution(),
        ..restart_for(holder, instance())
    };
    let run = restart.run(&mut client(store), local, &mut script);
    let warm = run.map(|(restarted, _)| {
        assert!(fenced_under(store, restarted.session()));
        restarted.warm().is_some()
    });
    (warm.map_err(|refused| refused.check), script.calls())
}

fn next_start_opens_cold_and_releases(store: &Shared, local: &Locals) {
    let attempts = shard_now(store).attempts;
    assert!(local.stands(), "the stop left the hold standing");
    let (warm, calls) = next_start(store, local);
    assert_eq!(warm, Ok(false), "a record that names nothing opens cold");
    assert!(calls.contains(&"mint"), "{calls:?}");
    assert_eq!(shard_now(store).attempts, attempts + 1, "its own bump");
    assert!(!local.stands(), "released behind its own bump");
}

fn next_start_refuses(store: &Shared, local: &Locals, check: SingleReachCheck) {
    let before = (shard_now(store), shard_version(store));
    assert!(local.stands(), "the stop left the hold standing");
    let (warm, calls) = next_start(store, local);
    assert_eq!(warm, Err(check));
    assert!(calls.is_empty(), "no device call: {calls:?}");
    assert_eq!((shard_now(store), shard_version(store)), before, "no bump");
    assert!(local.stands(), "the hold stands");
}

#[test]
fn single_reach_check_origin_ends_with_its_code() {
    let record = single(fresh_fixture::shard_record(0), instance());
    let volume = VolumeRecord {
        source: CreationSource::Foreign,
        ..fresh_fixture::volume_record()
    };
    let store = created(record, |shared| fresh_fixture::store(shared, volume));
    let (mut local, mut script) = (Locals::default(), fresh_script());
    let refused = fresh_refuses(&store, &mut local, &mut script);
    assert_eq!(refused.check, SingleReachCheck::Origin);
    assert_eq!((local.persists, local.markers), (0, 0));
    assert!(script.calls().is_empty());
    assert_eq!(shard_now(&store), record);
}

#[test]
fn single_reach_check_persist_on_a_failed_local_write() {
    let record = single(fresh_fixture::shard_record(0), instance());
    let store = fresh_store(record);
    let mut local = Locals {
        fail_persist: true,
        ..Locals::default()
    };
    let refused = fresh_refuses(&store, &mut local, &mut fresh_script());
    assert_eq!(
        refused.check,
        SingleReachCheck::Persist(AdmissionError::UNWRITTEN)
    );
    assert_eq!(shard_now(&store), record);
}

/// A volume record that pins another pair than the local record's for the live attach refuses
/// `EnrollRefused(Altered)` behind the local record and its hold, with no device call and no write to the store.
/// [`Script`] logs no admission, so the case reads one through the double's hook: the refusal precedes the attach's
/// admission as it precedes every device command.
/// The pinned pair carries another host ID under the attach key's incarnation at another epoch, a key the attach's
/// number does not derive, and the enrollment key the sequence hands `persist` is that key. The double holds a
/// local record under it and the own host ID, the record a writer that checks the key returns, so the two pairs
/// differ by host ID alone. [`Locals`] checks no key and keeps the one it was handed, so the case reads it there.
#[test]
fn single_reach_check_enroll_refused_for_an_altered_pair() {
    let record = single(fresh_fixture::shard_record(0), instance());
    let host = fresh_fixture::holder().host;
    let pinned = crate::storage::gate_fixture::foreign();
    let volume = VolumeRecord {
        pairs: vec![crate::failover::records::RecordedPair {
            host,
            pair: pinned,
            attach: 0,
            limits: None,
        }],
        ..fresh_fixture::volume_record()
    };
    assert_eq!(
        volume.enrollment_key(host),
        Some(pinned.key),
        "premise: the enrollment key is the pinned pair's"
    );
    let derived = volume.attach_key(host);
    assert_eq!(
        derived.map(|key| (key.incarnation(), key.epoch() == pinned.key.epoch())),
        Some((pinned.key.incarnation(), false)),
        "premise: the attach's number derives the pinned key's incarnation at another epoch"
    );
    let fixture = fresh_fixture::local_record();
    let exhid = fixture.pair().exhid.bytes();
    let kept = LocalRecord::fresh(fixture.binding().clone(), pinned.key, || Some(exhid)).unwrap();
    let store = created(record, |shared| {
        fresh_fixture::store(shared, volume.clone())
    });
    let received = store.0.borrow().received();
    let admitted = std::rc::Rc::new(Cell::new(false));
    let seen = std::rc::Rc::clone(&admitted);
    let mut script = fresh_script().on("admit", move || seen.set(true));
    let mut local = Locals::holding(kept, false);
    let run = activated(&store, &mut local, &mut script);
    assert_eq!(
        run.map(drop),
        Err(Refused {
            check: SingleReachCheck::EnrollRefused(Enrollment::Altered),
            recovery: Some(Target::of(&record)),
        })
    );
    assert!(script.calls().is_empty());
    assert!(
        !admitted.get(),
        "the refusal precedes the attach's admission"
    );
    script
        .admit(fresh_fixture::own(), instance())
        .expect("the double's admission passes");
    assert!(
        admitted.get(),
        "premise: the hook reads an admission of the double"
    );
    assert_eq!(shard_now(&store), record);
    assert_eq!(
        (local.persists, local.key, local.stands(), local.markers),
        (1, Some(pinned.key), true, 0),
        "the refusal follows the local record under the enrollment key and its hold, and writes no marker"
    );
    let stored = client(&store)
        .read::<VolumeRecord>(Key::Volume(volume.volume))
        .unwrap();
    assert_eq!(*stored.value(), volume, "no enrollment write");
    assert_eq!(
        store.0.borrow().received(),
        received,
        "the store received no write"
    );
}

#[test]
fn single_reach_check_enroll_write_on_an_unacknowledged_enrollment() {
    let record = single(fresh_fixture::shard_record(0), instance());
    let store = fresh_store(record);
    store.schedule(Arm::Pass);
    store.schedule(Arm::Pass);
    store.schedule(Arm::Timeout { commit: false });
    let mut script = fresh_script();
    let refused = fresh_refuses(&store, &mut Locals::default(), &mut script);
    assert_eq!(
        refused.check,
        SingleReachCheck::EnrollWrite(StoreError::Unknown)
    );
    assert!(script.calls().is_empty());
    assert_eq!(shard_now(&store), record);
}

#[test]
fn single_reach_check_bump_on_a_moved_record() {
    let record = single(restart_fixture::shard_record(3), instance());
    let store = restart_store(record);
    let writer = store.clone();
    let mut script = restart_script().on("ready", move || {
        let mut other = client(&writer);
        let read = other.read::<ShardRecord>(Key::Shard(shard())).unwrap();
        other.bump(&read).unwrap();
    });
    let refused = restarted(&store, &mut script).map(drop).unwrap_err();
    assert_eq!(
        refused.check,
        SingleReachCheck::Bump(StoreError::Refused(Refusal::Condition))
    );
    assert_eq!(script.calls(), ["start", "ready"], "no mint");
    let now = shard_now(&store);
    assert_eq!(
        (now.attempts, now.binding),
        (4, None),
        "the other writer's bump alone"
    );
}

#[test]
fn a_same_value_write_behind_the_read_refuses_each_sequence_s_bump_on_its_version() {
    let record = single(restart_fixture::shard_record(3), instance());
    let store = restart_store(record);
    let writer = store.clone();
    let mut script = restart_script().on("ready", move || {
        let mut other = client(&writer);
        let read = other.read::<ShardRecord>(Key::Shard(shard())).unwrap();
        let same = *read.value();
        other.replace(&read, same).unwrap();
    });
    let refused = restarted(&store, &mut script).map(drop).unwrap_err();
    assert_eq!(
        refused.check,
        SingleReachCheck::Bump(StoreError::Refused(Refusal::Condition))
    );
    assert_eq!(script.calls(), ["start", "ready"], "no mint");
    assert_eq!(
        shard_now(&store),
        record,
        "the restart's bump did not commit"
    );
    let record = single(fresh_fixture::shard_record(0), instance());
    let store = fresh_store(record);
    let writer = store.clone();
    let mut local = Locals::default();
    let mut script = fresh_script();
    let refused = fresh_for(instance())
        .run(
            &mut client(&store),
            &mut local,
            &mut Moved(&mut script, writer),
        )
        .map(drop)
        .unwrap_err();
    assert_eq!(
        refused.check,
        SingleReachCheck::Bump(StoreError::Refused(Refusal::Condition))
    );
    assert!(script.calls().is_empty(), "no connect");
    assert_eq!(shard_now(&store), record, "the fresh bump did not commit");
}

/// `Moved::built` advances the shard record's version while preserving its value.
struct Moved<'s>(&'s mut Script, Shared);

impl Device for Moved<'_> {
    fn built(&self) -> Statement {
        let mut other = client(&self.1);
        let read = other.read::<ShardRecord>(Key::Shard(shard())).unwrap();
        let same = *read.value();
        other.replace(&read, same).unwrap();
        self.0.built()
    }

    fn admit(&mut self, own: Pair, reach: Reach) -> Result<(), Start> {
        self.0.admit(own, reach)
    }

    fn start(&mut self, reach: Reach) -> Result<(), Start> {
        self.0.start(reach)
    }

    fn ready(&mut self, own: Pair) -> Result<(Statement, Option<Reach>), Failed> {
        self.0.ready(own)
    }

    fn mint(&self, session: &Session, own: Pair, reach: Reach) -> Option<Fenced> {
        self.0.mint(session, own, reach)
    }
}

#[test]
fn single_reach_check_mint_when_the_statement_ends_after_the_bump() {
    let store = restart_store(single(restart_fixture::shard_record(3), instance()));
    let mut script = restart_script();
    script.gone_after_ready = true;
    let refused = restarted(&store, &mut script).map(drop).unwrap_err();
    assert_eq!(refused.check, SingleReachCheck::Mint);
    assert_eq!(shard_now(&store).attempts, 4);
    assert_eq!(refused.recovery, Some(Target::of(&shard_now(&store))));
}

#[test]
fn single_reach_check_confirm_on_an_unavailable_store() {
    let store = fresh_store(single(fresh_fixture::shard_record(0), instance()));
    for _ in 0..4 {
        store.schedule(Arm::Pass);
    }
    store.schedule(Arm::Unavailable);
    let mut local = Locals::default();
    let refused = fresh_refuses(&store, &mut local, &mut fresh_script());
    assert_eq!(
        refused.check,
        SingleReachCheck::Confirm(StoreError::Unknown)
    );
    assert_eq!(shard_now(&store).attempts, 1);
    assert!(
        local.stands(),
        "the hold stands behind a confirming write with no acknowledgment"
    );
}

#[test]
fn single_reach_check_superseded_when_another_tenure_moves_the_record() {
    for landed in [Lands::Nothing, Lands::Checkpoint] {
        let store = fresh_store(single(fresh_fixture::shard_record(0), instance()));
        let writer = store.clone();
        let mut script = fresh_script().on("mint", move || {
            let mut other = client(&writer);
            let read = other.read::<ShardRecord>(Key::Shard(shard())).unwrap();
            other.bump(&read).unwrap();
        });
        let mut local = Locals::default();
        let refused = fresh_refuses(&store, &mut local, &mut script);
        assert!(local.stands(), "the hold stands behind Superseded");
        assert_eq!(refused.check, SingleReachCheck::Superseded);
        assert_eq!(shard_now(&store).attempts, 2);
        lands(&store, landed);
        match landed {
            Lands::Nothing => next_start_opens_cold_and_releases(&store, &local),
            _ => next_start_refuses(&store, &local, SingleReachCheck::Unconfirmed),
        }
    }
}

#[test]
fn single_reach_check_named_when_a_checkpoint_appears() {
    let store = fresh_store(single(fresh_fixture::shard_record(0), instance()));
    let fenced = fences(&store);
    let raced = std::rc::Rc::new(Cell::new(0));
    let (writer, seen) = (store.clone(), std::rc::Rc::clone(&raced));
    let mut script = fresh_script().on("mint", move || {
        let mut other = client(&writer);
        let read = other.read::<ShardRecord>(Key::Shard(shard())).unwrap();
        let named = ShardRecord {
            checkpoint: Some(named_checkpoint()),
            cut: 5,
            ..*read.value()
        };
        other.replace(&read, named).unwrap();
        seen.set(shard_version(&writer));
    });
    let refused = fresh_refuses(&store, &mut Locals::default(), &mut script);
    assert_eq!(refused.check, SingleReachCheck::Named);
    assert_eq!(shard_now(&store).attempts, 1);
    assert!(shard_now(&store).checkpoint.is_some());
    assert_eq!(
        shard_version(&store),
        raced.get(),
        "the raced write is the shard's last commit"
    );
    assert_eq!(
        fences(&store),
        fenced,
        "every coverage page keeps its fence"
    );
}

/// `BeforeShardWrite` runs callback `2` before forwarding the shard-record write selected by the one-based count in
/// field `1`. If field `3` holds `Outcome::NotCommitted`, `BeforeShardWrite` returns the refusal immediately. If it
/// holds another outcome, the store receives the write and the caller reads that outcome.
struct BeforeShardWrite(
    Shared,
    usize,
    Option<Box<dyn FnOnce()>>,
    Option<crate::storage::store::Outcome>,
);

impl Store for BeforeShardWrite {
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
        if *key == Key::Shard(shard()) {
            self.1 = self.1.saturating_sub(1);
            if self.1 == 0
                && let Some(then) = self.2.take()
            {
                then();
                if let Some(refused @ crate::storage::store::Outcome::NotCommitted(_)) = self.3 {
                    return refused;
                }
                let outcome = self.0.write(key, write);
                return self.3.unwrap_or(outcome);
            }
        }
        self.0.write(key, write)
    }

    fn namespace(&self) -> crate::failover::records::Namespace {
        self.0.namespace()
    }

    fn request_us(&self) -> Option<u64> {
        self.0.request_us()
    }
}

#[test]
fn a_checkpoint_published_during_the_final_confirming_write_refuses_named() {
    let store = fresh_store(single(fresh_fixture::shard_record(0), instance()));
    let writer = store.clone();
    let mut script = fresh_script().on("mint", move || {
        let mut other = client(&writer);
        let read = other.read::<ShardRecord>(Key::Shard(shard())).unwrap();
        let same = *read.value();
        other.replace(&read, same).unwrap();
    });
    let before = shard_version(&store);
    let fenced = fences(&store);
    let requests = |store: &Shared| store.0.borrow().requests(&Key::Shard(shard()));
    let at_publish = std::rc::Rc::new(Cell::new((0, 0)));
    let seen = std::rc::Rc::clone(&at_publish);
    let publisher = store.clone();
    let publish: Box<dyn FnOnce()> = Box::new(move || {
        seen.set((shard_version(&publisher), requests(&publisher)));
        let mut other = client(&publisher);
        let read = other.read::<ShardRecord>(Key::Shard(shard())).unwrap();
        assert!(read.value().checkpoint.is_none());
        let named = ShardRecord {
            checkpoint: Some(named_checkpoint()),
            cut: 5,
            ..*read.value()
        };
        other.replace(&read, named).unwrap();
    });
    let mut racing = Client::open(
        BeforeShardWrite(store.clone(), 3, Some(publish), None),
        crate::storage::store::sim::MemLog::default(),
    )
    .unwrap();
    let mut local = Locals::default();
    let refused = fresh_for(instance())
        .run(&mut racing, &mut local, &mut script)
        .map(drop)
        .unwrap_err();
    let requested_after = requests(&store);
    assert_eq!(
        refused.check,
        SingleReachCheck::Named,
        "a checkpoint published during the final confirming write ends Named"
    );
    assert!(local.stands(), "the hold stands behind Named");
    assert_eq!(shard_now(&store).attempts, 1);
    assert!(shard_now(&store).checkpoint.is_some());
    let (version, requested) = at_publish.get();
    assert_eq!(
        version,
        before + 2,
        "the publication follows the bump and the same-value write"
    );
    assert_eq!(
        shard_version(&store),
        before + 3,
        "the publication is the shard's last commit: the final confirming write committed nothing"
    );
    assert_eq!(
        requested_after - requested,
        4,
        "behind the publication's read and write stand the final confirming write and one reread"
    );
    assert_eq!(
        fences(&store),
        fenced,
        "every coverage page keeps its fence"
    );
}

/// The write another client commits on the shard record after the fresh bump.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Raced {
    Same,
    Checkpoint,
    Suffix,
    Tenure,
    Binding,
    BindingAndCheckpoint,
    BindingAndSuffix,
    Pages,
    PagesAndCheckpoint,
    PageCap,
    LaterAttemptAndPages,
}

fn races(writer: Shared, raced: Raced) -> impl FnOnce() + 'static {
    use crate::storage::store::{Outcome, Write};
    move || {
        let mut other = client(&writer);
        let read = other.read::<ShardRecord>(Key::Shard(shard())).unwrap();
        let held = *read.value();
        let next = match raced {
            Raced::Same => held,
            Raced::Checkpoint => ShardRecord {
                checkpoint: Some(named_checkpoint()),
                cut: 5,
                ..held
            },
            Raced::Suffix => ShardRecord {
                ancestry: crate::failover::records::Ancestry::new(&[
                    crate::failover::records::Suffix {
                        session: crate::net::ownership::session_of(held.generation.get() as u32, 2),
                        start: 0,
                        certified: 3,
                        end: 3,
                    },
                ])
                .unwrap(),
                ..held
            },
            Raced::Tenure => {
                other.bump(&read).unwrap();
                return;
            }
            Raced::LaterAttemptAndPages => {
                other.bump(&read).unwrap();
                let bumped = other.read::<ShardRecord>(Key::Shard(shard())).unwrap();
                let widened = ShardRecord {
                    pages: bumped.value().pages.checked_add(1).unwrap(),
                    ..*bumped.value()
                };
                let write = Write::Exact {
                    expect: bumped.version(),
                    value: widened.encode(),
                };
                let mut raw = writer.clone();
                assert!(matches!(
                    raw.write(&Key::Shard(shard()), &write),
                    Outcome::Committed(_)
                ));
                return;
            }
            Raced::Binding => ShardRecord {
                binding: Some(TenureBinding {
                    instance: fresh_fixture::holder().instance,
                    execution: Execution::new(*b"another!"),
                }),
                ..held
            },
            Raced::BindingAndCheckpoint => ShardRecord {
                binding: Some(TenureBinding {
                    instance: fresh_fixture::holder().instance,
                    execution: Execution::new(*b"another!"),
                }),
                checkpoint: Some(named_checkpoint()),
                cut: 5,
                ..held
            },
            Raced::BindingAndSuffix => ShardRecord {
                binding: Some(TenureBinding {
                    instance: fresh_fixture::holder().instance,
                    execution: Execution::new(*b"another!"),
                }),
                ancestry: crate::failover::records::Ancestry::new(&[
                    crate::failover::records::Suffix {
                        session: crate::net::ownership::session_of(held.generation.get() as u32, 2),
                        start: 0,
                        certified: 3,
                        end: 3,
                    },
                ])
                .unwrap(),
                ..held
            },
            Raced::Pages => ShardRecord {
                pages: held.pages.checked_add(1).unwrap(),
                ..held
            },
            Raced::PagesAndCheckpoint => ShardRecord {
                pages: held.pages.checked_add(1).unwrap(),
                checkpoint: Some(named_checkpoint()),
                cut: 5,
                ..held
            },
            Raced::PageCap => ShardRecord {
                page_cap: held.page_cap.checked_add(1).unwrap(),
                ..held
            },
        };
        let write = Write::Exact {
            expect: read.version(),
            value: next.encode(),
        };
        let mut raw = writer.clone();
        assert!(matches!(
            raw.write(&Key::Shard(shard()), &write),
            Outcome::Committed(_)
        ));
    }
}

fn fresh_with_a_confirm_reply(
    store: &Shared,
    write: usize,
    reply: Option<crate::storage::store::Outcome>,
    before: impl FnOnce() + 'static,
) -> Refused {
    fresh_with_a_confirm_reply_over(store, write, reply, before, &mut Locals::default())
}

fn fresh_with_a_confirm_reply_over(
    store: &Shared,
    write: usize,
    reply: Option<crate::storage::store::Outcome>,
    before: impl FnOnce() + 'static,
    local: &mut Locals,
) -> Refused {
    let mut script = match write {
        2 => fresh_script(),
        _ => fresh_script().on("mint", rewrites_the_same_value(store.clone())),
    };
    let mut racing = Client::open(
        BeforeShardWrite(store.clone(), write, Some(Box::new(before)), reply),
        crate::storage::store::sim::MemLog::default(),
    )
    .unwrap();
    let refused = fresh_for(instance())
        .run(&mut racing, local, &mut script)
        .map(drop)
        .unwrap_err();
    assert!(
        local.stands(),
        "shard write {write}: the hold stands behind {refused:?}"
    );
    refused
}

/// The sequence rereads the shard record when a confirming write returns `StoreError::Unknown`. A reread that names
/// a checkpoint or journal ancestry parks the incarnation, and a reread of a moved tenure ends it `Deposed`.
#[test]
fn a_record_raced_behind_a_confirming_write_whose_reply_is_lost_ends_with_the_reread_s_check() {
    use crate::failover::report::{RecoveryKind, RecoveryNext, RecoveryStatus};
    use crate::host::{Exit, Role};
    for (raced, check) in [
        (Raced::Checkpoint, SingleReachCheck::Named),
        (Raced::Suffix, SingleReachCheck::SuffixOnly),
        (Raced::Tenure, SingleReachCheck::Superseded),
    ] {
        for write in [2, 3] {
            let at = format!("{raced:?} before shard write {write}");
            let store = fresh_store(single(fresh_fixture::shard_record(0), instance()));
            let fenced = fences(&store);
            let refused = fresh_with_a_confirm_reply(
                &store,
                write,
                Some(crate::storage::store::Outcome::Unknown),
                races(store.clone(), raced),
            );
            assert_eq!(refused.check, check, "{at}");
            assert_eq!(
                refused.recovery.map(|target| target.attempts),
                Some(1),
                "{at}: the refusal names the bumped tenure"
            );
            assert_eq!(fences(&store), fenced, "{at}: no page fenced");
            let (exit, refusal) = crate::host::recover::single_exit(&refused, Role::Fresh);
            match raced {
                Raced::Tenure => assert_eq!(exit, Exit::Deposed, "{at}"),
                _ => assert_eq!(
                    exit,
                    Exit::Refused(crate::host::Refusal::SingleReach(check.clone())),
                    "{at}: the incarnation parks"
                ),
            }
            let mut status = RecoveryStatus::NO_ATTEMPT;
            status.start(RecoveryKind::Fresh, 0);
            status.refuse(refusal.expect("the refusal's class"));
            assert_eq!(status.recovery(0).next, Some(RecoveryNext::Stop), "{at}");
        }
    }
}

#[test]
fn the_reread_tells_a_same_value_rewrite_a_successor_a_moved_tenure_and_same_tenure_damage_apart() {
    use crate::failover::records::SuccessorRule;
    use crate::host::{Exit, Role};
    let damaged = |rule| SingleReachCheck::Reread(StoreError::Successor(rule));
    let lost = SingleReachCheck::Confirm(StoreError::Refused(Refusal::Condition));
    for (raced, first, last) in [
        (Raced::Same, None, Some(lost.clone())),
        (
            Raced::Checkpoint,
            Some(SingleReachCheck::Named),
            Some(SingleReachCheck::Named),
        ),
        (
            Raced::Tenure,
            Some(SingleReachCheck::Superseded),
            Some(SingleReachCheck::Superseded),
        ),
        (
            Raced::Binding,
            Some(SingleReachCheck::Superseded),
            Some(SingleReachCheck::Superseded),
        ),
        (
            Raced::BindingAndCheckpoint,
            Some(SingleReachCheck::Named),
            Some(SingleReachCheck::Named),
        ),
        (
            Raced::BindingAndSuffix,
            Some(SingleReachCheck::Superseded),
            Some(SingleReachCheck::Superseded),
        ),
        (
            Raced::PagesAndCheckpoint,
            Some(SingleReachCheck::Named),
            Some(SingleReachCheck::Named),
        ),
        (
            Raced::LaterAttemptAndPages,
            Some(SingleReachCheck::Superseded),
            Some(SingleReachCheck::Superseded),
        ),
        (
            Raced::Pages,
            Some(damaged(SuccessorRule::Pages)),
            Some(damaged(SuccessorRule::Pages)),
        ),
        (
            Raced::PageCap,
            Some(damaged(SuccessorRule::PageCap)),
            Some(damaged(SuccessorRule::PageCap)),
        ),
    ] {
        for (write, expected) in [(2, &first), (3, &last)] {
            let at = format!("{raced:?} before shard write {write}");
            let store = fresh_store(single(fresh_fixture::shard_record(0), instance()));
            let pages = shard_now(&store).pages.get();
            let fences = |store: &Shared| {
                (0..pages)
                    .map(|page| page_fence(store, page))
                    .collect::<Vec<_>>()
            };
            let fenced = fences(&store);
            let mut script = match write {
                2 => fresh_script(),
                _ => fresh_script().on("mint", rewrites_the_same_value(store.clone())),
            };
            let hook: Box<dyn FnOnce()> = Box::new(races(store.clone(), raced));
            let mut racing = Client::open(
                BeforeShardWrite(store.clone(), write, Some(hook), None),
                crate::storage::store::sim::MemLog::default(),
            )
            .unwrap();
            let mut local = Locals::default();
            let result = fresh_for(instance())
                .run(&mut racing, &mut local, &mut script)
                .map(drop);
            let Some(check) = expected else {
                result.unwrap_or_else(|refused| panic!("{at}: {refused:?}"));
                assert!(
                    !local.stands(),
                    "{at}: the hold is released behind the confirming write"
                );
                continue;
            };
            let refused = result.expect_err(&at);
            assert_eq!(&refused.check, check, "{at}");
            assert!(local.stands(), "{at}: the hold stands behind the refusal");
            assert_eq!(fences(&store), fenced, "{at}: no page fenced");
            let exit = crate::host::recover::single_exit(&refused, Role::Fresh).0;
            let parked = Exit::Refused(crate::host::Refusal::SingleReach(check.clone()));
            match check {
                SingleReachCheck::Superseded => assert_eq!(exit, Exit::Deposed, "{at}"),
                SingleReachCheck::Confirm(_) => {
                    assert_eq!(exit, Exit::Rerun(crate::host::Rerun::Unactivated), "{at}");
                }
                _ => assert_eq!(exit, parked, "{at}"),
            }
            if let SingleReachCheck::Reread(_) = check {
                let refusal = crate::failover::report::RecoveryRefusal::of_single_reach(
                    &refused,
                    crate::failover::report::RecoveryNext::Stop,
                );
                let confirm = crate::failover::report::RecoveryRefusal::of_single_reach(
                    &Refused {
                        check: SingleReachCheck::Confirm(StoreError::Successor(
                            SuccessorRule::Pages,
                        )),
                        recovery: refused.recovery,
                    },
                    crate::failover::report::RecoveryNext::Stop,
                );
                assert_eq!(refusal, confirm, "{at}: the confirm label");
            }
        }
    }
}

#[test]
fn a_confirming_write_whose_reply_is_lost_and_whose_reread_passes_ends_confirm_unknown() {
    use crate::host::{Exit, Rerun, Role};
    for write in [2, 3] {
        let store = fresh_store(single(fresh_fixture::shard_record(0), instance()));
        let fenced = fences(&store);
        let start = shard_version(&store);
        let refused = fresh_with_a_confirm_reply(
            &store,
            write,
            Some(crate::storage::store::Outcome::Unknown),
            || {},
        );
        assert_eq!(
            refused.check,
            SingleReachCheck::Confirm(StoreError::Unknown),
            "shard write {write}: the reread passes and confirms nothing"
        );
        assert_eq!(
            shard_version(&store) - start,
            write,
            "shard write {write}: the bump, at write 3 the other writer's rewrite, and the confirming write whose reply was lost commit"
        );
        assert_eq!(
            crate::host::recover::single_exit(&refused, Role::Fresh).0,
            Exit::Rerun(Rerun::Unactivated),
            "shard write {write}"
        );
        assert_eq!(shard_now(&store).attempts, 1, "shard write {write}");
        assert_eq!(
            fences(&store),
            fenced,
            "shard write {write}: no page fenced"
        );
    }
}

#[test]
fn a_checkpoint_named_behind_a_denied_or_rejected_confirming_write_ends_named() {
    use crate::host::{Exit, Role};
    use crate::storage::store::Outcome;
    for refusal in [Refusal::Denied, Refusal::Rejected] {
        for write in [2, 3] {
            let at = format!("{refusal:?} at shard write {write}");
            let store = fresh_store(single(fresh_fixture::shard_record(0), instance()));
            let fenced = fences(&store);
            let refused = fresh_with_a_confirm_reply(
                &store,
                write,
                Some(Outcome::NotCommitted(refusal)),
                races(store.clone(), Raced::Checkpoint),
            );
            assert_eq!(refused.check, SingleReachCheck::Named, "{at}");
            assert_eq!(
                crate::host::recover::single_exit(&refused, Role::Fresh).0,
                Exit::Refused(crate::host::Refusal::SingleReach(SingleReachCheck::Named)),
                "{at}: the incarnation parks"
            );
            assert_eq!(fences(&store), fenced, "{at}: no page fenced");
            let clean = fresh_store(single(fresh_fixture::shard_record(0), instance()));
            let start = shard_version(&clean);
            let refused = fresh_with_a_confirm_reply(
                &clean,
                write,
                Some(Outcome::NotCommitted(refusal)),
                || {},
            );
            assert_eq!(
                refused.check,
                SingleReachCheck::Confirm(StoreError::Refused(refusal)),
                "{at}: a record the reread passes returns the write's refusal"
            );
            assert_eq!(
                shard_version(&clean) - start,
                write - 1,
                "{at}: the bump commits, and at write 3 the other writer's rewrite, and the refused write does not"
            );
        }
    }
}

#[test]
fn single_reach_check_reread_when_the_read_behind_a_refused_or_lost_confirming_write_fails() {
    use crate::host::{Exit, Role};
    for (write, lost) in [(2, true), (3, true), (2, false), (3, false)] {
        let at = format!("shard write {write}, reply lost: {lost}");
        let store = fresh_store(single(fresh_fixture::shard_record(0), instance()));
        let fenced = fences(&store);
        let (publisher, armed) = (store.clone(), store.clone());
        let before = move || {
            races(publisher, Raced::Checkpoint)();
            armed.schedule(Arm::Pass);
            armed.schedule(Arm::Unavailable);
        };
        let reply = lost.then_some(crate::storage::store::Outcome::Unknown);
        let mut local = Locals::default();
        let refused = fresh_with_a_confirm_reply_over(&store, write, reply, before, &mut local);
        let check = SingleReachCheck::Reread(StoreError::Unavailable);
        assert_eq!(refused.check, check, "{at}");
        assert_eq!(
            crate::host::recover::single_exit(&refused, Role::Fresh).0,
            Exit::Rerun(crate::host::Rerun::Unactivated),
            "{at}: the incarnation reruns before judging the name"
        );
        assert_eq!(fences(&store), fenced, "{at}: no page fenced");
        assert!(shard_now(&store).checkpoint.is_some(), "{at}");
        next_start_refuses(&store, &local, SingleReachCheck::Unconfirmed);
    }
}

#[test]
fn a_confirm_reread_that_does_not_succeed_the_bump_refuses_superseded() {
    use crate::failover::records::Record;
    use crate::storage::store::{Store, Write};
    let store = fresh_store(single(fresh_fixture::shard_record(0), instance()));
    let writer = store.clone();
    let mut script = fresh_script().on("mint", move || {
        let read = client(&writer)
            .read::<ShardRecord>(Key::Shard(shard()))
            .unwrap();
        let rebound = ShardRecord {
            binding: Some(TenureBinding {
                instance: fresh_fixture::holder().instance,
                execution: Execution::new(*b"another!"),
            }),
            ..*read.value()
        };
        let write = Write::Exact {
            expect: read.version(),
            value: rebound.encode(),
        };
        let mut raw = writer.clone();
        assert!(matches!(
            raw.write(&Key::Shard(shard()), &write),
            crate::storage::store::Outcome::Committed(_)
        ));
    });
    let mut local = Locals::default();
    let refused = fresh_refuses(&store, &mut local, &mut script);
    assert!(local.stands(), "the hold stands behind Superseded");
    assert_eq!(refused.check, SingleReachCheck::Superseded);
    assert_eq!(shard_now(&store).attempts, 1, "the tenure's fields stay");
    next_start_opens_cold_and_releases(&store, &local);
}

#[test]
fn a_confirm_reread_that_names_a_suffix_and_no_checkpoint_refuses_suffix_only() {
    let store = fresh_store(single(fresh_fixture::shard_record(0), instance()));
    let writer = store.clone();
    let script = fresh_script().on("mint", move || {
        let mut other = client(&writer);
        let read = other.read::<ShardRecord>(Key::Shard(shard())).unwrap();
        let session = crate::net::ownership::session_of(read.value().generation.get() as u32, 2);
        let suffixed = ShardRecord {
            ancestry: crate::failover::records::Ancestry::new(&[
                crate::failover::records::Suffix {
                    session,
                    start: 0,
                    certified: 3,
                    end: 3,
                },
            ])
            .unwrap(),
            ..*read.value()
        };
        assert!(matches!(
            other.replace(&read, suffixed),
            Err(crate::storage::store::StoreError::Successor(
                crate::failover::records::SuccessorRule::Ancestry
            ))
        ));
        crate::storage::store_tests::overwrite(&writer, &read, &suffixed);
    });
    let before = fences(&store);
    let raced = std::rc::Rc::new(Cell::new(0));
    let seen = std::rc::Rc::clone(&raced);
    let counted = store.clone();
    let mut script = Script {
        hook: RefCell::new(script.hook.take().map(|(at, hook)| {
            let hook: Box<dyn FnOnce()> = Box::new(move || {
                hook();
                seen.set(shard_version(&counted));
            });
            (at, hook)
        })),
        ..script
    };
    let mut local = Locals::default();
    let refused = fresh_refuses(&store, &mut local, &mut script);
    assert!(local.stands(), "the hold stands behind SuffixOnly");
    assert_eq!(refused.check, SingleReachCheck::SuffixOnly);
    assert_eq!(shard_now(&store).attempts, 1);
    assert!(!shard_now(&store).ancestry.as_slice().is_empty());
    assert_eq!(
        shard_version(&store),
        raced.get(),
        "the raced write is the shard's last commit"
    );
    assert_eq!(
        fences(&store),
        before,
        "every coverage page keeps its fence"
    );
    next_start_refuses(&store, &local, SingleReachCheck::SuffixOnly);
    let control = fresh_store(single(fresh_fixture::shard_record(0), instance()));
    let writer = control.clone();
    let mut script = fresh_script().on("mint", move || {
        let mut other = client(&writer);
        let read = other.read::<ShardRecord>(Key::Shard(shard())).unwrap();
        let same = *read.value();
        other.replace(&read, same).unwrap();
    });
    activated(&control, &mut Locals::default(), &mut script)
        .expect("a same-value rewrite confirms");
}

pub(crate) fn named_checkpoint() -> crate::failover::records::NamedCheckpoint {
    crate::failover::records::NamedCheckpoint {
        slot: 1,
        session: crate::storage::session_at(3, 0).get(),
        capture: 3,
        units: 2,
    }
}

#[test]
fn a_checkpoint_read_at_e_zero_refuses_named_on_every_start_before_any_write() {
    let record = ShardRecord {
        checkpoint: Some(named_checkpoint()),
        cut: 5,
        ..single(fresh_fixture::shard_record(0), instance())
    };
    let store = fresh_store(record);
    let volume = client(&store)
        .read::<VolumeRecord>(Key::Volume(fresh_fixture::holder().volume))
        .unwrap()
        .value()
        .clone();
    for start in 0..2 {
        let (mut local, mut script) = (Locals::default(), fresh_script());
        let refused = fresh_refuses(&store, &mut local, &mut script);
        assert_eq!(refused.check, SingleReachCheck::Named, "start {start}");
        assert_eq!((local.persists, local.markers), (0, 0), "start {start}");
        assert!(script.calls().is_empty(), "start {start}");
        assert_eq!(shard_now(&store), record, "E stays 0 on start {start}");
        let now = client(&store)
            .read::<VolumeRecord>(Key::Volume(fresh_fixture::holder().volume))
            .unwrap();
        assert_eq!(*now.value(), volume, "no enrollment on start {start}");
    }
}

#[test]
fn a_live_attach_bound_to_another_instance_refuses_before_the_local_record() {
    let record = single(fresh_fixture::shard_record(0), instance());
    let bind = |instance| {
        let mut volume = fresh_fixture::volume_record();
        let host = fresh_fixture::holder().host;
        let live = volume.live(host).unwrap();
        let entry = volume.events.iter_mut().find(|event| event.seq == live);
        entry.unwrap().instance = instance;
        volume
    };
    let other = crate::failover::attachments::InstanceId::new("i-0fffffffffffffff0").unwrap();
    for reach in [
        instance(),
        identity_reach(DeviceKind::Hdd, (0x1d0f, 0x8061)),
    ] {
        let record = single(fresh_fixture::shard_record(0), reach);
        let store = created(record, |shared| {
            fresh_fixture::store(shared, bind(Some(other)))
        });
        let volume = Key::Volume(fresh_fixture::volume_record().volume);
        let before = (
            shard_version(&store),
            store.0.borrow().commit_count(&volume),
        );
        let (mut local, mut script) = (Locals::default(), fresh_script().mapping(reach));
        let refused = fresh_for(reach)
            .run(&mut client(&store), &mut local, &mut script)
            .map(drop)
            .unwrap_err();
        assert_eq!(
            refused.check,
            SingleReachCheck::Local(Local::Binding),
            "{reach:?}"
        );
        assert_eq!(local.persists, 0, "{reach:?}");
        assert!(script.calls().is_empty(), "{reach:?}");
        let after = (
            shard_version(&store),
            store.0.borrow().commit_count(&volume),
        );
        assert_eq!(after, before, "{reach:?}: neither record is written");
        assert_eq!(shard_now(&store), record, "{reach:?}");
    }
    for instance in [Some(fresh_fixture::holder().instance), None] {
        let store = created(record, |shared| {
            fresh_fixture::store(shared, bind(instance))
        });
        let mut local = Locals::default();
        activated(&store, &mut local, &mut fresh_script()).expect("activates");
        assert_eq!(shard_now(&store).attempts, 1, "{instance:?}");
    }
}

#[test]
fn single_reach_check_coverage_on_a_newer_fence() {
    let record = single(restart_fixture::shard_record(3), instance());
    let store = restart_store(record);
    let later = crate::storage::session_at(record.generation.get(), 40).get();
    let mut seed = client(&store);
    let page = seed.read::<CoveragePage>(Key::Page(shard(), 0)).unwrap();
    let fenced = CoveragePage {
        fence: later,
        ..page.value().clone()
    };
    seed.replace(&page, fenced).unwrap();
    let refused = restarted(&store, &mut restart_script())
        .map(drop)
        .unwrap_err();
    assert!(
        matches!(
            refused.check,
            SingleReachCheck::Coverage(FenceRefused::Fence(
                crate::storage::page_coverage::Withdraw::NewerFence { page: 0, .. }
            ))
        ),
        "{refused:?}"
    );
}

#[test]
fn an_eight_byte_observable_is_the_execution_and_a_longer_one_its_sha256_prefix() {
    assert_eq!(execution(b"12345678").bytes(), *b"12345678");
    let digest = Sha256::digest(b"i-0123456789abcdef0/boot-1");
    assert_eq!(
        execution(b"i-0123456789abcdef0/boot-1").bytes()[..],
        digest[..EXECUTION]
    );
    assert_ne!(execution(b"a"), execution(b"b"));
}

/// The position of `check`'s variant in `SingleReachCheck`. The match names every variant and no wildcard, so a new
/// variant fails to compile here until it takes a position.
pub(crate) fn variant(check: &SingleReachCheck) -> usize {
    use SingleReachCheck as C;
    match check {
        C::Records(_) => 0,
        C::Deposed => 1,
        C::Reach(_) => 2,
        C::Fresh => 3,
        C::Restart => 4,
        C::Volume(_) => 5,
        C::AttachPending => 6,
        C::Exhausted(_) => 7,
        C::SuffixOnly => 8,
        C::Origin => 9,
        C::Local(_) => 10,
        C::Persist(_) => 11,
        C::EnrollRefused(_) => 12,
        C::EnrollWrite(_) => 13,
        C::Driver(_) => 14,
        C::Attach(_) => 15,
        C::Ready(_) => 16,
        C::Statement(_) => 17,
        C::Mapped(_) => 18,
        C::Bump(_) => 19,
        C::Mint => 20,
        C::Confirm(_) => 21,
        C::Superseded => 22,
        C::Named => 23,
        C::Coverage(_) => 24,
        C::Reread(_) => 25,
        C::Unsupplied => 26,
        C::Unconfirmed => 27,
        C::Hold(_) => 28,
        C::Release(_) => 29,
        C::PastLimit(_) => 30,
        C::Window(_) => 31,
    }
}

/// The count of `SingleReachCheck`'s variants, one above the last position [`variant`] gives.
pub(crate) const VARIANTS: usize = 32;

pub(crate) fn single_exit_samples() -> Vec<(SingleReachCheck, &'static str)> {
    use crate::storage::page_coverage::{FencingRefusal, Withdraw};
    let later = crate::storage::session_at(3, 40).get();
    vec![
        (
            SingleReachCheck::Records(StoreError::Unavailable),
            "records",
        ),
        (SingleReachCheck::Deposed, "deposed"),
        (SingleReachCheck::Reach(Reach::Shared), "records"),
        (
            SingleReachCheck::PastLimit(restart_fixture::past_limit(3)),
            "parks",
        ),
        (SingleReachCheck::Window(WINDOW_MAX_US + 1), "parks"),
        (SingleReachCheck::Fresh, "records"),
        (SingleReachCheck::Restart, "records"),
        (SingleReachCheck::Volume(Trigger::VolumeState), "parks"),
        (SingleReachCheck::AttachPending, "reruns"),
        (
            SingleReachCheck::Exhausted(SessionRefusal::AttemptsExhausted),
            "parks",
        ),
        (SingleReachCheck::SuffixOnly, "parks"),
        (SingleReachCheck::Origin, "parks"),
        (SingleReachCheck::Local(Local::Absent), "parks"),
        (SingleReachCheck::Local(Local::Unreadable), "records"),
        (SingleReachCheck::Persist(AdmissionError::Retained), "parks"),
        (
            SingleReachCheck::Persist(AdmissionError::UNWRITTEN),
            "reruns",
        ),
        (
            SingleReachCheck::EnrollRefused(Enrollment::Unattached),
            "parks",
        ),
        (SingleReachCheck::EnrollWrite(StoreError::Unknown), "reruns"),
        (SingleReachCheck::Driver(Driver::LiveQueues), "reruns"),
        (SingleReachCheck::Driver(Driver::GeometryMismatch), "reruns"),
        (SingleReachCheck::Attach(SpdkAttachError::Config), "parks"),
        (SingleReachCheck::Attach(SpdkAttachError::Connect), "reruns"),
        (SingleReachCheck::Ready(Failed(None)), "reruns"),
        (SingleReachCheck::Statement(Statement::Limits), "reruns"),
        (SingleReachCheck::Mapped(Reach::Attached), "reruns"),
        (SingleReachCheck::Bump(StoreError::Unknown), "reruns"),
        (SingleReachCheck::Mint, "reruns"),
        (SingleReachCheck::Confirm(StoreError::Unknown), "reruns"),
        (SingleReachCheck::Reread(StoreError::Unavailable), "reruns"),
        (SingleReachCheck::Unsupplied, "parks"),
        (SingleReachCheck::Superseded, "deposed"),
        (SingleReachCheck::Named, "parks"),
        (
            SingleReachCheck::Coverage(FenceRefused::Fence(Withdraw::NewerFence {
                page: 0,
                fence: later,
            })),
            "deposed",
        ),
        (
            SingleReachCheck::Coverage(FenceRefused::Fencing(FencingRefusal::PageCap)),
            "parks",
        ),
        (
            SingleReachCheck::Coverage(FenceRefused::Unresolved { page: 1 }),
            "reruns",
        ),
        (SingleReachCheck::Unconfirmed, "parks"),
        (SingleReachCheck::Hold(AdmissionError::UNWRITTEN), "reruns"),
        (
            SingleReachCheck::Release(AdmissionError::UNWRITTEN),
            "reruns",
        ),
    ]
}

#[test]
fn a_driver_that_states_single_reach_for_another_pair_refuses_before_the_bump() {
    let record = single(restart_fixture::shard_record(3), instance());
    let store = restart_store(record);
    let mut script = Script::new(crate::storage::gate_fixture::foreign());
    let refused = restarted(&store, &mut script).map(drop).unwrap_err();
    assert_eq!(
        refused.check,
        SingleReachCheck::Statement(Statement::Neither)
    );
    assert_eq!(shard_now(&store), record, "no bump");
    assert_eq!(script.calls(), ["start", "ready"]);
}

/// Each pair lists the recorded `Reach` first and the device-mapped `Reach` second.
fn crossed() -> [(Reach, Reach); 2] {
    let attached = identity_reach(DeviceKind::Hdd, (0x1d0f, 0x8061));
    [(instance(), attached), (attached, instance())]
}

#[test]
fn a_restart_over_a_device_that_maps_another_single_reach_refuses_before_its_bump() {
    for (recorded, mapped) in crossed() {
        let record = single(restart_fixture::shard_record(3), recorded);
        let store = restart_store(record);
        let version = shard_version(&store);
        let mut script = restart_script().mapping(mapped);
        let refused = restart_for(restart_holder(), recorded)
            .run(&mut client(&store), &restart_fixture::sample(), &mut script)
            .map(drop)
            .unwrap_err();
        assert_eq!(
            refused.check,
            SingleReachCheck::Mapped(mapped),
            "{recorded:?}"
        );
        assert_eq!(refused.recovery, Some(Target::of(&record)), "{recorded:?}");
        assert_eq!(shard_now(&store), record, "{recorded:?}: E unchanged");
        assert_eq!(shard_version(&store), version, "{recorded:?}: no bump");
        assert_eq!(script.calls(), ["start", "ready"], "{recorded:?}: no mint");
    }
}

#[test]
fn a_fresh_sequence_over_a_device_that_maps_another_single_reach_refuses_behind_its_bump() {
    for (recorded, mapped) in crossed() {
        let record = single(fresh_fixture::shard_record(0), recorded);
        let store = fresh_store(record);
        let mut script = fresh_script().mapping(mapped);
        let refused = fresh_for(recorded)
            .run(&mut client(&store), &mut Locals::default(), &mut script)
            .map(drop)
            .unwrap_err();
        assert_eq!(
            refused.check,
            SingleReachCheck::Mapped(mapped),
            "{recorded:?}"
        );
        let bumped = shard_now(&store);
        assert_eq!(
            bumped.attempts, 1,
            "{recorded:?}: the refusal stands behind the bump"
        );
        assert_eq!(refused.recovery, Some(Target::of(&bumped)), "{recorded:?}");
        assert_eq!(script.calls(), ["start", "ready"], "{recorded:?}: no mint");
    }
}

#[test]
fn each_sequence_returns_the_label_of_its_last_shard_read() {
    use crate::failover::records::LabelState;
    use crate::storage::FormatId;
    let pending = Label {
        state: LabelState::Pending,
        id: FormatId([7; crate::failover::records::LABEL_ID]),
    };
    let labelled = |record| ShardRecord {
        label: Some(pending),
        ..record
    };
    let store = restart_store(labelled(single(
        restart_fixture::shard_record(3),
        instance(),
    )));
    let (_, label) = restarted(&store, &mut restart_script()).expect("the restart reaches FB");
    assert_eq!(label, Some(pending), "the restart's label");
    assert_eq!(
        shard_now(&store).label,
        Some(pending),
        "the bump keeps the label"
    );
    for state in [LabelState::Pending, LabelState::Committed] {
        let held = Label { state, ..pending };
        let record = ShardRecord {
            label: Some(held),
            ..single(fresh_fixture::shard_record(0), instance())
        };
        let store = fresh_store(record);
        let version = shard_version(&store);
        let mut locals = Locals::default();
        let refused = activated(&store, &mut locals, &mut fresh_script())
            .map(drop)
            .unwrap_err();
        let field = StoreError::Codec(crate::failover::records::CodecError::Field);
        assert_eq!(refused.check, SingleReachCheck::Records(field), "{state:?}");
        assert_eq!(locals.persists, 0, "{state:?}: no local record is written");
        assert_eq!(
            shard_version(&store),
            version,
            "{state:?}: the record is unchanged"
        );
    }
    let store = fresh_store(single(fresh_fixture::shard_record(0), instance()));
    let (_, label) =
        activated(&store, &mut Locals::default(), &mut fresh_script()).expect("activates");
    assert_eq!(label, None, "the fresh sequence's label");
    let relabelled = Label {
        id: FormatId([9; crate::failover::records::LABEL_ID]),
        ..pending
    };
    let store = fresh_store(single(fresh_fixture::shard_record(0), instance()));
    let writer = store.clone();
    let mut script = fresh_script().on("mint", move || {
        use crate::failover::records::Record;
        use crate::storage::store::{Store, Write};
        let read = client(&writer)
            .read::<ShardRecord>(Key::Shard(shard()))
            .unwrap();
        let moved = ShardRecord {
            label: Some(relabelled),
            ..*read.value()
        };
        let write = Write::Exact {
            expect: read.version(),
            value: moved.encode(),
        };
        let mut raw = writer.clone();
        assert!(matches!(
            raw.write(&Key::Shard(shard()), &write),
            crate::storage::store::Outcome::Committed(_)
        ));
    });
    let refused = activated(&store, &mut Locals::default(), &mut script)
        .map(drop)
        .unwrap_err();
    assert_eq!(
        refused.check,
        SingleReachCheck::Superseded,
        "a label that moved behind the bump is a tenure change, so every success returns the label its first read held"
    );
    assert_eq!(shard_now(&store).label, Some(relabelled));
}

#[test]
fn a_sequence_started_for_shared_reach_refuses_before_any_device_call() {
    let record = single(restart_fixture::shard_record(3), Reach::Shared);
    let store = restart_store(record);
    let mut script = restart_script();
    let refused = restart_for(restart_holder(), Reach::Shared)
        .run(&mut client(&store), &restart_fixture::sample(), &mut script)
        .map(drop)
        .unwrap_err();
    assert_eq!(refused.check, SingleReachCheck::Reach(Reach::Shared));
    let fresh = fresh_store(single(fresh_fixture::shard_record(0), Reach::Shared));
    let refused = fresh_for(Reach::Shared)
        .run(&mut client(&fresh), &mut Locals::default(), &mut script)
        .map(drop)
        .unwrap_err();
    assert_eq!(refused.check, SingleReachCheck::Reach(Reach::Shared));
    assert!(script.calls().is_empty());
    assert_eq!(shard_now(&store), record);
}

fn releases_one_commit(parked: Shared) -> impl FnOnce() + 'static {
    move || {
        let released = parked.release();
        assert!(
            matches!(
                released.as_slice(),
                [crate::storage::store::Outcome::Committed(_)]
            ),
            "the parked bump commits: {released:?}"
        );
    }
}

fn third_execution() -> Execution {
    execution(b"incarnation-9")
}

#[test]
fn a_lost_bump_that_commits_behind_the_rerun_s_read_refuses_the_rerun_s_bump_and_no_run_mints_under_it()
 {
    let lost_condition = SingleReachCheck::Bump(StoreError::Refused(Refusal::Condition));
    for reach in reaches() {
        let n = 3;
        let holder = restart_holder();
        let store = restart_store(single(restart_fixture::shard_record(n), reach));
        let sample = restart_fixture::sample();
        let sequence = restart_for(holder, reach);
        for arm in [Arm::Pass, Arm::Pass, Arm::Hold] {
            store.schedule(arm);
        }
        let mut stopped = restart_script().mapping(reach);
        let refused = sequence
            .run(&mut client(&store), &sample, &mut stopped)
            .map(drop)
            .unwrap_err();
        assert_eq!(refused.check, SingleReachCheck::Bump(StoreError::Unknown));
        assert_eq!(
            shard_now(&store).attempts,
            n,
            "{reach:?}: the bump is parked"
        );
        let mut rerun = restart_script()
            .mapping(reach)
            .on("ready", releases_one_commit(store.clone()));
        let again = Restart {
            execution: rerun_execution(),
            ..sequence
        };
        let refused = again
            .run(&mut client(&store), &sample, &mut rerun)
            .map(drop)
            .unwrap_err();
        assert_eq!(refused.check, lost_condition, "{reach:?}");
        assert!(reruns(&refused, crate::host::Role::Restart), "{reach:?}");
        assert_eq!(stopped.calls(), ["start", "ready"], "{reach:?}: no mint");
        assert_eq!(rerun.calls(), ["start", "ready"], "{reach:?}: no mint");
        let lost = shard_now(&store);
        assert_eq!(
            (lost.attempts, lost.binding),
            (n + 1, bound_by(&holder, execution_bytes())),
            "{reach:?}: of the two bumps on one read version the parked one alone committed"
        );
        let third = Restart {
            execution: third_execution(),
            ..sequence
        };
        let (restarted, _) = third
            .run(
                &mut client(&store),
                &sample,
                &mut restart_script().mapping(reach),
            )
            .expect("the next start reaches FB");
        assert_eq!(restarted.session().target().attempts, n + 2, "{reach:?}");
        assert_eq!(
            shard_now(&store).binding,
            bound_by(&holder, third_execution()),
            "{reach:?}"
        );
        assert!(fenced_under(&store, restarted.session()), "{reach:?}");

        let holder = fresh_fixture::holder();
        let store = fresh_store(single(fresh_fixture::shard_record(0), reach));
        let mut local = Locals::default();
        for arm in [Arm::Pass, Arm::Pass, Arm::Pass, Arm::Hold] {
            store.schedule(arm);
        }
        let mut stopped = fresh_script().mapping(reach);
        let refused = fresh_for(reach)
            .run(&mut client(&store), &mut local, &mut stopped)
            .map(drop)
            .unwrap_err();
        assert_eq!(refused.check, SingleReachCheck::Bump(StoreError::Unknown));
        assert_eq!(
            shard_now(&store).attempts,
            0,
            "{reach:?}: the bump is parked"
        );
        let mut rerun = fresh_script()
            .mapping(reach)
            .on("admit", releases_one_commit(store.clone()));
        let again = Fresh {
            execution: rerun_execution(),
            ..fresh_for(reach)
        };
        let refused = again
            .run(&mut client(&store), &mut local, &mut rerun)
            .map(drop)
            .unwrap_err();
        assert_eq!(refused.check, lost_condition, "{reach:?}");
        assert!(reruns(&refused, crate::host::Role::Fresh), "{reach:?}");
        assert!(
            stopped.calls().is_empty() && rerun.calls().is_empty(),
            "{reach:?}: no connect behind a bump with no acknowledgment"
        );
        let lost = shard_now(&store);
        assert_eq!(
            (lost.attempts, lost.binding),
            (1, bound_by(&holder, execution_bytes())),
            "{reach:?}: of the two bumps on one read version the parked one alone committed"
        );
        let third = Restart {
            execution: third_execution(),
            ..restart_for(holder, reach)
        };
        let (restarted, _) = third
            .run(
                &mut client(&store),
                &local,
                &mut fresh_script().mapping(reach),
            )
            .expect("the restart runs at E = 1");
        assert_eq!(restarted.session().target().attempts, 2, "{reach:?}");
        assert_eq!(
            shard_now(&store).binding,
            bound_by(&holder, third_execution()),
            "{reach:?}"
        );
        assert!(fenced_under(&store, restarted.session()), "{reach:?}");
    }
}

fn logged(
    store: &Shared,
    log: &crate::storage::store::sim::MemLog,
) -> Client<Shared, crate::storage::store::sim::MemLog> {
    Client::open(store.clone(), log.clone()).unwrap()
}

#[test]
fn a_bump_the_store_committed_and_the_watermark_log_refused_yields_no_mint_and_names_the_committed_e()
 {
    use crate::failover::report::{RecoveryNext, RecoveryRefusal};
    use crate::host::{Exit, Rerun, Role};
    use crate::storage::store::sim::MemLog;
    let fails = |log: &MemLog| {
        let fail = std::rc::Rc::clone(&log.fail);
        move || fail.set(true)
    };
    for (reach, held) in reaches()
        .into_iter()
        .flat_map(|reach| [(reach, false), (reach, true)])
    {
        let at = format!("{reach:?}, hold standing: {held}");
        let n = 3;
        let holder = restart_holder();
        let store = restart_store(single(restart_fixture::shard_record(n), reach));
        let sample = Locals::holding(restart_fixture::sample().0.unwrap(), held);
        let sequence = restart_for(holder, reach);
        let log = MemLog::default();
        let mut script = restart_script().mapping(reach).on("ready", fails(&log));
        let refused = sequence
            .run(&mut logged(&store, &log), &sample, &mut script)
            .map(drop)
            .unwrap_err();
        assert_eq!(refused.check, SingleReachCheck::Bump(StoreError::Log));
        assert_eq!(script.calls(), ["start", "ready"], "{at}: no mint");
        let committed = shard_now(&store);
        assert_eq!(committed.attempts, n + 1, "{at}: the store committed");
        assert_eq!(
            refused.recovery,
            Some(Target::of(&committed)),
            "{at}: the refusal names the committed E"
        );
        assert_eq!(
            crate::host::recover::single_exit(&refused, Role::Restart),
            (
                Exit::Held {
                    recovery: Target::of(&committed)
                },
                Some(RecoveryRefusal::of_single_reach(
                    &refused,
                    RecoveryNext::Hold
                ))
            ),
            "{at}: the stopped run holds behind the committed E"
        );
        assert_eq!(sample.stands(), held, "{at}: the hold stays as it stood");
        log.fail.set(false);
        let again = Restart {
            execution: rerun_execution(),
            ..sequence
        };
        let (restarted, _) = again
            .run(
                &mut logged(&store, &log),
                &sample,
                &mut restart_script().mapping(reach),
            )
            .expect("the next start reaches FB over the stopped run's log");
        assert_eq!(restarted.session().target().attempts, n + 2, "{at}");
        assert_eq!(
            shard_now(&store).binding,
            bound_by(&holder, rerun_execution()),
            "{at}"
        );
        assert!(fenced_under(&store, restarted.session()), "{at}");
        assert!(
            !sample.stands(),
            "{at}: the rerun releases the hold behind its own bump"
        );
        if held {
            continue;
        }

        let holder = fresh_fixture::holder();
        let store = fresh_store(single(fresh_fixture::shard_record(0), reach));
        let mut local = Locals::default();
        let log = MemLog::default();
        let mut script = fresh_script().mapping(reach).on("admit", fails(&log));
        let refused = fresh_for(reach)
            .run(&mut logged(&store, &log), &mut local, &mut script)
            .map(drop)
            .unwrap_err();
        assert_eq!(refused.check, SingleReachCheck::Bump(StoreError::Log));
        assert!(script.calls().is_empty(), "{reach:?}: no connect");
        let committed = shard_now(&store);
        assert_eq!(committed.attempts, 1, "{reach:?}: the store committed");
        assert_eq!(
            refused.recovery,
            Some(Target::of(&committed)),
            "{reach:?}: the refusal names the committed E"
        );
        assert_eq!(
            crate::host::recover::single_exit(&refused, Role::Fresh),
            (
                Exit::Rerun(Rerun::Unactivated),
                Some(RecoveryRefusal::of_single_reach(
                    &refused,
                    RecoveryNext::Restart
                ))
            ),
            "{reach:?}: the next incarnation runs the restart at the committed E"
        );
        assert!(local.stands(), "{reach:?}: the hold stands behind the bump");
        log.fail.set(false);
        let restart = Restart {
            execution: rerun_execution(),
            ..restart_for(holder, reach)
        };
        let (restarted, _) = restart
            .run(
                &mut logged(&store, &log),
                &local,
                &mut fresh_script().mapping(reach),
            )
            .expect("the restart runs at E = 1 over the stopped run's log");
        assert_eq!(restarted.session().target().attempts, 2, "{reach:?}");
        assert!(fenced_under(&store, restarted.session()), "{reach:?}");
        assert!(
            !local.stands(),
            "{reach:?}: the restart releases the hold behind its own bump"
        );
    }
}

fn coverage_refusal_then_boundary(
    store: &Shared,
    holder: Holder,
    reach: Reach,
    local: &impl HoldSource,
    script: fn() -> Script,
) {
    let n = shard_now(store).attempts;
    let seeded = page_fence(store, 1);
    let sequence = restart_for(holder, reach);
    let refused = sequence
        .run(
            &mut failing_page(store),
            local,
            &mut script().mapping(reach),
        )
        .map(drop)
        .unwrap_err();
    assert_eq!(
        refused.check,
        SingleReachCheck::Coverage(FenceRefused::Unresolved { page: 1 }),
        "{reach:?}"
    );
    assert_partial_fence(store, &refused, seeded);
    assert_eq!(shard_now(store).attempts, n + 1, "{reach:?}");
    assert!(reruns(&refused, crate::host::Role::Restart), "{reach:?}");
    let (restarted, _) = sequence
        .run(&mut client(store), local, &mut script().mapping(reach))
        .expect("the next start reaches FB");
    assert_eq!(restarted.session().target().attempts, n + 2, "{reach:?}");
    assert!(fenced_under(store, restarted.session()), "{reach:?}");
}

#[test]
fn each_role_passes_a_mint_refusal_and_then_a_coverage_refusal_and_fences_every_page_under_a_higher_session()
 {
    for reach in reaches() {
        let holder = restart_holder();
        let store = restart_store(single(restart_fixture::shard_record(3), reach));
        let before = fences(&store);
        let mut script = restart_script().mapping(reach);
        script.gone_after_ready = true;
        let refused = restart_for(holder, reach)
            .run(&mut client(&store), &restart_fixture::sample(), &mut script)
            .map(drop)
            .unwrap_err();
        assert_eq!(refused.check, SingleReachCheck::Mint, "{reach:?}");
        assert_eq!(refused.recovery, Some(Target::of(&shard_now(&store))));
        assert_eq!(shard_now(&store).attempts, 4, "{reach:?}");
        assert_eq!(
            fences(&store),
            before,
            "{reach:?}: a refused mint fences no page"
        );
        assert!(reruns(&refused, crate::host::Role::Restart), "{reach:?}");
        let sample = restart_fixture::sample();
        coverage_refusal_then_boundary(&store, holder, reach, &sample, restart_script);

        let holder = fresh_fixture::holder();
        let store = fresh_store(single(fresh_fixture::shard_record(0), reach));
        let before = fences(&store);
        let mut local = Locals::default();
        let mut script = fresh_script().mapping(reach);
        script.gone_after_ready = true;
        let refused = fresh_for(reach)
            .run(&mut client(&store), &mut local, &mut script)
            .map(drop)
            .unwrap_err();
        assert_eq!(refused.check, SingleReachCheck::Mint, "{reach:?}");
        assert_eq!(refused.recovery, Some(Target::of(&shard_now(&store))));
        assert_eq!(shard_now(&store).attempts, 1, "{reach:?}");
        assert_eq!(
            fences(&store),
            before,
            "{reach:?}: a refused mint fences no page"
        );
        assert!(reruns(&refused, crate::host::Role::Fresh), "{reach:?}");
        coverage_refusal_then_boundary(&store, holder, reach, &local, fresh_script);
    }
}

fn fresh_refused_with_no_write(
    record: ShardRecord,
    volume: VolumeRecord,
    mut local: Locals,
) -> (SingleReachCheck, Locals) {
    let store = created(record, |shared| {
        fresh_fixture::store(shared, volume.clone())
    });
    let key = Key::Volume(volume.volume);
    let commits = store.0.borrow().commit_count(&key);
    let mut script = fresh_script();
    let refused = fresh_refuses(&store, &mut local, &mut script);
    assert!(
        script.calls().is_empty(),
        "{:?}: no device call",
        refused.check
    );
    assert_eq!(shard_now(&store), record, "{:?}: no bump", refused.check);
    assert_eq!(
        store.0.borrow().commit_count(&key),
        commits,
        "{:?}: no enrollment write",
        refused.check
    );
    assert_eq!(local.markers, 0, "{:?}: no marker", refused.check);
    (refused.check, local)
}

#[test]
fn each_record_check_of_the_fresh_sequence_refuses_before_the_local_record_and_any_write() {
    let record = single(fresh_fixture::shard_record(0), instance());
    let retired = VolumeRecord {
        state: VolumeState::Retired,
        ..fresh_fixture::volume_record()
    };
    let (check, local) = fresh_refused_with_no_write(record, retired, Locals::default());
    assert!(matches!(check, SingleReachCheck::Volume(_)), "{check:?}");
    assert_eq!(local.persists, 0);
    let spent = ShardRecord {
        generation: crate::net::ownership::ShardGeneration::new(u64::from(u32::MAX)).unwrap(),
        ..record
    };
    let (check, local) =
        fresh_refused_with_no_write(spent, fresh_fixture::volume_record(), Locals::default());
    assert_eq!(
        check,
        SingleReachCheck::Exhausted(SessionRefusal::GenerationExhausted)
    );
    assert_eq!(local.persists, 0);
    let failing = Locals {
        fail_persist: true,
        ..Locals::default()
    };
    let (check, local) =
        fresh_refused_with_no_write(record, fresh_fixture::volume_record(), failing);
    assert_eq!(
        check,
        SingleReachCheck::Persist(AdmissionError::UNWRITTEN),
        "the unchanged fixture passes every record check and reaches the local record"
    );
    assert_eq!(local.persists, 1);
}

#[test]
fn a_page_cap_below_the_empty_page_refuses_in_each_record_step_before_any_write_or_device_call() {
    use crate::host::{Exit, Role};
    use crate::storage::page_coverage::{FencingRefusal, page_len};
    let empty = u32::try_from(page_len(0)).unwrap();
    let capped = |record: ShardRecord, cap: u32| ShardRecord {
        page_cap: std::num::NonZeroU32::new(cap).unwrap(),
        ..record
    };
    let refusal = SingleReachCheck::Coverage(FenceRefused::Fencing(FencingRefusal::PageCap));
    let parks = |check: &SingleReachCheck, role, attempts| {
        let record = capped(restart_fixture::shard_record(attempts), empty - 1);
        let refused = Refused {
            check: check.clone(),
            recovery: Some(Target::of(&record)),
        };
        crate::host::recover::single_exit(&refused, role).0
            == Exit::Refused(crate::host::Refusal::SingleReach(check.clone()))
    };

    let fresh = single(fresh_fixture::shard_record(0), instance());
    let (check, local) = fresh_refused_with_no_write(
        capped(fresh, empty - 1),
        fresh_fixture::volume_record(),
        Locals::default(),
    );
    assert_eq!(check, refusal, "fresh, one byte below the empty page");
    assert_eq!(local.persists, 0, "no host-local record");
    assert!(parks(&check, Role::Fresh, 0));
    let failing = Locals {
        fail_persist: true,
        ..Locals::default()
    };
    let (check, local) = fresh_refused_with_no_write(
        capped(fresh, empty),
        fresh_fixture::volume_record(),
        failing,
    );
    assert_eq!(
        check,
        SingleReachCheck::Persist(AdmissionError::UNWRITTEN),
        "fresh, at the empty page: the record step passes and the local record is next"
    );
    assert_eq!(local.persists, 1);

    let restart = single(restart_fixture::shard_record(3), instance());
    let below = capped(restart, empty - 1);
    let store = restart_store(below);
    let mut script = restart_script();
    let refused = restarted(&store, &mut script).map(drop).unwrap_err();
    assert_eq!(
        refused.check, refusal,
        "restart, one byte below the empty page"
    );
    assert!(script.calls().is_empty(), "no device call");
    assert_eq!(shard_now(&store), below, "no bump");
    assert!(parks(&refused.check, Role::Restart, 3));
    let at = capped(restart, empty);
    let store = restart_store(at);
    let mut script = Script {
        stop: Some("start"),
        ..restart_script()
    };
    let refused = restarted(&store, &mut script).map(drop).unwrap_err();
    assert_eq!(
        refused.check,
        SingleReachCheck::Driver(Driver::LiveQueues),
        "restart, at the empty page: the record step passes and the connect is next"
    );
    assert_eq!(script.calls(), ["start"]);
    assert_eq!(shard_now(&store), at, "no bump");
}

#[test]
fn a_window_above_the_ceiling_refuses_in_each_record_step_and_starts_once_corrected() {
    let bounds = |window| bounds_with(limits(), window, 0);
    let refusal = (SingleReachCheck::Window(10_000_001), None);
    for generation in [1, 3] {
        let at = |record: ShardRecord| ShardRecord {
            generation: crate::net::ownership::ShardGeneration::new(generation).unwrap(),
            ..single(record, instance())
        };

        let record = at(fresh_fixture::shard_record(0));
        let store = fresh_store(record);
        let received = restart_fixture::writes(&store);
        let (mut local, mut script) = (Locals::default(), fresh_script());
        let over = Fresh {
            bounds: bounds(10_000_001),
            ..fresh_for(instance())
        };
        let refused = over.run(&mut client(&store), &mut local, &mut script);
        let refused = refused.map(drop).unwrap_err();
        assert_eq!((refused.check, refused.recovery), refusal, "{generation}");
        assert_eq!(restart_fixture::writes(&store), received, "no store write");
        assert_eq!(local.persists, 0, "no host-local record");
        assert!(script.calls().is_empty(), "no device call");
        let corrected = Fresh {
            bounds: bounds(10_000_000),
            ..over
        };
        let started = corrected.run(&mut client(&store), &mut local, &mut script);
        assert!(
            started.is_ok(),
            "{generation}: a fresh start at the ceiling"
        );

        let record = at(restart_fixture::shard_record(3));
        let store = restart_store(record);
        let received = restart_fixture::writes(&store);
        let (local, mut script) = (restart_fixture::sample(), restart_script());
        let over = Restart {
            bounds: bounds(10_000_001),
            ..restart_for(restart_holder(), instance())
        };
        let refused = over.run(&mut client(&store), &local, &mut script);
        let refused = refused.map(drop).unwrap_err();
        assert_eq!((refused.check, refused.recovery), refusal, "{generation}");
        assert_eq!(restart_fixture::writes(&store), received, "no store write");
        assert!(script.calls().is_empty(), "no device call");
        let held = crate::storage::StartRefusal::Window(10_000_001);
        assert_eq!(held.stage(), "plan");
        assert_eq!(
            admits(&record, &bounds(10_000_001), None),
            Err(held),
            "{generation}: the start admission over the window the restart refuses"
        );
        assert_eq!(
            admits(&record, &bounds(10_000_000), None),
            Ok(()),
            "{generation}: the start admission at the ceiling"
        );
        let corrected = Restart {
            bounds: bounds(10_000_000),
            ..over
        };
        let started = corrected.run(&mut client(&store), &local, &mut script);
        assert!(started.is_ok(), "{generation}: a restart at the ceiling");
    }
}

#[test]
fn a_single_reach_restart_over_a_stored_account_refuses_in_its_record_step_with_no_device_call() {
    use crate::failover::records::CodecError;
    let restart = single(restart_fixture::shard_record(3), instance());
    let store = restart_store(restart);
    let held = crate::storage::store_tests::accounted(restart);
    crate::storage::store_tests::plant_chain(&store, &held);
    let unwritten = restart_fixture::writes(&store);
    let mut script = restart_script();
    let refused = restarted(&store, &mut script).map(drop).unwrap_err();
    let unstored = SingleReachCheck::Records(StoreError::Codec(CodecError::Field));
    assert_eq!((refused.check, refused.recovery), (unstored, None));
    assert!(script.calls().is_empty(), "no device call");
    assert_eq!(
        (restart_fixture::writes(&store), shard_now(&store)),
        (unwritten, held)
    );
}

#[test]
fn a_single_reach_record_past_the_last_lsn_refuses_in_each_record_step_before_any_write_or_device_call()
 {
    use crate::failover::records::LabelState;
    use crate::host::{Exit, Role};
    use crate::storage::FormatId;
    use crate::storage::store_tests::{
        NARROW_LIMIT as LSN_LIMIT, ending_at, narrow_writer, plant_chain,
    };
    let narrow = narrow_writer();
    let parks = |refused: &Refused, role| {
        crate::host::recover::single_exit(refused, role).0
            == Exit::Refused(crate::host::Refusal::SingleReach(refused.check.clone()))
    };

    let committed = Label {
        state: LabelState::Committed,
        id: FormatId([0x5a; 16]),
    };
    let restart = ShardRecord {
        label: Some(committed),
        ..single(restart_fixture::shard_record(3), instance())
    };
    let store = restart_store(restart);
    let past = ending_at(restart, LSN_LIMIT + 9);
    let wide_restart = past;
    plant_chain(&store, &past);
    let unwritten = restart_fixture::writes(&store);
    let mut script = restart_script();
    let refused = restarted(&store, &mut script).map(drop).unwrap_err();
    assert_eq!(
        (refused.check.clone(), refused.recovery),
        (
            SingleReachCheck::PastLimit(PastLimit {
                version: 7,
                ..restart_fixture::past_limit(3)
            }),
            None
        ),
        "restart, a chain that ends past the last LSN's successor"
    );
    assert!(script.calls().is_empty(), "no device call");
    assert_eq!(restart_fixture::writes(&store), unwritten, "no write");
    assert_eq!(shard_now(&store), past, "no bump");
    assert!(parks(&refused, Role::Restart));
    let elsewhere = ShardRecord {
        owner: crate::failover::sim::host(99),
        ..past
    };
    plant_chain(&store, &elsewhere);
    let unwritten = restart_fixture::writes(&store);
    let mut script = restart_script();
    let refused = restarted(&store, &mut script).map(drop).unwrap_err();
    assert_eq!(
        refused.check,
        SingleReachCheck::Deposed,
        "restart, a chain past the last LSN under another owner refuses at the ownership check"
    );
    assert!(script.calls().is_empty(), "no device call");
    assert_eq!(restart_fixture::writes(&store), unwritten, "no write");
    let at = ending_at(restart, LSN_LIMIT + 1);
    plant_chain(&store, &at);
    let mut script = Script {
        stop: Some("start"),
        ..restart_script()
    };
    let refused = restarted(&store, &mut script).map(drop).unwrap_err();
    assert_eq!(
        refused.check,
        SingleReachCheck::Driver(Driver::LiveQueues),
        "restart, a chain that ends at the last LSN's successor: the record step passes and the connect is next"
    );
    assert_eq!(script.calls(), ["start"]);

    let fresh = single(fresh_fixture::shard_record(0), instance());
    let store = fresh_store(fresh);
    let past = ending_at(fresh, LSN_LIMIT + 2);
    plant_chain(&store, &past);
    let unwritten = restart_fixture::writes(&store);
    let (mut local, mut script) = (Locals::default(), fresh_script());
    let refused = fresh_refuses(&store, &mut local, &mut script);
    assert_eq!(
        (refused.check.clone(), refused.recovery),
        (
            SingleReachCheck::PastLimit(PastLimit {
                version: 7,
                ..restart_fixture::past_limit(0)
            }),
            None
        ),
        "fresh, a cut past the last LSN's successor"
    );
    assert!(script.calls().is_empty(), "no device call");
    assert_eq!(local.persists, 0, "no host-local record");
    assert_eq!(restart_fixture::writes(&store), unwritten, "no write");
    assert_eq!(shard_now(&store), past, "no bump");
    assert!(parks(&refused, Role::Fresh));
    let elsewhere = ShardRecord {
        owner: crate::failover::sim::host(99),
        ..past
    };
    plant_chain(&store, &elsewhere);
    let unwritten = restart_fixture::writes(&store);
    let refused = fresh_refuses(&store, &mut local, &mut script);
    assert_eq!(
        refused.check,
        SingleReachCheck::Deposed,
        "fresh, a cut past the last LSN under another owner refuses at the ownership check"
    );
    assert!(script.calls().is_empty(), "no device call");
    assert_eq!(local.persists, 0, "no host-local record");
    assert_eq!(restart_fixture::writes(&store), unwritten, "no write");
    plant_chain(&store, &ending_at(fresh, LSN_LIMIT + 1));
    let refused = fresh_refuses(&store, &mut local, &mut script);
    assert_eq!(
        refused.check,
        SingleReachCheck::Named,
        "fresh, a cut at the last LSN's successor: the limit check passes and the named checkpoint refuses"
    );

    drop(narrow);
    let store = restart_store(restart);
    plant_chain(&store, &wide_restart);
    let mut script = restart_script();
    let outcome = restarted(&store, &mut script).map(drop);
    let bumped = shard_now(&store);
    assert_eq!(
        (
            bumped.attempts,
            bumped.version(),
            bumped.cut,
            bumped.ancestry
        ),
        (4, 7, wide_restart.cut, wide_restart.ancestry),
        "this build's restart bumps the same chain in the wide version of its length: {outcome:?}"
    );
    let store = fresh_store(fresh);
    plant_chain(&store, &past);
    let (mut local, mut script) = (Locals::default(), fresh_script());
    let refused = fresh_refuses(&store, &mut local, &mut script);
    assert_eq!(
        refused.check,
        SingleReachCheck::Named,
        "this build's fresh acquisition passes the same cut through the limit check"
    );
}

#[test]
fn negative_control_a_single_reach_restart_without_the_limit_check_calls_the_device_and_holds_on_its_bump()
 {
    use crate::failover::records::{CodecError, LabelState, UNLIMITED};
    use crate::storage::FormatId;
    use crate::storage::store::StoreError;
    use crate::storage::store_tests::{
        NARROW_LIMIT as LSN_LIMIT, ending_at, narrow_writer, plant_chain,
    };
    let _narrow = narrow_writer();
    let committed = Label {
        state: LabelState::Committed,
        id: FormatId([0x5a; 16]),
    };
    let restart = ShardRecord {
        label: Some(committed),
        ..single(restart_fixture::shard_record(3), instance())
    };
    let store = restart_store(restart);
    plant_chain(&store, &ending_at(restart, LSN_LIMIT + 9));
    let mut script = restart_script();
    UNLIMITED.with(|plant| plant.set(true));
    let refused = restarted(&store, &mut script).map(drop).unwrap_err();
    UNLIMITED.with(|plant| plant.set(false));
    assert_eq!(
        (
            refused.check,
            refused.recovery.map(|target| target.attempts)
        ),
        (
            SingleReachCheck::Bump(StoreError::Codec(CodecError::Field)),
            Some(3)
        ),
        "the bump's codec names the state and the restart holds"
    );
    assert!(
        !script.calls().is_empty(),
        "device calls precede the bump: {:?}",
        script.calls()
    );
}

#[test]
fn a_host_local_record_bound_to_another_instance_refuses_the_fresh_sequence_before_its_enrollment()
{
    let record = single(fresh_fixture::shard_record(0), instance());
    let own = fresh_fixture::local_record();
    let elsewhere = LocalRecord::fresh(
        crate::failover::record::Binding {
            instance: "i-0fedcba9876543210".into(),
            ..own.binding().clone()
        },
        crate::failover::records::attachment_key(0).unwrap(),
        || Some(own.pair().exhid.bytes()),
    )
    .unwrap();
    let local = Locals {
        record: Some(elsewhere),
        ..Locals::default()
    };
    let (check, local) = fresh_refused_with_no_write(record, fresh_fixture::volume_record(), local);
    assert_eq!(check, SingleReachCheck::Local(Local::Binding));
    assert_eq!(
        local.persists, 1,
        "the refusal follows the local record's read"
    );
}

#[test]
fn a_confirm_that_loses_its_version_condition_to_a_same_value_write_confirms_by_a_second_write() {
    let store = fresh_store(single(fresh_fixture::shard_record(0), instance()));
    let before = shard_version(&store);
    let writer = store.clone();
    let mut script = fresh_script().on("mint", move || {
        let mut other = client(&writer);
        let read = other.read::<ShardRecord>(Key::Shard(shard())).unwrap();
        let same = *read.value();
        other.replace(&read, same).unwrap();
    });
    let mut local = Locals::default();
    let (activated, _) = activated(&store, &mut local, &mut script)
        .expect("a same-value write behind the bump leaves the tenure");
    assert!(
        !local.stands(),
        "the hold is released behind the second confirming write"
    );
    assert_eq!(
        shard_version(&store),
        before + 3,
        "the bump, the other writer's rewrite and the second confirming write"
    );
    assert_eq!(shard_now(&store).attempts, 1);
    assert!(fenced_under(&store, activated.session()));
}

#[test]
fn single_reach_check_origin_on_a_volume_of_snapshot_or_clone_lineage() {
    for lineage in [Lineage::Snapshot, Lineage::Clone] {
        let record = single(fresh_fixture::shard_record(0), instance());
        let volume = VolumeRecord {
            lineage,
            ..fresh_fixture::volume_record()
        };
        let (check, local) = fresh_refused_with_no_write(record, volume, Locals::default());
        assert_eq!(check, SingleReachCheck::Origin, "{lineage:?}");
        assert_eq!(local.persists, 0, "{lineage:?}");
    }
}

fn rewrites_the_same_value(writer: Shared) -> impl FnOnce() + 'static {
    move || {
        let mut other = client(&writer);
        let read = other.read::<ShardRecord>(Key::Shard(shard())).unwrap();
        let same = *read.value();
        other.replace(&read, same).unwrap();
    }
}

#[test]
fn a_final_confirming_write_that_loses_its_version_condition_ends_the_attempt_with_no_page_fenced()
{
    let store = fresh_store(single(fresh_fixture::shard_record(0), instance()));
    let before = fences(&store);
    let mut script = fresh_script().on("mint", rewrites_the_same_value(store.clone()));
    let again: Box<dyn FnOnce()> = Box::new(rewrites_the_same_value(store.clone()));
    let mut racing = Client::open(
        BeforeShardWrite(store.clone(), 3, Some(again), None),
        crate::storage::store::sim::MemLog::default(),
    )
    .unwrap();
    let mut local = Locals::default();
    let refused = fresh_for(instance())
        .run(&mut racing, &mut local, &mut script)
        .map(drop)
        .unwrap_err();
    assert_eq!(
        refused.check,
        SingleReachCheck::Confirm(StoreError::Refused(Refusal::Condition)),
        "a final confirming write with no acknowledgment confirms nothing"
    );
    assert!(
        local.stands(),
        "the hold stands behind a final confirming write that confirmed nothing"
    );
    assert_eq!(shard_now(&store).attempts, 1);
    assert_eq!(fences(&store), before, "no page fenced");
    assert!(reruns(&refused, crate::host::Role::Fresh));
}

#[test]
fn a_single_reach_sequence_refuses_a_volume_whose_record_names_another_shard_at_step_one() {
    let another = crate::net::ownership::Shard::new(shard().get() + 1).unwrap();
    let foreign = SingleReachCheck::Volume(Trigger::VolumeState);
    for (named, passes) in [(None, false), (Some(shard()), true), (Some(another), false)] {
        let restarting = single(restart_fixture::shard_record(3), instance());
        let held = VolumeRecord {
            shard: named,
            ..restart_fixture::volume_record()
        };
        let first = single(fresh_fixture::shard_record(0), instance());
        let unactivated = VolumeRecord {
            shard: named,
            ..fresh_fixture::volume_record()
        };
        if passes {
            let store = created(restarting, |shared| restart_fixture::store(shared, held));
            let (restarted, _) = restarted(&store, &mut restart_script())
                .unwrap_or_else(|refused| panic!("naming {named:?}: {:?}", refused.check));
            assert_eq!(
                restarted.session().target(),
                Target::of(&shard_now(&store)),
                "naming {named:?}"
            );
            let store = created(first, |shared| fresh_fixture::store(shared, unactivated));
            let (activated, _) = activated(&store, &mut Locals::default(), &mut fresh_script())
                .unwrap_or_else(|refused| panic!("naming {named:?}: {:?}", refused.check));
            assert_eq!(
                activated.session().target(),
                Target::of(&shard_now(&store)),
                "naming {named:?}"
            );
            continue;
        }
        assert_eq!(
            refused_before_device(restarting, held),
            foreign,
            "naming {named:?}"
        );
        let (check, local) = fresh_refused_with_no_write(first, unactivated, Locals::default());
        assert_eq!(check, foreign, "naming {named:?}");
        assert_eq!(local.persists, 0, "no local record");
    }
}
