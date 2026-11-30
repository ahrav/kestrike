use std::cell::{Cell, RefCell};

use super::*;
use crate::bind::DeviceKind;
use crate::failover::fresh::tests as fresh_fixture;
use crate::failover::record::LocalRecord;
use crate::failover::records::{ATTEMPTS_MAX, CoveragePage, VolumeState};
use crate::failover::restart::tests as restart_fixture;
use crate::storage::device::reach_of;
use crate::storage::gate_fixture::{bounds_of, limits};
use crate::storage::store::sim::{Arm, Shared};
use crate::storage::store_tests::{client, shard};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Plant {
    MintWithoutBump,
    AcceptsUnready,
    ConnectBeforeBump,
    RetainsMarker,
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
    reach_of(DeviceKind::Nvme, (0x1d0f, 0xcd01))
}

pub(crate) fn execution_bytes() -> Execution {
    execution(b"incarnation-7")
}

pub(crate) fn single(record: ShardRecord, reach: Reach) -> ShardRecord {
    ShardRecord {
        reach,
        spare: None,
        standby: None,
        ..record
    }
}

type Hook = (&'static str, Box<dyn FnOnce()>);

pub(crate) struct Script {
    pub(crate) log: RefCell<Vec<&'static str>>,
    pub(crate) built: Statement,
    pub(crate) statement: Cell<Statement>,
    pub(crate) own: Pair,
    pub(crate) stop: Option<&'static str>,
    pub(crate) attach: Option<SpdkAttachError>,
    pub(crate) gone_after_ready: bool,
    pub(crate) hook: RefCell<Option<Hook>>,
}

impl Script {
    pub(crate) fn new(own: Pair) -> Self {
        Self {
            log: RefCell::default(),
            built: Statement::SingleReach,
            statement: Cell::new(Statement::SingleReach),
            own,
            stop: None,
            attach: None,
            gone_after_ready: false,
            hook: RefCell::new(None),
        }
    }

    pub(crate) fn on(self, at: &'static str, hook: impl FnOnce() + 'static) -> Self {
        *self.hook.borrow_mut() = Some((at, Box::new(hook)));
        self
    }

    fn call(&self, name: &'static str) -> bool {
        self.log.borrow_mut().push(name);
        let due = self
            .hook
            .borrow()
            .as_ref()
            .is_some_and(|(at, _)| *at == name);
        if due {
            let (_, hook) = self.hook.borrow_mut().take().unwrap();
            hook();
        }
        self.stop != Some(name)
    }

    pub(crate) fn calls(&self) -> Vec<&'static str> {
        self.log.borrow().clone()
    }
}

impl Device for Script {
    fn built(&self) -> Statement {
        self.built
    }

    fn start(&mut self) -> Result<(), Start> {
        if let Some(error) = self.attach.clone() {
            self.log.borrow_mut().push("start");
            return Err(Start::Attach(error));
        }
        match self.call("start") {
            true => Ok(()),
            false => Err(Start::Driver(Driver::LiveQueues)),
        }
    }

    fn ready(&mut self) -> Result<Statement, Failed> {
        if !self.call("ready") {
            return Err(Failed(None));
        }
        let stated = self.statement.get();
        if self.gone_after_ready {
            self.statement.set(Statement::Neither);
        }
        Ok(stated)
    }

    fn mint(&self, own: Pair) -> Option<Fenced> {
        let stated = self.call("mint") && self.statement.get() == Statement::SingleReach;
        (stated && own == self.own).then(|| Fenced::assumed_for(own))
    }
}

#[derive(Default)]
pub(crate) struct Locals {
    pub(crate) record: Option<LocalRecord>,
    pub(crate) fail_persist: bool,
    pub(crate) persists: usize,
    pub(crate) markers: usize,
}

impl LocalSource for Locals {
    fn local(&self) -> Result<LocalRecord, Local> {
        self.record.clone().ok_or(Local::Absent)
    }
}

impl LocalRecords for Locals {
    fn persist(
        &mut self,
        _: &Holder,
        attempt: u32,
        _: crate::failover::identity::Key,
    ) -> Result<LocalRecord, AdmissionError> {
        if attempt > 0 {
            return Err(AdmissionError::AttemptConsumed);
        }
        self.persists += 1;
        self.record.get_or_insert_with(fresh_fixture::local_record);
        if self.fail_persist {
            return Err(AdmissionError::DurableWrite);
        }
        Ok(self.record.clone().unwrap())
    }

    fn retain_refusal(&mut self, _: &LocalRecord) -> Result<(), AdmissionError> {
        self.markers += 1;
        Ok(())
    }

    fn release_refusal(&mut self, _: &LocalRecord) -> Result<(), AdmissionError> {
        self.markers += 1;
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
        intervals: 4,
    }
}

pub(crate) fn fresh_for(reach: Reach) -> Fresh {
    Fresh {
        shard: shard(),
        holder: fresh_fixture::holder(),
        reach,
        execution: execution_bytes(),
        bounds: bounds_of(limits()),
        intervals: 4,
    }
}

fn restart_holder() -> Holder {
    restart_fixture::restart().holder
}

pub(crate) fn restart_store(record: ShardRecord) -> Shared {
    restart_fixture::store(record, restart_fixture::volume_record())
}

pub(crate) fn fresh_store(record: ShardRecord) -> Shared {
    fresh_fixture::store(record, fresh_fixture::volume_record())
}

fn shard_now(store: &Shared) -> ShardRecord {
    restart_fixture::shard_now(store)
}

fn shard_version(store: &Shared) -> usize {
    store.0.borrow().commit_count(&Key::Shard(shard()))
}

fn restarted(store: &Shared, script: &mut Script) -> Result<(Restarted, Option<Label>), Refused> {
    restart_for(restart_holder(), instance()).run(
        &mut client(store),
        &restart_fixture::sample(),
        script,
    )
}

fn activated(
    store: &Shared,
    local: &mut Locals,
    script: &mut Script,
) -> Result<(Activated, Option<Label>), Refused> {
    fresh_for(instance()).run(&mut client(store), local, script)
}

fn restart_script() -> Script {
    Script::new(restart_fixture::own())
}

fn fresh_script() -> Script {
    Script::new(fresh_fixture::own())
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
}

#[derive(Debug, Clone, Copy)]
enum RestartCrash {
    Local,
    Connect,
    Ready,
    Bump(Arm),
    Mint,
    PartialFence,
}

fn fence_page_zero(store: &Shared) {
    let record = shard_now(store);
    let session = crate::storage::session_at(record.generation.get(), record.attempts - 1);
    let mut seed = client(store);
    let page = seed.read::<CoveragePage>(Key::Page(shard(), 0)).unwrap();
    let fenced = CoveragePage {
        fence: session.get(),
        ..page.value().clone()
    };
    seed.replace(&page, fenced).unwrap();
}

#[test]
fn the_restart_crash_table_reaches_fb_again_from_the_e_it_reads() {
    let rows = [
        RestartCrash::Local,
        RestartCrash::Connect,
        RestartCrash::Ready,
        RestartCrash::Bump(Arm::Unavailable),
        RestartCrash::Bump(Arm::Timeout { commit: false }),
        RestartCrash::Bump(Arm::Timeout { commit: true }),
        RestartCrash::Bump(Arm::Failure { commit: true }),
        RestartCrash::Mint,
        RestartCrash::PartialFence,
    ];
    let n = 3;
    for row in rows {
        let store = restart_store(single(restart_fixture::shard_record(n), instance()));
        let mut script = restart_script();
        let first = match row {
            RestartCrash::Local => restart_for(restart_holder(), instance()).run(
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
                restarted(&store, &mut script)
            }
            RestartCrash::Bump(arm) => {
                store.schedule(Arm::Pass);
                store.schedule(Arm::Pass);
                store.schedule(arm);
                restarted(&store, &mut script)
            }
            RestartCrash::PartialFence => {
                script.stop = Some("mint");
                let crashed = restarted(&store, &mut script);
                fence_page_zero(&store);
                crashed
            }
        };
        let refused = first.map(drop).expect_err("the crash ends the run");
        let committed = shard_now(&store).attempts - n;
        let expected = match row {
            RestartCrash::Local | RestartCrash::Connect | RestartCrash::Ready => 0,
            RestartCrash::Bump(Arm::Timeout { commit } | Arm::Failure { commit }) => {
                u32::from(commit)
            }
            RestartCrash::Bump(_) => 0,
            RestartCrash::Mint | RestartCrash::PartialFence => 1,
        };
        assert_eq!(committed, expected, "{row:?}: E after the crash");
        let minted = matches!(row, RestartCrash::Mint | RestartCrash::PartialFence);
        assert_eq!(
            script.calls().contains(&"mint"),
            minted,
            "{row:?}: a mint call only behind the acknowledged bump"
        );
        assert_eq!(refused.check == SingleReachCheck::Mint, minted, "{row:?}");
        let read = shard_now(&store);
        let mut rerun = restart_script();
        let (restarted, _) = restarted(&store, &mut rerun).expect("the rerun reaches FB");
        assert_eq!(
            restarted.session().target().attempts,
            read.attempts + 1,
            "{row:?}: the rerun bumps from the E it reads"
        );
        assert!(
            fenced_under(&store, restarted.session()),
            "{row:?}: the rerun fences every page under its own session"
        );
    }
}

#[derive(Debug, Clone, Copy)]
enum FreshCrash {
    Persist,
    Enroll(Arm),
    Bump(Arm),
    Connect,
    Confirm,
    PartialFence,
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
fn a_single_reach_fresh_stop_behind_its_bump_leaves_no_marker_file_and_the_restart_reads_the_record()
 {
    use crate::bind::authority_tests::{owner_records, owner_setup};
    let setup = owner_setup();
    let store = fresh_store(single(fresh_fixture::shard_record(0), instance()));
    let markers = |setup: &crate::bind::authority_tests::Setup| {
        std::fs::read_dir(&setup.state)
            .unwrap()
            .filter(|entry| {
                let name = entry.as_ref().unwrap().file_name();
                name.to_string_lossy().starts_with("authority-refused-")
            })
            .count()
    };
    for arm in [
        Arm::Pass,
        Arm::Pass,
        Arm::Pass,
        Arm::Timeout { commit: false },
    ] {
        store.schedule(arm);
    }
    let mut script = fresh_script();
    let refused = {
        let mut local = owner_records(&setup);
        fresh_for(instance())
            .run(&mut client(&store), &mut local, &mut script)
            .map(drop)
            .unwrap_err()
    };
    assert_eq!(refused.check, SingleReachCheck::Bump(StoreError::Unknown));
    assert_eq!(markers(&setup), 0, "no marker file behind an unknown bump");
    let mut script = fresh_script();
    script.stop = Some("start");
    let refused = {
        let mut local = owner_records(&setup);
        fresh_for(instance())
            .run(&mut client(&store), &mut local, &mut script)
            .map(drop)
            .unwrap_err()
    };
    assert_eq!(refused.check, SingleReachCheck::Driver(Driver::LiveQueues));
    assert_eq!(shard_now(&store).attempts, 1);
    assert_eq!(markers(&setup), 0, "no marker file behind the bump");
    let (restarted, _) = restart_for(fresh_fixture::holder(), instance())
        .run(&mut client(&store), &setup.lock, &mut fresh_script())
        .expect("the restart reads the host-local record and reaches FB");
    assert_eq!(restarted.session().target().attempts, 2);
    assert_eq!(markers(&setup), 0);
}

fn fresh_crash_table() {
    let rows = [
        FreshCrash::Persist,
        FreshCrash::Enroll(Arm::Timeout { commit: false }),
        FreshCrash::Enroll(Arm::Timeout { commit: true }),
        FreshCrash::Bump(Arm::Timeout { commit: false }),
        FreshCrash::Bump(Arm::Timeout { commit: true }),
        FreshCrash::Bump(Arm::Hold),
        FreshCrash::Connect,
        FreshCrash::Confirm,
        FreshCrash::PartialFence,
    ];
    for row in rows {
        let store = fresh_store(single(fresh_fixture::shard_record(0), instance()));
        let mut local = Locals::default();
        let mut script = fresh_script();
        let passes = match row {
            FreshCrash::Persist | FreshCrash::Connect | FreshCrash::PartialFence => 0,
            FreshCrash::Enroll(_) => 2,
            FreshCrash::Bump(_) => 3,
            FreshCrash::Confirm => 4,
        };
        for _ in 0..passes {
            store.schedule(Arm::Pass);
        }
        match row {
            FreshCrash::Persist => local.fail_persist = true,
            FreshCrash::Enroll(arm) | FreshCrash::Bump(arm) => store.schedule(arm),
            FreshCrash::Confirm => store.schedule(Arm::Unavailable),
            FreshCrash::Connect => script.stop = Some("start"),
            FreshCrash::PartialFence => script.stop = Some("mint"),
        }
        let refused = activated(&store, &mut local, &mut script)
            .map(drop)
            .expect_err("the crash ends the run");
        if matches!(row, FreshCrash::PartialFence) {
            fence_page_zero(&store);
        }
        local.fail_persist = false;
        let expected = match row {
            FreshCrash::Persist | FreshCrash::Enroll(_) => 0,
            FreshCrash::Bump(Arm::Timeout { commit }) => u32::from(commit),
            FreshCrash::Bump(_) => 0,
            FreshCrash::Connect | FreshCrash::Confirm | FreshCrash::PartialFence => 1,
        };
        let after = shard_now(&store).attempts;
        assert_eq!(after, expected, "{row:?}: E after the stop ({refused:?})");
        assert!(
            !script.calls().contains(&"start") || after == 1,
            "{row:?}: no connect at E = 0"
        );
        let (target, fenced) = match after {
            0 => {
                let (activated, _) = activated(&store, &mut local, &mut fresh_script())
                    .expect("the fresh sequence runs again");
                (
                    activated.session().target(),
                    fenced_under(&store, activated.session()),
                )
            }
            _ => {
                let (restarted, _) = restart_for(fresh_fixture::holder(), instance())
                    .run(&mut client(&store), &local, &mut fresh_script())
                    .expect("the restart runs at E = 1");
                (
                    restarted.session().target(),
                    fenced_under(&store, restarted.session()),
                )
            }
        };
        if matches!(row, FreshCrash::Bump(Arm::Hold)) {
            let _ = store.release();
            assert_eq!(
                shard_now(&store).attempts,
                1,
                "at most one of the two bumps commits"
            );
        }
        assert_eq!(target.attempts, after + 1, "{row:?}");
        assert!(fenced, "{row:?}: every page fenced again");
        assert_eq!(local.markers, 0, "{row:?}: no retention marker");
    }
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

fn restart_refuses(store: &Shared, local: &impl LocalSource) -> (Refused, Vec<&'static str>) {
    let mut script = restart_script();
    let refused = restart_for(restart_holder(), instance())
        .run(&mut client(store), local, &mut script)
        .map(drop)
        .unwrap_err();
    (refused, script.calls())
}

fn refused_before_device(record: ShardRecord, volume: VolumeRecord) -> SingleReachCheck {
    let store = restart_fixture::store(record, volume);
    let (refused, calls) = restart_refuses(&store, &restart_fixture::sample());
    assert!(calls.is_empty(), "{:?}: no device call", refused.check);
    assert_eq!(shard_now(&store), record, "{:?}: no write", refused.check);
    refused.check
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

#[test]
fn single_reach_check_origin_ends_with_its_code() {
    let record = single(fresh_fixture::shard_record(0), instance());
    let volume = VolumeRecord {
        source: CreationSource::Foreign,
        ..fresh_fixture::volume_record()
    };
    let store = fresh_fixture::store(record, volume);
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
        SingleReachCheck::Persist(AdmissionError::DurableWrite)
    );
    assert_eq!(shard_now(&store), record);
}

#[test]
fn single_reach_check_enroll_refused_for_an_unattached_host() {
    let record = single(fresh_fixture::shard_record(0), instance());
    let volume = VolumeRecord {
        pairs: vec![crate::failover::records::RecordedPair {
            host: fresh_fixture::holder().host,
            pair: crate::storage::gate_fixture::foreign(),
            attach: 0,
        }],
        ..fresh_fixture::volume_record()
    };
    let store = fresh_fixture::store(record, volume);
    let mut script = fresh_script();
    let refused = fresh_refuses(&store, &mut Locals::default(), &mut script);
    assert!(
        matches!(refused.check, SingleReachCheck::EnrollRefused(_)),
        "{refused:?}"
    );
    assert!(script.calls().is_empty());
    assert_eq!(shard_now(&store), record);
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
    let refused = fresh_refuses(&store, &mut Locals::default(), &mut fresh_script());
    assert_eq!(
        refused.check,
        SingleReachCheck::Confirm(StoreError::Unknown)
    );
    assert_eq!(shard_now(&store).attempts, 1);
}

#[test]
fn single_reach_check_superseded_when_another_tenure_moves_the_record() {
    let store = fresh_store(single(fresh_fixture::shard_record(0), instance()));
    let writer = store.clone();
    let mut script = fresh_script().on("mint", move || {
        let mut other = client(&writer);
        let read = other.read::<ShardRecord>(Key::Shard(shard())).unwrap();
        other.bump(&read).unwrap();
    });
    let refused = fresh_refuses(&store, &mut Locals::default(), &mut script);
    assert_eq!(refused.check, SingleReachCheck::Superseded);
    assert_eq!(shard_now(&store).attempts, 2);
}

#[test]
fn single_reach_check_named_when_a_checkpoint_appears() {
    let named = crate::failover::records::NamedCheckpoint {
        slot: 1,
        session: crate::storage::session_at(3, 0).get(),
        capture: 3,
        units: 2,
    };
    let record = ShardRecord {
        checkpoint: Some(named),
        cut: 5,
        ..single(fresh_fixture::shard_record(0), instance())
    };
    let store = fresh_store(record);
    let refused = fresh_refuses(&store, &mut Locals::default(), &mut fresh_script());
    assert_eq!(refused.check, SingleReachCheck::Named);
    assert_eq!(shard_now(&store).attempts, 1);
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
fn a_bound_bump_of_a_shared_record_refuses_before_any_request() {
    let store = restart_store(restart_fixture::shard_record(3));
    let mut writer = client(&store);
    let read = writer.read::<ShardRecord>(Key::Shard(shard())).unwrap();
    let before = shard_version(&store);
    let binding = TenureBinding {
        instance: restart_holder().instance,
        execution: execution_bytes(),
    };
    assert!(matches!(
        writer.bump_bound(&read, binding),
        Err(StoreError::Codec(_))
    ));
    assert_eq!(shard_version(&store), before);
    let exhausted = ShardRecord {
        attempts: ATTEMPTS_MAX,
        ..*read.value()
    };
    assert_eq!(
        crate::failover::flip::bound(&exhausted, binding),
        Err(crate::failover::flip::TenureRefusal::AttemptsExhausted)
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
