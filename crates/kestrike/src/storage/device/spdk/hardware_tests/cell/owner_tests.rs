//! The owner over the simulated disk: each state of the owner file, a refused session, an invalidation and zeroing.

use super::binding::{OwnerLock, Record, RecordStep, SCRIPT, Script, Scripted};
use super::binding_tests::renew;
use super::cap::Capped;
use super::ops::{Class, Drained, Local, Op, Ops, Outcome, Pattern, Pool, Request, Work, content};
use super::owner::{
    self, BUFFER_BYTES, CellRig, Cut, OpenRecord, Opened, OwnerFile, OwnerScope, RETIRING, Refused,
    Shape, Storages, Tenure, Turn, open, remove_store_owned, remove_store_with, stop,
};
use super::sim::Sim;
use super::state;
use crate::failover::records::NamedCheckpoint;
use crate::storage::device::sim::{Media, QuiesceMode, SimControl, SimDisk};
use crate::storage::layout::ObjectGeometry;
use crate::storage::test_platform::TestPlatform;
use crate::storage::volume_fixture::pools_with;
use crate::storage::warm_cycle::{Captured, Patience, Rig, RigVolume, install_run};
use crate::storage::{
    BufferArena, CommandToken, DeviceStatus, Operation, PoolKind, ReadEvent, ReadOp, ReadStatus,
    ServingAuthority, Storage, VerifiedReadInfo,
};

/// A cell case's build directory. In the head's tree `new` makes it under the base that the crate's selection
/// returns, `select` of `crates/kestrike/src/scratch.rs`: the canonical form of the temporary directory where the
/// crate's rule admits it, and otherwise the checked fallback under the home directory. Where the selection
/// refuses, `new` panics with its refusal: the rule admits neither candidate, the rule refuses the temporary
/// directory and `HOME` names no absolute fallback, or the selection refuses the effective user by its reading
/// of the kernel's overflow user ID. In a start tree, whose crate holds no selection, `new` makes it under the
/// temporary directory as the environment spells it, a relative value joined to the working directory. `under`
/// makes it under the directory its caller names and checks nothing of the way to that directory. `new` and
/// `under` panic where the directory cannot be made or held under their base. This `Scratch` stays apart from
/// the tools crate's checked helper: that helper is test-build code of the tools crate, and this crate has no
/// dependency edge to it.
pub(crate) struct Scratch(super::device_tests::BuildScratch);

impl Scratch {
    pub(crate) fn new() -> Self {
        let selected = std::cell::Cell::new(None);
        super::binding::head_form! {
            let home = std::env::var_os("HOME").map(std::path::PathBuf::from);
            selected.set(Some(Self::selected(&std::env::temp_dir(), home.as_deref())));
        }
        if let Some(scratch) = selected.into_inner() {
            return scratch;
        }
        let base = std::env::temp_dir();
        match base.is_absolute() {
            true => Self::under(&super::binding::scratch_base(base)),
            false => {
                let working = std::env::current_dir().expect("the working directory");
                Self::under(&super::binding::scratch_base(working.join(base)))
            }
        }
    }

    pub(crate) fn under(root: &std::path::Path) -> Self {
        Self(super::device_tests::BuildScratch::made(root, "cell"))
    }

    pub(crate) fn path(&self) -> &std::path::Path {
        self.0.path()
    }

    pub(crate) fn anchored(&self) -> std::path::PathBuf {
        self.0.anchored()
    }

    pub(crate) fn held_at(&self, path: &std::path::Path) -> std::path::PathBuf {
        self.0.held_at(path)
    }

    pub(crate) fn renewed(&self, path: &std::path::Path, made: bool) -> Vec<String> {
        self.0.renewed(path, made)
    }

    pub(crate) fn renewed_keeping(
        &self,
        path: &std::path::Path,
        made: bool,
        kept: &std::fs::File,
    ) -> Vec<String> {
        self.0.renewed_keeping(path, made, kept)
    }

    pub(crate) fn with_state<T>(
        &self,
        write: impl FnOnce(&std::path::Path) -> T,
    ) -> std::io::Result<T> {
        self.0.with_state(write)
    }

    pub(crate) fn state_held(&self) -> std::io::Result<std::fs::File> {
        self.0.state_held()
    }
}

const SEED: u64 = 6;
pub(super) const KEYS: u64 = 12;

pub(super) fn zero<'a, R: CellRig<'a>>(
    rig: &mut R,
    dir: &std::path::Path,
    shape: &Shape,
) -> Result<(), Cut> {
    owner::zero(rig, dir, shape, &mut || Ok(()))
}

pub(super) fn clean_stop<'a, R: CellRig<'a>>(
    rig: &mut R,
    tenure: Tenure<'_, 'a, R::Disk>,
) -> Result<OwnerFile, Cut> {
    owner::clean_stop(rig, tenure, &mut || Ok(()))
}

pub(crate) fn scripted<T>(
    outcomes: Vec<(RecordStep, Scripted)>,
    observe: Box<dyn FnMut(RecordStep)>,
    act: impl FnOnce() -> T,
) -> (T, Vec<(RecordStep, Option<Scripted>)>) {
    let script = Script {
        outcomes,
        reached: Vec::new(),
        observe,
    };
    SCRIPT.with(|slot| *slot.borrow_mut() = Some(script));
    let value = act();
    let script = SCRIPT.with(|slot| slot.borrow_mut().take());
    (value, script.expect("the script this call set").reached)
}

pub(super) fn link_step() -> RecordStep {
    writer_step("Link")
}

pub(super) fn writer_step(name: &str) -> RecordStep {
    static STEPS: std::sync::OnceLock<Vec<RecordStep>> = std::sync::OnceLock::new();
    let steps = STEPS.get_or_init(|| {
        let read = std::thread::spawn(|| {
            let scratch = Scratch::new();
            let publish = || state::publish(scratch.path(), "record", b"one\n");
            let (published, reached) = scripted(vec![], Box::new(|_| {}), publish);
            published.expect("the premise: the publish succeeds");
            reached.into_iter().map(|(step, _)| step).collect()
        });
        read.join().expect("the thread that reads the steps")
    });
    let found = steps.iter().find(|step| format!("{step:?}") == name);
    *found.unwrap_or_else(|| panic!("the record writer takes no step {name}: {steps:?}"))
}

/// `owned` writes a scope line for `line` using the simulated rig's run, cycle, and `bytes`, then writes `line` to the owner file. Device authorization stays unchanged.
pub(super) fn owned(dir: &std::path::Path, line: impl AsRef<[u8]>, bytes: u64) {
    let line = line.as_ref();
    let scope = OwnerScope {
        run: super::sim::RUN.to_owned(),
        cycle: super::sim::CYCLE,
        bytes,
        owner_sha256: super::tools::sha256_of(line),
    };
    state::publish(dir, state::SCOPE, scope.line().as_bytes()).unwrap();
    state::publish(dir, state::OWNER, line).unwrap();
}

/// `authorized_owned` publishes the device's authorization of `line` through `owner::authorize`, then writes the files [`owned`] writes.
pub(super) fn authorized_owned<'a>(
    rig: &impl CellRig<'a>,
    dir: &std::path::Path,
    line: impl AsRef<[u8]>,
    bytes: u64,
) {
    owner::authorize(rig, rig.device_dir().unwrap(), line.as_ref()).unwrap();
    owned(dir, line, bytes);
}

pub(super) fn put(path: &std::path::Path, bytes: &[u8]) -> std::io::Result<()> {
    use std::io::Write;
    use std::os::unix::fs::OpenOptionsExt;
    let mut options = std::fs::OpenOptions::new();
    let mut file = options
        .write(true)
        .create_new(true)
        .mode(0o600)
        .open(path)?;
    file.write_all(bytes)
}

pub(super) fn private(dir: &std::path::Path) {
    use std::os::unix::fs::{DirBuilderExt, PermissionsExt};
    std::fs::DirBuilder::new().mode(0o700).create(dir).unwrap();
    std::fs::set_permissions(dir, std::fs::Permissions::from_mode(0o700)).unwrap();
}

#[test]
fn private_makes_its_directory_at_mode_0700_under_a_set_group_id_parent() {
    use std::os::unix::fs::{MetadataExt, PermissionsExt};
    let scratch = Scratch::new();
    let parent = scratch.path().join("parent");
    std::fs::create_dir(&parent).unwrap();
    std::fs::set_permissions(&parent, std::fs::Permissions::from_mode(0o2700)).unwrap();
    let mode = std::fs::metadata(&parent).unwrap().mode() & 0o7777;
    assert_eq!(mode, 0o2700, "the parent holds the set-group-ID bit");
    let dir = parent.join("state");
    private(&dir);
    assert_eq!(std::fs::metadata(&dir).unwrap().mode() & 0o7777, 0o700);
    assert_eq!(
        super::commands::state_held(&dir, super::commands_tests::euid()).map(drop),
        Ok(())
    );
}

fn retiring(dir: &std::path::Path, removed: &std::path::Path) {
    let root = std::fs::File::open(removed).unwrap();
    let (_, line) = owner::identity(&root).unwrap();
    state::publish(dir, RETIRING, line.as_bytes()).unwrap();
}

/// `landed` runs `act` under `outcomes` and asserts that each scripted outcome landed, in the order scripted.
fn landed<T>(outcomes: Vec<(RecordStep, Scripted)>, act: impl FnOnce() -> T) -> T {
    let (value, reached) = scripted(outcomes.clone(), Box::new(|_| {}), act);
    let wanted = outcomes
        .iter()
        .map(|&(step, outcome)| (step, Some(outcome)));
    let took = (reached.iter().copied()).filter(|(_, outcome)| outcome.is_some());
    assert!(took.eq(wanted), "{reached:?}");
    value
}

fn failing_unlinks<T>(count: usize, act: impl FnOnce() -> T) -> T {
    let refused = (RecordStep::Unlink, Scripted::Errno(libc::EACCES));
    landed(vec![refused; count], act)
}

fn unlink_views<T>(media: &Media, act: impl FnOnce() -> T) -> (T, Vec<bool>, bool) {
    let before = media.borrow().clone();
    let views = std::rc::Rc::new(std::cell::RefCell::new(Vec::new()));
    let (seen, medium, start) = (views.clone(), media.clone(), before.clone());
    let observe = move |step| {
        if step == RecordStep::Unlink {
            seen.borrow_mut().push(*medium.borrow() == start);
        }
    };
    let (value, _) = scripted(Vec::new(), Box::new(observe), act);
    let changed = *media.borrow() != before;
    (value, views.take(), changed)
}

/// `Step` records the attached driver's count of accepted write commands as the record step is reached, or `None` while no driver is attached. `Driver` records whether the owner file exists as the rig hands a driver out. `Stop` records whether the soak store exists as the rig takes a driver back, and that driver's count of accepted write commands.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Mark {
    Step(RecordStep, Option<usize>),
    Driver { owner: bool },
    Stop { store: bool, writes: usize },
}

pub(super) fn marked<'a, T>(
    rig: &mut Sim<'a>,
    dir: &std::path::Path,
    outcomes: Vec<(RecordStep, Scripted)>,
    act: impl FnOnce(&mut Sim<'a>) -> T,
) -> (T, Vec<Mark>) {
    use std::cell::RefCell;
    use std::rc::Rc;
    assert!(rig.watch.is_none(), "marked takes the rig's watch");
    let scripted_ahead = SCRIPT.with(|slot| slot.borrow().is_some());
    assert!(!scripted_ahead, "marked takes the record script");
    let writes = |control: &SimControl| control.accepted(Operation::Write);
    let log = Rc::new(RefCell::new(Vec::new()));
    let live = Rc::new(RefCell::new(rig.control().cloned()));
    let (owner, store) = (dir.join(state::OWNER), dir.join(crate::soak::STORE_DIR));
    let (turns, attached) = (log.clone(), live.clone());
    rig.watch = Some(Box::new(move |control| {
        let mark = match control {
            Some(_) => Mark::Driver {
                owner: owner.exists(),
            },
            None => Mark::Stop {
                store: store.exists(),
                writes: attached.borrow().as_ref().map_or(0, writes),
            },
        };
        *attached.borrow_mut() = control.cloned();
        turns.borrow_mut().push(mark);
    }));
    let (steps, attached) = (log.clone(), live);
    let observe = move |step| {
        let accepted = attached.borrow().as_ref().map(writes);
        steps.borrow_mut().push(Mark::Step(step, accepted));
    };
    let scripted_steps = outcomes.len();
    let (value, reached) = scripted(outcomes, Box::new(observe), || act(rig));
    let landed = reached.iter().filter(|(_, outcome)| outcome.is_some());
    assert_eq!(landed.count(), scripted_steps, "{reached:?}");
    rig.watch = None;
    (value, log.take())
}

pub(super) fn turns(marks: &[Mark]) -> Vec<Mark> {
    let turn = |mark: &&Mark| !matches!(mark, Mark::Step(..));
    marks.iter().filter(turn).copied().collect()
}

fn retired(marks: &[Mark]) -> usize {
    let turn = (marks.iter()).position(|mark| !matches!(mark, Mark::Step(..)));
    let ahead = &marks[..turn.unwrap_or(marks.len())];
    synced_behind(marks, (ahead.iter()).rposition(at(RecordStep::Unlink)))
}

fn at(wanted: RecordStep) -> impl Fn(&Mark) -> bool {
    move |mark| matches!(mark, Mark::Step(step, _) if *step == wanted)
}

/// `synced_behind` returns the index just past the first `DirectorySync` mark at or behind the `Unlink` mark at `unlink`.
fn synced_behind(marks: &[Mark], unlink: Option<usize>) -> usize {
    let unlink = unlink.unwrap_or_else(|| panic!("no unlink: {marks:?}"));
    let sync = (marks[unlink..].iter()).position(at(RecordStep::DirectorySync));
    unlink + sync.unwrap_or_else(|| panic!("no sync behind the unlink: {marks:?}")) + 1
}

/// [`Tight`] records these events in call order. `Poll.loading` reflects the volume's readiness after the rig's step.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Seen {
    Poll { loading: bool },
    Latch,
    Records,
}

pub(crate) struct Tight<'a, const POLLS: usize> {
    pub(crate) sim: Sim<'a>,
    pub(crate) steps: usize,
    fail_at: Option<usize>,
    pub(crate) seen: std::cell::RefCell<Vec<Seen>>,
    /// `step` calls `ahead` with the attached device's control before the simulated rig's step.
    ahead: Option<Ahead>,
    /// On cold fallback, the attach's first poll runs `survey` extra simulation steps, two per buffer-sized chunk of the delta region.
    survey: usize,
    warmed: bool,
    fallback: bool,
}

type Ahead = Box<dyn FnMut(&SimControl)>;

pub(super) const INSTANT: usize = 0;

impl<'a, const POLLS: usize> Tight<'a, POLLS> {
    pub(crate) fn over(sim: Sim<'a>) -> Self {
        let shape = shape();
        let layout = shape.layout().expect("the shape lays out");
        let region =
            crate::failover::records::delta_blocks(&layout) * crate::storage::IO_UNIT as u64;
        Self {
            sim,
            steps: 0,
            fail_at: None,
            seen: Default::default(),
            ahead: None,
            survey: 2 * region.div_ceil(u64::from(shape.values().buffer_bytes)) as usize,
            warmed: false,
            fallback: false,
        }
    }

    fn attaching(&mut self, authority: &ServingAuthority) {
        let warm = super::binding::warm_sourced(authority);
        self.fallback = self.warmed && !warm;
        self.warmed |= warm;
    }
}

impl<'a, const POLLS: usize> Rig<'a> for Tight<'a, POLLS> {
    type Disk = Capped<SimDisk>;

    const PATIENCE: Patience = match POLLS {
        INSTANT => Patience::Wall(std::time::Duration::from_nanos(1)),
        polls => Patience::Polls(polls),
    };

    fn attach<'s>(
        &mut self,
        storage: &'s Storage<TestPlatform>,
        authority: ServingAuthority,
    ) -> RigVolume<'s, 'a, Self::Disk> {
        self.attaching(&authority);
        self.sim.attach(storage, authority)
    }

    fn step(&mut self, volume: &mut RigVolume<'_, 'a, Self::Disk>, out: &mut Vec<ReadEvent<'a>>) {
        self.steps += 1;
        if let (Some(ahead), Some(control)) = (&mut self.ahead, self.sim.control()) {
            ahead(control);
        }
        if std::mem::take(&mut self.fallback) {
            for _ in 0..self.survey {
                self.sim.step(volume, out);
            }
        }
        self.sim.step(volume, out);
        let loading = volume.readiness().initializing();
        self.seen.borrow_mut().push(Seen::Poll { loading });
        if Some(self.steps) == self.fail_at
            && let Some(reach) = &mut self.sim.reach
        {
            reach.failed.get_or_insert_with(|| "Planted".to_owned());
        }
    }

    fn read_failure(&self) -> Option<String> {
        self.seen.borrow_mut().push(Seen::Latch);
        self.sim.read_failure()
    }

    fn fault(&mut self, volume: RigVolume<'_, 'a, Self::Disk>, captured: Captured) {
        self.sim.fault(volume, captured);
    }

    fn close(&mut self, volume: RigVolume<'_, 'a, Self::Disk>) {
        self.sim.close(volume);
    }
}

impl<'a, const POLLS: usize> CellRig<'a> for Tight<'a, POLLS> {
    fn records(&mut self) -> Option<&mut super::binding::Records> {
        self.seen.borrow_mut().push(Seen::Records);
        self.sim.records()
    }

    fn arena(&self) -> &'a BufferArena<TestPlatform> {
        self.sim.arena()
    }

    fn serial(&self) -> &str {
        self.sim.serial()
    }

    fn cap(&self) -> u64 {
        self.sim.cap()
    }

    fn authority(&mut self) -> Result<ServingAuthority, Refused> {
        self.sim.authority()
    }

    fn scope(&self) -> (&str, u64) {
        self.sim.scope()
    }

    fn planner(&self) -> super::shape::Planner {
        self.sim.planner()
    }

    fn try_attach<'s>(
        &mut self,
        storage: &'s Storage<TestPlatform>,
        authority: ServingAuthority,
    ) -> Result<RigVolume<'s, 'a, Self::Disk>, Refused> {
        self.attaching(&authority);
        self.sim.try_attach(storage, authority)
    }

    fn device_dir(&self) -> Result<super::owner::AdmittedDevice<'_>, Refused> {
        self.sim.device_dir()
    }

    fn driver(&mut self) -> Result<Self::Disk, Refused> {
        self.sim.driver()
    }

    fn service(&mut self) {
        self.sim.service();
    }

    fn stop_driver(&mut self, disk: Self::Disk) -> Result<(), Cut> {
        self.sim.stop_driver(disk)
    }
}

pub(crate) fn shape() -> Shape {
    Shape {
        bytes: 64 << 20,
        keys: 24,
        classes: vec![
            Class {
                metadata: 64,
                body: 4096,
            },
            Class {
                metadata: 256,
                body: 200_000,
            },
        ],
        concurrency: 2,
        record: None,
        cpus: None,
    }
}

fn drive_under<'a>(
    rig: &mut Sim<'a>,
    dir: &std::path::Path,
    tenure: &mut Tenure<'_, 'a, Capped<SimDisk>>,
    (seed, requests): (u64, &[Request]),
) -> Vec<Outcome> {
    drive_with(rig, dir, tenure, (seed, &shape().classes), requests)
}

pub(super) fn drive_with<'a>(
    rig: &mut Sim<'a>,
    dir: &std::path::Path,
    tenure: &mut Tenure<'_, 'a, Capped<SimDisk>>,
    (seed, classes): (u64, &[Class]),
    requests: &[Request],
) -> Vec<Outcome> {
    assert_eq!(tenure.marks().dir(), dir);
    let mut ops = Local::new(rig, tenure, seed, classes).expect("a reader");
    let mut outcomes = vec![None; requests.len()];
    let mut ended = Vec::new();
    for (id, request) in requests.iter().enumerate() {
        assert_eq!(
            outcomes[id], None,
            "operation {id} ended ahead of its start"
        );
        outcomes[id] = ops.start(id as u64, *request);
        for _ in 0..65536 {
            if outcomes[id].is_some() {
                break;
            }
            ops.step(&mut ended);
            for (ended, outcome) in ended.drain(..) {
                assert_eq!(ended, id as u64, "operation {ended} ended out of turn");
                let second = outcomes[id].replace(outcome);
                assert_eq!(second, None, "operation {id} ended twice");
            }
        }
    }
    assert_eq!(ops.in_flight(), 0, "{outcomes:?}");
    ops.step(&mut ended);
    assert_eq!(ended, [], "a terminal behind the last operation");
    (outcomes.into_iter())
        .map(|outcome| outcome.expect("ended"))
        .collect()
}

fn overlapped<'a>(
    rig: &mut Sim<'a>,
    dir: &std::path::Path,
    tenure: &mut Tenure<'_, 'a, Capped<SimDisk>>,
    requests: &[Request],
) -> Vec<Outcome> {
    together(rig, dir, tenure, (&shape(), requests))
}

pub(super) fn drive<'a>(
    rig: &mut Sim<'a>,
    dir: &std::path::Path,
    tenure: &mut Tenure<'_, 'a, Capped<SimDisk>>,
    requests: &[Request],
) -> Vec<Outcome> {
    drive_under(rig, dir, tenure, (SEED, requests))
}

fn request(op: Op, key: u64) -> Request {
    Request {
        op,
        key,
        version: 1,
        class: (key % 2) as usize,
    }
}

pub(super) fn all(op: Op) -> Vec<Request> {
    (0..KEYS).map(|key| request(op, key)).collect()
}

pub(super) fn opened<'s, 'a>(
    rig: &mut Sim<'a>,
    dir: &std::path::Path,
    storages: &'s Storages,
) -> (
    OpenRecord,
    Tenure<'s, 'a, super::cap::Capped<crate::storage::device::sim::SimDisk>>,
) {
    let (record, tenure) = open(rig, dir, &shape(), storages, &mut || Ok(()));
    (
        record.clone(),
        tenure.unwrap_or_else(|| panic!("{record:?}")),
    )
}

/// A device with no valid root formats and opens cold; behind fills and a clean stop the next open reads `warm` under a later session, serves every filled key its pattern's bytes and misses a key that was never filled, and the owner file stands because a read acknowledges nothing.
#[test]
fn a_clean_stop_opens_warm_and_serves_every_filled_key() {
    let scratch = Scratch::new();
    let arena = shape().arena(TestPlatform::heap(4096));
    let mut rig = Sim::new(&arena, shape().bytes);
    zero(&mut rig, scratch.path(), &shape()).unwrap();
    let storages = Storages::default();
    let (first, mut tenure) = opened(&mut rig, scratch.path(), &storages);
    assert_eq!(
        (first.open, first.reason_code.as_str()),
        (Opened::Cold, "Open")
    );
    assert!(!first.owner_file && !first.fallback);
    assert_eq!(first.generation, Some(3));
    assert_eq!(first.session.map(|session| session >> 32), Some(3));
    assert_eq!(owner::warm_reads_peak(&first, Some(&tenure)), None);
    assert_eq!(
        first.row(None),
        serde_json::json!({
            "open": "cold",
            "reason_code": "Open",
            "format_version": 0x8004,
            "generation": 3,
            "session": first.session,
            "owner_file": false,
            "fallback": null,
            "warm_reads_peak": null,
            "authority": "fixture",
            "coverage": "harness",
        })
    );
    let acked = drive(&mut rig, scratch.path(), &mut tenure, &all(Op::Fill));
    assert!(
        acked.iter().all(|&outcome| outcome == Outcome::Acked),
        "{acked:?}"
    );
    let file = clean_stop(&mut rig, tenure).unwrap();
    assert_eq!(
        (file.serial.as_str(), file.captured.entries),
        (super::sim::SERIAL, KEYS as usize)
    );
    let text = state::read(scratch.path(), state::OWNER).unwrap().unwrap();
    assert_eq!(OwnerFile::parse(&text), Some(file.clone()));

    let storages = Storages::default();
    let (second, mut tenure) = opened(&mut rig, scratch.path(), &storages);
    assert_eq!(
        (second.open, second.reason_code.as_str()),
        (Opened::Warm, "Open")
    );
    assert!(second.owner_file && !second.fallback);
    assert!(second.session > Some(file.session));
    let peak = super::binding::warm_reads_peak(tenure.volume());
    assert!(peak.is_none_or(|peak| peak == 1), "{peak:?}");
    assert_eq!(owner::warm_reads_peak(&second, Some(&tenure)), peak);
    let mut stated = serde_json::json!({
        "open": "warm",
        "reason_code": "Open",
        "format_version": 0x8004,
        "generation": 3,
        "session": second.session,
        "owner_file": true,
        "fallback": null,
        "authority": "fixture",
        "coverage": "harness",
    });
    if let Some(peak) = peak {
        stated["warm_reads_peak"] = peak.into();
    }
    assert_eq!(second.row(peak), stated);
    let hits = drive(&mut rig, scratch.path(), &mut tenure, &all(Op::Get));
    assert!(
        hits.iter().all(|&outcome| outcome == Outcome::Hit),
        "{hits:?}"
    );
    let missed = drive(
        &mut rig,
        scratch.path(),
        &mut tenure,
        &[request(Op::Get, KEYS)],
    );
    assert_eq!(missed, [Outcome::Miss]);
    assert!(
        state::read(scratch.path(), state::OWNER).unwrap().is_some(),
        "reads acknowledge nothing, so the owner file stands"
    );
    stop(&mut rig, tenure).unwrap();
}

/// The sessions share a shard distinct from `store_tests::shard()` so the warm reopen tests checkpoint recovery on the attach shard.
#[test]
fn a_clean_stop_stages_its_checkpoint_under_the_shard_of_the_attach() {
    let scratch = super::device_tests::BuildScratch::new();
    let arena = shape().arena(TestPlatform::heap(4096));
    let mut rig = Sim::new(&arena, shape().bytes);
    zero(&mut rig, scratch.path(), &shape()).unwrap();
    Record::sample().write(&scratch.anchored());
    let mut lock = OwnerLock::acquire(scratch.path()).unwrap();
    let drawn = super::device::taken_authorities(&mut lock, 3);
    let shards: Vec<_> = (drawn.iter())
        .map(|draw| draw.as_ref().map(|authority| authority.session().shard()))
        .collect();
    let attached = shards[0].unwrap();
    assert_ne!(attached, crate::storage::store_tests::shard());
    assert_eq!(shards[1..], [Ok(attached); 2]);
    rig.drawn = Some(drawn);

    let storages = Storages::default();
    let (first, mut tenure) = opened(&mut rig, scratch.path(), &storages);
    assert_eq!(first.open, Opened::Cold);
    let acked = drive(&mut rig, scratch.path(), &mut tenure, &all(Op::Fill));
    assert!(
        acked.iter().all(|&outcome| outcome == Outcome::Acked),
        "{acked:?}"
    );
    clean_stop(&mut rig, tenure).unwrap();

    let storages = Storages::default();
    let (second, mut tenure) = opened(&mut rig, scratch.path(), &storages);
    assert_eq!(
        (second.open, second.reason_code.as_str(), second.fallback),
        (Opened::Warm, "Open", false)
    );
    let hits = drive(&mut rig, scratch.path(), &mut tenure, &all(Op::Get));
    assert!(
        hits.iter().all(|&outcome| outcome == Outcome::Hit),
        "{hits:?}"
    );
    stop(&mut rig, tenure).unwrap();
}

super::binding::head_form! {
#[test]
fn a_warm_open_behind_a_clean_stop_reads_the_index_key_pair_that_the_stop_s_cut_stated() {
    let scratch = Scratch::new();
    let arena = shape().arena(TestPlatform::heap(4096));
    let mut rig = Sim::new(&arena, shape().bytes);
    let storages = Storages::default();
    let (first, mut tenure) = opened(&mut rig, scratch.path(), &storages);
    assert_eq!(first.open, Opened::Cold);
    drive(&mut rig, scratch.path(), &mut tenure, &all(Op::Fill));
    let stated = tenure.volume().storage().index_key_pair();
    assert!(stated.is_some(), "premise: the tenure's index holds a pair");
    clean_stop(&mut rig, tenure).unwrap();

    let storages = Storages::default();
    let (second, mut tenure) = opened(&mut rig, scratch.path(), &storages);
    assert_eq!(second.open, Opened::Warm);
    assert_eq!(tenure.volume().storage().index_key_pair(), stated);
    let hits = drive(&mut rig, scratch.path(), &mut tenure, &all(Op::Get));
    assert!(
        hits.iter().all(|&outcome| outcome == Outcome::Hit),
        "{hits:?}"
    );
    stop(&mut rig, tenure).unwrap();
}
}

/// A cold open beside a standing owner file removes the file before it attaches, so the file is gone ahead of any acknowledgment. Behind that tenure's clean stop the opens are warm for as long as a tenure only reads; a warm tenure's fill is refused for the history a warm load requires, yet its start removes the owner file, so the open behind that tenure finds no owner file and is cold.
#[test]
fn a_tenure_dropped_behind_an_acknowledgment_opens_cold() {
    let scratch = Scratch::new();
    let arena = shape().arena(TestPlatform::heap(4096));
    let mut rig = Sim::new(&arena, shape().bytes);
    let storages = Storages::default();
    let (_, mut tenure) = opened(&mut rig, scratch.path(), &storages);
    drive(&mut rig, scratch.path(), &mut tenure, &all(Op::Fill));
    let file = clean_stop(&mut rig, tenure).unwrap();

    let fresh = [request(Op::Fill, KEYS)];
    rig.serial = "vol0another".to_owned();
    let storages = Storages::default();
    let (fallback, mut tenure) = opened(&mut rig, scratch.path(), &storages);
    assert_eq!((fallback.open, fallback.fallback), (Opened::Cold, true));
    let missed = drive(
        &mut rig,
        scratch.path(),
        &mut tenure,
        &[request(Op::Get, 0)],
    );
    assert_eq!(
        missed,
        [Outcome::Miss],
        "a cold open trusts nothing the device holds"
    );
    assert_eq!(state::read(scratch.path(), state::OWNER).unwrap(), None);
    let acked = drive(&mut rig, scratch.path(), &mut tenure, &fresh);
    assert_eq!(acked, [Outcome::Acked]);
    assert_eq!(state::read(scratch.path(), state::OWNER).unwrap(), None);
    let second = clean_stop(&mut rig, tenure).unwrap();
    assert!(second.session > file.session);

    for _ in 0..2 {
        let storages = Storages::default();
        let (warm, mut tenure) = opened(&mut rig, scratch.path(), &storages);
        assert_eq!(warm.open, Opened::Warm);
        let hit = drive(
            &mut rig,
            scratch.path(),
            &mut tenure,
            &[request(Op::Get, KEYS)],
        );
        assert_eq!(hit, [Outcome::Hit]);
        assert!(state::read(scratch.path(), state::OWNER).unwrap().is_some());
        stop(&mut rig, tenure).unwrap();
    }
    let storages = Storages::default();
    let (warm, mut tenure) = opened(&mut rig, scratch.path(), &storages);
    assert_eq!(warm.open, Opened::Warm);
    let refused = drive(
        &mut rig,
        scratch.path(),
        &mut tenure,
        &[request(Op::Fill, KEYS + 1)],
    );
    assert_eq!(refused, [Outcome::Refused]);
    assert_eq!(state::read(scratch.path(), state::OWNER).unwrap(), None);
    stop(&mut rig, tenure).unwrap();

    let storages = Storages::default();
    let (cold, tenure) = opened(&mut rig, scratch.path(), &storages);
    assert_eq!(
        (
            cold.open,
            cold.reason_code.as_str(),
            cold.owner_file,
            cold.fallback
        ),
        (Opened::Cold, "Open", false, false)
    );
    stop(&mut rig, tenure).unwrap();
}

/// An owner file of another serial, of another form or with a byte behind its line is never loaded: the open is cold, recorded as the harness's fallback under the refusing label, with the composition's words.
#[test]
fn an_owner_file_of_another_device_opens_cold_as_the_fallback() {
    let scratch = Scratch::new();
    let arena = shape().arena(TestPlatform::heap(4096));
    let mut rig = Sim::new(&arena, shape().bytes);
    let storages = Storages::default();
    let (_, mut tenure) = opened(&mut rig, scratch.path(), &storages);
    drive(&mut rig, scratch.path(), &mut tenure, &all(Op::Fill));
    let file = clean_stop(&mut rig, tenure).unwrap();
    let later = crate::storage::recovery::session_at(3, 64).get();
    assert!(later > file.session + (8 << 1));
    assert!(crate::storage::recovery::Session::is_activated(later));
    let unactivated = |session: u64| {
        assert!(!crate::storage::recovery::Session::is_activated(session));
        let named = NamedCheckpoint {
            session,
            ..file.captured.named
        };
        let captured = Captured {
            named,
            ..file.captured
        };
        OwnerFile {
            session,
            captured,
            ..file.clone()
        }
        .line()
    };
    for (text, label) in [
        (
            OwnerFile {
                serial: "vol0another".to_owned(),
                ..file.clone()
            }
            .line(),
            "Serial",
        ),
        (
            OwnerFile {
                session: later,
                captured: Captured {
                    named: NamedCheckpoint {
                        session: later,
                        ..file.captured.named
                    },
                    ..file.captured
                },
                ..file.clone()
            }
            .line(),
            "Session",
        ),
        (unactivated(0), "OwnerFile"),
        (unactivated(u64::MAX), "OwnerFile"),
        (unactivated(file.session + 1), "OwnerFile"),
        (
            OwnerFile {
                session: later,
                ..file.clone()
            }
            .line(),
            "OwnerFile",
        ),
        (file.line().replace("\"form\":1", "\"form\":2"), "OwnerFile"),
        (format!("{} ", file.line()), "OwnerFile"),
    ]
    .map(|(text, label)| (text.into_bytes(), label))
    .into_iter()
    .chain([(
        file.line().replace("vol", "v\u{0}l").into_bytes(),
        "OwnerFile",
    )]) {
        let text = if text.contains(&0) {
            text.iter()
                .map(|&byte| if byte == 0 { 0xff } else { byte })
                .collect()
        } else {
            text
        };
        if label == "Session" {
            authorized_owned(&rig, &scratch.anchored(), &text, shape().bytes);
        } else {
            state::remove(scratch.path(), state::SCOPE).unwrap();
            state::publish(&scratch.anchored(), state::OWNER, &text).unwrap();
        }
        let storages = Storages::default();
        let (record, tenure) = opened(&mut rig, scratch.path(), &storages);
        let left = state::read_bounded(scratch.path(), state::OWNER, state::OWNER_LIMIT).unwrap();
        assert_eq!(left, None, "{label}: the open removes the file");
        assert_eq!(
            (
                record.open,
                record.reason_code.as_str(),
                record.owner_file,
                record.fallback
            ),
            (Opened::Cold, label, true, true)
        );
        let json = record.json();
        assert_eq!(
            (
                &json["open"],
                &json["fallback"],
                &json["authority"],
                &json["coverage"]
            ),
            (
                &"cold".into(),
                &"harness".into(),
                &"fixture".into(),
                &"harness".into()
            )
        );
        assert_eq!(json["format_version"], 0x8004);
        stop(&mut rig, tenure).unwrap();
    }
}

#[test]
fn an_owner_file_of_the_open_s_own_session_opens_cold_as_the_fallback() {
    let scratch = Scratch::new();
    let arena = shape().arena(TestPlatform::heap(4096));
    let mut rig = Sim::new(&arena, shape().bytes);
    let storages = Storages::default();
    let (_, mut tenure) = opened(&mut rig, scratch.path(), &storages);
    drive(&mut rig, scratch.path(), &mut tenure, &all(Op::Fill));
    let file = clean_stop(&mut rig, tenure).unwrap();
    let own = crate::storage::recovery::session_at(rig.generation, rig.attempts + 1).get();
    assert!(own > file.session);
    let named = NamedCheckpoint {
        session: own,
        ..file.captured.named
    };
    let captured = Captured {
        named,
        ..file.captured
    };
    let line = OwnerFile {
        session: own,
        captured,
        ..file.clone()
    }
    .line();
    authorized_owned(&rig, &scratch.anchored(), &line, shape().bytes);
    let storages = Storages::default();
    let (record, tenure) = opened(&mut rig, scratch.path(), &storages);
    assert_eq!(
        (
            record.open,
            record.reason_code.as_str(),
            record.owner_file,
            record.fallback
        ),
        (Opened::Cold, "Session", true, true)
    );
    assert_eq!(record.session, Some(own));
    let left = state::read_bounded(scratch.path(), state::OWNER, state::OWNER_LIMIT).unwrap();
    assert_eq!(left, None);
    stop(&mut rig, tenure).unwrap();
}

/// A session the store refuses reads `refused` with the code `store`, with no tenure and no byte written to the medium.
#[test]
fn a_refused_session_reads_refused_with_store() {
    let scratch = Scratch::new();
    let arena = shape().arena(TestPlatform::heap(4096));
    let mut rig = Sim::new(&arena, shape().bytes);
    rig.store_refuses = true;
    let storages = Storages::default();
    let (record, tenure) = open(
        &mut rig,
        scratch.path(),
        &shape(),
        &storages,
        &mut || Ok(()),
    );
    assert!(tenure.is_none());
    assert_eq!(
        (record.open, record.reason_code.as_str(), record.session),
        (Opened::Refused, "store", None)
    );
    assert!(rig.media.borrow().iter().all(|&byte| byte == 0));
}

/// In a cold tenure an acknowledged invalidation makes the next get of its key miss while another key still hits; zeroing then removes the owner file and the soak store's directory and leaves every metadata unit zero and the payload as it was, so the next open formats.
#[test]
fn an_invalidation_is_acknowledged_and_zeroing_leaves_no_saved_state() {
    let scratch = Scratch::new();
    let arena = shape().arena(TestPlatform::heap(4096));
    let mut rig = Sim::new(&arena, shape().bytes);
    let storages = Storages::default();
    let (_, mut tenure) = opened(&mut rig, scratch.path(), &storages);
    drive(&mut rig, scratch.path(), &mut tenure, &all(Op::Fill));
    let read = drive(
        &mut rig,
        scratch.path(),
        &mut tenure,
        &[
            request(Op::Invalidate, 3),
            request(Op::Get, 3),
            request(Op::Get, 4),
        ],
    );
    assert_eq!(read, [Outcome::Acked, Outcome::Miss, Outcome::Hit]);
    clean_stop(&mut rig, tenure).unwrap();
    let store = scratch.path().join(crate::soak::STORE_DIR);
    private(&store);
    put(&store.join("watermark"), b"x").unwrap();
    let prefix = shape().layout().unwrap().units as usize * crate::storage::IO_UNIT;
    let marked = prefix + 4 * crate::storage::IO_UNIT;
    rig.media.borrow_mut()[..marked].fill(0xA5);
    let payload = rig.media.borrow()[prefix..].to_vec();

    let whole = rig.media.borrow().to_vec();
    let unit = crate::storage::IO_UNIT as u64;
    for bytes in [prefix as u64, prefix as u64 - unit, prefix as u64 + 1, 0] {
        let short = Shape { bytes, ..shape() };
        if bytes.is_multiple_of(unit) && bytes > 0 {
            rig.bytes = bytes;
        }
        let cut = zero(&mut rig, scratch.path(), &short).unwrap_err();
        rig.bytes = shape().bytes;
        assert!(cut.what.starts_with("bytes: "), "{bytes}: {cut:?}");
        assert!(rig.media.borrow()[..] == whole[..], "{bytes}");
        let owner = state::read(scratch.path(), state::OWNER).unwrap();
        assert!(owner.is_some() && store.is_dir(), "{bytes}");
    }

    zero(&mut rig, scratch.path(), &shape()).unwrap();
    assert!(rig.media.borrow()[..prefix].iter().all(|&byte| byte == 0));
    assert!(rig.media.borrow()[prefix..] == payload[..]);
    let removed = scratch.path().join("soak-store.removed");
    assert!(!removed.exists());
    assert_eq!(state::read(scratch.path(), state::OWNER).unwrap(), None);
    assert!(!store.exists());
    let storages = Storages::default();
    let (record, tenure) = opened(&mut rig, scratch.path(), &storages);
    assert_eq!(
        (record.open, record.owner_file, record.fallback),
        (Opened::Cold, false, false)
    );
    stop(&mut rig, tenure).unwrap();
}

/// `zero` removes a leftover `soak-store.removed` directory with its entries, beside a live store and alone. A regular file at either store path makes `zero` return an error and leaves the file's contents intact.
#[test]
fn zeroing_removes_a_leftover_store_and_refuses_a_regular_file_at_a_store_path() {
    let scratch = Scratch::new();
    let arena = shape().arena(TestPlatform::heap(4096));
    let mut rig = Sim::new(&arena, shape().bytes);
    let store = scratch.path().join(crate::soak::STORE_DIR);
    let removed = scratch.path().join("soak-store.removed");
    for dir in [&store, &removed] {
        private(dir);
        put(&dir.join("watermark"), b"x").unwrap();
    }
    retiring(&scratch.anchored(), &removed);
    zero(&mut rig, scratch.path(), &shape()).unwrap();
    assert!(!store.exists() && !removed.exists());

    private(&removed);
    put(&removed.join("watermark"), b"x").unwrap();
    retiring(&scratch.anchored(), &removed);
    zero(&mut rig, scratch.path(), &shape()).unwrap();
    assert!(!removed.exists());
    assert_eq!(state::read(scratch.path(), RETIRING).unwrap(), None);

    std::fs::write(&store, b"kept").unwrap();
    let cut = zero(&mut rig, scratch.path(), &shape()).unwrap_err();
    assert_eq!(cut.what, "soak-store is no directory");
    assert_eq!(std::fs::read(&store).unwrap(), b"kept");
    std::fs::remove_file(&store).unwrap();
    std::fs::write(&removed, b"kept").unwrap();
    let cut = zero(&mut rig, scratch.path(), &shape()).unwrap_err();
    assert_eq!(cut.what, "the removed soak-store is no directory");
    assert_eq!(std::fs::read(&removed).unwrap(), b"kept");
}

#[test]
fn zeroing_refuses_a_store_that_holds_a_directory_and_keeps_every_entry() {
    let scratch = Scratch::new();
    let arena = shape().arena(TestPlatform::heap(4096));
    let mut rig = Sim::new(&arena, shape().bytes);
    let store = scratch.path().join(crate::soak::STORE_DIR);
    let removed = scratch.path().join("soak-store.removed");
    let refused = "soak-store holds shard-2, which is no record of the store";
    let plant = |planted: &std::path::Path| {
        std::fs::create_dir(planted.join("shard-2")).unwrap();
        std::fs::write(planted.join("shard-2").join("marker"), b"held").unwrap();
    };
    let kept = |planted: &std::path::Path| {
        let read = |name: &str| std::fs::read(planted.join(name)).unwrap();
        assert_eq!(read("watermark"), b"kept");
        assert_eq!(read("watermark.tmp"), b"staged");
        assert_eq!(read("shard-2/marker"), b"held");
    };
    private(&store);
    put(&store.join("watermark"), b"kept").unwrap();
    put(&store.join("watermark.tmp"), b"staged").unwrap();
    plant(&store);
    let cut = zero(&mut rig, scratch.path(), &shape()).unwrap_err();
    assert_eq!(cut.what, refused);
    assert!(!removed.exists());
    kept(&store);

    renew(&scratch, &store.join("shard-2"), false);
    let sync = RecordStep::DirectorySync;
    let passed = (sync, Scripted::Pass);
    let failed = (sync, Scripted::Errno(libc::EIO));
    let outcomes = vec![passed, passed, failed];
    let (cut, _) = scripted(outcomes, Box::new(|_| {}), || {
        zero(&mut rig, scratch.path(), &shape())
    });
    assert!(cut.is_err() && !store.exists());
    plant(&removed);
    let cut = zero(&mut rig, scratch.path(), &shape()).unwrap_err();
    assert_eq!(cut.what, refused);
    kept(&removed);
}

#[test]
fn a_zeroing_whose_driver_stop_fails_keeps_the_soak_store() {
    let scratch = Scratch::new();
    let arena = shape().arena(TestPlatform::heap(4096));
    let mut rig = Sim::new(&arena, shape().bytes);
    let store = scratch.path().join(crate::soak::STORE_DIR);
    private(&store);
    put(&store.join("watermark"), b"kept").unwrap();
    let prefix = shape().layout().unwrap().units as usize * crate::storage::IO_UNIT;
    rig.media.borrow_mut()[..prefix].fill(0xA5);
    rig.stop_refuses = true;
    let cut = zero(&mut rig, scratch.path(), &shape()).unwrap_err();
    assert_eq!((cut.what.as_str(), cut.unproven), ("stop-driver", false));
    assert!(rig.media.borrow()[..prefix].iter().all(|&byte| byte == 0));
    assert_eq!(std::fs::read(store.join("watermark")).unwrap(), b"kept");
    assert!(!scratch.path().join("soak-store.removed").exists());
}

#[test]
fn zeroing_stops_an_attached_driver_of_another_capacity_ahead_of_any_write() {
    let scratch = Scratch::new();
    let arena = shape().arena(TestPlatform::heap(4096));
    let mut rig = Sim::new(&arena, shape().bytes);
    let storages = Storages::default();
    let (_, mut tenure) = opened(&mut rig, scratch.path(), &storages);
    drive(&mut rig, scratch.path(), &mut tenure, &all(Op::Fill));
    clean_stop(&mut rig, tenure).unwrap();
    let store = scratch.path().join(crate::soak::STORE_DIR);
    private(&store);
    put(&store.join("watermark"), b"kept").unwrap();
    let whole = rig.media.borrow().to_vec();
    let stops = rig.stops;
    let short = shape().bytes - crate::storage::IO_UNIT as u64;
    rig.cap = Some(shape().bytes);
    rig.bytes = short;
    let cut = zero(&mut rig, scratch.path(), &shape()).unwrap_err();
    assert_eq!(
        (cut.what, cut.unproven),
        (format!("capacity {short}"), false)
    );
    assert_eq!((rig.stops, rig.attached()), (stops + 1, false));
    assert!(rig.media.borrow()[..] == whole[..]);
    assert_eq!(state::read(scratch.path(), state::OWNER).unwrap(), None);
    assert_eq!(std::fs::read(store.join("watermark")).unwrap(), b"kept");
    assert!(!scratch.path().join("soak-store.removed").exists());
}

#[test]
fn an_owner_file_retirement_returns_each_failed_directory_sync() {
    let scratch = Scratch::new();
    let dir = scratch.path();
    let sync = RecordStep::DirectorySync;
    let failed = (sync, Scripted::Errno(libc::EIO));
    let passed = (sync, Scripted::Pass);
    let retire = || state::retire(dir, state::OWNER);
    state::publish(&scratch.anchored(), state::OWNER, b"line\n").unwrap();

    let (first, reached) = scripted(vec![failed], Box::new(|_| {}), retire);
    assert!(first.is_err());
    assert!(reached.contains(&(sync, Some(failed.1))), "{reached:?}");
    assert!(reached.iter().all(|(step, _)| *step != RecordStep::Unlink));
    assert_eq!(state::read(dir, state::OWNER).unwrap().as_deref(), Some(""));

    let (second, reached) = scripted(vec![passed, failed], Box::new(|_| {}), retire);
    assert!(second.is_err());
    assert_eq!(reached.last(), Some(&(sync, Some(failed.1))), "{reached:?}");
    assert_eq!(state::read(dir, state::OWNER).unwrap(), None);

    let (absent, reached) = scripted(vec![failed], Box::new(|_| {}), retire);
    assert!(absent.is_err());
    assert_eq!(reached.last(), Some(&(sync, Some(failed.1))), "{reached:?}");
    let (rerun, reached) = scripted(Vec::new(), Box::new(|_| {}), retire);
    assert!(rerun.is_ok());
    assert_eq!(reached.last(), Some(&(sync, None)), "{reached:?}");

    let arena = shape().arena(TestPlatform::heap(4096));
    let mut rig = Sim::new(&arena, shape().bytes);
    let storages = Storages::default();
    let ((record, tenure), reached) = scripted(vec![failed], Box::new(|_| {}), || {
        open(&mut rig, dir, &shape(), &storages, &mut || Ok(()))
    });
    assert!(tenure.is_none());
    assert!(reached.contains(&(sync, Some(failed.1))), "{reached:?}");
    assert_eq!(
        (record.open, record.reason_code.as_str()),
        (Opened::Refused, "owner-file")
    );
    assert_eq!((rig.stops, rig.attached()), (0, false));
    assert!(rig.media.borrow().iter().all(|&byte| byte == 0));
}

#[test]
fn a_zeroing_returns_each_failed_directory_sync_of_the_store_removal() {
    let scratch = Scratch::new();
    let arena = shape().arena(TestPlatform::heap(4096));
    let mut rig = Sim::new(&arena, shape().bytes);
    let store = scratch.path().join(crate::soak::STORE_DIR);
    let removed = scratch.path().join("soak-store.removed");
    let sync = RecordStep::DirectorySync;
    let failed = (sync, Scripted::Errno(libc::EIO));
    let passed = (sync, Scripted::Pass);
    for passes in 1..=4 {
        private(&store);
        put(&store.join("watermark"), b"kept").unwrap();
        let mut outcomes = vec![passed; passes];
        outcomes.push(failed);
        let (cut, reached) = scripted(outcomes, Box::new(|_| {}), || {
            zero(&mut rig, scratch.path(), &shape())
        });
        let cut = cut.unwrap_err();
        assert!(cut.what.starts_with("soak-store "), "{cut:?}");
        assert_eq!(reached.last(), Some(&(sync, Some(failed.1))), "{reached:?}");
        let live = std::fs::read(store.join("watermark")).ok();
        let staged = std::fs::read(removed.join("watermark")).ok();
        assert_eq!(live.is_some(), passes == 1, "{passes}");
        assert_eq!(staged.is_some(), passes == 2, "{passes}");
        assert_eq!(removed.exists(), passes == 2, "{passes}");
        let marker = state::read(scratch.path(), RETIRING).unwrap();
        assert_eq!(marker.is_some(), passes <= 3, "{passes}");
        zero(&mut rig, scratch.path(), &shape()).unwrap();
        assert!(!store.exists() && !removed.exists());
        assert_eq!(state::read(scratch.path(), RETIRING).unwrap(), None);
    }
}

#[test]
fn a_clean_stop_whose_capture_is_refused_stops_the_driver_and_keeps_the_owner_file() {
    let scratch = Scratch::new();
    let arena = shape().arena(TestPlatform::heap(4096));
    let mut rig = Sim::new(&arena, shape().bytes);
    let cap = shape().layout().unwrap().entries as usize;
    let mut standing = None;
    for round in 0..3 {
        let storages = Storages::default();
        let (record, mut tenure) = opened(&mut rig, scratch.path(), &storages);
        if round == 1 {
            drive(&mut rig, scratch.path(), &mut tenure, &all(Op::Fill));
            standing = Some(clean_stop(&mut rig, tenure).unwrap().line());
            continue;
        }
        assert_eq!(record.open == Opened::Warm, round == 2);
        let storage = tenure.volume().storage();
        storage.start_capture(cap, true, cap).unwrap();
        let stops = rig.stops;
        let cut = clean_stop(&mut rig, tenure).unwrap_err();
        assert_eq!(
            (cut.what.as_str(), cut.unproven),
            ("capture InFlight", false)
        );
        assert_eq!((rig.stops, rig.attached()), (stops + 1, false));
        let owner = state::read(scratch.path(), state::OWNER).unwrap();
        assert_eq!(owner, standing, "round {round}");
    }
}

#[test]
fn the_owner_file_line_of_a_fixed_value_is_one_literal() {
    let session = (3 << 32) + 2;
    let file = OwnerFile {
        serial: "vol0simulated".to_owned(),
        session,
        captured: Captured {
            named: NamedCheckpoint {
                slot: 1,
                session,
                capture: 1,
                units: 2,
            },
            entries: 12,
        },
        nonce: 0x0000_4567_89ab_cdef_fedc_ba98_7654_3210,
        format: None,
    };
    let line = concat!(
        r#"{"checkpoint":"captured slot 1 session 12884901890 capture 1 units 2 entries 12","#,
        r#""form":1,"nonce":"0000456789abcdeffedcba9876543210","#,
        r#""serial":"vol0simulated","session":12884901890}"#,
        "\n"
    );
    assert_eq!(file.line(), line);
    assert_eq!(OwnerFile::parse(line), Some(file));
    let nonce = r#""nonce":"0000456789abcdeffedcba9876543210""#;
    for other in [
        r#""nonce":"456789abcdeffedcba9876543210""#,
        r#""nonce":"0000456789ABCDEFfedcba9876543210""#,
        r#""nonce":"+000456789abcdeffedcba9876543210""#,
        r#""nonce":"00000456789abcdeffedcba9876543210""#,
        r#""nonce":"0000456789abcdeffedcba987654321g""#,
        r#""nonce":92162508543709200"#,
        r#""nonce":"""#,
        r#""nonce":"00000000000000000000000000000000""#,
        r#""nonce":"\u0030000456789abcdeffedcba9876543210""#,
    ] {
        assert_eq!(
            OwnerFile::parse(&line.replace(nonce, other)),
            None,
            "{other}"
        );
    }
    let absent = line.replace(&format!("{nonce},"), "");
    assert_eq!(absent.len() + nonce.len() + 1, line.len());
    assert_eq!(OwnerFile::parse(&absent), None);

    let stated = OwnerFile {
        format: Some(0x0123_4567_89ab_cdef_0011_2233_4455_6677),
        ..OwnerFile::parse(line).unwrap()
    };
    let format = r#""format_id":"0123456789abcdef0011223344556677","#;
    let with = line.replace(r#""nonce":"#, &format!(r#"{format}"nonce":"#));
    assert_eq!(with.len(), line.len() + format.len());
    assert_eq!(stated.line(), with);
    assert_eq!(OwnerFile::parse(&with), Some(stated));
    for other in [
        r#""format_id":"123456789abcdef0011223344556677","#,
        r#""format_id":"0123456789ABCDEF0011223344556677","#,
        r#""format_id":"00123456789abcdef0011223344556677","#,
        r#""format_id":"0123456789abcdef001122334455667g","#,
        r#""format_id":1512366075204170929049582354406559215,"#,
        r#""format_id":"","#,
        r#""format_id":null,"#,
        r#""format_id":"00000000000000000000000000000000","#,
    ] {
        assert_eq!(
            OwnerFile::parse(&with.replace(format, other)),
            None,
            "{other}"
        );
    }
}

#[test]
fn the_scope_line_of_a_fixed_value_is_one_literal_and_an_input_may_not_stand_at_its_name() {
    let scope = OwnerScope {
        run: "made-run-1".to_owned(),
        cycle: 4,
        bytes: 1 << 30,
        owner_sha256: "ab".repeat(32),
    };
    let line = concat!(
        r#"{"bytes":1073741824,"cycle":4,"form":1,"owner_sha256":"#,
        r#""abababababababababababababababababababababababababababababababab","#,
        r#""run":"made-run-1"}"#,
        "\n"
    );
    assert_eq!(scope.line(), line);
    assert_eq!(OwnerScope::parse(line), Some(scope));
    for other in [
        line.replace("\"form\":1", "\"form\":2"),
        line.replace("\"cycle\":4", "\"cycle\":\"4\""),
        line.replace("\"cycle\":4,", ""),
        line.replace(",\"run\"", ",\"run\":\"a\",\"run\""),
        format!("{line}{line}"),
        line.trim_end().to_owned(),
    ] {
        assert_eq!(OwnerScope::parse(&other), None, "{other:?}");
    }
    assert_eq!(state::SCOPE, "cell-owner-scope");
    let scratch = Scratch::new();
    let state = scratch.path().canonicalize().unwrap();
    for name in ["cell-owner-scope", "cell-owner-scope.tmp"] {
        let at = super::measure::collides(&state, &state.join(name));
        assert!(matches!(at, Ok(true)), "{name}: {at:?}");
    }
    let free = super::measure::collides(&state, &state.join("workload"));
    assert!(matches!(free, Ok(false)), "{free:?}");
}

/// For the 61-byte cases tested, changing only the seed, key, or version, or swapping key and version, changes the first eight bytes. For `(6, 3, 1)`, the 61-byte pattern matches the first 61 bytes of the 64-byte pattern.
#[test]
fn the_pattern_changes_with_each_of_seed_key_and_version() {
    let base = content(6, 3, 1, 61);
    assert_eq!(base.len(), 61);
    assert_eq!(base, content(6, 3, 1, 61));
    for (seed, key, version) in [(7, 3, 1), (6, 4, 1), (6, 3, 2), (6, 1, 3)] {
        let other = content(seed, key, version, 61);
        assert_ne!(other, base, "{seed} {key} {version}");
        assert_ne!(other[..8], base[..8], "{seed} {key} {version}");
    }
    assert_eq!(content(6, 3, 1, 64)[..61], base[..]);
    assert!(content(6, 3, 1, 0).is_empty());
}

/// `Pattern::matches` compares each piece with the corresponding bytes from `content` and advances by the full piece length on either result. Swapping distinct words yields two identical nonzero differences whose XOR is zero. Read as little-endian `u64` values, the first two word differences in `opposed` are 1 and `u64::MAX`, whose wrapping sum is zero. In both cases, `Pattern::matches` must reject a piece containing both words.
#[test]
fn the_pattern_matches_its_bytes_in_pieces_of_any_size() {
    let longer = content(6, 3, 1, 72);
    let (bytes, behind) = longer.split_at(61);
    let mut objects = vec![bytes.to_vec()];
    for at in 0..bytes.len() {
        for flip in [0x01, 0x80, 0xff] {
            let mut changed = bytes.to_vec();
            changed[at] ^= flip;
            objects.push(changed);
        }
    }
    assert_ne!(bytes[..8], bytes[8..16]);
    let mut swapped = bytes.to_vec();
    swapped[..16].rotate_left(8);
    objects.push(swapped);
    let mut opposed = bytes.to_vec();
    opposed[0] ^= 0x01;
    opposed[8..16].iter_mut().for_each(|byte| *byte ^= 0xff);
    objects.push(opposed);
    let sizes = [1, 3, 7, 8, 9, 13, 16, 24, 61];
    let cuts = |size: usize| (size..bytes.len()).step_by(size).chain([bytes.len()]);
    let mut splits: Vec<Vec<usize>> = sizes.map(|size| cuts(size).collect()).into();
    for first in 0..=bytes.len() {
        for second in first..=bytes.len() {
            splits.push(vec![first, second, bytes.len()]);
        }
    }
    for (at, object) in objects.iter().enumerate() {
        for ends in &splits {
            let mut pattern = Pattern::new(6, 3, 1);
            let mut start = 0;
            for &end in ends {
                let piece = &object[start..end];
                let allocations = crate::instrument::allocations();
                let matched = pattern.matches(piece);
                assert_eq!(crate::instrument::allocations(), allocations, "allocated");
                let equal = *piece == bytes[start..end];
                assert_eq!(matched, equal, "object {at} {ends:?} piece {start}..{end}");
                start = end;
            }
            assert!(pattern.matches(behind), "object {at} {ends:?}");
        }
    }
    let mut long = content(6, 3, 1, BUFFER_BYTES as usize + 5);
    for at in 0..long.len() {
        long[at] ^= 0x01;
        let mut pattern = Pattern::new(6, 3, 1);
        let (head, rest) = long.split_at(3);
        let matched = (pattern.matches(head), pattern.matches(rest));
        assert_eq!(matched, (at >= 3, at < 3), "byte {at}");
        long[at] ^= 0x01;
    }
    assert!(!Pattern::new(6, 3, 2).matches(bytes));
}

/// The closed-load case uses `Counted::poll` calls as clock ticks.
struct Counted<'c, O> {
    ops: O,
    polls: &'c std::cell::Cell<u64>,
}

impl<O: Ops> Ops for Counted<'_, O> {
    fn prepare(&mut self, request: Request) {
        self.ops.prepare(request);
    }

    fn start(&mut self, id: u64, request: Request) -> Option<Outcome> {
        self.ops.start(id, request)
    }

    fn poll(&mut self) {
        self.ops.poll();
        self.polls.set(self.polls.get() + 1);
    }

    fn failed(&self) -> Option<String> {
        self.ops.failed()
    }

    fn settle(&mut self, ended: &mut Vec<(u64, Outcome)>) {
        self.ops.settle(ended);
    }
}

fn idle_room<D: crate::storage::Disk>(
    volume: &RigVolume<'_, '_, D>,
    values: super::shape::Values,
) -> u32 {
    let lent = std::cell::Cell::new(0);
    super::binding::head_form! {
        let facts = volume.attach_facts().expect("the simulated device's attach facts");
        if facts.read_share == crate::storage::device::ReadShare::Lent {
            lent.set(values.read_commands.saturating_sub(1));
        }
    }
    let kept = u32::from(values.table_depth).checked_sub(values.read_commands);
    let room = kept.expect("a table deeper than the read share") + lent.get();
    assert_eq!(volume.write_room(), room, "the write room");
    room
}

#[test]
fn a_closed_load_that_keeps_its_fills_in_start_order_ends_every_fill_within_64_polls() {
    closed_load(None);
}

/// `sample.end_us - sample.start_us` measures elapsed owner polls. The subsequent gets verify that every filled key remains readable after the load.
fn closed_load(facts: Option<fn(u64) -> Option<crate::storage::AttachFacts>>) -> u32 {
    use super::timed::{Bounds, Ends, Mode, Row, Sample, run};
    const FILLS: u64 = 2000;
    const BOUND: u64 = 64;
    const WRITES: u64 = 9000;
    let class = |metadata, body| Class { metadata, body };
    let classes = vec![
        class(48, 8192),
        class(48, 15_743),
        class(48, 241_011),
        class(0, 8076),
    ];
    let in_turn = |op: Op, key: u64| Request {
        op,
        key,
        version: 1,
        class: key as usize % classes.len(),
    };
    let rows = |op: Op| -> Vec<Row> {
        let row = |key| Row {
            offset_us: None,
            request: in_turn(op, key),
        };
        (0..FILLS).map(row).collect()
    };
    let unit = crate::storage::IO_UNIT;
    let per_fill = |key: u64| {
        let staged = classes[in_turn(Op::Fill, key).class].staged();
        (staged + unit).next_multiple_of(unit) as u64
    };
    let headroom: u64 = 24 << 20;
    let pinned = r#"{"read_ops":8,"read_commands":4,"read_ahead":0,"buffer_bytes":16384,"table_depth":8,"metadata_commands":1}"#;
    let tuned = Shape {
        bytes: ((0..FILLS).map(per_fill).sum::<u64>() + headroom).next_multiple_of(1 << 20),
        keys: FILLS,
        classes: classes.clone(),
        concurrency: 8,
        record: Some(super::shape::Record::parse(pinned.as_bytes()).unwrap()),
        cpus: None,
    };
    let scratch = Scratch::new();
    let arena = tuned.arena(TestPlatform::heap(4096));
    let mut rig = Sim::shaped(&arena, &tuned);
    rig.facts = facts;
    let storages = Storages::default();
    let (record, tenure) = open(&mut rig, scratch.path(), &tuned, &storages, &mut || Ok(()));
    let mut tenure = tenure.unwrap_or_else(|| panic!("{record:?}"));
    let room = idle_room(tenure.volume(), tuned.values());
    let control = rig.control().expect("the simulated device").clone();
    let polls = std::cell::Cell::new(0);
    let ops = Local::new(&mut rig, &mut tenure, SEED, &classes).expect("a reader");
    let mut counted = Counted { ops, polls: &polls };
    let mut load = |op: Op, outcome: Outcome| {
        let begin = polls.get();
        let bounds = Bounds {
            concurrency: std::num::NonZeroUsize::new(8).expect("8 slots"),
            cut_us: begin + FILLS * BOUND,
            cut: "limit",
            phase: op.word(),
            filling: false,
            ends: Ends::AtPoll,
        };
        let mut samples = Vec::new();
        let ran = run(
            &mut counted,
            &mut || Some(polls.get()),
            (&rows(op), &classes),
            Mode::Closed,
            bounds,
            &mut |sample| {
                samples.push(sample);
                Ok(())
            },
        );
        assert!(ran.is_ok(), "{op:?}: {ran:?}");
        let ended = |sample: &&Sample| (sample.op, sample.outcome) != (op, outcome);
        let other: Vec<&Sample> = samples.iter().filter(ended).collect();
        assert!(other.is_empty(), "{other:?}");
        assert_eq!(samples.len(), FILLS as usize, "{op:?}");
        (samples, polls.get() - begin)
    };
    let accepted = control.capture().accepted;
    let (filled, spent) = load(Op::Fill, Outcome::Acked);
    let writes = control.capture().accepted - accepted;
    assert_eq!(
        writes, WRITES,
        "the commands the device accepted over the load"
    );
    let waited = filled.iter().map(|sample| sample.end_us - sample.start_us);
    let waited = waited.max().expect("a fill");
    assert!(waited <= BOUND, "the longest fill took {waited} polls");
    let mut ends: Vec<_> = (filled.iter())
        .map(|sample| (sample.key, sample.end_us))
        .collect();
    ends.sort_unstable();
    let overtaken = ends.windows(2).find(|pair| pair[0].1 > pair[1].1);
    assert_eq!(overtaken, None, "a fill ended behind a later fill");
    let segment = tuned.values().buffer_bytes as usize;
    let staged = |key: u64| classes[in_turn(Op::Fill, key).class].staged();
    let paired = (0..FILLS).filter(|&key| staged(key) > segment).count() as u64;
    assert_eq!(paired, FILLS / 4, "the fills of more than one command");
    let polls_of = |places: u64| places.div_ceil(u64::from(room));
    let (needed, most) = (polls_of(WRITES), polls_of(WRITES + paired) + 1);
    assert!(
        (needed..=most).contains(&spent),
        "the load took {spent} polls: its writes fill {needed}, and {most} hold one empty place beside each of {paired} fills whose last two commands leave together"
    );
    load(Op::Get, Outcome::Hit);
    drop(counted);
    stop(&mut rig, tenure).unwrap();
    room
}

super::binding::head_form! {
    fn kept_share(capacity: u64) -> Option<crate::storage::AttachFacts> {
        let facts = crate::storage::volume_fixture::facts_for(capacity, BUFFER_BYTES);
        Some(crate::storage::AttachFacts {
            read_share: crate::storage::device::ReadShare::Kept,
            ..facts
        })
    }

    /// `ReadShare::Kept` reserves four of the eight command slots for reads, leaving four for fills.
    #[test]
    fn a_closed_load_on_a_kept_read_share_holds_its_order_and_its_64_polls_at_four_write_slots() {
        assert_eq!(
            closed_load(Some(kept_share)),
            4,
            "the room of a kept read share"
        );
    }

    /// The crate's rule admits a private directory in a root of this fixture, and the selection returns that
    /// directory's canonical form whether or not a home stands. Where the root stands directly below a sticky
    /// directory that its group or others can write, the rule admits the two only where `statx` reports the mount
    /// IDs of the root and that directory and they name one mount. So `selected`, handed a link to the directory and
    /// no home, makes its root under the directory itself, and so does `Scratch::new` in a child whose temporary
    /// directory is the link and whose environment holds no `HOME`. A fixture that kept the temporary directory as
    /// spelled, always or where `HOME` is unset, would make its root under the link.
    #[test]
    fn the_fixture_makes_its_root_under_the_canonical_form_of_an_admitted_temporary_directory_with_no_home() {
        const ID: &str = concat!(
            "storage::device::spdk::hardware_tests::cell::owner_tests::",
            "the_fixture_makes_its_root_under_the_canonical_form_of_an_admitted_temporary_directory_with_no_home",
        );
        const HOMELESS: &str = "KESTRIKE_CELL_CASE_SCRATCH_WITH_NO_HOME";
        if std::env::var_os(HOMELESS).is_some() {
            assert_eq!(std::env::var_os("HOME"), None, "premise: the child holds no HOME");
            let spelled = std::env::temp_dir();
            let admitted = std::fs::canonicalize(&spelled).unwrap();
            assert_ne!(spelled, admitted, "premise: the child's temporary directory is a link");
            let scratch = Scratch::new();
            assert_eq!(
                scratch.path().parent(),
                Some(admitted.as_path()),
                "the child's root stands under the canonical form of its temporary directory"
            );
            return;
        }
        assert_eq!(super::tools::children_awaited(), Ok(()));
        let own = Scratch::new();
        let admitted = own.path().join("admitted");
        private(&admitted);
        let link = own.path().join("link");
        std::os::unix::fs::symlink(&admitted, &link).unwrap();
        let admitted = std::fs::canonicalize(&admitted).unwrap();
        let scratch = Scratch::selected(&link, None);
        assert_eq!(
            scratch.path().parent(),
            Some(admitted.as_path()),
            "the root stands under the canonical form of the admitted directory"
        );
        let mut child = std::process::Command::new(std::env::current_exe().unwrap());
        child.args(["--exact", ID, "--test-threads=1"]);
        child.env(HOMELESS, "1").env("TMPDIR", &link).env_remove("HOME");
        let ran = super::commands_tests::ran_as_a_child(ID, child, true, super::measure::clock_us);
        let (status, printed) = ran.unwrap_or_else(|ran| panic!("{}", String::from(ran)));
        assert!(
            status.success() && printed.contains("test result: ok. 1 passed;"),
            "a child that holds no HOME makes its root under the canonical form of its temporary directory: {printed}"
        );
    }
}

#[test]
fn a_fill_that_fails_behind_a_pending_fill_ends_alone_and_the_later_fills_end_in_start_order() {
    use crate::storage::device::sim::{Fault, Stage};
    let wide = Shape {
        concurrency: 8,
        ..shape()
    };
    let scratch = Scratch::new();
    let arena = wide.arena(TestPlatform::heap(4096));
    let mut rig = Sim::new(&arena, wide.bytes);
    let storages = Storages::default();
    let (record, tenure) = open(&mut rig, scratch.path(), &wide, &storages, &mut || Ok(()));
    let mut tenure = tenure.unwrap_or_else(|| panic!("{record:?}"));
    let room = idle_room(tenure.volume(), wide.values());
    let control = rig.control().expect("the simulated device").clone();
    let mut ops = Local::new(&mut rig, &mut tenure, SEED, &wide.classes).expect("a reader");
    let keys = [0u64, 2, 1, 3, 5];
    for (id, &key) in keys.iter().enumerate() {
        assert_eq!(ops.start(id as u64, request(Op::Fill, key)), None);
    }
    let mut ended = Vec::new();
    ops.step(&mut ended);
    let writes = control.ready(Stage::Execute);
    assert_eq!((writes.len(), ended.len()), (room as usize, 0), "{ended:?}");
    control.hold(writes[0]);
    control.fault(writes[1], Fault::Status(DeviceStatus::Kernel(-5)));
    ops.step(&mut ended);
    assert_eq!(ended, [(1, Outcome::Error)]);
    control.release(writes[0]);
    for _ in 0..256 {
        if ops.in_flight() == 0 {
            break;
        }
        ops.step(&mut ended);
    }
    let acked = |id| (id, Outcome::Acked);
    let reported = [(1, Outcome::Error), acked(0), acked(2), acked(3), acked(4)];
    assert_eq!(ended, reported);
    let gets = keys.map(|key| ops.start(10 + key, request(Op::Get, key)));
    assert_eq!(gets, [None, Some(Outcome::Miss), None, None, None]);
    let hit = |key: u64| (10 + key, Outcome::Hit);
    assert_eq!(drained(&mut ops, || {}), [hit(0), hit(1), hit(3), hit(5)]);
    drop(ops);
    stop(&mut rig, tenure).unwrap();
}

/// Twelve one-command fills start over a write room of at most ten, and the device holds each write it took.
/// Each later turn stages the fills that hold a command and the oldest fill that waits for one: the room and
/// one. The wrong form stages all twelve in each turn.
#[test]
fn a_turn_stages_the_fills_that_hold_a_command_and_the_oldest_fill_that_waits_for_one() {
    use crate::storage::device::sim::Stage;
    let (fills, turns) = (12, 3);
    let wide = Shape {
        concurrency: fills as u32,
        ..shape()
    };
    let scratch = Scratch::new();
    let arena = wide.arena(TestPlatform::heap(4096));
    let mut rig = Sim::new(&arena, wide.bytes);
    let storages = Storages::default();
    let (record, tenure) = open(&mut rig, scratch.path(), &wide, &storages, &mut || Ok(()));
    let mut tenure = tenure.unwrap_or_else(|| panic!("{record:?}"));
    let room = u64::from(idle_room(tenure.volume(), wide.values()));
    assert!(
        room + 1 < fills,
        "a write room of {room} under {fills} fills"
    );
    let control = rig.control().expect("the simulated device").clone();
    let mut ops = Local::new(&mut rig, &mut tenure, SEED, &wide.classes).expect("a reader");
    for id in 0..fills {
        assert_eq!(ops.start(id, request(Op::Fill, 2 * id)), None);
    }
    let mut ended = Vec::new();
    ops.step(&mut ended);
    let writes = control.ready(Stage::Execute);
    assert_eq!((writes.len() as u64, ended.len()), (room, 0), "{ended:?}");
    for &write in &writes {
        control.hold(write);
    }
    for turn in 0..turns {
        let before = super::ops::STAGINGS.get();
        ops.step(&mut ended);
        let staged = super::ops::STAGINGS.get() - before;
        assert_eq!((staged, ended.len()), (room + 1, 0), "turn {turn}");
    }
    for &write in &writes {
        control.release(write);
    }
    let acked: Vec<(u64, Outcome)> = (0..fills).map(|id| (id, Outcome::Acked)).collect();
    assert_eq!(drained(&mut ops, || {}), acked);
    drop(ops);
    stop(&mut rig, tenure).unwrap();
}

/// Twelve one-command fills start over a write room of at most ten, the device holds each write it took, and the
/// device is lost. The fills that wait for a command end `Error` in one turn, all of them. The wrong form
/// stages one waiting fill a turn, also behind one that ended, so they end a turn apart. The start commit's
/// volume asks its driver for no loss: its `Disk` holds no such question, and its turn, `Volume::poll_storage_turn`,
/// reads a loss from its command table's admission or from a submit that the device refuses (`lost` of its
/// `volume/tick.rs`). In the start form the device holds every write, the room stays empty, no
/// fill ends in the 64 turns, every fill stays in flight and the volume reads as present.
#[test]
fn a_lost_volume_ends_every_fill_that_waits_for_a_command_in_one_turn() {
    use crate::storage::device::sim::Stage;
    let fills = 12;
    let wide = Shape {
        concurrency: fills as u32,
        ..shape()
    };
    let scratch = Scratch::new();
    let arena = wide.arena(TestPlatform::heap(4096));
    let mut rig = Sim::new(&arena, wide.bytes);
    let storages = Storages::default();
    let (record, tenure) = open(&mut rig, scratch.path(), &wide, &storages, &mut || Ok(()));
    let mut tenure = tenure.unwrap_or_else(|| panic!("{record:?}"));
    let room = u64::from(idle_room(tenure.volume(), wide.values()));
    assert!(
        room + 1 < fills,
        "a write room of {room} under {fills} fills"
    );
    let control = rig.control().expect("the simulated device").clone();
    let mut ops = Local::new(&mut rig, &mut tenure, SEED, &wide.classes).expect("a reader");
    for id in 0..fills {
        assert_eq!(ops.start(id, request(Op::Fill, 2 * id)), None);
    }
    let mut ended = Vec::new();
    ops.step(&mut ended);
    let writes = control.ready(Stage::Execute);
    assert_eq!((writes.len() as u64, ended.len()), (room, 0), "{ended:?}");
    for &write in &writes {
        control.hold(write);
    }
    control.set_gone();
    let mut waited = Vec::new();
    for _ in 0..64 {
        ops.step(&mut ended);
        let turn: Vec<(u64, Outcome)> = ended.drain(..).filter(|&(id, _)| id >= room).collect();
        if !turn.is_empty() {
            waited.push(turn);
        }
        if ops.in_flight() == 0 {
            break;
        }
    }
    let lost: Vec<(u64, Outcome)> = (room..fills).map(|id| (id, Outcome::Error)).collect();
    let head = include_str!("binding.rs") != include_str!("binding_start.rs");
    let turns = match head {
        true => vec![lost],
        false => Vec::new(),
    };
    assert_eq!(waited, turns, "the turns in which a waiting fill ended");
    if !head {
        assert_eq!(ops.in_flight(), fills as usize, "every fill in flight");
    }
    drop(ops);
    assert_eq!(tenure.volume().is_lost(), head);
    let _ = stop(&mut rig, tenure);
}

/// The request passed to `start` determines the stored key and pattern. After `prepare` for key 1 and `start` for key 2, key 2 yields `Outcome::Hit` and key 1 yields `Outcome::Miss`. Reading key 0 with class 1 yields `Outcome::Mismatched`.
#[test]
fn a_prepared_fill_writes_the_pattern_of_the_request_that_starts() {
    let scratch = Scratch::new();
    let arena = shape().arena(TestPlatform::heap(4096));
    let mut rig = Sim::new(&arena, shape().bytes);
    let storages = Storages::default();
    let (_, mut tenure) = opened(&mut rig, scratch.path(), &storages);
    let classes = shape().classes;
    let mut ops = Local::new(&mut rig, &mut tenure, SEED, &classes).unwrap();
    let mut run = |prepared: Option<Request>, request: Request| {
        if let Some(prepared) = prepared {
            ops.prepare(prepared);
        }
        let mut ended = Vec::new();
        ended.extend(ops.start(0, request).map(|outcome| (0, outcome)));
        for _ in 0..65536 {
            if !ended.is_empty() {
                break;
            }
            ops.poll();
            ops.settle(&mut ended);
        }
        assert_eq!((ended.len(), ops.in_flight()), (1, 0), "{request:?}");
        ended[0].1
    };
    let (first, other, third) = (
        request(Op::Fill, 0),
        request(Op::Fill, 1),
        request(Op::Fill, 2),
    );
    assert_eq!(run(Some(first), first), Outcome::Acked);
    assert_eq!(run(Some(other), third), Outcome::Acked);
    let outcomes = [0, 1, 2].map(|key| run(None, request(Op::Get, key)));
    assert_eq!(outcomes, [Outcome::Hit, Outcome::Miss, Outcome::Hit]);
    let longer = Request {
        class: 1,
        ..request(Op::Get, 0)
    };
    assert_eq!(run(None, longer), Outcome::Mismatched);
    drop(run);
    drop(ops);
    stop(&mut rig, tenure).unwrap();
}

/// Each overlapping get completes under its own id: a key filled under `SEED` yields `Outcome::Hit`, and a key filled under `SEED ^ 1` yields `Outcome::Mismatched`, in either request order.
#[test]
fn operations_in_flight_together_each_end_once_under_their_own_id() {
    let scratch = Scratch::new();
    let arena = shape().arena(TestPlatform::heap(4096));
    let mut rig = Sim::new(&arena, shape().bytes);
    let storages = Storages::default();
    let (_, mut tenure) = opened(&mut rig, scratch.path(), &storages);
    let fills = [request(Op::Fill, 0), request(Op::Fill, 1)];
    let acked = overlapped(&mut rig, scratch.path(), &mut tenure, &fills);
    assert_eq!(acked, [Outcome::Acked, Outcome::Acked]);
    let foreign = [request(Op::Fill, 2)];
    let acked = drive_under(&mut rig, scratch.path(), &mut tenure, (SEED ^ 1, &foreign));
    assert_eq!(acked, [Outcome::Acked]);
    for (gets, outcomes) in [
        ([2, 1], [Outcome::Mismatched, Outcome::Hit]),
        ([0, 2], [Outcome::Hit, Outcome::Mismatched]),
    ] {
        let gets = gets.map(|key| request(Op::Get, key));
        let read = overlapped(&mut rig, scratch.path(), &mut tenure, &gets);
        assert_eq!(read, outcomes);
    }
    stop(&mut rig, tenure).unwrap();
}

/// A clean stop omits the invalidated key from the capture, so the next warm tenure misses that key and serves its neighbor. The warm tenure acknowledges invalidation of an absent key and removes the owner file. It refuses invalidation of the loaded neighbor and continues to serve it.
#[test]
fn a_warm_open_behind_an_acknowledged_invalidation_misses_its_key() {
    let scratch = Scratch::new();
    let arena = shape().arena(TestPlatform::heap(4096));
    let mut rig = Sim::new(&arena, shape().bytes);
    let storages = Storages::default();
    let (_, mut tenure) = opened(&mut rig, scratch.path(), &storages);
    drive(&mut rig, scratch.path(), &mut tenure, &all(Op::Fill));
    let ahead = [request(Op::Get, 3), request(Op::Invalidate, 3)];
    let read = drive(&mut rig, scratch.path(), &mut tenure, &ahead);
    assert_eq!(read, [Outcome::Hit, Outcome::Acked]);
    let file = clean_stop(&mut rig, tenure).unwrap();
    assert_eq!(file.captured.entries, KEYS as usize - 1);

    let storages = Storages::default();
    let (warm, mut tenure) = opened(&mut rig, scratch.path(), &storages);
    assert_eq!(warm.open, Opened::Warm);
    let behind = [request(Op::Get, 3), request(Op::Get, 4)];
    let read = drive(&mut rig, scratch.path(), &mut tenure, &behind);
    assert_eq!(read, [Outcome::Miss, Outcome::Hit]);
    assert!(state::read(scratch.path(), state::OWNER).unwrap().is_some());
    let absent = [request(Op::Invalidate, KEYS + 5)];
    let read = drive(&mut rig, scratch.path(), &mut tenure, &absent);
    assert_eq!(read, [Outcome::Acked]);
    assert_eq!(state::read(scratch.path(), state::OWNER).unwrap(), None);
    let held = [request(Op::Invalidate, 4), request(Op::Get, 4)];
    let read = drive(&mut rig, scratch.path(), &mut tenure, &held);
    assert_eq!(read, [Outcome::Refused, Outcome::Hit]);
    stop(&mut rig, tenure).unwrap();
}

/// When the volume refuses a warm load, the harness opens a second session cold and retains the load's label: `Unloadable` for a multi-extent object, `Installed` when the owner file counts one more entry than the checkpoint. The fallback removes the owner file, misses the saved key, and acknowledges a new fill.
#[test]
fn a_refused_warm_load_opens_cold_under_the_next_session_as_the_fallback() {
    let wide = Shape {
        classes: vec![Class {
            metadata: 256,
            body: 300_000,
        }],
        ..shape()
    };
    let wide_fill = Request {
        class: 0,
        ..request(Op::Fill, 0)
    };
    let wide_get = Request {
        op: Op::Get,
        ..wide_fill
    };
    let more = |file: &OwnerFile| {
        let mut file = file.clone();
        file.captured.entries += 1;
        file
    };
    for (shape, requests, label) in [
        (wide, vec![wide_fill, wide_get], "Unloadable"),
        (shape(), all(Op::Fill), "Installed"),
    ] {
        let scratch = Scratch::new();
        let arena = shape.arena(TestPlatform::heap(4096));
        let mut rig = Sim::new(&arena, shape.bytes);
        let dir = scratch.path();
        let run = (SEED, &shape.classes[..]);
        let storages = Storages::default();
        let (_, tenure) = open(&mut rig, scratch.path(), &shape, &storages, &mut || Ok(()));
        let mut tenure = tenure.unwrap();
        let filled = drive_with(&mut rig, dir, &mut tenure, run, &requests);
        assert_eq!(filled[0], Outcome::Acked, "{label}");
        let file = clean_stop(&mut rig, tenure).unwrap();
        if label == "Installed" {
            let line = more(&file).line();
            authorized_owned(&rig, &scratch.anchored(), &line, shape.bytes);
        }

        let storages = Storages::default();
        let (record, tenure) = open(&mut rig, scratch.path(), &shape, &storages, &mut || Ok(()));
        let mut tenure = tenure.unwrap_or_else(|| panic!("{record:?}"));
        assert_eq!(
            (
                record.open,
                record.reason_code.as_str(),
                record.owner_file,
                record.fallback
            ),
            (Opened::Cold, label, true, true)
        );
        assert_eq!(record.session, Some(tenure.volume().session()));
        assert_eq!((rig.stops, rig.attached()), (2, true), "{label}");
        assert_eq!(state::read(scratch.path(), state::OWNER).unwrap(), None);
        let get = Request {
            op: Op::Get,
            ..requests[0]
        };
        let again = [get, requests[0], get];
        let read = drive_with(&mut rig, dir, &mut tenure, run, &again);
        assert_eq!(
            read,
            [Outcome::Miss, Outcome::Acked, Outcome::Hit],
            "{label}"
        );
        stop(&mut rig, tenure).unwrap();

        let storages = Storages::default();
        let (next, tenure) = open(&mut rig, scratch.path(), &shape, &storages, &mut || Ok(()));
        let one = next.session.unwrap() - record.session.unwrap();
        assert_eq!(record.session.unwrap() - file.session, 2 * one, "{label}");
        stop(&mut rig, tenure.unwrap()).unwrap();
    }
}

#[test]
fn a_refused_warm_load_whose_stop_fails_refuses_the_open_with_no_cold_attach() {
    for (unproven, label, step) in [
        (false, "Installed", "stop-driver"),
        (true, "Bootstrapping", "close Draining { outstanding: 1 }"),
    ] {
        let scratch = Scratch::new();
        let arena = shape().arena(TestPlatform::heap(4096));
        let mut rig = Sim::new(&arena, shape().bytes);
        let storages = Storages::default();
        let (_, mut tenure) = opened(&mut rig, scratch.path(), &storages);
        drive(&mut rig, scratch.path(), &mut tenure, &all(Op::Fill));
        let mut file = clean_stop(&mut rig, tenure).unwrap();
        file.captured.entries += 1;
        authorized_owned(&rig, &scratch.anchored(), file.line(), shape().bytes);
        if unproven {
            rig.halted = true;
            rig.quiesce = Some(QuiesceMode::Unproven);
        } else {
            rig.stop_refuses = true;
        }
        let stops = rig.stops;
        let storages = Storages::default();
        let (record, tenure) = open(
            &mut rig,
            scratch.path(),
            &shape(),
            &storages,
            &mut || Ok(()),
        );
        assert!(tenure.is_none());
        assert_eq!(
            (
                record.open,
                record.reason_code.as_str(),
                record.stop.as_deref()
            ),
            (Opened::Refused, label, Some(step))
        );
        assert_eq!(
            (record.fallback, record.unproven, record.owner_file),
            (false, unproven, true)
        );
        assert_eq!(
            (rig.stops, rig.attached(), rig.contained),
            (stops + u32::from(!unproven), unproven, u32::from(unproven))
        );
        let owner = state::read(scratch.path(), state::OWNER).unwrap();
        assert_eq!(owner, Some(file.line()), "{label}");
    }
}

#[test]
fn a_volume_attach_refused_behind_a_started_driver_stops_that_driver() {
    let scratch = Scratch::new();
    let arena = shape().arena(TestPlatform::heap(4096));
    let mut rig = Sim::new(&arena, shape().bytes);
    rig.cap = Some(shape().bytes);
    rig.bytes -= crate::storage::IO_UNIT as u64;
    let storages = Storages::default();
    let (record, tenure) = open(
        &mut rig,
        scratch.path(),
        &shape(),
        &storages,
        &mut || Ok(()),
    );
    assert!(tenure.is_none());
    assert_eq!(
        (
            record.open,
            record.reason_code.as_str(),
            record.stop.as_deref()
        ),
        (Opened::Refused, "VolumeExceedsDevice", None)
    );
    assert_eq!((rig.stops, rig.attached()), (1, false));
}

#[test]
fn a_publish_that_meets_a_file_planted_at_the_staging_name_as_its_create_begins_leaves_that_file() {
    use std::os::unix::fs::MetadataExt;
    let start_form = include_str!("binding.rs") == include_str!("binding_start.rs");
    let scratch = Scratch::new();
    let dir = scratch.path();
    state::publish(&scratch.anchored(), "record", b"one\n").unwrap();
    let staging = dir.join("record.tmp");
    let (planted, at) = (
        std::rc::Rc::new(std::cell::Cell::new(None)),
        staging.clone(),
    );
    let seen = std::rc::Rc::clone(&planted);
    let observe = Box::new(move |step| {
        if step == RecordStep::Create && seen.get().is_none() {
            std::fs::write(&at, b"another writer's file").unwrap();
            seen.set(Some(std::fs::metadata(&at).unwrap().ino()));
        }
    });
    let (published, reached) =
        scripted(vec![], observe, || state::publish(dir, "record", b"two\n"));
    let error = published.unwrap_err();
    assert_eq!(
        (error.kind(), state::foreign_staging(&error)),
        (std::io::ErrorKind::AlreadyExists, true)
    );
    let refused_at = match start_form {
        true => RecordStep::Create,
        false => link_step(),
    };
    assert_eq!(reached.last(), Some(&(refused_at, None)), "{reached:?}");
    assert!(planted.get().is_some(), "the premise: the file was planted");
    assert_eq!(
        (
            std::fs::read(&staging).ok(),
            std::fs::symlink_metadata(&staging)
                .ok()
                .map(|meta| meta.ino())
        ),
        (Some(b"another writer's file".to_vec()), planted.get())
    );
    assert_eq!(
        state::read(dir, "record").unwrap().as_deref(),
        Some("one\n")
    );
}

#[test]
fn a_publish_whose_file_sync_fails_behind_a_replaced_staging_entry_leaves_that_entry() {
    use std::os::unix::fs::MetadataExt;
    if include_str!("binding.rs") == include_str!("binding_start.rs") {
        return;
    }
    for (at, kept) in [
        (RecordStep::FileSync, "one\n"),
        (RecordStep::DirectorySync, "two\n"),
    ] {
        let scratch = Scratch::new();
        let dir = scratch.path();
        state::publish(&scratch.anchored(), "record", b"one\n").unwrap();
        let staging = dir.join("record.tmp");
        let (planted, name) = (
            std::rc::Rc::new(std::cell::Cell::new(None)),
            staging.clone(),
        );
        let seen = std::rc::Rc::clone(&planted);
        let observe = Box::new(move |step| {
            if step == at && seen.get().is_none() {
                let _ = std::fs::remove_file(&name);
                std::fs::write(&name, b"another writer's file").unwrap();
                seen.set(Some(std::fs::metadata(&name).unwrap().ino()));
            }
        });
        let failed = (at, Scripted::Errno(libc::EIO));
        let (published, reached) = scripted(vec![failed], observe, || {
            state::publish(dir, "record", b"two\n")
        });
        let refused = published.expect_err("the scripted step fails");
        let eio = std::io::Error::from_raw_os_error(libc::EIO).kind();
        assert_eq!(
            (refused.kind(), super::binding::installed_unsynced(&refused)),
            (eio, at == RecordStep::DirectorySync),
            "{at:?}: the kind and the writer's cause of an installed file left unsynced"
        );
        assert_eq!(reached.last(), Some(&(failed.0, Some(failed.1))), "{at:?}");
        assert!(planted.get().is_some(), "{at:?}: the file was planted");
        assert_eq!(
            (
                std::fs::read(&staging).ok(),
                std::fs::symlink_metadata(&staging)
                    .ok()
                    .map(|meta| meta.ino())
            ),
            (Some(b"another writer's file".to_vec()), planted.get()),
            "{at:?}"
        );
        assert_eq!(
            state::read(dir, "record").unwrap().as_deref(),
            Some(kept),
            "{at:?}"
        );
    }
}

#[test]
fn a_retirement_refused_for_another_entry_at_the_owner_file_s_staging_name_publishes_no_more_while_it_stands()
 {
    let scratch = Scratch::new();
    let dir = scratch.path();
    let device = dir.join("device");
    private(&device);
    state::publish(&scratch.anchored(), state::OWNER, b"an owner\n").unwrap();
    let staging = dir.join(format!("{}.tmp", state::OWNER));
    std::fs::create_dir(&staging).unwrap();
    let mut marks = super::owner::Marks::new(
        dir,
        (super::owner::held_device(&device).unwrap(), "vol0abc"),
    );
    let first = marks.retire();
    std::fs::remove_dir(&staging).unwrap();
    std::fs::write(&staging, b"another writer's file").unwrap();
    let second = marks.retire();
    let stood = std::fs::read(&staging).ok();
    std::fs::remove_file(&staging).unwrap();
    let third = marks.retire();
    let exists = std::io::ErrorKind::AlreadyExists;
    assert_eq!(
        (first, second, third, marks.retired()),
        (Err(exists), Err(exists), Ok(()), true)
    );
    assert_eq!(stood.as_deref(), Some(&b"another writer's file"[..]));
    assert_eq!(state::read(dir, state::OWNER).unwrap(), None);
}

#[test]
fn a_publish_over_a_cut_staging_file_refuses_naming_it_and_keeps_it_and_the_record() {
    if include_str!("binding.rs") == include_str!("binding_start.rs") {
        return;
    }
    let scratch = Scratch::new();
    let dir = scratch.path();
    state::publish(&scratch.anchored(), "record", b"one\n").unwrap();
    std::fs::write(dir.join("record.tmp"), b"a cut publish's file\n").unwrap();
    let error = state::publish(dir, "record", b"two\n").unwrap_err();
    assert_eq!(
        (error.kind(), state::foreign_staging(&error)),
        (std::io::ErrorKind::AlreadyExists, true)
    );
    let named = format!(
        "the staging name \"record.tmp\" in {} holds an entry this write did not make: a file of 21 bytes, \
         where the write removes an empty file alone",
        dir.display()
    );
    assert!(error.to_string().starts_with(&named), "{error}");
    assert_eq!(
        std::fs::read(dir.join("record.tmp")).unwrap(),
        b"a cut publish's file\n"
    );
    assert_eq!(
        state::read(dir, "record").unwrap().as_deref(),
        Some("one\n")
    );
}

#[test]
fn a_retirement_passes_over_the_empty_stages_that_cut_empty_publishes_of_its_two_records_left() {
    use std::os::unix::fs::OpenOptionsExt;
    if include_str!("binding.rs") == include_str!("binding_start.rs") {
        return;
    }
    let scratch = Scratch::new();
    let dir = scratch.path();
    let device = dir.join("device");
    private(&device);
    let entry = super::owner::entry("vol0abc");
    state::publish(&scratch.anchored(), state::OWNER, b"an owner\n").unwrap();
    state::publish(&device, &entry, b"an authorization\n").unwrap();
    let stages = [
        dir.join(format!("{}.tmp", state::OWNER)),
        device.join(format!("{entry}.tmp")),
    ];
    for stage in &stages {
        let mut options = std::fs::OpenOptions::new();
        options.write(true).create_new(true).mode(0o600);
        drop(options.open(stage).unwrap());
    }
    let mut marks = super::owner::Marks::new(
        dir,
        (super::owner::held_device(&device).unwrap(), "vol0abc"),
    );
    let retired = marks.retire();
    let left = stages.map(|stage| stage.exists());
    assert_eq!(
        (retired, marks.retired(), left),
        (Ok(()), true, [false, false]),
        "(the retirement, its mark, an entry at the owner file's and at the authorization's staging name)"
    );
    assert_eq!(state::read(dir, state::OWNER).unwrap(), None);
    assert!(
        !device.join(&entry).exists(),
        "the authorization is revoked"
    );
    let stage = dir.join("record.tmp");
    let mut options = std::fs::OpenOptions::new();
    options.write(true).create_new(true).mode(0o600);
    drop(options.open(&stage).unwrap());
    let (file, answered) = state::published(&scratch.anchored(), "record", b"one\n");
    assert_eq!(
        (
            file.is_some(),
            answered.map_err(|error| error.to_string()),
            stage.exists()
        ),
        (true, Ok(()), false),
        "(the answered write hands its file back, its answer, an entry at the record's staging name)"
    );
}

#[test]
fn a_failed_publish_leaves_no_staged_file() {
    let scratch = Scratch::new();
    let dir = scratch.path();
    state::publish(&scratch.anchored(), "record", b"one\n").unwrap();
    for step in [RecordStep::FileSync, RecordStep::Rename] {
        let failed = (step, Scripted::Errno(libc::EIO));
        let (published, reached) = scripted(vec![failed], Box::new(|_| {}), || {
            state::publish(&scratch.anchored(), "record", b"two\n")
        });
        assert!(published.is_err());
        assert!(reached.contains(&(step, Some(failed.1))), "{reached:?}");
        assert!(!dir.join("record.tmp").exists(), "{step:?}");
        let held = state::read(dir, "record").unwrap();
        assert_eq!(held.as_deref(), Some("one\n"), "{step:?}");
    }
}

/// When another file occupies the staging name at `RecordStep::Link`, `state::publish` returns `AlreadyExists`
/// before renaming and preserves the inode and bytes of that file.
#[test]
fn a_publish_refused_for_another_file_at_the_staging_name_leaves_that_file() {
    use std::os::unix::fs::MetadataExt;
    if include_str!("binding.rs") == include_str!("binding_start.rs") {
        return;
    }
    let plant = |staging: std::path::PathBuf| {
        let planted = std::rc::Rc::new(std::cell::Cell::new(None));
        let seen = std::rc::Rc::clone(&planted);
        let observe = Box::new(move |step| {
            if step == link_step() && seen.get().is_none() {
                std::fs::write(&staging, b"another writer's file").unwrap();
                seen.set(Some(std::fs::metadata(&staging).unwrap().ino()));
            }
        });
        (planted, observe)
    };
    let left = |dir: &std::path::Path| {
        let staging = dir.join("record.tmp");
        (
            std::fs::read(&staging).ok(),
            std::fs::symlink_metadata(&staging)
                .ok()
                .map(|meta| meta.ino()),
        )
    };
    let scratch = Scratch::new();
    let dir = scratch.path();
    state::publish(&scratch.held_at(dir), "record", b"one\n").unwrap();
    let (planted, observe) = plant(dir.join("record.tmp"));
    let (published, reached) =
        scripted(vec![], observe, || state::publish(dir, "record", b"two\n"));
    let error = published.unwrap_err();
    assert_eq!(
        (
            error.kind(),
            state::foreign_staging(&error),
            state::replaced(&error)
        ),
        (std::io::ErrorKind::AlreadyExists, true, false)
    );
    assert_eq!(reached.last(), Some(&(link_step(), None)), "{reached:?}");
    assert!(planted.get().is_some(), "the premise: the file was planted");
    assert_eq!(
        left(dir),
        (Some(b"another writer's file".to_vec()), planted.get())
    );
    assert_eq!(
        state::read(dir, "record").unwrap().as_deref(),
        Some("one\n")
    );

    let scratch = Scratch::new();
    let dir = scratch.path();
    state::publish(&scratch.held_at(dir), "record", b"one\n").unwrap();
    let (planted, observe) = plant(dir.join("record.tmp"));
    let mut notes = Vec::new();
    let (published, _) = scripted(vec![], observe, || {
        let lines = ("two\n", "spare\n");
        let mut refused =
            |dir: &std::path::Path, name: &str, bytes: &[u8], _: super::commands::Put| {
                state::publish(dir, name, bytes)
            };
        super::commands::published(dir, "record", lines, &mut refused, &mut notes)
    });
    let failed = published.unwrap_err();
    assert_eq!(
        (state::foreign_staging(&failed.error), failed.spared),
        (true, false)
    );
    assert_eq!(
        notes,
        ["record's staging name holds another writer's entry, which stays"]
    );
    assert!(planted.get().is_some(), "the premise: the file was planted");
    assert_eq!(
        left(dir),
        (Some(b"another writer's file".to_vec()), planted.get())
    );
    assert_eq!(
        state::read(dir, "record").unwrap().as_deref(),
        Some("one\n")
    );
}

#[test]
fn a_get_under_a_class_of_another_split_reads_mismatched() {
    let split = Shape {
        classes: vec![
            Class {
                metadata: 64,
                body: 4096,
            },
            Class {
                metadata: 128,
                body: 4032,
            },
        ],
        ..shape()
    };
    let scratch = Scratch::new();
    let arena = split.arena(TestPlatform::heap(4096));
    let mut rig = Sim::new(&arena, split.bytes);
    let storages = Storages::default();
    let (record, tenure) = open(&mut rig, scratch.path(), &split, &storages, &mut || Ok(()));
    let mut tenure = tenure.unwrap_or_else(|| panic!("{record:?}"));
    let fill = Request {
        class: 0,
        ..request(Op::Fill, 0)
    };
    let get = |class| Request {
        op: Op::Get,
        class,
        ..fill
    };
    let run = (SEED, &split.classes[..]);
    let requests = [fill, get(1), get(0)];
    let read = drive_with(&mut rig, scratch.path(), &mut tenure, run, &requests);
    assert_eq!(read, [Outcome::Acked, Outcome::Mismatched, Outcome::Hit]);
    stop(&mut rig, tenure).unwrap();
}

/// After a read-only warm tenure, `clean_stop` publishes an owner file with a higher session number. The next open is warm, and every key hits.
#[test]
fn a_warm_tenure_that_only_reads_clean_stops_into_a_later_owner_file() {
    let scratch = Scratch::new();
    let arena = shape().arena(TestPlatform::heap(4096));
    let mut rig = Sim::new(&arena, shape().bytes);
    let storages = Storages::default();
    let (_, mut tenure) = opened(&mut rig, scratch.path(), &storages);
    drive(&mut rig, scratch.path(), &mut tenure, &all(Op::Fill));
    let first = clean_stop(&mut rig, tenure).unwrap();
    let mut last = first.clone();
    for _ in 0..2 {
        let storages = Storages::default();
        let (warm, mut tenure) = opened(&mut rig, scratch.path(), &storages);
        assert_eq!(warm.open, Opened::Warm);
        let hits = drive(&mut rig, scratch.path(), &mut tenure, &all(Op::Get));
        assert!(hits.iter().all(|&outcome| outcome == Outcome::Hit));
        let file = clean_stop(&mut rig, tenure).unwrap();
        assert!(file.session > last.session);
        assert_eq!(file.captured.entries, KEYS as usize);
        let text = state::read(scratch.path(), state::OWNER).unwrap().unwrap();
        assert_eq!(OwnerFile::parse(&text), Some(file.clone()));
        last = file;
    }
    assert_eq!((rig.stops, rig.attached()), (3, false));
}

/// With a directory at `state::OWNER`, `clean_stop` preserves the directory, stops the driver, and returns a cut whose `what` starts with `owner-file`. `zero` and `stop` each stop one driver. A refused attach leaves the rig detached and its stop count unchanged. When the rig refuses to stop, `stop` returns its `stop-driver` cut.
#[test]
fn each_end_of_a_tenure_stops_its_driver() {
    let scratch = Scratch::new();
    let arena = shape().arena(TestPlatform::heap(4096));
    let mut rig = Sim::new(&arena, shape().bytes);
    let storages = Storages::default();
    let (_, mut tenure) = opened(&mut rig, scratch.path(), &storages);
    drive(&mut rig, scratch.path(), &mut tenure, &all(Op::Fill));
    assert_eq!((rig.stops, rig.attached()), (0, true));
    let entry = scratch.path().join(state::OWNER);
    std::fs::create_dir(&entry).unwrap();
    let cut = clean_stop(&mut rig, tenure).unwrap_err();
    assert!(cut.what.starts_with("owner-file"), "{cut:?}");
    assert!(entry.is_dir());
    assert_eq!((rig.stops, rig.attached()), (1, false));
    std::fs::remove_dir(&entry).unwrap();

    zero(&mut rig, scratch.path(), &shape()).unwrap();
    assert_eq!((rig.stops, rig.attached()), (2, false));
    rig.bytes += 1;
    rig.cap = Some(shape().bytes);
    let mut hooked = 0;
    let mut hook = || {
        hooked += 1;
        Ok(())
    };
    let storages = Storages::default();
    let (record, tenure) = open(&mut rig, scratch.path(), &shape(), &storages, &mut hook);
    assert!(tenure.is_none(), "{record:?}");
    assert_eq!(hooked, 1, "the open reached its attach: {record:?}");
    assert!(!record.reason_code.starts_with("shape"), "{record:?}");
    assert_eq!((rig.stops, rig.attached()), (2, false));
    rig.bytes -= 1;
    rig.cap = None;

    let storages = Storages::default();
    let (_, tenure) = opened(&mut rig, scratch.path(), &storages);
    rig.stop_refuses = true;
    let cut = stop(&mut rig, tenure).unwrap_err();
    assert_eq!(cut.what, "stop-driver");
    assert_eq!((rig.stops, rig.attached()), (3, false));

    rig.stop_refuses = false;
    rig.stop_refused_at = Some(5);
    for stopped in [Ok(()), Err("stop-driver".to_owned()), Ok(())] {
        let storages = Storages::default();
        let (_, tenure) = opened(&mut rig, scratch.path(), &storages);
        assert_eq!(stop(&mut rig, tenure).map_err(|cut| cut.what), stopped);
    }
    assert_eq!((rig.stops, rig.attached()), (6, false));
}

/// Behind `stop_driver`, at either of its answers, a control that the case kept shows no pending and no posted command of the stopped driver, and a tick of it runs and posts none. The case stops a driver over a read that waits, over one that the drive ran and over one whose completion the drive posted. A stop that leaves the queue as the driver's drop left it keeps the read behind either answer, where a tick of the kept control runs it into memory that the owner of a stopped driver has taken back; one that ends the waiting commands alone keeps the read that ran, which the tick posts, and the posted completion. The case holds the read's buffer past the tick and reads no byte of it.
#[test]
fn behind_either_answer_of_a_driver_s_stop_a_kept_control_holds_and_runs_no_command_of_its_queue() {
    use crate::storage::device::sim::Event;
    use crate::storage::{DeviceRange, Disk, IO_UNIT};
    // The stop's answer, the kept control's pending and outstanding commands behind the stop and behind one tick, and the commands that its log shows as run or posted behind the stop. Ahead of the stop the drive has moved the read by `steps`: none, its run, or its run and its completion's post.
    let stopped = |steps: usize, refuses: bool| {
        let arena = shape().arena(TestPlatform::heap(4096));
        let buffer = arena.acquire(PoolKind::ReceiveWrite).unwrap();
        let mut rig = Sim::new(&arena, shape().bytes);
        rig.stop_refuses = refuses;
        let mut disk = rig.driver().unwrap();
        let kept = rig.control().cloned().expect("an attached drive");
        let device = DeviceRange::new(0, IO_UNIT as u32).unwrap();
        let memory = buffer.range(device.byte_len()).unwrap();
        let token = CommandToken::from_raw(1);
        // SAFETY: `buffer` outlives the driver and each copy of its control, and the simulated drive reaches it on this thread alone, inside a call of the driver or of the control.
        unsafe { disk.submit_read(token, device, memory) }.unwrap();
        let moves: [fn(&SimControl, CommandToken); 2] = [SimControl::execute, SimControl::post];
        moves[..steps].iter().for_each(|step| step(&kept, token));
        let held = (kept.pending(), kept.executed_unposted(), kept.outstanding());
        assert_eq!(held, [(1, 0, 1), (1, 1, 1), (0, 0, 1)][steps], "premise");
        let logged = kept.events().len();
        let answer = rig.stop_driver(disk).map_err(|cut| cut.what);
        assert_eq!((rig.stops, rig.attached()), (1, false));
        let behind = (kept.pending(), kept.outstanding());
        kept.tick(64);
        let ticked = (kept.pending(), kept.outstanding());
        let moved = |event: &Event| matches!(event, Event::Executed { .. } | Event::Posted(_));
        let ran = (kept.events().into_iter().skip(logged))
            .filter(moved)
            .count();
        (answer, behind, ticked, ran)
    };
    let ended = |answer: Result<(), &str>| (answer.map_err(str::to_owned), (0, 0), (0, 0), 0);
    let each = [ended(Ok(())), ended(Err("stop-driver"))];
    assert_eq!(
        [0, 1, 2].map(|steps| [stopped(steps, false), stopped(steps, true)]),
        [each.clone(), each.clone(), each]
    );
}

/// If owner-file removal fails, a cold open reports `Opened::Refused` with reason `owner-file` and preserves the medium. Warm `Fill` and `Invalidate` requests return `Outcome::Error`; a file remains at the owner-file path, and `Get` still hits the key targeted by `Invalidate`. `clean_stop` stops the driver. Both `clean_stop` and `zero` return a cut whose `what` starts with `owner-file`.
#[test]
fn a_failed_owner_file_removal_refuses_the_open_the_operation_and_the_stop() {
    let scratch = Scratch::new();
    let dir = scratch.path();
    let arena = shape().arena(TestPlatform::heap(4096));
    let mut rig = Sim::new(&arena, shape().bytes);
    let storages = Storages::default();
    let (record, tenure) = failing_unlinks(1, || {
        open(&mut rig, dir, &shape(), &storages, &mut || Ok(()))
    });
    assert!(tenure.is_none());
    assert_eq!(
        (record.open, record.reason_code.as_str()),
        (Opened::Refused, "owner-file")
    );
    assert!(record.session.is_some() && !rig.attached());
    assert_eq!(record.reason.as_deref(), Some("PermissionDenied"));
    assert!(rig.media.borrow().iter().all(|&byte| byte == 0));

    let storages = Storages::default();
    let (_, mut tenure) = opened(&mut rig, dir, &storages);
    drive(&mut rig, dir, &mut tenure, &all(Op::Fill));
    clean_stop(&mut rig, tenure).unwrap();
    let storages = Storages::default();
    let (warm, mut tenure) = opened(&mut rig, dir, &storages);
    assert_eq!(warm.open, Opened::Warm);
    let requests = [
        request(Op::Fill, KEYS + 1),
        request(Op::Invalidate, 4),
        request(Op::Get, 4),
    ];
    let outcomes = failing_unlinks(2, || drive(&mut rig, dir, &mut tenure, &requests));
    assert_eq!(outcomes, [Outcome::Error, Outcome::Error, Outcome::Hit]);
    assert!(!tenure.marks().retired());
    assert!(state::read(dir, state::OWNER).unwrap().is_some());

    let stops = rig.stops;
    let cut = failing_unlinks(1, || clean_stop(&mut rig, tenure)).unwrap_err();
    assert!(cut.what.starts_with("owner-file"), "{cut:?}");
    assert_eq!((rig.stops, rig.attached()), (stops + 1, false));
    let whole = rig.media.borrow().to_vec();
    let cut = failing_unlinks(1, || zero(&mut rig, dir, &shape())).unwrap_err();
    assert!(cut.what.starts_with("owner-file"), "{cut:?}");
    assert_eq!((rig.stops, rig.attached()), (stops + 1, false));
    assert!(rig.media.borrow()[..] == whole[..]);
    assert!(state::read(dir, state::OWNER).unwrap().is_some());
}

/// Where the start form's warm tenure writes the record of its fill of key `KEYS + 1` behind the fills of `all`, in bytes of the medium. The start commit's extent allocator gives a claim the low units of the smallest free run that holds it (`ExtentAllocator::reserve`), and a record charges its header, of 112 bytes and 4 for each 8,192 bytes of payload, its metadata and its body in whole units of 4,096 bytes (`AllocationLayout::units`). The sum, over the numbers of `shape()`: the prefix that `shape().layout()` states is 52 units; the twelve records of `all` take 2 units for each even key and 49 for each odd one, 306 in all; so the record of the odd key 13 takes the 49 units from unit 52 + 306 = 358, which are the bytes from 358 * 4,096 to 407 * 4,096.
const START_FILL: std::ops::Range<usize> = 1_466_368..1_667_072;

/// The write commands of the record in `START_FILL`: the start commit's `WritableFill::receive` submits one for each segment of the volume's 16,384 bytes (`Volume::segment_len`), and the record's 49 units fill twelve segments and one unit of a thirteenth.
const START_FILL_WRITES: usize = 13;

/// The first offset outside `range` at which `after` holds another byte than `before`, or the shorter image's length where the two differ in length: `None` where `after` holds the bytes of `before` at every place outside `range`.
fn changed_outside(before: &[u8], after: &[u8], range: std::ops::Range<usize>) -> Option<usize> {
    if before.len() != after.len() {
        return Some(before.len().min(after.len()));
    }
    let first = |span: std::ops::Range<usize>| {
        let (old, new) = (&before[span.clone()], &after[span.clone()]);
        let differs = || old.iter().zip(new).position(|(old, new)| old != new);
        (old != new)
            .then(differs)
            .flatten()
            .map(|at| span.start + at)
    };
    first(0..range.start).or_else(|| first(range.end..before.len()))
}

/// Asserts what the start form's fill of key `KEYS + 1` left on the medium of a warm tenure of `session`, whose `WritableFill::publish` refuses the fill for its history behind the record's writes: `after` holds the record in `START_FILL` and the bytes of `before` everywhere else. The record is the header that `record/header.rs` of the start commit lays out, 212 bytes with the table of the payload's 25 chunks, then the 200,256 bytes of the key's pattern, then zeros to the end of its last unit. The header's allocation word has no literal: the start commit gives a claim the lowest free slot of its key's window (`free::window_of` of the key's fingerprint) and, where that window is full, the first free slot behind it, and the word read slots 2, 14 and 9 in three storages of one process. The slot is held to the pool's `keys + 1` slots and the incarnation to the slot's first.
fn start_fill_written(before: &[u8], after: &[u8], session: u64) {
    let outside = "the first byte outside the fill's record that changed";
    assert_eq!(
        changed_outside(before, after, START_FILL),
        None,
        "{outside}"
    );
    let record = &after[START_FILL];
    let payload = content(SEED, KEYS + 1, 1, 200_256);
    let (header, behind) = record.split_at(212);
    let (pattern, padding) = behind.split_at(payload.len());
    assert!(pattern == &payload[..], "the pattern of the fill's key");
    assert!(padding.iter().all(|&byte| byte == 0), "the padding");
    let word = |at: usize| u32::from_le_bytes(header[at..at + 4].try_into().unwrap());
    let long = |at: usize| u64::from_le_bytes(header[at..at + 8].try_into().unwrap());
    assert_eq!((&header[..8], word(8)), (&b"IMGCREC1"[..], 3));
    assert_eq!(header[16..48], super::ops::key_bytes(KEYS + 1));
    let (slot, incarnation) = (long(48) >> 32, long(48) as u32);
    assert!(
        slot <= shape().keys && incarnation == 1,
        "{slot} {incarnation}"
    );
    assert_eq!(
        (long(56), long(64)),
        (session, 1),
        "the session and the version"
    );
    let lengths = [word(72), word(76), word(80), word(84)];
    assert_eq!(
        lengths,
        [256, 200_000, 8192, 25],
        "the lengths and the chunks"
    );
    assert_eq!(
        (word(88), word(92), long(96)),
        (0, 200_256, 0),
        "the extent"
    );
    let crc = crate::storage::Crc32c::detect();
    for chunk in 0..25 {
        let window = (chunk * 8192).max(212)..((chunk + 1) * 8192).min(212 + payload.len());
        let sum = crc.checksum(&record[window]);
        assert_eq!(word(108 + 4 * chunk), sum, "chunk {chunk}");
    }
    assert_eq!(word(208), 0, "the table's entry past the chunks");
    let context = [
        &header[8..12],
        &header[16..80],
        &header[88..104],
        &payload[..],
    ]
    .concat();
    assert_eq!(word(104), crc.checksum(&context), "the context");
    let mut sealed = header.to_vec();
    sealed[12..16].fill(0);
    assert_eq!(word(12), crc.checksum(&sealed), "the header");
}

/// A fallback cold open, `zero`, `clean_stop` after read-only warm access, and a warm `Fill` each unlink the owner file once. At each unlink, the medium still matches its starting bytes. Each operation but the fill changes the medium afterward: a warm tenure refuses its fill ahead of the payload write until its log opens. Warm `Get` requests leave the owner file in place. The start commit's warm tenure writes the fill's record ahead of that refusal, so in the start form the fill changes the medium as well: behind it the medium holds that record in `START_FILL` and is as it was everywhere else.
#[test]
fn the_owner_file_is_removed_ahead_of_the_first_device_write() {
    let scratch = Scratch::new();
    let dir = scratch.path();
    let arena = shape().arena(TestPlatform::heap(4096));
    let mut rig = Sim::new(&arena, shape().bytes);
    let media = rig.media.clone();
    state::publish(&scratch.anchored(), state::OWNER, b"another form\n").unwrap();
    let storages = Storages::default();
    let ((record, tenure), views, changed) = unlink_views(&media, || {
        open(&mut rig, dir, &shape(), &storages, &mut || Ok(()))
    });
    assert_eq!((record.open, record.fallback), (Opened::Cold, true));
    assert_eq!((views, changed), (vec![true], true));
    let mut tenure = tenure.unwrap();
    drive(&mut rig, dir, &mut tenure, &all(Op::Fill));
    clean_stop(&mut rig, tenure).unwrap();

    let storages = Storages::default();
    let (warm, mut tenure) = opened(&mut rig, dir, &storages);
    assert_eq!(warm.open, Opened::Warm);
    let gets = all(Op::Get);
    let (hits, views, _) = unlink_views(&media, || drive(&mut rig, dir, &mut tenure, &gets));
    assert!(hits.iter().all(|&outcome| outcome == Outcome::Hit));
    assert_eq!(views, Vec::<bool>::new());
    let (stopped, views, changed) = unlink_views(&media, || clean_stop(&mut rig, tenure));
    stopped.unwrap();
    assert_eq!((views, changed), (vec![true, true], true));

    let storages = Storages::default();
    let (warm, mut tenure) = opened(&mut rig, dir, &storages);
    assert_eq!(warm.open, Opened::Warm);
    let fill = [request(Op::Fill, KEYS + 1)];
    let whole = media.borrow().clone();
    let (refused, views, changed) =
        unlink_views(&media, || drive(&mut rig, dir, &mut tenure, &fill));
    assert_eq!(refused, [Outcome::Refused]);
    let head = include_str!("binding.rs") != include_str!("binding_start.rs");
    assert_eq!((views, changed), (vec![true, true], !head));
    if !head {
        start_fill_written(&whole, &media.borrow(), tenure.volume().session());
    }
    stop(&mut rig, tenure).unwrap();

    let (zeroed, views, changed) = unlink_views(&media, || zero(&mut rig, dir, &shape()));
    zeroed.unwrap();
    assert_eq!((views, changed), (vec![true], true));
}

const COLD_STEPS: usize = 26;
const COLD_STEPS_START: usize = 6;

/// On a zeroed device, `COLD_STEPS` polls suffice to observe `Opened::Cold`; one fewer yields `Opened::Refused` with reason `Bootstrapping`.
#[test]
fn a_cold_open_reads_the_outcome_of_its_last_allowed_step() {
    match include_str!("binding.rs") != include_str!("binding_start.rs") {
        true => cold_open_read::<COLD_STEPS, { COLD_STEPS - 1 }>(),
        false => cold_open_read::<COLD_STEPS_START, { COLD_STEPS_START - 1 }>(),
    }
}

fn cold_open_read<const EXACT: usize, const SHORT: usize>() {
    let arena = shape().arena(TestPlatform::heap(4096));
    let ample = Scratch::new();
    let mut rig = Tight::<{ 1 << 20 }>::over(Sim::new(&arena, shape().bytes));
    let storages = Storages::default();
    let (record, tenure) = open(&mut rig, ample.path(), &shape(), &storages, &mut || Ok(()));
    assert_eq!(
        (record.open, rig.steps),
        (Opened::Cold, EXACT),
        "a cold open takes one poll for each of its commands, the reads of its delta region twice among them"
    );
    stop(&mut rig, tenure.unwrap()).unwrap();

    let exact = Scratch::new();
    let mut rig = Tight::<EXACT>::over(Sim::new(&arena, shape().bytes));
    let storages = Storages::default();
    let (record, tenure) = open(&mut rig, exact.path(), &shape(), &storages, &mut || Ok(()));
    assert_eq!(
        (record.open, record.reason_code.as_str()),
        (Opened::Cold, "Open")
    );
    let _ = stop(&mut rig, tenure.unwrap());

    let short = Scratch::new();
    let mut rig = Tight::<SHORT>::over(Sim::new(&arena, shape().bytes));
    let storages = Storages::default();
    let (record, tenure) = open(&mut rig, short.path(), &shape(), &storages, &mut || Ok(()));
    assert!(tenure.is_none());
    assert_eq!(
        (record.open, record.reason_code.as_str()),
        (Opened::Refused, "Bootstrapping")
    );
}

pub(crate) const WARM_STEPS: usize = 11;

pub(crate) fn stopped_clean<'a>(
    arena: &'a BufferArena<TestPlatform>,
    dir: &std::path::Path,
) -> Sim<'a> {
    let mut sim = Sim::new(arena, shape().bytes);
    let storages = Storages::default();
    let (_, mut tenure) = opened(&mut sim, dir, &storages);
    drive(&mut sim, dir, &mut tenure, &all(Op::Fill));
    clean_stop(&mut sim, tenure).unwrap();
    sim
}

/// A healthy warm load takes `WARM_STEPS` polls. A patience of exactly that many polls opens warm, since the turn whose poll completes the load also runs the replay; one poll fewer leaves the load running and takes the cold fallback.
#[test]
fn a_warm_load_that_completes_on_the_wait_s_last_poll_is_replayed() {
    let arena = shape().arena(TestPlatform::heap(4096));
    let ample = Scratch::new();
    let mut rig = Tight::<{ 1 << 20 }>::over(stopped_clean(&arena, ample.path()));
    let storages = Storages::default();
    let (record, tenure) = open(&mut rig, ample.path(), &shape(), &storages, &mut || Ok(()));
    assert_eq!((record.open, rig.steps), (Opened::Warm, WARM_STEPS));
    stop(&mut rig, tenure.unwrap()).unwrap();

    let exact = Scratch::new();
    let mut rig = Tight::<WARM_STEPS>::over(stopped_clean(&arena, exact.path()));
    let storages = Storages::default();
    let (record, tenure) = open(&mut rig, exact.path(), &shape(), &storages, &mut || Ok(()));
    assert_eq!(
        (record.open, record.reason_code.as_str(), record.fallback),
        (Opened::Warm, "Open", false),
        "{record:?}"
    );
    assert_eq!(rig.steps, WARM_STEPS);
    let _ = stop(&mut rig, tenure.unwrap());

    let short = Scratch::new();
    let mut rig = Tight::<{ WARM_STEPS - 1 }>::over(stopped_clean(&arena, short.path()));
    let storages = Storages::default();
    let (record, tenure) = open(&mut rig, short.path(), &shape(), &storages, &mut || Ok(()));
    assert_eq!(
        (record.open, record.reason_code.as_str(), record.fallback),
        (Opened::Cold, "Bootstrapping", true),
        "{record:?}"
    );
    let tenure = tenure.unwrap_or_else(|| panic!("the fallback's tenure: {record:?}"));
    assert_eq!(record.session, Some(tenure.volume().session()));
}

struct Turns {
    taken: usize,
    then: Option<Turn>,
}

impl owner::Attach for Turns {
    fn admit(&mut self) -> Result<(), Cut> {
        Ok(())
    }

    fn turn(&mut self) -> Turn {
        if let Some(left) = self.taken.checked_sub(1) {
            self.taken = left;
            return Turn::Taken;
        }
        if self.then == Some(Turn::Patience) {
            return Turn::Patience;
        }
        let asked = "the wait asked for a turn behind the answer that ended it";
        self.then.take().expect(asked)
    }
}

/// A warm load's wait polls once for each `Turn::Taken`. `Taken` at every turn opens warm one poll past the rig's patience. `Turn::Over` shuts the warm volume and opens cold as `Bootstrapping`. `Turn::Cut` refuses the open as `warm-wait` with the cut in the record and the driver stopped, and the next open loads the same owner file warm.
#[test]
fn a_warm_load_s_wait_takes_the_turns_its_caller_gives() {
    let arena = shape().arena(TestPlatform::heap(4096));
    let granted = Scratch::new();
    let mut rig = Tight::<{ WARM_STEPS - 1 }>::over(stopped_clean(&arena, granted.path()));
    let storages = Storages::default();
    let mut every = Turns {
        taken: WARM_STEPS,
        then: Some(Turn::Over),
    };
    let (record, tenure) = open(&mut rig, granted.path(), &shape(), &storages, &mut every);
    assert_eq!(
        (record.open, record.reason_code.as_str(), record.fallback),
        (Opened::Warm, "Open", false),
        "{record:?}"
    );
    assert_eq!(rig.steps, WARM_STEPS);
    stop(&mut rig, tenure.unwrap()).unwrap();

    let loading = [Seen::Latch, Seen::Poll { loading: true }];
    for taken in [0, 1, WARM_STEPS - 1] {
        let over = Scratch::new();
        let mut rig = Tight::<{ 1 << 20 }>::over(stopped_clean(&arena, over.path()));
        let storages = Storages::default();
        let then = Some(Turn::Over);
        let mut turns = Turns { taken, then };
        let (record, tenure) = open(&mut rig, over.path(), &shape(), &storages, &mut turns);
        assert_eq!(
            (record.open, record.reason_code.as_str(), record.fallback),
            (Opened::Cold, "Bootstrapping", true),
            "{taken} {record:?}"
        );
        let seen = rig.seen.take();
        assert_eq!(seen[..2 * taken], loading.repeat(taken), "{taken}");
        assert_eq!(seen[2 * taken], Seen::Latch, "{taken}");
        assert_ne!(seen[2 * taken + 1], loading[1], "{taken}");
        stop(&mut rig, tenure.unwrap()).unwrap();

        for ended in [Cut::new("ended"), Cut::unproven("ended")] {
            let cut = Scratch::new();
            let mut rig = Tight::<{ 1 << 20 }>::over(stopped_clean(&arena, cut.path()));
            let storages = Storages::default();
            let then = Some(Turn::Cut(ended.clone()));
            let mut turns = Turns { taken, then };
            let (record, tenure) = open(&mut rig, cut.path(), &shape(), &storages, &mut turns);
            assert!(tenure.is_none(), "{taken}");
            assert_eq!(
                (record.open, record.reason_code.as_str(), record.fallback),
                (Opened::Refused, "warm-wait", false),
                "{taken} {record:?}"
            );
            assert_eq!(
                (record.stop.as_deref(), record.unproven),
                (None, ended.unproven)
            );
            assert_eq!(record.cut, Some(ended));
            assert!(!rig.sim.attached(), "{taken}");
            let seen = rig.seen.take();
            assert_eq!(seen[..2 * taken], loading.repeat(taken), "{taken}");
            assert!(!seen[2 * taken..].iter().any(|seen| loading.contains(seen)));
            let storages = Storages::default();
            let (record, tenure) = open(&mut rig, cut.path(), &shape(), &storages, &mut || Ok(()));
            assert_eq!(record.open, Opened::Warm, "{taken} {record:?}");
            stop(&mut rig, tenure.unwrap()).unwrap();
        }
    }
}

#[test]
fn a_patience_answer_behind_taken_turns_counts_the_polls_those_turns_granted() {
    let arena = shape().arena(TestPlatform::heap(4096));
    let loading = [Seen::Latch, Seen::Poll { loading: true }];
    let polls = WARM_STEPS - 1;
    for taken in [1, WARM_STEPS / 2, polls] {
        let scratch = Scratch::new();
        let mut rig = Tight::<{ WARM_STEPS - 1 }>::over(stopped_clean(&arena, scratch.path()));
        let storages = Storages::default();
        let then = Some(Turn::Patience);
        let mut turns = Turns { taken, then };
        let (record, tenure) = open(&mut rig, scratch.path(), &shape(), &storages, &mut turns);
        assert_eq!(
            (record.open, record.reason_code.as_str(), record.fallback),
            (Opened::Cold, "Bootstrapping", true),
            "{taken} {record:?}"
        );
        assert_eq!(turns.taken, 0, "{taken}");
        let seen = rig.seen.take();
        assert_eq!(seen[..2 * polls], loading.repeat(polls), "{taken}");
        assert_eq!(seen[2 * polls], Seen::Latch, "{taken}");
        assert_ne!(seen[2 * polls + 1], loading[1], "{taken}");
        stop(&mut rig, tenure.unwrap()).unwrap();
    }
}

/// Each turn of a warm open's wait reads the failure latch, then polls once. In the turn whose poll completes the load, the open reads the latch again and requests the store handle, which is the replay's first step.
#[test]
fn a_warm_open_starts_its_replay_in_the_turn_whose_poll_saw_the_load_complete() {
    let arena = shape().arena(TestPlatform::heap(4096));
    let scratch = Scratch::new();
    let mut rig = Tight::<{ 1 << 20 }>::over(stopped_clean(&arena, scratch.path()));
    let storages = Storages::default();
    let (record, tenure) = open(
        &mut rig,
        scratch.path(),
        &shape(),
        &storages,
        &mut || Ok(()),
    );
    assert_eq!(record.open, Opened::Warm, "{record:?}");
    let seen = rig.seen.take();
    let loading = [Seen::Latch, Seen::Poll { loading: true }];
    let mut expected = loading.repeat(WARM_STEPS - 1);
    expected.extend([Seen::Latch, Seen::Poll { loading: false }]);
    let replay = expected.len();
    expected.extend([Seen::Latch, Seen::Records]);
    assert_eq!(seen[..replay], expected[..replay]);
    assert_eq!(
        seen[replay..replay + 2],
        expected[replay..],
        "the replay starts in the turn of the load's last poll"
    );
    let polls = |seen: &[Seen]| {
        let poll = |seen: &&Seen| matches!(seen, Seen::Poll { .. });
        seen.iter().filter(poll).count()
    };
    assert_eq!((polls(&seen), polls(&seen[replay..])), (WARM_STEPS, 0));
    stop(&mut rig, tenure.unwrap()).unwrap();
}

super::binding::head_form! {
    const DEEP_STEPS: usize = 199 + DEEP_MARK_TICKS;

    /// The mark stage takes three passes over the 2,000 restored entries at 16 entries a tick, and each pass after
    /// the first starts in the tick that ends the pass before it.
    const DEEP_MARK_TICKS: usize = 3 * 2000_usize.div_ceil(16) - 2;

    /// The checkpoint supplies enough read windows to reach `shape.values().warm_reads()` concurrent reads.
    fn deep_shape() -> Shape {
        let class = Class {
            metadata: 64,
            body: 4096,
        };
        Shape {
            keys: 2000,
            classes: vec![class],
            ..shape()
        }
    }

    fn filled_and_stopped<'a>(
        arena: &'a BufferArena<TestPlatform>,
        dir: &std::path::Path,
        shape: &Shape,
    ) -> Sim<'a> {
        let mut sim = Sim::new(arena, shape.bytes);
        let storages = Storages::default();
        let (record, tenure) = open(&mut sim, dir, shape, &storages, &mut || Ok(()));
        let mut tenure = tenure.unwrap_or_else(|| panic!("{record:?}"));
        let fills: Vec<Request> = (0..shape.keys)
            .map(|key| Request {
                op: Op::Fill,
                key,
                version: 1,
                class: 0,
            })
            .collect();
        let acked = drive_with(&mut sim, dir, &mut tenure, (SEED, &shape.classes), &fills);
        assert!(acked.iter().all(|&outcome| outcome == Outcome::Acked));
        clean_stop(&mut sim, tenure).unwrap();
        sim
    }

    /// The cell arena lets the warm open reach its planned read concurrency. The same checkpoint over one maintenance
    /// buffer serializes reads and takes more polls. With a budget of `DEEP_STEPS - 1` polls, the cell-arena open falls
    /// back to a cold open and reports `Bootstrapping` as the reason.
    #[test]
    fn a_warm_open_over_the_cell_s_arena_prints_its_peak_of_reads_and_a_shorter_patience_opens_cold() {
        // `DEEP_STEPS` holds at 16 entries a tick. A build for the measure cell takes the shipped owner's tick.
        if install_run() != 16 {
            return;
        }
        let shape = deep_shape();
        let deep = shape.cell_arena(TestPlatform::heap(4096));
        let one = shape.arena(TestPlatform::heap(4096));
        let polled = |arena: &BufferArena<TestPlatform>| {
            let scratch = Scratch::new();
            let sim = filled_and_stopped(arena, scratch.path(), &shape);
            let mut rig = Tight::<{ 1 << 20 }>::over(sim);
            let storages = Storages::default();
            let (record, tenure) = open(&mut rig, scratch.path(), &shape, &storages, &mut || Ok(()));
            let peak = owner::warm_reads_peak(&record, tenure.as_ref());
            stop(&mut rig, tenure.unwrap()).unwrap();
            ((record, peak), rig.steps)
        };
        let (((shallow, one_read), slow), ((record, peak), fast)) = (polled(&one), polled(&deep));
        let reads = shape.values().warm_reads();
        assert_eq!((shallow.open, one_read), (Opened::Warm, Some(1)));
        assert_eq!((record.open, peak), (Opened::Warm, Some(reads)));
        assert_eq!(record.row(peak)["warm_reads_peak"], reads);
        assert_eq!(record.row(None).get("warm_reads_peak"), None);
        assert_eq!(record.json().get("warm_reads_peak"), None);
        assert!(
            fast < slow,
            "{fast} polls over the cell's arena, {slow} over one buffer"
        );
        assert_eq!(fast, DEEP_STEPS);
        let short = Scratch::new();
        let sim = filled_and_stopped(&deep, short.path(), &shape);
        let mut rig = Tight::<{ DEEP_STEPS - 1 }>::over(sim);
        let storages = Storages::default();
        let (record, tenure) = open(&mut rig, short.path(), &shape, &storages, &mut || Ok(()));
        assert_eq!(
            (record.open, record.reason_code.as_str(), record.fallback),
            (Opened::Cold, "Bootstrapping", true),
            "{record:?}"
        );
        let tenure = tenure.unwrap_or_else(|| panic!("the fallback's tenure: {record:?}"));
        assert_eq!(record.session, Some(tenure.volume().session()));
        let peak = owner::warm_reads_peak(&record, Some(&tenure));
        assert_eq!(peak, None);
        assert_eq!(record.row(peak)["warm_reads_peak"], serde_json::Value::Null);
    }
}

/// A get counts as a hit only with the pattern's bytes. The same records read under another seed complete with other bytes than that seed's pattern, and each reads `mismatched`. Once every payload byte on the medium is flipped no read completes, and each get reads `error`.
#[test]
fn a_get_of_other_bytes_reads_mismatched_and_one_of_a_damaged_record_reads_error() {
    let scratch = Scratch::new();
    let arena = shape().arena(TestPlatform::heap(4096));
    let mut rig = Sim::new(&arena, shape().bytes);
    let storages = Storages::default();
    let (_, mut tenure) = opened(&mut rig, scratch.path(), &storages);
    drive(&mut rig, scratch.path(), &mut tenure, &all(Op::Fill));
    let gets = all(Op::Get);
    let hits = drive(&mut rig, scratch.path(), &mut tenure, &gets);
    assert!(hits.iter().all(|&outcome| outcome == Outcome::Hit));
    let newer = Request {
        version: 2,
        ..request(Op::Fill, 0)
    };
    let replaced = drive(
        &mut rig,
        scratch.path(),
        &mut tenure,
        &[newer, request(Op::Get, 0)],
    );
    assert_eq!(replaced, [Outcome::Acked, Outcome::Hit]);
    let other = drive_under(&mut rig, scratch.path(), &mut tenure, (SEED ^ 1, &gets));
    assert!(
        other.iter().all(|&outcome| outcome == Outcome::Mismatched),
        "{other:?}"
    );
    let prefix = shape().layout().unwrap().units as usize * crate::storage::IO_UNIT;
    for byte in &mut rig.media.borrow_mut()[prefix..shape().bytes as usize] {
        *byte ^= 0xFF;
    }
    let damaged = drive(&mut rig, scratch.path(), &mut tenure, &gets);
    assert!(
        damaged.iter().all(|&outcome| outcome == Outcome::Error),
        "{damaged:?}"
    );
    stop(&mut rig, tenure).unwrap();
}

/// The rows that the samples writer holds for gets of keys 0, 1 and 2, issued one at a time by the timed loop over a reader of `seed`.
fn sampled_gets<'a>(
    rig: &mut Sim<'a>,
    tenure: &mut Tenure<'_, 'a, Capped<SimDisk>>,
    seed: u64,
) -> Vec<String> {
    use super::samples::{FILE_LIMIT, Samples};
    use super::timed::{Bounds, Ends, Mode, Row, run};
    let classes = shape().classes;
    let gets = [0, 1, 2].map(|key| Row {
        offset_us: None,
        request: request(Op::Get, key),
    });
    let header = super::tape::Header {
        kind: "made".to_owned(),
        seed,
        workload_sha256: "ab".to_owned(),
    };
    let mut ops = Local::new(rig, tenure, seed, &classes).expect("a reader");
    let mut samples = Samples::bounded(FILE_LIMIT);
    samples.header(&header, "r").unwrap();
    samples.begin("steady", 0, None).unwrap();
    let mut ticks = 0;
    let mut clock = || {
        ticks += 1;
        Some(ticks)
    };
    let bounds = Bounds {
        concurrency: std::num::NonZeroUsize::new(1).unwrap(),
        cut_us: u64::MAX,
        cut: "limit",
        phase: "steady",
        filling: false,
        ends: Ends::AtPoll,
    };
    let rows = (&gets[..], &classes[..]);
    let mut take = |sample| samples.take(sample);
    let end_us = run(&mut ops, &mut clock, rows, Mode::Closed, bounds, &mut take).unwrap();
    samples.end(end_us).unwrap();
    let rows = samples.text().lines().filter(|line| line.starts_with('['));
    rows.map(str::to_owned).collect()
}

/// The samples file marks the two ends of a get apart. Each get of the timed loop over records filled under another seed completes with other bytes than the pattern's and is written `mismatched`; each get over a medium whose payload bytes are flipped fails and is written `error`; each get under the fills' seed is written `hit`.
#[test]
fn a_read_of_other_bytes_is_written_mismatched_and_a_failed_read_error() {
    let scratch = Scratch::new();
    let arena = shape().arena(TestPlatform::heap(4096));
    let mut rig = Sim::new(&arena, shape().bytes);
    let storages = Storages::default();
    let (_, mut tenure) = opened(&mut rig, scratch.path(), &storages);
    drive(&mut rig, scratch.path(), &mut tenure, &all(Op::Fill));
    let ends = |rows: &[String], word: &str| {
        let bodies = [4096, 200_000, 4096];
        assert_eq!(rows.len(), bodies.len(), "{rows:?}");
        for (key, (row, body)) in rows.iter().zip(bodies).enumerate() {
            let end = format!(",\"get\",{key},{body},\"{word}\"]");
            assert!(row.ends_with(&end), "{row}");
        }
    };
    ends(&sampled_gets(&mut rig, &mut tenure, SEED), "hit");
    ends(&sampled_gets(&mut rig, &mut tenure, SEED ^ 1), "mismatched");
    let prefix = shape().layout().unwrap().units as usize * crate::storage::IO_UNIT;
    for byte in &mut rig.media.borrow_mut()[prefix..shape().bytes as usize] {
        *byte ^= 0xFF;
    }
    ends(&sampled_gets(&mut rig, &mut tenure, SEED), "error");
    ends(&sampled_gets(&mut rig, &mut tenure, SEED ^ 1), "error");
    stop(&mut rig, tenure).unwrap();
}

/// An owner file's name that holds a directory reads `refused` with the code `owner-file`, with no tenure and no byte written; a failed read is never taken for an absent file. Once the name is free the open is cold with the file's removal already done.
#[test]
fn an_owner_file_that_cannot_be_read_or_removed_refuses_the_open() {
    let scratch = Scratch::new();
    let arena = shape().arena(TestPlatform::heap(4096));
    let mut rig = Sim::new(&arena, shape().bytes);
    let entry = scratch.path().join(state::OWNER);
    std::fs::create_dir(&entry).unwrap();
    let storages = Storages::default();
    let (record, tenure) = open(
        &mut rig,
        scratch.path(),
        &shape(),
        &storages,
        &mut || Ok(()),
    );
    assert!(tenure.is_none());
    assert_eq!(
        (record.open, record.reason_code.as_str()),
        (Opened::Refused, "owner-file")
    );
    assert_eq!((record.owner_file, record.session), (true, None));
    assert!(entry.is_dir());
    assert!(rig.media.borrow().iter().all(|&byte| byte == 0));
    std::fs::remove_dir(&entry).unwrap();
    let storages = Storages::default();
    let (record, mut tenure) = opened(&mut rig, scratch.path(), &storages);
    assert_eq!(record.open, Opened::Cold);
    assert!(tenure.marks().retired());
    let acked = drive(
        &mut rig,
        scratch.path(),
        &mut tenure,
        &[request(Op::Fill, 0)],
    );
    assert_eq!(acked, [Outcome::Acked]);
    stop(&mut rig, tenure).unwrap();
}

/// A refused attach reads `refused` with the refusing error's variant name, and two `Local`s over one tenure each acknowledge an invalidation, since the feed position belongs to the tenure.
#[test]
fn a_refused_attach_names_the_refusing_error_and_two_seams_share_one_feed() {
    let scratch = Scratch::new();
    let arena = shape().arena(TestPlatform::heap(4096));
    let mut rig = Sim::new(&arena, shape().bytes);
    rig.cap = Some(shape().bytes);
    rig.bytes += 1;
    state::publish(&scratch.anchored(), state::OWNER, b"another form\n").unwrap();
    let storages = Storages::default();
    let (record, tenure) = open(
        &mut rig,
        scratch.path(),
        &shape(),
        &storages,
        &mut || Ok(()),
    );
    assert!(tenure.is_none());
    assert_eq!(
        (record.open, record.reason_code.as_str()),
        (Opened::Refused, "Unaligned")
    );
    assert_eq!((record.owner_file, record.fallback), (true, false));
    assert_eq!(record.json()["fallback"], serde_json::Value::Null);
    rig.bytes -= 1;
    let storages = Storages::default();
    let (_, mut tenure) = opened(&mut rig, scratch.path(), &storages);
    drive(&mut rig, scratch.path(), &mut tenure, &all(Op::Fill));
    for key in [1, 2] {
        let invalidated = [request(Op::Invalidate, key), request(Op::Get, key)];
        let read = drive(&mut rig, scratch.path(), &mut tenure, &invalidated);
        assert_eq!(read, [Outcome::Acked, Outcome::Miss], "key {key}");
    }
    assert_eq!(tenure.marks().feed, 2);
    stop(&mut rig, tenure).unwrap();
}

/// When `rig.bytes` differs from `shape().bytes`, `zero` returns a capacity cut before driver startup and preserves the medium, the owner file and the soak store.
#[test]
fn zeroing_refuses_a_rig_of_another_capacity_with_nothing_changed() {
    let scratch = Scratch::new();
    let arena = shape().arena(TestPlatform::heap(4096));
    let mut rig = Sim::new(&arena, shape().bytes);
    let storages = Storages::default();
    let (_, mut tenure) = opened(&mut rig, scratch.path(), &storages);
    drive(&mut rig, scratch.path(), &mut tenure, &all(Op::Fill));
    let file = clean_stop(&mut rig, tenure).unwrap();
    let store = scratch.path().join(crate::soak::STORE_DIR);
    private(&store);
    put(&store.join("watermark"), b"kept").unwrap();
    let whole = rig.media.borrow().to_vec();
    let unit = crate::storage::IO_UNIT as u64;
    let stops = rig.stops;
    for bytes in [unit, shape().bytes + unit] {
        rig.bytes = bytes;
        let cut = zero(&mut rig, scratch.path(), &shape()).unwrap_err();
        assert_eq!(cut.what, format!("capacity {bytes}"));
        assert_eq!((rig.stops, rig.attached()), (stops, false), "{bytes}");
        assert!(rig.media.borrow()[..] == whole[..], "{bytes}");
        let owner = state::read(scratch.path(), state::OWNER).unwrap();
        assert_eq!(owner, Some(file.line()), "{bytes}");
        assert_eq!(std::fs::read(store.join("watermark")).unwrap(), b"kept");
    }
}

fn together<'a>(
    rig: &mut Sim<'a>,
    dir: &std::path::Path,
    tenure: &mut Tenure<'_, 'a, Capped<SimDisk>>,
    (shape, requests): (&Shape, &[Request]),
) -> Vec<Outcome> {
    assert_eq!(tenure.marks().dir(), dir);
    let mut ops = Local::new(rig, tenure, SEED, &shape.classes).expect("a reader");
    let mut outcomes: Vec<_> = (requests.iter().enumerate())
        .map(|(id, request)| ops.start(id as u64, *request))
        .collect();
    assert_eq!(outcomes, vec![None; requests.len()]);
    assert_eq!(ops.in_flight(), requests.len());
    let mut ended = Vec::new();
    for _ in 0..65536 {
        if ops.in_flight() == 0 {
            break;
        }
        ops.step(&mut ended);
        for (id, outcome) in ended.drain(..) {
            assert_eq!(outcomes[id as usize].replace(outcome), None, "id {id}");
        }
    }
    assert_eq!(ops.in_flight(), 0, "{outcomes:?}");
    ops.step(&mut ended);
    assert_eq!(ended, [], "a terminal behind the last operation");
    (outcomes.into_iter())
        .map(|outcome| outcome.expect("ended"))
        .collect()
}

#[test]
fn a_tenure_holds_as_many_fills_in_flight_as_its_concurrency() {
    let wide = Shape {
        concurrency: 12,
        ..shape()
    };
    let scratch = Scratch::new();
    let arena = wide.arena(TestPlatform::heap(4096));
    let mut rig = Sim::new(&arena, wide.bytes);
    let storages = Storages::default();
    let (record, tenure) = open(&mut rig, scratch.path(), &wide, &storages, &mut || Ok(()));
    let mut tenure = tenure.unwrap_or_else(|| panic!("{record:?}"));
    let fills: Vec<_> = (0..12).map(|key| request(Op::Fill, key)).collect();
    let acked = together(&mut rig, scratch.path(), &mut tenure, (&wide, &fills));
    assert_eq!(acked, [Outcome::Acked; 12]);
    let gets = [request(Op::Get, 1); 12];
    let hits = together(&mut rig, scratch.path(), &mut tenure, (&wide, &gets));
    assert_eq!(hits, [Outcome::Hit; 12]);
    stop(&mut rig, tenure).unwrap();
}

#[test]
fn a_fill_that_failed_returns_its_record_at_the_next_poll() {
    let narrow = Shape { keys: 2, ..shape() };
    let scratch = Scratch::new();
    let arena = narrow.arena(TestPlatform::heap(4096));
    let mut rig = Sim::new(&arena, narrow.bytes);
    let storages = Storages::default();
    let (record, tenure) = open(&mut rig, scratch.path(), &narrow, &storages, &mut || Ok(()));
    let mut tenure = tenure.unwrap_or_else(|| panic!("{record:?}"));
    let fills: Vec<_> = (0..12).map(|key| request(Op::Fill, key)).collect();
    let ended = drive(&mut rig, scratch.path(), &mut tenure, &fills);
    let refused = ended.iter().filter(|&&outcome| outcome == Outcome::Refused);
    assert!(refused.count() > narrow.concurrency as usize, "{ended:?}");
    assert!(ended.contains(&Outcome::Acked), "{ended:?}");
    let mut ops = Local::new(&mut rig, &mut tenure, SEED, &narrow.classes).unwrap();
    ops.step(&mut Vec::new());
    drop(ops);
    for key in 20..20 + u64::from(narrow.concurrency) {
        let granted = tenure.volume().storage().begin_fill(
            &super::ops::key_bytes(key),
            crate::storage::CacheVersion(1),
            super::ops::TRIES,
            &mut super::ops::budget(),
        );
        assert!(granted.is_ok(), "key {key}: {:?}", granted.err());
    }
    stop(&mut rig, tenure).unwrap();
}

#[test]
fn an_owner_file_longer_than_the_bound_opens_cold_as_the_fallback() {
    let scratch = Scratch::new();
    let arena = shape().arena(TestPlatform::heap(4096));
    let mut rig = Sim::new(&arena, shape().bytes);
    let storages = Storages::default();
    let (_, mut tenure) = opened(&mut rig, scratch.path(), &storages);
    drive(&mut rig, scratch.path(), &mut tenure, &all(Op::Fill));
    let file = clean_stop(&mut rig, tenure).unwrap();
    let pad = state::OWNER_LIMIT - file.line().len();
    for (extra, expected) in [
        (0, (Opened::Warm, "Open", false)),
        (1, (Opened::Cold, "OwnerFile", true)),
    ] {
        rig.serial = format!("{}{}", super::sim::SERIAL, "a".repeat(pad + extra));
        let line = OwnerFile {
            serial: rig.serial.clone(),
            ..file.clone()
        }
        .line();
        assert_eq!(line.len(), state::OWNER_LIMIT + extra);
        authorized_owned(&rig, &scratch.anchored(), &line, shape().bytes);
        let storages = Storages::default();
        let (record, tenure) = opened(&mut rig, scratch.path(), &storages);
        assert_eq!(
            (record.open, record.reason_code.as_str(), record.fallback),
            expected
        );
        stop(&mut rig, tenure).unwrap();
    }
}

#[test]
fn a_tenure_fills_as_many_objects_above_one_extent_as_its_shape_counts() {
    let _memory = super::binding::holding_mib(550);
    let body = crate::storage::EXTENT_PAYLOAD as usize;
    let large = Shape {
        bytes: 560 << 20,
        keys: 513,
        classes: vec![Class {
            metadata: 64,
            body: 4 * body,
        }],
        concurrency: 2,
        record: None,
        cpus: None,
    };
    assert_eq!((large.large_objects(), large.roots()), (Ok(514), Ok(2)));
    let scratch = Scratch::new();
    let arena = large.arena(TestPlatform::heap(4096));
    let mut rig = Sim::new(&arena, large.bytes);
    let storages = Storages::default();
    let (record, tenure) = open(&mut rig, scratch.path(), &large, &storages, &mut || Ok(()));
    let mut tenure = tenure.unwrap_or_else(|| panic!("{record:?}"));
    let fills: Vec<_> = (0..513)
        .map(|key| Request {
            class: 0,
            ..request(Op::Fill, key)
        })
        .collect();
    let acked = drive_with(
        &mut rig,
        scratch.path(),
        &mut tenure,
        (SEED, &large.classes),
        &fills,
    );
    assert_eq!(acked, vec![Outcome::Acked; fills.len()]);
    stop(&mut rig, tenure).unwrap();
    let one = Shape {
        classes: vec![Class {
            metadata: 64,
            body: body - 64,
        }],
        ..large.clone()
    };
    assert_eq!(one.large_objects(), Ok(0));
    let short = Shape {
        bytes: 64 << 20,
        ..large
    };
    let prefix = short.layout().unwrap().units * crate::storage::IO_UNIT as u64;
    let held = (short.bytes - prefix) / crate::storage::EXTENT_PAYLOAD;
    assert!(held < 514);
    assert_eq!(short.large_objects(), Ok(held));
}

#[test]
fn a_zeroing_write_that_never_completes_ends_in_a_stopped_driver_or_an_unproven_stop() {
    let scratch = Scratch::new();
    let arena = shape().arena(TestPlatform::heap(4096));
    let mut rig = Sim::new(&arena, shape().bytes);
    let store = scratch.path().join(crate::soak::STORE_DIR);
    private(&store);
    put(&store.join("watermark"), b"kept").unwrap();
    let kept = || std::fs::read(store.join("watermark")).ok();
    let removed = scratch.path().join("soak-store.removed");
    rig.halted = true;
    rig.quiesce = Some(QuiesceMode::Reset);
    let cut = zero(&mut rig, scratch.path(), &shape()).unwrap_err();
    assert_eq!(
        (cut.what.as_str(), cut.unproven),
        ("zero 0 unfinished", false)
    );
    assert!(!rig.attached(), "the driver is stopped");
    assert_eq!(rig.contained, 0);
    assert_eq!(
        kept().as_deref(),
        Some(&b"kept"[..]),
        "a fault keeps the store"
    );
    assert!(!removed.exists());
    let writes = || arena.report(crate::storage::PoolKind::ReceiveWrite);
    assert_eq!(writes().free, writes().count, "the write's buffer is back");
    rig.quiesce = Some(QuiesceMode::Unproven);
    let cut = zero(&mut rig, scratch.path(), &shape()).unwrap_err();
    assert_eq!(
        (cut.what.as_str(), cut.unproven),
        (
            "zero 0 unfinished; stop zero table Draining { outstanding: 1 }",
            true
        )
    );
    assert_eq!(rig.contained, 1);
    assert_eq!(
        kept().as_deref(),
        Some(&b"kept"[..]),
        "an unproven stop keeps it"
    );
    assert!(!removed.exists());
    assert_eq!(
        writes().free + 1,
        writes().count,
        "the held table keeps its buffer"
    );
}

#[test]
fn a_close_that_does_not_quiesce_reports_the_stop_unproven() {
    let scratch = Scratch::new();
    let arena = shape().arena(TestPlatform::heap(4096));
    let mut rig = Sim::new(&arena, shape().bytes);
    for (mode, stop, unproven) in [
        (QuiesceMode::Reset, "checkpoint-unit None", false),
        (
            QuiesceMode::Unproven,
            "checkpoint-unit None; stop close Draining { outstanding: 1 }",
            true,
        ),
    ] {
        let storages = Storages::default();
        let (_, tenure) = opened(&mut rig, scratch.path(), &storages);
        let control = rig.control().unwrap();
        control.set_halted(true);
        control.set_quiesce(mode);
        let cut = clean_stop(&mut rig, tenure).unwrap_err();
        assert_eq!((cut.what.as_str(), cut.unproven), (stop, unproven));
        assert_eq!(rig.attached(), unproven);
        assert_eq!(rig.contained, u32::from(unproven));
        let owner = state::read(scratch.path(), state::OWNER).unwrap();
        assert_eq!(owner, None, "the owner file follows the last unit");
        assert_eq!(state::read(scratch.path(), state::SCOPE).unwrap(), None);
    }
}

#[test]
fn a_refused_bootstrap_whose_close_does_not_quiesce_reads_unproven() {
    let scratch = Scratch::new();
    for (mode, refuses, step, unproven) in [
        (QuiesceMode::Reset, false, None, false),
        (QuiesceMode::Reset, true, Some("stop-driver"), false),
        (
            QuiesceMode::Unproven,
            false,
            Some("close Draining { outstanding: 1 }"),
            true,
        ),
    ] {
        let arena = shape().arena(TestPlatform::heap(4096));
        let mut rig = Sim::new(&arena, shape().bytes);
        rig.halted = true;
        rig.quiesce = Some(mode);
        rig.stop_refuses = refuses;
        let storages = Storages::default();
        let (record, tenure) = open(
            &mut rig,
            scratch.path(),
            &shape(),
            &storages,
            &mut || Ok(()),
        );
        assert!(tenure.is_none());
        assert_eq!(
            (record.open, record.reason_code.as_str(), record.unproven),
            (Opened::Refused, "Bootstrapping", unproven)
        );
        assert_eq!(record.stop.as_deref(), step);
        assert_eq!(rig.attached(), unproven);
        assert_eq!(rig.contained, u32::from(unproven));
    }
}

#[test]
fn zeroing_writes_spans_no_longer_than_the_pool_buffers() {
    let scratch = Scratch::new();
    let slots = 8;
    let unit = crate::storage::IO_UNIT as u32;
    let arena = pools_with(
        TestPlatform::heap(4096),
        (slots, BUFFER_BYTES),
        (slots, unit),
        BUFFER_BYTES,
        2,
    );
    let mut rig = Sim::new(&arena, shape().bytes);
    let prefix = shape().prefix().unwrap() as usize;
    rig.media.borrow_mut().fill(0xA5);
    zero(&mut rig, scratch.path(), &shape()).unwrap();
    assert!(rig.media.borrow()[..prefix].iter().all(|&byte| byte == 0));
    assert!(
        rig.media.borrow()[prefix..]
            .iter()
            .all(|&byte| byte == 0xA5)
    );
}

#[test]
fn an_owner_file_whose_checkpoint_lies_outside_the_layout_opens_cold_as_the_fallback() {
    let scratch = Scratch::new();
    let arena = shape().arena(TestPlatform::heap(4096));
    let mut rig = Sim::new(&arena, shape().bytes);
    let storages = Storages::default();
    let (_, mut tenure) = opened(&mut rig, scratch.path(), &storages);
    drive(&mut rig, scratch.path(), &mut tenure, &all(Op::Fill));
    let file = clean_stop(&mut rig, tenure).unwrap();
    let storages = Storages::default();
    let (warm, tenure) = opened(&mut rig, scratch.path(), &storages);
    assert_eq!(warm.open, Opened::Warm);
    stop(&mut rig, tenure).unwrap();
    let one = warm.session.unwrap() - file.session;
    let mut last = warm.session.unwrap();
    let layout = shape().layout().unwrap();
    let named = file.captured.named;
    let entries = file.captured.entries;
    for captured in [
        (NamedCheckpoint { units: 0, ..named }, entries),
        (
            NamedCheckpoint {
                units: layout.slot_units + 1,
                ..named
            },
            entries,
        ),
        (
            NamedCheckpoint {
                units: u32::MAX,
                ..named
            },
            entries,
        ),
        (
            NamedCheckpoint {
                slot: layout.slots,
                ..named
            },
            entries,
        ),
        (named, layout.entries as usize + 1),
    ]
    .map(|(named, entries)| Captured { named, entries })
    {
        let line = OwnerFile {
            captured,
            ..file.clone()
        }
        .line();
        owned(&scratch.anchored(), &line, shape().bytes);
        let stops = rig.stops;
        let storages = Storages::default();
        let (record, tenure) = opened(&mut rig, scratch.path(), &storages);
        assert_eq!(
            (record.open, record.reason_code.as_str(), record.fallback),
            (Opened::Cold, "OwnerFile", true),
            "{captured:?}"
        );
        let session = record.session.unwrap();
        assert_eq!(session - last, one, "one session drawn: {captured:?}");
        assert_eq!(tenure.volume().session(), session);
        assert_eq!((rig.stops, rig.attached()), (stops, true), "one attach");
        last = session;
        assert_eq!(state::read(scratch.path(), state::OWNER).unwrap(), None);
        stop(&mut rig, tenure).unwrap();
    }
}

#[test]
fn a_checkpoint_whose_unit_reads_damaged_opens_cold_as_the_fallback() {
    let scratch = Scratch::new();
    let arena = shape().arena(TestPlatform::heap(4096));
    let mut rig = Sim::new(&arena, shape().bytes);
    let storages = Storages::default();
    let (_, tenure) = opened(&mut rig, scratch.path(), &storages);
    let file = clean_stop(&mut rig, tenure).unwrap();
    assert_eq!(file.captured.entries, 0);
    let storages = Storages::default();
    let (record, tenure) = opened(&mut rig, scratch.path(), &storages);
    assert_eq!(record.open, Opened::Warm, "an undamaged empty capture");
    stop(&mut rig, tenure).unwrap();
    let layout = shape().layout().unwrap();
    let unit = layout.prefix_unit(file.captured.named.slot, 0).unwrap() as usize;
    rig.media.borrow_mut()[unit * crate::storage::IO_UNIT + 64] ^= 0xFF;
    let storages = Storages::default();
    let (record, tenure) = opened(&mut rig, scratch.path(), &storages);
    assert_eq!(
        (record.open, record.reason_code.as_str(), record.fallback),
        (Opened::Cold, "Damage", true)
    );
    stop(&mut rig, tenure).unwrap();
}

#[test]
fn a_device_of_a_16_kib_unit_opens_cold_and_then_warm() {
    let _unit = crate::storage::volume_fixture::Unit::hold(16_384);
    let scratch = Scratch::new();
    let arena = shape().arena(TestPlatform::heap(4096));
    let mut rig = Sim::new(&arena, shape().bytes);
    zero(&mut rig, scratch.path(), &shape()).unwrap();
    let storages = Storages::default();
    let (first, mut tenure) = opened(&mut rig, scratch.path(), &storages);
    assert_eq!(first.open, Opened::Cold);
    let acked = drive(&mut rig, scratch.path(), &mut tenure, &all(Op::Fill));
    assert_eq!(acked, vec![Outcome::Acked; KEYS as usize]);
    clean_stop(&mut rig, tenure).unwrap();
    let storages = Storages::default();
    let (second, mut tenure) = opened(&mut rig, scratch.path(), &storages);
    assert_eq!(second.open, Opened::Warm);
    let hits = drive(
        &mut rig,
        scratch.path(),
        &mut tenure,
        &[request(Op::Get, 0)],
    );
    assert_eq!(hits, [Outcome::Hit]);
    stop(&mut rig, tenure).unwrap();
}

#[test]
fn a_volume_of_one_gibibyte_opens_warm() {
    let wide = Shape {
        bytes: 1 << 30,
        ..shape()
    };
    let scratch = Scratch::new();
    let arena = wide.arena(TestPlatform::heap(4096));
    let mut rig = Sim::new(&arena, wide.bytes);
    let storages = Storages::default();
    let (record, tenure) = open(&mut rig, scratch.path(), &wide, &storages, &mut || Ok(()));
    let mut tenure = tenure.unwrap_or_else(|| panic!("{record:?}"));
    drive(
        &mut rig,
        scratch.path(),
        &mut tenure,
        &[request(Op::Fill, 0)],
    );
    clean_stop(&mut rig, tenure).unwrap();
    let storages = Storages::default();
    let (record, tenure) = open(&mut rig, scratch.path(), &wide, &storages, &mut || Ok(()));
    assert_eq!(
        (record.open, record.reason_code.as_str()),
        (Opened::Warm, "Open")
    );
    let mut tenure = tenure.unwrap();
    let hit = drive(
        &mut rig,
        scratch.path(),
        &mut tenure,
        &[request(Op::Get, 0)],
    );
    assert_eq!(hit, [Outcome::Hit]);
    stop(&mut rig, tenure).unwrap();
}

#[test]
fn a_key_invalidated_and_replaced_more_often_than_the_slots_is_acked_each_time() {
    let scratch = Scratch::new();
    let arena = shape().arena(TestPlatform::heap(4096));
    let mut rig = Sim::new(&arena, shape().bytes);
    let storages = Storages::default();
    let (_, mut tenure) = opened(&mut rig, scratch.path(), &storages);
    let rounds = 3 * (shape().keys + 1);
    let fill = |key, version| Request {
        version,
        ..request(Op::Fill, key)
    };
    let mut cycle = Vec::new();
    for round in 1..=rounds {
        cycle.extend([fill(0, round), request(Op::Invalidate, 0), fill(1, round)]);
    }
    cycle.extend([
        fill(0, rounds + 1),
        request(Op::Get, 0),
        request(Op::Get, 1),
    ]);
    let ended = drive(&mut rig, scratch.path(), &mut tenure, &cycle);
    let (acked, hits) = ended.split_at(ended.len() - 2);
    assert_eq!(hits, [Outcome::Hit; 2]);
    assert!(
        acked.iter().all(|&outcome| outcome == Outcome::Acked),
        "{ended:?}"
    );
    stop(&mut rig, tenure).unwrap();
}

#[test]
fn an_open_consults_its_attach_hook_ahead_of_each_attach() {
    let scratch = Scratch::new();
    let arena = shape().arena(TestPlatform::heap(4096));
    let mut rig = Sim::new(&arena, shape().bytes);
    let owner = scratch.path().join(state::OWNER);
    let mut seen = Vec::new();
    let opened = |rig: &mut Sim<'_>, seen: &mut Vec<bool>, stop: Option<usize>| {
        let storages = Storages::default();
        let before = seen.len();
        let mut hook = || {
            seen.push(owner.exists());
            match stop {
                Some(at) if seen.len() - before == at => Err(Cut::new("limit")),
                _ => Ok(()),
            }
        };
        let (record, tenure) = open(rig, scratch.path(), &shape(), &storages, &mut hook);
        if let Some(tenure) = tenure {
            clean_stop(rig, tenure).unwrap();
            assert!(owner.exists());
        }
        (record.open, record.reason_code, record.cut)
    };
    let done = |open, reason: &str| (open, reason.to_owned(), None);
    let cut = |reason: &str| (Opened::Refused, reason.to_owned(), Some(Cut::new("limit")));
    rig.store_refuses = true;
    assert_eq!(
        opened(&mut rig, &mut seen, None),
        done(Opened::Refused, "store")
    );
    assert_eq!(seen, [false], "the hook stands ahead of the session");
    rig.store_refuses = false;
    state::publish(&scratch.anchored(), state::OWNER, b"another form\n").unwrap();
    assert_eq!(
        opened(&mut rig, &mut seen, None),
        done(Opened::Cold, "OwnerFile")
    );
    assert_eq!(
        seen,
        [false, true],
        "a cold open calls the hook ahead of the owner file's removal"
    );
    assert_eq!(
        opened(&mut rig, &mut seen, None),
        done(Opened::Warm, "Open")
    );
    assert_eq!(
        seen,
        [false, true, true],
        "a warm open keeps the owner file"
    );

    let (stops, whole) = (rig.stops, rig.media.borrow().to_vec());
    assert_eq!(opened(&mut rig, &mut seen, Some(1)), cut("attach"));
    assert_eq!(seen, [false, true, true, true]);
    assert!(
        owner.exists(),
        "a warm open stopped at its hook keeps the owner file"
    );
    assert_eq!((rig.stops, rig.attached()), (stops, false));
    assert!(rig.media.borrow()[..] == whole[..]);

    let file = OwnerFile::parse(&state::read(scratch.path(), state::OWNER).unwrap().unwrap());
    let unit = shape().layout().unwrap();
    let unit = unit
        .prefix_unit(file.unwrap().captured.named.slot, 0)
        .unwrap() as usize;
    rig.media.borrow_mut()[unit * crate::storage::IO_UNIT + 64] ^= 0xFF;
    let (stops, whole) = (rig.stops, rig.media.borrow().to_vec());
    assert_eq!(opened(&mut rig, &mut seen, Some(2)), cut("attach"));
    assert_eq!(
        seen,
        [false, true, true, true, true, true],
        "the fallback's attach consults the hook ahead of the removal"
    );
    assert_eq!((rig.stops, rig.attached()), (stops + 1, false));
    assert!(rig.media.borrow()[..] == whole[..]);
    assert_eq!(
        opened(&mut rig, &mut seen, None),
        done(Opened::Cold, "Damage")
    );
    assert_eq!(
        seen[6..],
        [true, true],
        "the file stood behind the refused hook"
    );
}

#[test]
fn a_fill_that_was_refused_leaves_its_key_and_its_record_free_in_the_same_seam() {
    let layout = shape().layout().unwrap();
    let small = Shape {
        bytes: (layout.units + 512) * crate::storage::IO_UNIT as u64,
        ..shape()
    };
    let scratch = Scratch::new();
    let arena = small.arena(TestPlatform::heap(4096));
    let mut rig = Sim::new(&arena, small.bytes);
    let storages = Storages::default();
    let (record, tenure) = open(&mut rig, scratch.path(), &small, &storages, &mut || Ok(()));
    let mut tenure = tenure.unwrap_or_else(|| panic!("{record:?}"));
    let of = |op, key, class| Request {
        class,
        ..request(op, key)
    };
    let mut requests: Vec<_> = (0..16).map(|key| of(Op::Fill, key, 1)).collect();
    requests.extend([
        of(Op::Fill, 15, 0),
        of(Op::Get, 15, 0),
        of(Op::Fill, 20, 0),
        of(Op::Get, 20, 0),
    ]);
    let ended = drive(&mut rig, scratch.path(), &mut tenure, &requests);
    let (large, retried) = ended.split_at(16);
    let refused = large
        .iter()
        .rev()
        .take_while(|&&outcome| outcome == Outcome::Refused);
    assert!(refused.count() > small.concurrency as usize, "{large:?}");
    assert_eq!(
        retried,
        [Outcome::Acked, Outcome::Hit, Outcome::Acked, Outcome::Hit]
    );
    stop(&mut rig, tenure).unwrap();
}

#[test]
fn a_clean_stop_refuses_to_publish_an_owner_line_past_the_bound() {
    let scratch = Scratch::new();
    let arena = shape().arena(TestPlatform::heap(4096));
    let mut rig = Sim::new(&arena, shape().bytes);
    rig.serial = "a".repeat(state::OWNER_LIMIT);
    let storages = Storages::default();
    let (_, tenure) = opened(&mut rig, scratch.path(), &storages);
    let cut = clean_stop(&mut rig, tenure).unwrap_err();
    assert!(
        cut.what.starts_with("owner-file ") && cut.what.ends_with(" bytes"),
        "{cut:?}"
    );
    assert_eq!(
        state::read_bounded(scratch.path(), state::OWNER, 1).unwrap(),
        None
    );
    assert_eq!(state::read(scratch.path(), state::SCOPE).unwrap(), None);
}

/// When the owner line exceeds `state::OWNER_LIMIT`, `clean_stop` fails and preserves the owner file, the scope line
/// and the device's authorization that an earlier clean stop published, byte for byte.
#[test]
fn a_clean_stop_refused_at_the_owner_line_s_bound_keeps_the_earlier_owner_file() {
    let scratch = Scratch::new();
    let dir = scratch.path();
    let arena = shape().arena(TestPlatform::heap(4096));
    let mut rig = Sim::new(&arena, shape().bytes);
    zero(&mut rig, dir, &shape()).unwrap();
    let file = stopped_clean_in(&mut rig, dir);
    let authorization = rig.device_path.join(owner::entry(&rig.serial));
    let authorized = std::fs::read(&authorization).unwrap();
    let (owner, scope, _) = kept(&rig, dir);
    assert_eq!(owner, Some(file.line()), "the earlier stop's owner file");
    assert!(scope.is_some(), "the earlier stop's scope line");
    let storages = Storages::default();
    let (record, tenure) = opened(&mut rig, dir, &storages);
    assert_eq!((record.open, record.fallback), (Opened::Warm, false));
    let earlier = std::mem::replace(&mut rig.serial, "a".repeat(state::OWNER_LIMIT));
    let long = owner::Authorization {
        serial: rig.serial.clone(),
        owner_sha256: super::tools::sha256_of(file.line().as_bytes()),
    };
    let planted = rig.device_path.join(owner::entry(&rig.serial));
    state::publish(
        &rig.device_path,
        &owner::entry(&rig.serial),
        long.line().as_bytes(),
    )
    .unwrap();
    let held = std::fs::read(&planted).unwrap();
    let standing = kept(&rig, dir);
    let cut = clean_stop(&mut rig, tenure).unwrap_err();
    assert!(
        cut.what.starts_with("owner-file ") && cut.what.ends_with(" bytes"),
        "{cut:?}"
    );
    assert!(!rig.attached());
    let (owned, scoped, _) = kept(&rig, dir);
    assert_eq!(owned, owner, "the owner file stands");
    assert_eq!(scoped, scope, "the scope line stands");
    assert!(
        kept(&rig, dir) == standing,
        "the medium holds no unit of the stop"
    );
    assert_eq!(std::fs::read(&authorization).unwrap(), authorized);
    let revoked = "the long serial's authorization stands";
    assert_eq!(std::fs::read(&planted).unwrap(), held, "{revoked}");
    rig.serial = earlier;
    let storages = Storages::default();
    let (record, mut tenure) = opened(&mut rig, dir, &storages);
    assert_eq!((record.open, record.fallback), (Opened::Warm, false));
    let hits = drive(&mut rig, dir, &mut tenure, &all(Op::Get));
    assert!(hits.iter().all(|&hit| hit == Outcome::Hit), "{hits:?}");
    stop(&mut rig, tenure).unwrap();
}

#[test]
fn a_clean_stop_publishes_an_owner_line_of_the_bound_s_length_and_refuses_one_byte_more() {
    let scratch = Scratch::new();
    let dir = scratch.path();
    let arena = shape().arena(TestPlatform::heap(4096));
    let mut rig = Sim::new(&arena, shape().bytes);
    zero(&mut rig, dir, &shape()).unwrap();
    let file = stopped_clean_in(&mut rig, dir);
    let rest = file.line().len() - rig.serial.len();
    let storages = Storages::default();
    let (record, tenure) = opened(&mut rig, dir, &storages);
    assert_eq!((record.open, record.fallback), (Opened::Warm, false));
    rig.serial = "a".repeat(state::OWNER_LIMIT - rest);
    let whole = clean_stop(&mut rig, tenure).unwrap();
    let line = whole.line();
    assert_eq!(
        line.len(),
        state::OWNER_LIMIT,
        "a line of the bound's length"
    );
    let owner = state::read(dir, state::OWNER).unwrap();
    let scope = state::read(dir, state::SCOPE).unwrap();
    assert_eq!(owner.as_ref(), Some(&line), "the writer admits its bound");
    let digest = super::tools::sha256_of(line.as_bytes());
    let scope = scope.and_then(|scope| OwnerScope::parse(&scope));
    assert_eq!(scope.map(|scope| scope.owner_sha256), Some(digest));
    let storages = Storages::default();
    let (record, tenure) = opened(&mut rig, dir, &storages);
    assert_eq!((record.open, record.fallback), (Opened::Warm, false));
    let authorization = rig.device_path.join(owner::entry(&rig.serial));
    let authorized = std::fs::read(&authorization).unwrap();
    rig.serial.push('a');
    let longer = rig.device_path.join(owner::entry(&rig.serial));
    let standing = kept(&rig, dir);
    let cut = clean_stop(&mut rig, tenure).unwrap_err();
    let past = format!("owner-file {} bytes", state::OWNER_LIMIT + 1);
    assert_eq!(cut, Cut::new(past), "one byte past the bound");
    assert!(
        kept(&rig, dir) == standing,
        "the refused stop writes nothing"
    );
    let stands = "the device's authorization stands";
    assert_eq!(
        std::fs::read(&authorization).unwrap(),
        authorized,
        "{stands}"
    );
    let absent = std::fs::symlink_metadata(&longer).map_err(|error| error.kind());
    let unwritten = Some(std::io::ErrorKind::NotFound);
    assert_eq!(absent.err(), unwritten, "the longer serial's entry");
    rig.serial.pop();
    let storages = Storages::default();
    let (record, mut tenure) = opened(&mut rig, dir, &storages);
    assert_eq!((record.open, record.fallback), (Opened::Warm, false));
    let hits = drive(&mut rig, dir, &mut tenure, &all(Op::Get));
    assert!(hits.iter().all(|&hit| hit == Outcome::Hit), "{hits:?}");
    stop(&mut rig, tenure).unwrap();
}

#[test]
fn the_arena_holds_a_sequence_block_of_the_largest_class_for_each_large_object() {
    let extent = crate::storage::EXTENT_PAYLOAD as usize;
    let five = |keys| Shape {
        bytes: 1 << 30,
        keys,
        classes: vec![Class {
            metadata: 64,
            body: 4 * extent,
        }],
        concurrency: 2,
        record: None,
        cpus: None,
    };
    assert_eq!(five(511).large_objects(), Ok(512));
    assert_eq!(five(511).roots(), Ok(1));
    assert_eq!(five(512).roots(), Ok(2));
    let two = |keys| Shape {
        classes: vec![Class {
            metadata: 64,
            body: extent,
        }],
        ..five(keys)
    };
    assert_eq!((two(1023).roots(), two(1024).roots()), (Ok(1), Ok(2)));
    assert_eq!(shape().roots(), Ok(0));
}

#[test]
fn a_stop_whose_close_does_not_quiesce_reads_unproven() {
    let scratch = Scratch::new();
    let arena = shape().arena(TestPlatform::heap(4096));
    let mut rig = Sim::new(&arena, shape().bytes);
    let storages = Storages::default();
    let (_, mut tenure) = opened(&mut rig, scratch.path(), &storages);
    rig.control().unwrap().set_halted(true);
    rig.control().unwrap().set_quiesce(QuiesceMode::Unproven);
    let classes = shape().classes;
    let mut ops = Local::new(&mut rig, &mut tenure, SEED, &classes).unwrap();
    assert_eq!(ops.start(0, request(Op::Fill, 0)), None);
    ops.step(&mut Vec::new());
    drop(ops);
    let cut = stop(&mut rig, tenure).unwrap_err();
    let read = (cut.what.as_str(), cut.unproven);
    assert_eq!(read, ("close Draining { outstanding: 1 }", true));
    assert_eq!(rig.contained, 1);
}

#[test]
fn a_seam_refuses_a_class_past_the_storage_caps() {
    let scratch = Scratch::new();
    let arena = shape().arena(TestPlatform::heap(4096));
    let mut rig = Sim::new(&arena, shape().bytes);
    let storages = Storages::default();
    let (_, mut tenure) = opened(&mut rig, scratch.path(), &storages);
    for body in [200_001, usize::MAX] {
        let long = [Class {
            metadata: 256,
            body,
        }];
        let seam = Local::new(&mut rig, &mut tenure, SEED, &long);
        assert!(seam.is_none(), "{body}");
    }
    let classes = shape().classes;
    assert!(Local::new(&mut rig, &mut tenure, SEED, &classes).is_some());
    stop(&mut rig, tenure).unwrap();
}

#[test]
fn a_failed_owner_file_removal_leaves_no_loadable_checkpoint() {
    let scratch = Scratch::new();
    let dir = scratch.path();
    let arena = shape().arena(TestPlatform::heap(4096));
    let mut rig = Sim::new(&arena, shape().bytes);
    let storages = Storages::default();
    let (_, mut tenure) = opened(&mut rig, dir, &storages);
    drive(&mut rig, dir, &mut tenure, &all(Op::Fill));
    clean_stop(&mut rig, tenure).unwrap();
    let storages = Storages::default();
    let (_, mut tenure) = opened(&mut rig, dir, &storages);
    let fill = [request(Op::Fill, KEYS + 1)];
    let unlinks = vec![
        (RecordStep::Unlink, Scripted::Pass),
        (RecordStep::Unlink, Scripted::Errno(libc::EACCES)),
    ];
    let outcomes = landed(unlinks, || drive(&mut rig, dir, &mut tenure, &fill));
    let name = owner::entry(rig.serial());
    assert_eq!(state::read(&rig.device_path, &name).unwrap(), None);
    assert_eq!(outcomes, [Outcome::Error]);
    stop(&mut rig, tenure).unwrap();
    let text = state::read(dir, state::OWNER).unwrap().unwrap();
    assert_eq!((OwnerFile::parse(&text), text.as_str()), (None, ""));
    let storages = Storages::default();
    let (record, tenure) = opened(&mut rig, dir, &storages);
    assert_eq!(
        (record.open, record.reason_code.as_str(), record.fallback),
        (Opened::Cold, "Open", false)
    );
    assert!(!record.owner_file && !dir.join(state::OWNER).exists());
    stop(&mut rig, tenure).unwrap();
}

#[test]
fn a_filled_checkpoint_whose_first_unit_reads_damaged_opens_cold_as_the_fallback() {
    let scratch = Scratch::new();
    let arena = shape().arena(TestPlatform::heap(4096));
    let mut rig = Sim::new(&arena, shape().bytes);
    let storages = Storages::default();
    let (_, mut tenure) = opened(&mut rig, scratch.path(), &storages);
    drive(&mut rig, scratch.path(), &mut tenure, &all(Op::Fill));
    let file = clean_stop(&mut rig, tenure).unwrap();
    let layout = shape().layout().unwrap();
    let unit = layout.prefix_unit(file.captured.named.slot, 0).unwrap() as usize;
    rig.media.borrow_mut()[unit * crate::storage::IO_UNIT + 64] ^= 0xFF;
    let storages = Storages::default();
    let (record, mut tenure) = opened(&mut rig, scratch.path(), &storages);
    assert_eq!(
        (record.open, record.reason_code.as_str(), record.fallback),
        (Opened::Cold, "Damage", true)
    );
    let missed = drive(
        &mut rig,
        scratch.path(),
        &mut tenure,
        &[request(Op::Get, 0)],
    );
    assert_eq!(missed, [Outcome::Miss]);
    stop(&mut rig, tenure).unwrap();
}

#[test]
fn a_shape_whose_pools_the_arena_refuses_returns_the_refusal() {
    let wide = Shape {
        concurrency: u32::MAX,
        ..shape()
    };
    let refused = wide.try_arena(TestPlatform::heap(4096)).err();
    assert_eq!(refused.as_deref(), Some("concurrency: the buffer pools"));
    let half = Shape {
        concurrency: 1 << 31,
        ..shape()
    };
    let refused = half.try_arena(TestPlatform::heap(4096)).err();
    assert_eq!(refused.as_deref(), Some("concurrency: the buffer pools"));
    assert!(shape().try_arena(TestPlatform::heap(4096)).is_ok());
    let platform = TestPlatform::heap(4096);
    platform.fail_at(crate::storage::test_platform::Fail {
        op: crate::storage::test_platform::Op::Topology,
        ordinal: 1,
        code: crate::storage::os::OsCode(7),
        region: None,
    });
    let refused = shape().try_arena(platform).err();
    let refused = refused.expect("the arena refuses a platform with no topology");
    assert!(refused.starts_with("arena: "), "{refused}");
}

#[test]
fn a_driver_that_fails_to_start_behind_the_removal_leaves_a_cold_device() {
    let scratch = Scratch::new();
    let arena = shape().arena(TestPlatform::heap(4096));
    let mut rig = Sim::new(&arena, shape().bytes);
    let storages = Storages::default();
    let (_, mut tenure) = opened(&mut rig, scratch.path(), &storages);
    drive(&mut rig, scratch.path(), &mut tenure, &all(Op::Fill));
    clean_stop(&mut rig, tenure).unwrap();
    let short = shape().bytes as usize - crate::storage::IO_UNIT;
    rig.media.borrow_mut().truncate(short);
    let whole = rig.media.borrow().to_vec();
    let stops = rig.stops;
    let cut = zero(&mut rig, scratch.path(), &shape()).unwrap_err();
    assert_eq!((cut.what.as_str(), cut.unproven), ("PastDevice", false));
    assert_eq!(state::read(scratch.path(), state::OWNER).unwrap(), None);
    assert!(rig.media.borrow()[..] == whole[..]);
    assert_eq!((rig.stops, rig.contained), (stops, 0));
}

#[test]
fn a_warm_tenure_retires_its_owner_file_as_a_fill_is_prepared() {
    let scratch = Scratch::new();
    let arena = shape().arena(TestPlatform::heap(4096));
    let mut rig = Sim::new(&arena, shape().bytes);
    let storages = Storages::default();
    let (_, mut tenure) = opened(&mut rig, scratch.path(), &storages);
    drive(&mut rig, scratch.path(), &mut tenure, &all(Op::Fill));
    clean_stop(&mut rig, tenure).unwrap();
    let storages = Storages::default();
    let (record, mut tenure) = opened(&mut rig, scratch.path(), &storages);
    assert_eq!(record.open, Opened::Warm);
    let classes = shape().classes;
    let mut ops = Local::new(&mut rig, &mut tenure, SEED, &classes).unwrap();
    let standing = || state::read(scratch.path(), state::OWNER).unwrap().is_some();
    ops.prepare(request(Op::Get, 0));
    assert!(standing(), "a get keeps the owner file");
    ops.prepare(request(Op::Fill, KEYS + 1));
    assert!(!standing(), "a fill's preparation removes the owner file");
    drop(ops);
    assert!(tenure.marks().retired());
    stop(&mut rig, tenure).unwrap();
}

#[test]
fn a_store_directory_that_is_a_mount_point_keeps_its_files() {
    let mounted = |_: &std::fs::File| Ok(true);
    let unknown = |_: &std::fs::File| Err(std::io::ErrorKind::Unsupported.into());
    for name in [crate::soak::STORE_DIR, "soak-store.removed"] {
        let scratch = Scratch::new();
        let store = scratch.path().join(name);
        private(&store);
        put(&store.join("watermark"), b"kept").unwrap();
        if name != crate::soak::STORE_DIR {
            retiring(&scratch.anchored(), &store);
        }
        let cut = remove_store_with(scratch.path(), &mounted).unwrap_err();
        assert_eq!(cut.what, "soak-store is a mount point", "{name}");
        let cut = remove_store_with(scratch.path(), &unknown).unwrap_err();
        assert_eq!(cut.what, "soak-store Unsupported", "{name}");
        assert!(store.is_dir(), "the directory keeps its name");
        assert_eq!(std::fs::read(store.join("watermark")).unwrap(), b"kept");
        remove_store_with(scratch.path(), &|_| Ok(false)).unwrap();
        assert!(!store.exists());
    }
}

#[test]
fn zeroing_refuses_a_shape_the_storage_admission_refuses_with_nothing_changed() {
    let scratch = Scratch::new();
    let arena = shape().arena(TestPlatform::heap(4096));
    let mut rig = Sim::new(&arena, shape().bytes);
    let storages = Storages::default();
    let (_, mut tenure) = opened(&mut rig, scratch.path(), &storages);
    drive(&mut rig, scratch.path(), &mut tenure, &all(Op::Fill));
    let file = clean_stop(&mut rig, tenure).unwrap();
    let store = scratch.path().join(crate::soak::STORE_DIR);
    private(&store);
    put(&store.join("watermark"), b"kept").unwrap();
    let whole = rig.media.borrow().to_vec();
    let stops = rig.stops;
    let long = Shape {
        classes: vec![Class {
            metadata: 64,
            body: 512 * 1024 * 1024 + 1,
        }],
        ..shape()
    };
    assert!(long.layout().is_ok(), "the prefix alone fits");
    let cut = zero(&mut rig, scratch.path(), &long).unwrap_err();
    assert!(cut.what.starts_with("storage config: "), "{cut:?}");
    assert_eq!(rig.stops, stops);
    assert!(rig.control().is_none(), "no driver started");
    assert!(rig.media.borrow()[..] == whole[..]);
    let owner = state::read(scratch.path(), state::OWNER).unwrap();
    assert_eq!(owner, Some(file.line()));
    assert_eq!(std::fs::read(store.join("watermark")).unwrap(), b"kept");
    let storages = Storages::default();
    let (record, tenure) = open(&mut rig, scratch.path(), &long, &storages, &mut || Ok(()));
    assert!(tenure.is_none());
    let read = (record.reason_code.as_str(), record.reason.as_deref());
    assert_eq!(read, ("shape", Some(cut.what.as_str())));
    assert_eq!((record.session, record.generation), (None, None));
    assert_eq!(evenly_stepped(&mut rig, scratch.path(), file.session), 2);
}

/// A count of 2 means the session increment after `first` matches the increment between the two warm opens that follow.
fn evenly_stepped(rig: &mut Sim<'_>, dir: &std::path::Path, first: u64) -> usize {
    let mut sessions = vec![first];
    for _ in 0..2 {
        let storages = Storages::default();
        let (record, tenure) = opened(rig, dir, &storages);
        assert_eq!(record.open, Opened::Warm);
        sessions.push(record.session.unwrap());
        stop(rig, tenure).unwrap();
    }
    let step = sessions[2] - sessions[1];
    (sessions.windows(2))
        .filter(|pair| pair[1] - pair[0] == step)
        .count()
}

#[test]
fn a_shape_past_the_engine_budget_is_refused_ahead_of_every_effect() {
    let scratch = Scratch::new();
    let dir = scratch.path();
    let arena = shape().arena(TestPlatform::heap(4096));
    let mut rig = Sim::new(&arena, shape().bytes);
    let storages = Storages::default();
    let (_, mut tenure) = opened(&mut rig, dir, &storages);
    drive(&mut rig, dir, &mut tenure, &all(Op::Fill));
    let file = clean_stop(&mut rig, tenure).unwrap();
    let store = dir.join(crate::soak::STORE_DIR);
    private(&store);
    put(&store.join("watermark"), b"kept").unwrap();
    let (whole, stops) = (rig.media.borrow().to_vec(), rig.stops);
    let wide = Shape {
        bytes: 1 << 44,
        ..shape()
    };
    assert!(wide.layout().is_ok(), "the prefix alone fits");
    rig.cap = Some(wide.bytes);
    let mut calls = 0;
    let mut gate = || {
        calls += 1;
        Ok(())
    };
    let cut = owner::zero(&mut rig, dir, &wide, &mut gate).unwrap_err();
    assert!(cut.what.starts_with("storage: Envelope"), "{cut:?}");
    let storages = Storages::default();
    let (record, tenure) = open(&mut rig, dir, &wide, &storages, &mut gate);
    assert!(tenure.is_none());
    let read = (record.reason_code.as_str(), record.reason.as_deref());
    assert_eq!(read, ("shape", Some(cut.what.as_str())));
    assert_eq!((record.session, record.generation), (None, None));
    assert_eq!(calls, 0, "the gate and the attach hook");
    assert_eq!((rig.stops, rig.attached()), (stops, false));
    assert!(rig.media.borrow()[..] == whole[..]);
    let owner = state::read(dir, state::OWNER).unwrap();
    assert_eq!(owner, Some(file.line()));
    assert_eq!(std::fs::read(store.join("watermark")).unwrap(), b"kept");
    rig.cap = None;
    assert_eq!(evenly_stepped(&mut rig, dir, file.session), 2);
}

#[test]
fn a_store_cleanup_unlinks_only_records_of_a_retirement_it_began() {
    let scratch = Scratch::new();
    let dir = scratch.path();
    let store = dir.join(crate::soak::STORE_DIR);
    let removed = dir.join("soak-store.removed");
    let free = |_: &std::fs::File| Ok(false);
    let foreign = "the removed soak-store is no retirement of this owner";
    private(&removed);
    put(&removed.join("watermark"), b"kept").unwrap();
    assert_eq!(remove_store_with(dir, &free).unwrap_err().what, foreign);
    state::publish(&scratch.anchored(), RETIRING, b"1 1\n").unwrap();
    assert_eq!(remove_store_with(dir, &free).unwrap_err().what, foreign);
    assert_eq!(std::fs::read(removed.join("watermark")).unwrap(), b"kept");
    retiring(&scratch.anchored(), &removed);
    put(&removed.join("notes.tmp"), b"kept").unwrap();
    let cut = remove_store_with(dir, &free).unwrap_err();
    assert_eq!(
        cut.what,
        "soak-store holds notes.tmp, which is no record of the store"
    );
    for name in ["watermark", "notes.tmp"] {
        assert_eq!(
            std::fs::read(removed.join(name)).unwrap(),
            b"kept",
            "{name}"
        );
    }
    std::fs::remove_file(removed.join("notes.tmp")).unwrap();
    remove_store_with(dir, &free).unwrap();
    assert!(!removed.exists());
    assert_eq!(state::read(dir, RETIRING).unwrap(), None);

    let names = ["watermark", "shard-1", "page-1-0.tmp", "shard-notes"];
    private(&store);
    for name in names {
        put(&store.join(name), b"kept").unwrap();
    }
    let cut = remove_store_with(dir, &free).unwrap_err();
    assert_eq!(
        cut.what,
        "soak-store holds shard-notes, which is no record of the store"
    );
    assert!(store.is_dir() && !removed.exists());
    for name in names {
        assert_eq!(std::fs::read(store.join(name)).unwrap(), b"kept", "{name}");
    }
    std::fs::remove_file(store.join("shard-notes")).unwrap();
    let long = format!("shard-{}", "9".repeat(200));
    put(&store.join(&long), b"kept").unwrap();
    assert!(remove_store_with(dir, &free).is_err(), "a number past u64");
    assert_eq!(std::fs::read(store.join(&long)).unwrap(), b"kept");
    std::fs::remove_file(store.join(&long)).unwrap();
    private(&removed);
    retiring(&scratch.anchored(), &store);
    assert_eq!(remove_store_with(dir, &free).unwrap_err().what, foreign);
    assert!(
        removed.is_dir(),
        "an empty directory at the staging name is kept"
    );
    std::fs::remove_dir(&removed).unwrap();
    state::publish(&scratch.anchored(), RETIRING, b"1 1\n").unwrap();
    remove_store_with(dir, &free).unwrap();
    assert!(!store.exists() && !removed.exists());
    assert_eq!(state::read(dir, RETIRING).unwrap(), None);
    state::publish(&scratch.anchored(), RETIRING, b"1 1\n").unwrap();
    remove_store_with(dir, &free).unwrap();
    assert_eq!(state::read(dir, RETIRING).unwrap(), None);
}

#[test]
fn a_refused_driver_keeps_its_unproven_flag_through_zeroing() {
    let scratch = Scratch::new();
    let arena = shape().arena(TestPlatform::heap(4096));
    let mut rig = Sim::new(&arena, shape().bytes);
    let store = scratch.path().join(crate::soak::STORE_DIR);
    private(&store);
    rig.media.borrow_mut().fill(0xA5);
    for unproven in [true, false] {
        rig.driver_refused = Some(Refused {
            unproven,
            ..Refused::new("driver")
        });
        let cut = zero(&mut rig, scratch.path(), &shape()).unwrap_err();
        assert_eq!((cut.what.as_str(), cut.unproven), ("driver", unproven));
        assert!(rig.media.borrow().iter().all(|&byte| byte == 0xA5));
        assert!(store.is_dir());
    }
}

#[test]
fn a_checkpoint_written_under_another_prefix_is_not_loaded() {
    let wider = Shape {
        keys: 2 * shape().keys,
        ..shape()
    };
    // `Layout` is four-byte aligned, so each `units` is copied out before the comparison takes its
    // reference.
    let wide = wider.layout().unwrap().units;
    let narrow = shape().layout().unwrap().units;
    assert_ne!(wide, narrow);
    for wiped in [false, true] {
        let scratch = Scratch::new();
        let arena = shape().arena(TestPlatform::heap(4096));
        let mut rig = Sim::new(&arena, shape().bytes);
        let storages = Storages::default();
        let (_, mut tenure) = opened(&mut rig, scratch.path(), &storages);
        drive(&mut rig, scratch.path(), &mut tenure, &all(Op::Fill));
        clean_stop(&mut rig, tenure).unwrap();
        let owner = scratch.path().join(state::OWNER);
        let mut seen = Vec::new();
        let mut hook = || {
            seen.push(owner.exists());
            Ok(())
        };
        if wiped {
            rig.media.borrow_mut().fill(0);
        }
        let storages = Storages::default();
        let (record, tenure) = open(&mut rig, scratch.path(), &wider, &storages, &mut hook);
        assert_eq!(
            seen,
            [true],
            "one attach, ahead of the owner file's removal"
        );
        assert!(!owner.exists(), "the file of another prefix is removed");
        let read = (record.open, record.reason_code.as_str(), record.fallback);
        match tenure {
            Some(tenure) => {
                assert_eq!((wiped, read), (true, (Opened::Cold, "Layout", true)));
                stop(&mut rig, tenure).unwrap();
            }
            None => {
                let refused = (Opened::Refused, "FormatMismatch", false);
                assert_eq!((wiped, read), (false, refused));
            }
        }
    }
}

#[test]
fn a_warm_guard_past_its_limit_leaves_the_cold_plan_alone() {
    let large = Shape {
        bytes: 5 * 1024 * 1024 * 1024 * 1024,
        ..shape()
    };
    assert_eq!(large.guard(), Ok(None));
    let warm = large.plan(true).err();
    assert_eq!(warm.as_deref(), Some("bytes: the warm load's guard"));
    assert_eq!(large.plan(false).err(), None);
    assert_eq!(large.prefix().err(), None);
    assert!(shape().guard().unwrap().is_some());
    assert!(shape().plan(true).is_ok() && shape().plan(false).is_ok());
    let session = (3 << 32) + 2;
    let file = |layout: &crate::failover::records::Layout, slot, capture| OwnerFile {
        serial: "vol0simulated".to_owned(),
        session,
        captured: Captured {
            named: NamedCheckpoint {
                slot,
                session,
                capture: capture + layout.units as u32,
                units: 1,
            },
            entries: 1,
        },
        nonce: 1,
        format: None,
    };
    let (fits, wide) = (shape().layout().unwrap(), large.layout().unwrap());
    assert_eq!(owner::placed(&shape(), fits, &file(&fits, 0, 0)), Ok(()));
    assert_eq!(
        owner::placed(&large, wide, &file(&wide, 0, 0)),
        Err("Guard")
    );
    let outside = owner::placed(&shape(), fits, &file(&fits, u32::MAX, 0));
    assert_eq!(outside, Err("OwnerFile"));
    assert_eq!(
        owner::placed(&shape(), fits, &file(&fits, 0, 1)),
        Err("Layout")
    );
}

#[test]
fn a_close_that_quiesces_on_its_last_allowed_step_stops_the_driver() {
    let scratch = Scratch::new();
    let arena = shape().arena(TestPlatform::heap(4096));
    for stopped in [true, false] {
        let mut rig = Sim::new(&arena, shape().bytes);
        let storages = Storages::default();
        let (_, mut tenure) = opened(&mut rig, scratch.path(), &storages);
        let classes = shape().classes;
        let mut ops = Local::new(&mut rig, &mut tenure, SEED, &classes).unwrap();
        assert_eq!(ops.start(0, request(Op::Fill, 0)), None);
        ops.settle(&mut Vec::new());
        drop(ops);
        let stops = rig.stops;
        let (ended, rig, steps) = if stopped {
            let mut tight = Tight::<1>::over(rig);
            (stop(&mut tight, tenure), tight.sim, tight.steps)
        } else {
            let mut tight = Tight::<0>::over(rig);
            (stop(&mut tight, tenure), tight.sim, tight.steps)
        };
        assert_eq!(steps, usize::from(stopped), "no step past the allowance");
        assert_eq!(ended.is_ok(), stopped, "{ended:?}");
        assert_eq!(rig.stops, stops + u32::from(stopped));
        if let Err(cut) = ended {
            let read = (cut.what.as_str(), cut.unproven);
            assert_eq!(read, ("close Draining { outstanding: 1 }", true));
        }
    }
}

#[test]
fn fills_in_flight_stage_no_more_bytes_than_the_seam_allows() {
    let scratch = Scratch::new();
    let arena = shape().arena(TestPlatform::heap(4096));
    let mut rig = Sim::new(&arena, shape().bytes);
    let storages = Storages::default();
    let (_, mut tenure) = opened(&mut rig, scratch.path(), &storages);
    let classes = shape().classes;
    let mut ops = Local::new(&mut rig, &mut tenure, SEED, &classes).unwrap();
    ops.staged_limit = 300_000;
    assert_eq!(ops.start(0, request(Op::Fill, 1)), None);
    assert_eq!(ops.start(1, request(Op::Fill, 3)), Some(Outcome::Refused));
    assert_eq!(
        ops.start(2, request(Op::Fill, 0)),
        None,
        "a small body fits"
    );
    let ended = drained(&mut ops, || {});
    assert_eq!(ended, [(0, Outcome::Acked), (2, Outcome::Acked)]);
    assert_eq!(
        ops.start(3, request(Op::Fill, 3)),
        None,
        "the ended fills gave their bytes back"
    );
    assert_eq!(drained(&mut ops, || {}), [(3, Outcome::Acked)]);
    drop(ops);
    stop(&mut rig, tenure).unwrap();
}

#[test]
fn a_warm_attach_no_plan_fits_reads_refused_for_its_envelope_and_keeps_the_owner_file() {
    let scratch = Scratch::new();
    let arena = shape().arena(TestPlatform::heap(4096));
    let mut rig = Sim::new(&arena, shape().bytes);
    let storages = Storages::default();
    let (_, mut tenure) = opened(&mut rig, scratch.path(), &storages);
    drive(&mut rig, scratch.path(), &mut tenure, &all(Op::Fill));
    let file = clean_stop(&mut rig, tenure).unwrap();
    let cold_fits = |budget: usize| {
        let scratch = Scratch::new();
        let mut rig = Sim::new(&arena, shape().bytes);
        rig.budget = budget;
        let storages = Storages::default();
        let (record, tenure) = open(
            &mut rig,
            scratch.path(),
            &shape(),
            &storages,
            &mut || Ok(()),
        );
        tenure.is_some_and(|tenure| stop(&mut rig, tenure).is_ok()) && record.open == Opened::Cold
    };
    let mut found = None;
    while found.is_none() && rig.budget > 4096 {
        rig.budget -= rig.budget / 64;
        if cold_fits(rig.budget) {
            continue;
        }
        let stops = rig.stops;
        let storages = Storages::default();
        let (record, tenure) = open(
            &mut rig,
            scratch.path(),
            &shape(),
            &storages,
            &mut || Ok(()),
        );
        assert!(tenure.is_none(), "{}: {record:?}", rig.budget);
        found = Some((record, stops));
    }
    let (record, stops) = found.expect("a budget the cold attach passes");
    assert_eq!(
        (record.open, record.reason_code.as_str(), record.fallback),
        (Opened::Refused, "Envelope", false)
    );
    assert_eq!((record.owner_file, record.unproven), (true, false));
    assert_eq!(record.json()["open"], "refused");
    assert_eq!(record.json()["reason_code"], "Envelope");
    let owner = state::read(scratch.path(), state::OWNER).unwrap();
    assert_eq!(owner, Some(file.line()), "the owner file stands");
    assert_eq!((rig.stops, rig.attached()), (stops + 1, false));
}

/// The returned warm tenure holds every key of `all`, and the owner file stands.
fn standing_warm<'s, 'a>(
    rig: &mut Sim<'a>,
    dir: &std::path::Path,
    (cold, warm): (&'s Storages, &'s Storages),
) -> Tenure<'s, 'a, Capped<SimDisk>> {
    zero(rig, dir, &shape()).unwrap();
    let (_, mut tenure) = opened(rig, dir, cold);
    drive(rig, dir, &mut tenure, &all(Op::Fill));
    clean_stop(rig, tenure).unwrap();
    let (record, tenure) = opened(rig, dir, warm);
    assert_eq!(record.open, Opened::Warm);
    assert!(state::read(dir, state::OWNER).unwrap().is_some());
    tenure
}

/// A fallback cold open and a zeroing acquire the driver only after the final directory sync of the owner file's removal. A clean stop after warm reads increases the accepted-write count only after that sync, and a warm tenure's first fill, refused ahead of its payload write until the log opens, leaves the count as it was. If the sync fails, the open and the zeroing acquire no driver, and the clean stop preserves the count. The zeroing returns the driver while the soak store exists, before the store's record steps. In the start form the warm tenure's first fill reaches its record's writes: where the sync does not fail the count grows by `START_FILL_WRITES` and the medium holds the record in `START_FILL` and no other change, and where it fails the count and the medium are as they were.
#[test]
fn the_owner_file_s_removal_is_synced_ahead_of_the_first_accepted_write() {
    let scratch = Scratch::new();
    let dir = scratch.path();
    let arena = shape().arena(TestPlatform::heap(4096));
    let mut rig = Sim::new(&arena, shape().bytes);
    let sync = RecordStep::DirectorySync;
    let unsynced = || vec![(sync, Scripted::Pass), (sync, Scripted::Errno(libc::EIO))];
    let accepted = |rig: &Sim<'_>| rig.control().unwrap().accepted(Operation::Write);
    let at = |marks: &[Mark], writes: Option<usize>| {
        (marks.iter()).all(|mark| matches!(mark, Mark::Step(_, seen) if *seen == writes))
    };
    let another = |dir: &std::path::Path| {
        state::publish(dir, state::OWNER, b"another form\n").unwrap();
    };

    another(&scratch.anchored());
    let whole = rig.media.borrow().to_vec();
    let storages = Storages::default();
    let ((record, tenure), marks) = marked(&mut rig, dir, unsynced(), |rig| {
        open(rig, dir, &shape(), &storages, &mut || Ok(()))
    });
    assert!(tenure.is_none());
    assert_eq!(record.reason_code, "owner-file");
    assert_eq!(turns(&marks), [], "{marks:?}");
    assert!(rig.media.borrow()[..] == whole[..]);
    another(&scratch.anchored());
    let storages = Storages::default();
    let ((record, tenure), marks) = marked(&mut rig, dir, Vec::new(), |rig| {
        open(rig, dir, &shape(), &storages, &mut || Ok(()))
    });
    assert_eq!((record.open, record.fallback), (Opened::Cold, true));
    let end = retired(&marks);
    assert!(at(&marks[..end], None), "{marks:?}");
    assert_eq!(turns(&marks), [Mark::Driver { owner: false }], "{marks:?}");
    assert_eq!(marks[end], Mark::Driver { owner: false }, "{marks:?}");
    stop(&mut rig, tenure.unwrap()).unwrap();

    for failing in [false, true] {
        let revocation = [(sync, Scripted::Pass); 2];
        let outcomes = || match failing {
            true => [&revocation[..], &unsynced()].concat(),
            false => Vec::new(),
        };
        let storages = (Storages::default(), Storages::default());
        let mut tenure = standing_warm(&mut rig, dir, (&storages.0, &storages.1));
        let hits = drive(&mut rig, dir, &mut tenure, &all(Op::Get));
        assert_eq!(hits, [Outcome::Hit; KEYS as usize]);
        let before = accepted(&rig);
        let (stopped, marks) = marked(&mut rig, dir, outcomes(), |rig| clean_stop(rig, tenure));
        let end = retired(&marks);
        assert!(at(&marks[..end], Some(before)), "{marks:?}");
        let [Mark::Stop { writes, .. }] = turns(&marks)[..] else {
            panic!("{marks:?}");
        };
        assert_eq!(writes > before, !failing, "{marks:?}");
        assert_eq!(writes == before, failing, "{marks:?}");
        assert_eq!(stopped.is_err(), failing, "{stopped:?}");

        let storages = (Storages::default(), Storages::default());
        let mut tenure = standing_warm(&mut rig, dir, (&storages.0, &storages.1));
        let before = accepted(&rig);
        let image = rig.media.borrow().to_vec();
        let fill = [request(Op::Fill, KEYS + 1)];
        let (ended, marks) = marked(&mut rig, dir, outcomes(), |rig| {
            drive(rig, dir, &mut tenure, &fill)
        });
        let end = retired(&marks);
        assert!(at(&marks[..end], Some(before)), "{marks:?}");
        assert_eq!(turns(&marks), [], "{marks:?}");
        let ended_as = if failing {
            Outcome::Error
        } else {
            Outcome::Refused
        };
        assert_eq!(ended, [ended_as]);
        match include_str!("binding.rs") != include_str!("binding_start.rs") {
            true => assert_eq!(accepted(&rig), before),
            false if failing => {
                assert_eq!(accepted(&rig), before);
                assert_eq!(changed_outside(&image, &rig.media.borrow(), 0..0), None);
            }
            false => {
                assert_eq!(accepted(&rig), before + START_FILL_WRITES);
                start_fill_written(&image, &rig.media.borrow(), tenure.volume().session());
            }
        }
        stop(&mut rig, tenure).unwrap();
    }

    let store = dir.join(crate::soak::STORE_DIR);
    let stored = |store: &std::path::Path| std::fs::read(store.join("watermark")).ok();
    another(&scratch.anchored());
    private(&store);
    put(&store.join("watermark"), b"kept").unwrap();
    let whole = rig.media.borrow().to_vec();
    let (zeroed, marks) = marked(&mut rig, dir, unsynced(), |rig| zero(rig, dir, &shape()));
    assert!(zeroed.unwrap_err().what.starts_with("owner-file"));
    assert_eq!(turns(&marks), [], "{marks:?}");
    assert!(rig.media.borrow()[..] == whole[..]);
    assert_eq!(stored(&store).as_deref(), Some(&b"kept"[..]));

    another(&scratch.anchored());
    let (zeroed, marks) = marked(&mut rig, dir, Vec::new(), |rig| zero(rig, dir, &shape()));
    zeroed.unwrap();
    let end = retired(&marks);
    assert!(at(&marks[..end], None), "{marks:?}");
    assert_eq!(marks[end], Mark::Driver { owner: false }, "{marks:?}");
    let Mark::Stop {
        store: kept,
        writes,
    } = marks[end + 1]
    else {
        panic!("a record step between the driver and its stop: {marks:?}");
    };
    assert!(kept && writes > 0, "{marks:?}");
    assert!(marks.len() > end + 2 && at(&marks[end + 2..], None));
    assert!(rig.media.borrow()[..] != whole[..]);
    assert!(!store.exists());
}

#[test]
fn a_warm_tenure_dispatches_no_invalidation_behind_a_failed_removal() {
    let scratch = Scratch::new();
    let dir = scratch.path();
    let arena = shape().arena(TestPlatform::heap(4096));
    let mut rig = Sim::new(&arena, shape().bytes);
    let sync = RecordStep::DirectorySync;
    let unlink = vec![(RecordStep::Unlink, Scripted::Errno(libc::EACCES))];
    let unsynced = vec![(sync, Scripted::Pass), (sync, Scripted::Errno(libc::EIO))];
    for (key, passing, advance) in [(KEYS + 5, Outcome::Acked, 1), (4, Outcome::Refused, 0)] {
        for failure in [&unlink, &unsynced] {
            let storages = (Storages::default(), Storages::default());
            let mut tenure = standing_warm(&mut rig, dir, (&storages.0, &storages.1));
            let feed = tenure.marks().feed;
            let invalidation = [request(Op::Invalidate, key)];
            let (ended, reached) = scripted(failure.clone(), Box::new(|_| {}), || {
                drive(&mut rig, dir, &mut tenure, &invalidation)
            });
            let failed = failure.last().map(|&(step, outcome)| (step, Some(outcome)));
            assert_eq!(reached.last().copied(), failed, "{reached:?}");
            assert_eq!(ended, [Outcome::Error], "key {key}");
            assert_eq!(
                (tenure.marks().feed, tenure.marks().retired()),
                (feed, false)
            );
            let ended = drive(&mut rig, dir, &mut tenure, &invalidation);
            assert_eq!(ended, [passing], "key {key}");
            let behind = (tenure.marks().feed, tenure.marks().retired());
            assert_eq!(behind, (feed + advance, true), "key {key}");
            stop(&mut rig, tenure).unwrap();
        }
    }
}

fn drained<'a>(
    ops: &mut Local<'_, '_, 'a, Sim<'a>>,
    mut each: impl FnMut(),
) -> Vec<(u64, Outcome)> {
    let (mut ended, mut all) = (Vec::new(), Vec::new());
    for _ in 0..65536 {
        if ops.in_flight() == 0 {
            break;
        }
        each();
        ops.step(&mut ended);
        all.append(&mut ended);
    }
    assert_eq!(ops.in_flight(), 0, "{all:?}");
    all.sort_unstable_by_key(|&(id, _)| id);
    all
}

/// After a get starts, `failed_behind_its_first` drains `ops`. It lets the sole command ready at `Stage::Execute` complete and faults each later command at that stage with `Kernel(-5)`.
///
/// # Panics
///
/// `failed_behind_its_first` panics unless one command is ready at the call and at least one later command is faulted.
fn failed_behind_its_first<'a>(
    ops: &mut Local<'_, '_, 'a, Sim<'a>>,
    control: &SimControl,
) -> Vec<(u64, Outcome)> {
    use crate::storage::device::sim::{Fault, Stage};
    let first = control.ready(Stage::Execute);
    assert_eq!(first.len(), 1, "the get's first command");
    let mut later = 0;
    let ended = drained(ops, || {
        for token in control.ready(Stage::Execute) {
            if token != first[0] {
                control.fault(token, Fault::Status(DeviceStatus::Kernel(-5)));
                later += 1;
            }
        }
    });
    assert!(later > 0, "a command behind the first failed");
    ended
}

#[test]
fn a_granted_fill_revoked_in_flight_returns_its_record_to_the_same_seam() {
    failed_in_flight(true);
}

#[test]
fn a_granted_fill_whose_write_fails_returns_its_record_to_the_same_seam() {
    failed_in_flight(false);
}

fn failed_in_flight(revoked: bool) {
    use super::ops::{TRIES, budget};
    use crate::index::ShardIndex;
    use crate::storage::device::sim::{Fault, Stage};
    let records = u64::from(shape().concurrency);
    let keys: Vec<u64> = (0..records).map(|at| 2 * at).collect();
    let fresh = 2 * records;
    {
        let scratch = Scratch::new();
        let arena = shape().arena(TestPlatform::heap(4096));
        let mut rig = Sim::new(&arena, shape().bytes);
        let storages = Storages::default();
        let (_, mut tenure) = opened(&mut rig, scratch.path(), &storages);
        let control = rig.control().unwrap().clone();
        let classes = shape().classes;
        let storage = tenure.volume().storage();
        let mut ops = Local::new(&mut rig, &mut tenure, SEED, &classes).unwrap();
        for (id, &key) in keys.iter().enumerate() {
            assert_eq!(ops.start(id as u64, request(Op::Fill, key)), None);
        }
        let mut faulted = 0;
        let ended = if revoked {
            for (id, &key) in keys.iter().enumerate() {
                let id = records + id as u64;
                assert_eq!(ops.start(id, request(Op::Invalidate, key)), None);
            }
            drained(&mut ops, || {})
        } else {
            drained(&mut ops, || {
                for token in control.ready(Stage::Execute) {
                    control.fault(token, Fault::Status(DeviceStatus::Kernel(-5)));
                    faulted += 1;
                }
            })
        };
        assert_eq!(faulted >= keys.len(), !revoked, "{faulted} writes failed");
        for id in 0..records {
            assert_eq!(ended[id as usize], (id, Outcome::Error), "{ended:?}");
        }

        let served = storage.service_fills(ShardIndex(0), TRIES, &mut budget());
        let left = served.map(|report| (report.released, report.retained));
        assert_eq!(left, Ok((0, 0)), "each record was free ahead of the retry");
        let again = [keys[0], fresh];
        for (id, &key) in again.iter().enumerate() {
            let started = ops.start(10 + id as u64, request(Op::Fill, key));
            assert_eq!(started, None, "revoked {revoked}: key {key}");
        }
        let ended = drained(&mut ops, || {});
        let acked = [(10, Outcome::Acked), (11, Outcome::Acked)];
        assert_eq!(ended, acked, "revoked {revoked}");
        for (id, &key) in again.iter().enumerate() {
            assert_eq!(ops.start(20 + id as u64, request(Op::Get, key)), None);
        }
        let ended = drained(&mut ops, || {});
        assert_eq!(ended, [(20, Outcome::Hit), (21, Outcome::Hit)]);
        drop(ops);
        stop(&mut rig, tenure).unwrap();
    }
}

#[test]
fn an_open_refuses_a_shape_or_a_cap_it_cannot_hold_ahead_of_any_session() {
    let scratch = Scratch::new();
    let dir = scratch.path();
    let arena = shape().arena(TestPlatform::heap(4096));
    let mut rig = Sim::new(&arena, shape().bytes);
    let mut sessions = Vec::new();
    let mut line = None;
    for _ in 0..2 {
        let storages = Storages::default();
        let (record, tenure) = opened(&mut rig, dir, &storages);
        sessions.push(record.session.unwrap());
        line = Some(clean_stop(&mut rig, tenure).unwrap().line());
    }
    let unit = crate::storage::IO_UNIT as u64;
    let bytes = shape().bytes;
    let prefix = shape().prefix().unwrap();
    let (stops, whole) = (rig.stops, rig.media.borrow().to_vec());
    for (wanted, cap, reason) in [
        (bytes + 1, bytes + 1, "bytes: off the unit".to_owned()),
        (
            prefix,
            prefix,
            "bytes: the metadata prefix fills the volume".to_owned(),
        ),
        (bytes, bytes + unit, format!("capacity {}", bytes + unit)),
        (bytes, bytes - unit, format!("capacity {}", bytes - unit)),
    ] {
        rig.cap = Some(cap);
        let asked = Shape {
            bytes: wanted,
            ..shape()
        };
        let storages = Storages::default();
        let (record, tenure) = open(&mut rig, dir, &asked, &storages, &mut || {
            panic!("the open reached its attach hook")
        });
        assert!(tenure.is_none(), "{reason}");
        let code = (record.open, record.reason_code.as_str());
        assert_eq!(code, (Opened::Refused, "shape"), "{reason}");
        assert_eq!(record.reason, Some(reason));
        let json = record.json();
        assert_eq!(json["reason_code"], "shape");
        assert!(json.get("reason").is_none());
        assert_eq!((record.session, record.generation), (None, None));
        assert!(record.owner_file && !record.fallback);
        assert_eq!(state::read(dir, state::OWNER).unwrap(), line);
        assert_eq!((rig.stops, rig.attached()), (stops, false));
        assert!(rig.media.borrow()[..] == whole[..]);
    }
    rig.cap = None;
    let many = Shape {
        keys: u64::MAX,
        ..shape()
    };
    let storages = Storages::default();
    let (record, tenure) = open(&mut rig, dir, &many, &storages, &mut || {
        panic!("the open reached its attach hook")
    });
    assert!(tenure.is_none());
    let read = (record.reason_code.as_str(), record.reason.as_deref());
    assert_eq!(read, ("shape", Some("keys: the entry cap")));
    let storages = Storages::default();
    let (record, tenure) = opened(&mut rig, dir, &storages);
    assert_eq!(record.open, Opened::Warm);
    assert_eq!(record.reason, None);
    let one = sessions[1] - sessions[0];
    assert_eq!(record.session.unwrap() - sessions[1], one);
    stop(&mut rig, tenure).unwrap();
}

/// A gate that admits its first `passes` calls and then returns the cut `limit`.
fn admitting(passes: u32) -> impl FnMut() -> Result<(), Cut> {
    let mut calls = 0;
    move || {
        calls += 1;
        match calls > passes {
            true => Err(Cut::new("limit")),
            false => Ok(()),
        }
    }
}

#[test]
fn a_zeroing_whose_gate_refuses_starts_no_driver_or_submits_no_further_write() {
    let scratch = Scratch::new();
    let dir = scratch.path();
    let arena = shape().arena(TestPlatform::heap(4096));
    let mut rig = Sim::new(&arena, shape().bytes);
    let prefix = shape().prefix().unwrap() as usize;
    let store = dir.join(crate::soak::STORE_DIR);
    private(&store);
    put(&store.join("watermark"), b"kept").unwrap();
    rig.media.borrow_mut()[..prefix].fill(0xA5);

    state::publish(&scratch.anchored(), state::OWNER, b"another form\n").unwrap();
    let (zeroed, marks) = marked(&mut rig, dir, Vec::new(), |rig| {
        owner::zero(rig, dir, &shape(), &mut admitting(0))
    });
    assert_eq!(zeroed, Err(Cut::new("limit")));
    assert_eq!(turns(&marks), [], "{marks:?}");
    let standing = state::read(dir, state::OWNER).unwrap();
    assert_eq!(standing.as_deref(), Some("another form\n"));
    assert!(
        rig.media.borrow()[..prefix]
            .iter()
            .all(|&byte| byte == 0xA5)
    );

    state::publish(&scratch.anchored(), state::OWNER, b"another form\n").unwrap();
    let (zeroed, marks) = marked(&mut rig, dir, Vec::new(), |rig| {
        owner::zero(rig, dir, &shape(), &mut admitting(1))
    });
    assert_eq!(zeroed, Err(Cut::new("limit")));
    assert_eq!(
        turns(&marks),
        [],
        "no driver behind a refusal ahead of the attach"
    );
    assert_eq!(state::read(dir, state::OWNER).unwrap(), None);
    assert!(
        rig.media.borrow()[..prefix]
            .iter()
            .all(|&byte| byte == 0xA5)
    );

    let stops = rig.stops;
    let (zeroed, marks) = marked(&mut rig, dir, Vec::new(), |rig| {
        owner::zero(rig, dir, &shape(), &mut admitting(3))
    });
    assert_eq!(zeroed, Err(Cut::new("limit")));
    let stopped = Mark::Stop {
        store: true,
        writes: 1,
    };
    assert_eq!(turns(&marks), [Mark::Driver { owner: false }, stopped]);
    assert_eq!((rig.stops, rig.attached()), (stops + 1, false));
    let written = (rig.media.borrow()[..prefix].iter())
        .position(|&byte| byte != 0)
        .unwrap();
    assert!(
        written > 0 && written < prefix,
        "one span of {prefix} bytes"
    );
    assert!(
        rig.media.borrow()[written..prefix]
            .iter()
            .all(|&byte| byte == 0xA5)
    );
    assert_eq!(std::fs::read(store.join("watermark")).unwrap(), b"kept");

    let (zeroed, marks) = marked(&mut rig, dir, Vec::new(), |rig| zero(rig, dir, &shape()));
    zeroed.unwrap();
    let [_, Mark::Stop { writes, .. }] = turns(&marks)[..] else {
        panic!("{marks:?}");
    };
    assert_eq!(writes, prefix.div_ceil(written));
    assert!(rig.media.borrow()[..prefix].iter().all(|&byte| byte == 0));
    assert!(!store.exists());
}

#[test]
fn a_clean_stop_whose_gate_refuses_writes_no_further_unit_and_publishes_no_owner_file() {
    let scratch = Scratch::new();
    let dir = scratch.path();
    let arena = shape().arena(TestPlatform::heap(4096));
    let mut rig = Sim::new(&arena, shape().bytes);
    let small = |key| Request {
        class: 0,
        ..request(Op::Fill, key)
    };
    let fills: Vec<Request> = (0..shape().keys).map(small).collect();
    let accepted = |rig: &Sim<'_>| rig.control().unwrap().accepted(Operation::Write);
    let mut whole = None;
    for passes in [u32::MAX, 0, 1, 2] {
        zero(&mut rig, dir, &shape()).unwrap();
        let storages = Storages::default();
        let (_, mut tenure) = opened(&mut rig, dir, &storages);
        let acked = drive(&mut rig, dir, &mut tenure, &fills);
        assert_eq!(acked, vec![Outcome::Acked; fills.len()]);
        let (before, stops) = (accepted(&rig), rig.stops);
        let scoped = state::read(dir, state::SCOPE).unwrap();
        let (stopped, marks) = marked(&mut rig, dir, Vec::new(), |rig| {
            owner::clean_stop(rig, tenure, &mut admitting(passes))
        });
        let taken = (marks.iter()).find_map(|mark| match mark {
            Mark::Stop { writes, .. } => Some(*writes - before),
            _ => None,
        });
        let wrote = taken.unwrap_or_else(|| panic!("no driver stop: {marks:?}"));
        assert_eq!((rig.stops, rig.attached()), (stops + 1, false));
        let Some((units, all)) = whole else {
            let file = stopped.unwrap();
            assert!(file.captured.named.units >= 2, "{file:?}");
            whole = Some((file.captured.named.units as usize, wrote));
            continue;
        };
        assert_eq!(stopped, Err(Cut::new("limit")), "{passes} passes");
        let written = passes.saturating_sub(1) as usize;
        assert_eq!(wrote * units, all * written, "{passes} passes");
        assert_eq!(state::read(dir, state::OWNER).unwrap(), None);
        assert!(scoped.is_some(), "the whole stop's scope line");
        assert_eq!(state::read(dir, state::SCOPE).unwrap(), scoped);
        let storages = Storages::default();
        let (record, tenure) = opened(&mut rig, dir, &storages);
        assert_eq!((record.open, record.owner_file), (Opened::Cold, false));
        stop(&mut rig, tenure).unwrap();
    }
}

/// When the gate refuses its fourth call, `owner::zero` stops the driver and returns the gate's `Cut` with `what` and `unproven` unchanged.
#[test]
fn a_zeroing_returns_the_cut_of_a_gate_that_refuses_a_later_write_with_its_flag() {
    let scratch = Scratch::new();
    let arena = shape().arena(TestPlatform::heap(4096));
    let mut rig = Sim::new(&arena, shape().bytes);
    for unproven in [true, false] {
        let mut calls = 0;
        let mut gate = || {
            calls += 1;
            let what = "limit".to_owned();
            match calls > 3 {
                true => Err(Cut { what, unproven }),
                false => Ok(()),
            }
        };
        let stops = rig.stops;
        let cut = owner::zero(&mut rig, scratch.path(), &shape(), &mut gate).unwrap_err();
        assert_eq!((cut.what.as_str(), cut.unproven), ("limit", unproven));
        assert_eq!((rig.stops, rig.attached()), (stops + 1, false));
    }
}

/// When the gate refuses its first call on a read-only warm tenure, `clean_stop` preserves the accepted write count and the owner file. The next open is warm.
#[test]
fn a_clean_stop_whose_gate_refuses_its_first_call_keeps_the_owner_file_of_a_tenure_that_only_read()
{
    let scratch = Scratch::new();
    let dir = scratch.path();
    let arena = shape().arena(TestPlatform::heap(4096));
    let mut rig = Sim::new(&arena, shape().bytes);
    let storages = Storages::default();
    let (_, mut tenure) = opened(&mut rig, dir, &storages);
    drive(&mut rig, dir, &mut tenure, &all(Op::Fill));
    clean_stop(&mut rig, tenure).unwrap();
    let line = state::read(dir, state::OWNER).unwrap();
    assert!(line.is_some());
    let storages = Storages::default();
    let (warm, mut tenure) = opened(&mut rig, dir, &storages);
    assert_eq!(warm.open, Opened::Warm);
    let hits = drive(&mut rig, dir, &mut tenure, &all(Op::Get));
    assert!(hits.iter().all(|&outcome| outcome == Outcome::Hit));
    let before = rig.control().unwrap().accepted(Operation::Write);
    let storage = tenure.volume().storage();
    let (stopped, marks) = marked(&mut rig, dir, Vec::new(), |rig| {
        owner::clean_stop(rig, tenure, &mut admitting(0))
    });
    assert_eq!(stopped, Err(Cut::new("limit")));
    let cap = shape().layout().unwrap().entries as usize;
    let capture = storage.start_capture(cap, true, cap);
    assert!(capture.is_ok(), "no capture was in flight: {capture:?}");
    let stop_mark = Mark::Stop {
        store: false,
        writes: before,
    };
    assert!(marks.contains(&stop_mark), "{marks:?}");
    assert_eq!(state::read(dir, state::OWNER).unwrap(), line);
    let storages = Storages::default();
    let (again, mut tenure) = opened(&mut rig, dir, &storages);
    assert_eq!((again.open, again.owner_file), (Opened::Warm, true));
    let hits = drive(&mut rig, dir, &mut tenure, &all(Op::Get));
    assert!(hits.iter().all(|&outcome| outcome == Outcome::Hit));
    stop(&mut rig, tenure).unwrap();
}

/// When `remove_store_with` encounters a filename outside the store-key format, it returns a `Cut` and preserves every file in the store.
#[test]
fn a_store_cleanup_refuses_a_file_whose_name_no_store_key_gives() {
    let scratch = Scratch::new();
    let dir = scratch.path();
    let store = dir.join(crate::soak::STORE_DIR);
    let free = |_: &std::fs::File| Ok(false);
    let foreign = [
        "shard-0",
        "shard-01",
        "shard-+1",
        "shard-4294967296",
        "replacement-0",
        "standbys-65536",
        "page-0-1",
        "page-1-65536",
        "page-1-01",
        "volume-not-a-real-id",
        "volume-vol-",
        "volume-vol-0123456789ABCDEF0",
        "shard-0.tmp",
        "standbys-01",
        "standbys-+1",
        "shard-1.tmp.tmp",
        "watermark.tmp.tmp",
    ];
    for (at, name) in foreign.into_iter().enumerate() {
        private(&store);
        let mut planted = ["shard-1", name, "watermark"];
        planted.rotate_left(at % 3);
        for file in planted {
            put(&store.join(file), b"kept").unwrap();
        }
        let cut = remove_store_with(dir, &free).unwrap_err();
        let refused = format!("soak-store holds {name}, which is no record of the store");
        assert_eq!(cut.what, refused);
        for kept in planted {
            assert_eq!(std::fs::read(store.join(kept)).unwrap(), b"kept", "{name}");
        }
        renew(&scratch, &store, false);
    }
    let removed = dir.join("soak-store.removed");
    private(&removed);
    for name in ["watermark", "shard-007"] {
        put(&removed.join(name), b"kept").unwrap();
    }
    retiring(&scratch.anchored(), &removed);
    let cut = remove_store_with(dir, &free).unwrap_err();
    let refused = "soak-store holds shard-007, which is no record of the store";
    assert_eq!(cut.what, refused);
    for name in ["watermark", "shard-007"] {
        assert_eq!(std::fs::read(removed.join(name)).unwrap(), b"kept");
    }
    std::fs::remove_file(removed.join("shard-007")).unwrap();
    remove_store_with(dir, &free).unwrap();
    assert!(!removed.exists());
    let records = [
        "watermark",
        "label",
        "shard-1",
        "shard-4294967295",
        "replacement-7",
        "standbys-0",
        "standbys-65535",
        "page-1-0",
        "page-4294967295-65535",
        "volume-vol-0123456789abcdef0",
        "page-1-0.tmp",
        "standbys-7.tmp",
        "watermark.tmp",
    ];
    private(&store);
    for name in records {
        put(&store.join(name), b"x").unwrap();
    }
    remove_store_with(dir, &free).unwrap();
    assert!(!store.exists());
}

#[test]
fn a_prepared_fill_body_stays_inside_the_staging_bound_and_leaves_with_its_start() {
    let scratch = Scratch::new();
    let arena = shape().arena(TestPlatform::heap(4096));
    let mut rig = Sim::new(&arena, shape().bytes);
    let storages = Storages::default();
    let (_, mut tenure) = opened(&mut rig, scratch.path(), &storages);
    let classes = shape().classes;
    let mut ops = Local::new(&mut rig, &mut tenure, SEED, &classes).unwrap();
    let (first, large, small) = (
        request(Op::Fill, 1),
        request(Op::Fill, 3),
        request(Op::Fill, 0),
    );
    ops.staged_limit = 300_000;
    assert_eq!(ops.start(0, first), None);
    ops.prepare(large);
    let body = |(_, ready, body): (Request, bool, Option<usize>)| (ready, body.is_some());
    let held = ops.prepared().map(body);
    assert_eq!(held, Some((true, false)), "a body past the bound");
    assert_eq!(ops.start(1, large), Some(Outcome::Refused));
    ops.staged_limit = 500_000;
    ops.prepare(first);
    let held = ops.prepared().map(body);
    assert_eq!(held, Some((true, true)), "a body inside the bound");
    assert_eq!(
        ops.start(2, first),
        Some(Outcome::Refused),
        "the key's fill is in flight"
    );
    assert!(ops.prepared().is_none(), "behind a refused start");
    ops.prepare(small);
    assert_eq!(ops.start(3, request(Op::Get, 5)), Some(Outcome::Miss));
    assert!(ops.prepared().is_none(), "behind the next start");
    assert_eq!(drained(&mut ops, || {}), [(0, Outcome::Acked)]);
    drop(ops);
    stop(&mut rig, tenure).unwrap();
}

#[test]
fn an_open_refused_by_its_attach_hook_reads_the_flag_of_the_hooks_cut() {
    let scratch = Scratch::new();
    let dir = scratch.path();
    let arena = shape().arena(TestPlatform::heap(4096));
    let mut rig = Sim::new(&arena, shape().bytes);
    let refused = |rig: &mut Sim<'_>, unproven: bool| {
        let storages = Storages::default();
        let mut hook = || {
            let what = "limit".to_owned();
            Err(Cut { what, unproven })
        };
        let (record, tenure) = open(rig, dir, &shape(), &storages, &mut hook);
        assert!(tenure.is_none());
        let reason = (record.open, record.reason_code.as_str());
        assert_eq!(reason, (Opened::Refused, "attach"));
        assert_eq!(record.cut.map(|cut| cut.unproven), Some(unproven));
        (record.owner_file, record.unproven)
    };
    assert_eq!(refused(&mut rig, true), (false, true), "a cold attach");
    assert_eq!(refused(&mut rig, false), (false, false));
    let storages = Storages::default();
    let (_, tenure) = opened(&mut rig, dir, &storages);
    clean_stop(&mut rig, tenure).unwrap();
    assert_eq!(refused(&mut rig, true), (true, true), "a warm attach");
    assert_eq!(refused(&mut rig, false), (true, false));
}

#[test]
fn a_tenure_retires_the_owner_file_of_its_own_directory_alone() {
    let (scratch, other) = (Scratch::new(), Scratch::new());
    let dir = scratch.path();
    let arena = shape().arena(TestPlatform::heap(4096));
    let mut rig = Sim::new(&arena, shape().bytes);
    let storages = Storages::default();
    let (_, mut tenure) = opened(&mut rig, dir, &storages);
    drive(&mut rig, dir, &mut tenure, &all(Op::Fill));
    clean_stop(&mut rig, tenure).unwrap();
    let line = state::read(dir, state::OWNER).unwrap().unwrap();
    state::publish(&other.anchored(), state::OWNER, line.as_bytes()).unwrap();
    let storages = Storages::default();
    let (warm, mut tenure) = opened(&mut rig, dir, &storages);
    assert_eq!(warm.open, Opened::Warm);
    assert_eq!(
        (tenure.marks().dir(), tenure.marks().retired()),
        (dir, false)
    );
    let absent = [request(Op::Invalidate, KEYS + 1)];
    let acked = drive(&mut rig, dir, &mut tenure, &absent);
    assert_eq!(acked, [Outcome::Acked]);
    assert!(tenure.marks().retired());
    assert_eq!(state::read(dir, state::OWNER).unwrap(), None);
    let kept = state::read(other.path(), state::OWNER).unwrap();
    assert_eq!(kept, Some(line));
    stop(&mut rig, tenure).unwrap();
}

#[test]
fn a_retirement_that_failed_in_prepare_is_not_tried_again_by_its_start() {
    let scratch = Scratch::new();
    let dir = scratch.path();
    let arena = shape().arena(TestPlatform::heap(4096));
    let mut rig = Sim::new(&arena, shape().bytes);
    let storages = Storages::default();
    let (_, mut tenure) = opened(&mut rig, dir, &storages);
    drive(&mut rig, dir, &mut tenure, &all(Op::Fill));
    clean_stop(&mut rig, tenure).unwrap();
    let storages = Storages::default();
    let (warm, mut tenure) = opened(&mut rig, dir, &storages);
    assert_eq!(warm.open, Opened::Warm);
    let classes = shape().classes;
    let mut ops = Local::new(&mut rig, &mut tenure, SEED, &classes).unwrap();
    let absent = request(Op::Invalidate, KEYS + 1);
    let started = failing_unlinks(1, || {
        ops.prepare(absent);
        ops.start(0, absent)
    });
    assert_eq!(started, Some(Outcome::Error), "one attempt, in prepare");
    assert!(state::read(dir, state::OWNER).unwrap().is_some());
    let started = failing_unlinks(1, || ops.start(1, absent));
    assert_eq!(started, Some(Outcome::Error), "a start with no prepare");
    assert_eq!(ops.start(2, absent), None);
    assert_eq!(drained(&mut ops, || {}), [(2, Outcome::Acked)]);
    assert_eq!(state::read(dir, state::OWNER).unwrap(), None);
    drop(ops);
    stop(&mut rig, tenure).unwrap();
}

#[test]
fn a_prepared_fill_whose_body_cannot_be_reserved_reads_error() {
    use super::ops::try_content;
    assert_eq!(try_content(SEED, 0, 1, usize::MAX), None);
    assert_eq!(try_content(SEED, 0, 1, isize::MAX as usize), None);
    assert_eq!(try_content(SEED, 0, 1, 24), Some(content(SEED, 0, 1, 24)));
    let scratch = Scratch::new();
    let arena = shape().arena(TestPlatform::heap(4096));
    let mut rig = Sim::new(&arena, shape().bytes);
    let storages = Storages::default();
    let (_, mut tenure) = opened(&mut rig, scratch.path(), &storages);
    let classes = shape().classes;
    let vast = [Class {
        metadata: 64,
        body: isize::MAX as usize - 64,
    }];
    let mut ops = Local::new(&mut rig, &mut tenure, SEED, &classes).unwrap();
    ops.classes = &vast;
    ops.staged_limit = usize::MAX;
    let fill = Request {
        class: 0,
        ..request(Op::Fill, 0)
    };
    ops.prepare(fill);
    assert_eq!(ops.prepared(), Some((fill, false, None)));
    assert_eq!(ops.start(0, fill), Some(Outcome::Error));
    assert!(ops.prepared().is_none());
    assert_eq!(ops.in_flight(), 0);
    drop(ops);
    stop(&mut rig, tenure).unwrap();
}

#[test]
fn a_zeroing_stages_each_write_ahead_of_its_gate_reading() {
    use crate::storage::PoolKind;
    let scratch = Scratch::new();
    let arena = shape().arena(TestPlatform::heap(4096));
    let mut rig = Sim::new(&arena, shape().bytes);
    let count = arena.report(PoolKind::ReceiveWrite).count;
    let mut free = Vec::new();
    let mut gate = || {
        free.push(arena.report(PoolKind::ReceiveWrite).free);
        Ok(())
    };
    owner::zero(&mut rig, scratch.path(), &shape(), &mut gate).unwrap();
    let writes = (shape().prefix().unwrap() as usize).div_ceil(BUFFER_BYTES as usize);
    assert!(writes > 2, "{writes} writes");
    assert_eq!(free.len(), 2 + writes, "one gate call ahead of each write");
    assert_eq!(free[..2], [count; 2], "ahead of the removal and the attach");
    let staged = |&free: &u32| free == count - 1;
    assert!(free[2..].iter().all(staged), "{free:?}");
    assert_eq!(arena.report(PoolKind::ReceiveWrite).free, count);
}

#[test]
fn a_retirement_marker_names_its_directory_by_its_birth_time_too() {
    use std::os::unix::fs::MetadataExt;
    let scratch = Scratch::new();
    let dir = scratch.path();
    let removed = dir.join("soak-store.removed");
    let free = |_: &std::fs::File| Ok(false);
    let foreign = "the removed soak-store is no retirement of this owner";
    private(&removed);
    put(&removed.join("watermark"), b"kept").unwrap();
    let meta = std::fs::metadata(&removed).unwrap();
    let born = meta.created().unwrap();
    let born = born
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    let (device, inode) = (meta.dev(), meta.ino());
    let malformed = "the retirement marker is not one identity line";
    let markers = [
        (format!("{inode}\n"), malformed),
        (format!("{device} {inode}\n"), foreign),
        (format!("{inode} {}\n", born + 1), foreign),
        (format!("{device} {inode} {born}\n"), malformed),
    ];
    for (marker, refusal) in markers {
        state::publish(&scratch.anchored(), RETIRING, marker.as_bytes()).unwrap();
        let cut = remove_store_with(dir, &free).unwrap_err();
        assert_eq!(cut.what, refusal, "{marker:?}");
        let kept = std::fs::read(removed.join("watermark")).unwrap();
        assert_eq!(kept, b"kept", "{marker:?}");
    }
    retiring(&scratch.anchored(), &removed);
    let marker = state::read(dir, RETIRING).unwrap();
    assert_eq!(marker, Some(format!("{inode} {born}\n")));
    remove_store_with(dir, &free).unwrap();
    assert!(!removed.exists());
    assert_eq!(state::read(dir, RETIRING).unwrap(), None);
}

#[test]
fn a_store_cleanup_keeps_a_directory_that_takes_the_staging_name_ahead_of_its_rename() {
    let scratch = Scratch::new();
    let dir = scratch.path();
    let store = dir.join(crate::soak::STORE_DIR);
    let removed = dir.join("soak-store.removed");
    private(&store);
    put(&store.join("watermark"), b"kept").unwrap();
    let checks = std::cell::Cell::new(0);
    let taken = |root: &std::fs::File| {
        use std::os::unix::fs::DirBuilderExt;
        // The admission hands this reader each record and the marker as well; the count is of a directory's readings.
        if !root.metadata()?.is_dir() {
            return Ok(false);
        }
        checks.set(checks.get() + 1);
        if checks.get() == 2 {
            std::fs::DirBuilder::new().mode(0o700).create(&removed)?;
        }
        Ok(false)
    };
    let cut = remove_store_with(dir, &taken).unwrap_err();
    assert_eq!(checks.get(), 2, "the reader's calls ahead of the rename");
    assert_eq!(cut.what, "soak-store AlreadyExists");
    assert_eq!(std::fs::read(store.join("watermark")).unwrap(), b"kept");
    assert!(removed.is_dir(), "the rename replaced nothing");
    let free = |_: &std::fs::File| Ok(false);
    let cut = remove_store_with(dir, &free).unwrap_err();
    let foreign = "the removed soak-store is no retirement of this owner";
    assert_eq!(cut.what, foreign);
    assert_eq!(std::fs::read(store.join("watermark")).unwrap(), b"kept");
    assert!(removed.is_dir());
}

#[test]
fn a_get_whose_first_chunk_differs_reads_mismatched_though_every_later_chunk_matches() {
    let scratch = Scratch::new();
    let arena = shape().arena(TestPlatform::heap(4096));
    let mut rig = Sim::new(&arena, shape().bytes);
    let storages = Storages::default();
    let (_, mut tenure) = opened(&mut rig, scratch.path(), &storages);
    let classes = shape().classes;
    let Class { metadata, body } = classes[1];
    assert!(
        metadata + body > 2 * BUFFER_BYTES as usize,
        "several chunks"
    );
    let mut ops = Local::new(&mut rig, &mut tenure, SEED, &classes).unwrap();
    let last = metadata + body - 1;
    for (id, key, flipped) in [(0, 1, Some(0)), (1, 3, None), (2, 5, Some(last))] {
        let fill = request(Op::Fill, key);
        let mut bytes = content(SEED, key, fill.version, metadata + body);
        if let Some(at) = flipped {
            bytes[at] ^= 0xFF;
        }
        ops.write_prepared(fill, Some(bytes));
        assert_eq!(ops.start(id, fill), None);
        assert_eq!(drained(&mut ops, || {}), [(id, Outcome::Acked)]);
    }
    let other = request(Op::Fill, 7);
    ops.write_prepared(
        other,
        Some(content(SEED ^ 1, 7, other.version, metadata + body)),
    );
    assert_eq!(ops.start(3, other), None);
    assert_eq!(drained(&mut ops, || {}), [(3, Outcome::Acked)]);
    let other = Outcome::Mismatched;
    let outcomes = [other, Outcome::Hit, other, other];
    for (id, key) in [(4, 1), (5, 3), (6, 5), (7, 7)] {
        assert_eq!(ops.start(id, request(Op::Get, key)), None);
        let read = drained(&mut ops, || {});
        assert_eq!(read, [(id, outcomes[id as usize - 4])], "key {key}");
    }
    drop(ops);
    let stored = [request(Op::Get, 7)];
    let under = drive_under(&mut rig, scratch.path(), &mut tenure, (SEED ^ 1, &stored));
    assert_eq!(
        under,
        [Outcome::Hit],
        "the started fill stored its prepared body"
    );
    stop(&mut rig, tenure).unwrap();
}

#[test]
fn a_failed_get_reads_mismatched_behind_other_bytes_or_bytes_past_its_class_and_error_behind_the_pattern_s_bytes_within_it()
 {
    let scratch = Scratch::new();
    let arena = shape().arena(TestPlatform::heap(4096));
    let mut rig = Sim::new(&arena, shape().bytes);
    let storages = Storages::default();
    let (_, mut tenure) = opened(&mut rig, scratch.path(), &storages);
    let classes = shape().classes;
    let Class { metadata, body } = classes[1];
    assert!(
        metadata + body > 2 * BUFFER_BYTES as usize,
        "several chunks"
    );
    let fill = [request(Op::Fill, 1)];
    let acked = drive(&mut rig, scratch.path(), &mut tenure, &fill);
    assert_eq!(acked, [Outcome::Acked]);
    let control = rig.control().unwrap().clone();
    let chunk = BUFFER_BYTES as usize;
    let (_, config, _) = shape().plan(false).unwrap();
    let stored = ObjectGeometry::new((metadata + body) as u64, &config.record()).unwrap();
    assert_eq!(stored.extents(), 1, "the record is one extent");
    let handed = chunk - stored.header_bytes(0) as usize;
    let first = Class {
        metadata,
        body: handed - metadata,
    };
    let under_first = Class {
        metadata,
        body: handed - metadata - 1,
    };
    let classes = [classes[0], classes[1], first, under_first];
    assert!(
        classes[0].staged() < handed,
        "the first chunk passes the short class"
    );
    assert!(
        first.staged() == handed && handed < metadata + body,
        "the first chunk fills the third class, and the record passes it"
    );
    assert_eq!(
        under_first.staged() + 1,
        handed,
        "the first chunk passes the fourth class by one byte"
    );
    let under = |class: usize| Request {
        class,
        ..request(Op::Get, 1)
    };
    let rows = [
        (SEED ^ 1, under(1), Outcome::Mismatched),
        (SEED, under(1), Outcome::Error),
        (SEED, under(0), Outcome::Mismatched),
        (SEED, under(2), Outcome::Error),
        (SEED, under(3), Outcome::Mismatched),
    ];
    for (seed, get, outcome) in rows {
        let mut ops = Local::new(&mut rig, &mut tenure, seed, &classes).unwrap();
        assert_eq!(ops.start(0, get), None);
        let ended = failed_behind_its_first(&mut ops, &control);
        assert_eq!(ended, [(0, outcome)], "seed {seed} class {}", get.class);
    }
    let hit = drive(
        &mut rig,
        scratch.path(),
        &mut tenure,
        &[request(Op::Get, 1)],
    );
    assert_eq!(
        hit,
        [Outcome::Hit],
        "the record stands behind the five failed gets"
    );
    stop(&mut rig, tenure).unwrap();
}

#[test]
fn a_get_under_a_class_whose_two_lengths_sum_past_usize_is_judged_against_usize_max() {
    let scratch = Scratch::new();
    let arena = shape().arena(TestPlatform::heap(4096));
    let mut rig = Sim::new(&arena, shape().bytes);
    let storages = Storages::default();
    let (_, mut tenure) = opened(&mut rig, scratch.path(), &storages);
    let fill = [request(Op::Fill, 1)];
    let acked = drive(&mut rig, scratch.path(), &mut tenure, &fill);
    assert_eq!(acked, [Outcome::Acked]);
    let control = rig.control().unwrap().clone();
    let classes = shape().classes;
    let vast = [Class {
        metadata: usize::MAX,
        body: 1,
    }];
    assert_eq!(vast[0].staged(), usize::MAX);
    let mut ops = Local::new(&mut rig, &mut tenure, SEED, &classes).unwrap();
    ops.classes = &vast;
    let get = Request {
        class: 0,
        ..request(Op::Get, 1)
    };
    assert_eq!(ops.start(0, get), None);
    let failed = failed_behind_its_first(&mut ops, &control);
    assert_eq!(
        failed,
        [(0, Outcome::Error)],
        "the failed read's one chunk stands within usize::MAX bytes"
    );
    ops.keep_hits = true;
    assert_eq!(ops.start(1, get), None);
    let kept = drained(&mut ops, || {});
    assert_eq!(kept, [(1, Outcome::Mismatched)], "the kept read");
    let verified = ops.verified.take().expect("a complete read of the key");
    assert_eq!((verified.version, verified.bytes.len()), (get.version, 0));
    drop(ops);
    stop(&mut rig, tenure).unwrap();
}

#[test]
fn a_pending_operation_is_acknowledged_only_while_the_metadata_is_open() {
    use super::ops::settled;
    use crate::storage::MetadataOutcome;
    assert_eq!(settled(true, false, MetadataOutcome::Open), None);
    let acked = settled(true, true, MetadataOutcome::Open);
    assert_eq!(acked, Some(Outcome::Acked));
    for journal in [false, true] {
        let lost = settled(false, journal, MetadataOutcome::Open);
        assert_eq!(lost, Some(Outcome::Error), "journal {journal}");
    }
    let ended = [
        MetadataOutcome::MetadataFailed,
        MetadataOutcome::Bootstrapping,
        MetadataOutcome::Collided,
        MetadataOutcome::StaleSession,
    ];
    for outcome in ended {
        let ended = settled(true, true, outcome);
        assert_eq!(ended, Some(Outcome::Error), "{outcome:?}");
    }
}

#[test]
fn a_hook_that_refuses_an_attach_leaves_the_session_counter_as_it_stood() {
    let scratch = Scratch::new();
    let dir = scratch.path();
    let arena = shape().arena(TestPlatform::heap(4096));
    let mut rig = Sim::new(&arena, shape().bytes);
    let standing = || state::read(dir, state::OWNER).unwrap();
    let refused = |rig: &mut Sim<'_>, passes: u32| {
        let storages = Storages::default();
        let (stops, whole) = (rig.stops, rig.media.borrow().to_vec());
        let (record, tenure) = open(rig, dir, &shape(), &storages, &mut admitting(passes));
        assert!(tenure.is_none());
        let reason = (record.open, record.reason_code.as_str());
        assert_eq!(reason, (Opened::Refused, "attach"));
        assert_eq!(record.cut, Some(Cut::new("limit")));
        assert!(!rig.attached());
        let untouched = rig.media.borrow()[..] == whole[..];
        (rig.stops - stops, untouched, record.session)
    };

    let sessions = rig.sessions();
    assert_eq!(refused(&mut rig, 0), (0, true, None), "a cold attach");
    assert_eq!((rig.sessions(), standing()), (sessions, None));

    let other = Some("another form\n".to_owned());
    state::publish(&scratch.anchored(), state::OWNER, b"another form\n").unwrap();
    assert_eq!(refused(&mut rig, 0), (0, true, None), "a fallback attach");
    assert_eq!((rig.sessions(), standing()), (sessions, other.clone()));
    rig.store_refuses = true;
    let storages = Storages::default();
    let (record, tenure) = open(&mut rig, dir, &shape(), &storages, &mut || Ok(()));
    rig.store_refuses = false;
    assert!(tenure.is_none());
    assert_eq!(record.reason_code, "store");
    assert_eq!((rig.sessions(), standing()), (sessions, other));

    let storages = Storages::default();
    let (_, mut tenure) = opened(&mut rig, dir, &storages);
    drive(&mut rig, dir, &mut tenure, &all(Op::Fill));
    let file = clean_stop(&mut rig, tenure).unwrap();
    let sessions = rig.sessions();
    assert_eq!(refused(&mut rig, 0), (0, true, None), "a warm attach");
    assert_eq!((rig.sessions(), standing()), (sessions, Some(file.line())));

    let later = crate::storage::recovery::session_at(3, 64).get();
    let ahead = OwnerFile {
        session: later,
        captured: Captured {
            named: NamedCheckpoint {
                session: later,
                ..file.captured.named
            },
            ..file.captured
        },
        ..file.clone()
    };
    authorized_owned(&rig, &scratch.anchored(), ahead.line(), shape().bytes);
    assert_eq!(refused(&mut rig, 0), (0, true, None), "a later session");
    assert_eq!((rig.sessions(), standing()), (sessions, Some(ahead.line())));
    let mut calls = 0;
    let mut hook = || {
        calls += 1;
        Ok(())
    };
    let storages = Storages::default();
    let (record, tenure) = open(&mut rig, dir, &shape(), &storages, &mut hook);
    let read = (record.open, record.reason_code.as_str(), record.fallback);
    assert_eq!(read, (Opened::Cold, "Session", true));
    assert_eq!((calls, rig.sessions()), (1, sessions + 1), "one hook call");
    let mut tenure = tenure.unwrap();
    drive(&mut rig, dir, &mut tenure, &all(Op::Fill));
    let file = clean_stop(&mut rig, tenure).unwrap();

    let sessions = rig.sessions();
    let unit = shape().layout().unwrap();
    let unit = unit.prefix_unit(file.captured.named.slot, 0).unwrap() as usize;
    rig.media.borrow_mut()[unit * crate::storage::IO_UNIT + 64] ^= 0xFF;
    let (stops, untouched, session) = refused(&mut rig, 1);
    assert_eq!((stops, untouched), (1, true), "the refused warm load");
    assert_eq!(session, None, "the second attempt drew no session");
    assert_eq!(rig.sessions(), sessions + 1, "the warm attach's session");
    assert_eq!(standing(), Some(file.line()), "the second hook refused");
}

fn factless(_: u64) -> Option<crate::storage::AttachFacts> {
    None
}

fn bounded(capacity: u64) -> Option<crate::storage::AttachFacts> {
    use crate::storage::device::identify_fixture::{EBS, Fields, facts_sized};
    let limits = crate::storage::TransferLimits {
        namespace_max: BUFFER_BYTES,
        boundary: 0,
        command: BUFFER_BYTES,
    };
    let fields = Fields {
        awupf: 0,
        nsfeat: 0x02,
        nawupf: 7,
        nabo: 132,
        nabspf: u16::MAX,
        vendor: None,
        limits,
        ..EBS
    };
    Some(facts_sized(fields, capacity / 512))
}

fn volatile(capacity: u64) -> Option<crate::storage::AttachFacts> {
    use crate::storage::device::identify_fixture::{EBS, Fields, facts_sized};
    let limits = crate::storage::TransferLimits {
        namespace_max: BUFFER_BYTES,
        boundary: 0,
        command: BUFFER_BYTES,
    };
    let fields = Fields {
        vwc: 1,
        awupf: 7,
        nsfeat: 0,
        nawupf: 0,
        nabo: 0,
        nabspf: 0,
        vendor: None,
        limits,
        ..EBS
    };
    Some(facts_sized(fields, capacity / 512))
}

#[test]
fn a_zeroing_refuses_a_driver_that_reports_a_volatile_write_cache() {
    let scratch = Scratch::new();
    let dir = scratch.path();
    let arena = shape().arena(TestPlatform::heap(4096));
    let mut rig = Sim::new(&arena, shape().bytes);
    let prefix = shape().prefix().unwrap() as usize;
    let store = dir.join(crate::soak::STORE_DIR);
    private(&store);
    put(&store.join("watermark"), b"kept").unwrap();
    rig.media.borrow_mut()[..prefix].fill(0xA5);
    for (facts, refused) in [
        (
            volatile as fn(u64) -> _,
            "profile Ineligible(VolatileWriteCache)",
        ),
        (factless, "profile NoAttachFacts"),
        (bounded, "area Unqualified { block: 16 }"),
    ] {
        state::publish(&scratch.anchored(), state::OWNER, b"another form\n").unwrap();
        rig.facts = Some(facts);
        let (zeroed, marks) = marked(&mut rig, dir, Vec::new(), |rig| zero(rig, dir, &shape()));
        assert_eq!(zeroed, Err(Cut::new(refused)));
        let stopped = Mark::Stop {
            store: true,
            writes: 0,
        };
        assert_eq!(turns(&marks), [Mark::Driver { owner: false }, stopped]);
        assert!(!rig.attached());
        let kept = rig.media.borrow()[..prefix]
            .iter()
            .all(|&byte| byte == 0xA5);
        assert!(kept, "no write reached the prefix");
        assert_eq!(std::fs::read(store.join("watermark")).unwrap(), b"kept");
        assert_eq!(state::read(dir, state::OWNER).unwrap(), None);
    }
    rig.facts = None;
    zero(&mut rig, dir, &shape()).unwrap();
    assert!(!store.exists());
}

#[test]
fn a_resumed_store_removal_returns_its_failed_directory_sync() {
    let scratch = Scratch::new();
    let dir = scratch.path();
    let removed = dir.join("soak-store.removed");
    let free = |_: &std::fs::File| Ok(false);
    private(&removed);
    put(&removed.join("watermark"), b"kept").unwrap();
    retiring(&scratch.anchored(), &removed);
    let marker = state::read(dir, RETIRING).unwrap();
    let sync = RecordStep::DirectorySync;
    let failed = (sync, Scripted::Errno(libc::EIO));
    let (cut, reached) = scripted(vec![failed], Box::new(|_| {}), || {
        remove_store_with(dir, &free)
    });
    let cut = cut.unwrap_err();
    assert!(cut.what.starts_with("soak-store "), "{cut:?}");
    assert_eq!(reached.last(), Some(&(sync, Some(failed.1))), "{reached:?}");
    assert_eq!(std::fs::read(removed.join("watermark")).unwrap(), b"kept");
    assert_eq!(state::read(dir, RETIRING).unwrap(), marker);
    remove_store_with(dir, &free).unwrap();
    assert!(!removed.exists());
    assert_eq!(state::read(dir, RETIRING).unwrap(), None);
}

#[test]
fn a_zeroing_whose_write_the_device_refuses_or_fails_stops_the_driver_and_keeps_the_store() {
    use crate::storage::device::sim::Fault;
    let scratch = Scratch::new();
    let dir = scratch.path();
    let arena = shape().arena(TestPlatform::heap(4096));
    let mut rig = Sim::new(&arena, shape().bytes);
    let prefix = shape().prefix().unwrap() as usize;
    let store = dir.join(crate::soak::STORE_DIR);
    private(&store);
    put(&store.join("watermark"), b"kept").unwrap();
    rig.media.borrow_mut()[..prefix].fill(0xA5);
    let untouched = |rig: &Sim<'_>| {
        rig.media.borrow()[..prefix]
            .iter()
            .all(|&byte| byte == 0xA5)
    };
    let free = || {
        let report = arena.report(crate::storage::PoolKind::ReceiveWrite);
        (report.free, report.count)
    };

    rig.watch = Some(Box::new(|control| {
        if let Some(control) = control {
            control.set_gone();
        }
    }));
    let stops = rig.stops;
    let cut = zero(&mut rig, dir, &shape()).unwrap_err();
    rig.watch = None;
    assert!(cut.what.starts_with("zero 0 refused "), "{cut:?}");
    assert_eq!(
        (rig.stops, rig.attached(), cut.unproven),
        (stops + 1, false, false)
    );
    assert!(untouched(&rig) && free().0 == free().1);
    assert_eq!(std::fs::read(store.join("watermark")).unwrap(), b"kept");

    rig.fault = Some(Fault::Status(DeviceStatus::Kernel(-5)));
    let cut = zero(&mut rig, dir, &shape()).unwrap_err();
    rig.fault = None;
    assert_eq!(cut.what, "zero 0 failed Device Kernel(-5)");
    assert_eq!(
        (rig.stops, rig.attached(), cut.unproven),
        (stops + 2, false, false)
    );
    assert!(untouched(&rig) && free().0 == free().1);
    assert_eq!(std::fs::read(store.join("watermark")).unwrap(), b"kept");

    zero(&mut rig, dir, &shape()).unwrap();
    assert!(rig.media.borrow()[..prefix].iter().all(|&byte| byte == 0));
    assert!(!store.exists());
}

#[test]
fn a_store_cleanup_refuses_a_symbolic_link_at_a_store_path_and_keeps_its_target() {
    let scratch = Scratch::new();
    let dir = scratch.path();
    let free = |_: &std::fs::File| Ok(false);
    let target = dir.join("elsewhere");
    std::fs::create_dir(&target).unwrap();
    std::fs::write(target.join("watermark"), b"kept").unwrap();
    let rows = [
        (crate::soak::STORE_DIR, "soak-store is no directory"),
        (
            "soak-store.removed",
            "the removed soak-store is no directory",
        ),
    ];
    for (name, refused) in rows {
        let link = dir.join(name);
        std::os::unix::fs::symlink(&target, &link).unwrap();
        let cut = remove_store_with(dir, &free).unwrap_err();
        assert_eq!(cut.what, refused);
        assert!(link.symlink_metadata().unwrap().file_type().is_symlink());
        assert_eq!(std::fs::read(target.join("watermark")).unwrap(), b"kept");
        std::fs::remove_file(&link).unwrap();
    }
}

#[test]
fn a_store_cleanup_refuses_a_state_directory_behind_a_symbolic_link_or_of_another_user() {
    use std::os::unix::fs::MetadataExt;
    let scratch = Scratch::new();
    let dir = scratch.path().join("state");
    private(&dir);
    let store = dir.join(crate::soak::STORE_DIR);
    private(&store);
    put(&store.join("watermark"), b"kept").unwrap();
    let line = "a standing owner file\n";
    let published = scratch.with_state(|dir| state::publish(dir, state::OWNER, line.as_bytes()));
    published.unwrap().unwrap();
    let link = scratch.path().join("link");
    std::os::unix::fs::symlink(&dir, &link).unwrap();
    let user = std::fs::metadata("/proc/self").unwrap().uid();
    let arena = shape().arena(TestPlatform::heap(4096));
    let mut rig = Sim::new(&arena, shape().bytes);
    let cuts = [
        ("admission", owner::admit_store(&link)),
        ("removal", owner::remove_store(&link)),
        ("zeroing", zero(&mut rig, &link, &shape())),
        ("another user", owner::state_owned(&dir, user + 1)),
    ];
    for (row, cut) in cuts {
        let refused = Err(Cut::new("the state directory is no private directory"));
        assert_eq!(cut, refused, "{row}");
    }
    assert_eq!(owner::state_owned(&dir, user), Ok(()));
    assert_eq!((rig.stops, rig.attached()), (0, false));
    let standing = state::read(&dir, state::OWNER).unwrap();
    assert_eq!(standing.as_deref(), Some(line));
    assert_eq!(std::fs::read(store.join("watermark")).unwrap(), b"kept");
}

/// `unread` classifies refusals that reach the caller: an exhausted buffer pool or read-operation table is `Refused`, and every other refusal is `Error`. A full device queue on first submission leaves the get pending.
#[test]
fn a_get_the_volume_rejects_for_good_reads_error_and_a_get_behind_a_full_queue_waits() {
    use super::ops::unread;
    use crate::storage::{ReadRefusal, Refusal, RefusalReason, SubmitRefusal};
    let device = |reason| {
        let refusal = SubmitRefusal { reason, code: None };
        ReadRefusal::Submit(Refusal::Device(refusal))
    };
    let pressure = [ReadRefusal::PoolExhausted, ReadRefusal::OpsExhausted];
    for refusal in pressure {
        assert_eq!(unread(refusal), Outcome::Refused);
    }
    let faults = [
        ReadRefusal::Submit(Refusal::TableFull { abandoned: 0 }),
        device(RefusalReason::QueueFull),
        device(RefusalReason::InvalidRange),
        device(RefusalReason::NotVerified),
        device(RefusalReason::Unsupported),
        device(RefusalReason::DeviceGone),
        ReadRefusal::Submit(Refusal::ForeignArena),
        ReadRefusal::Submit(Refusal::OutOfCapacity),
        ReadRefusal::Layout,
        ReadRefusal::Closed,
        ReadRefusal::Lost,
        ReadRefusal::ForeignLease,
    ];
    for refusal in faults {
        assert_eq!(unread(refusal), Outcome::Error);
    }

    let scratch = Scratch::new();
    let arena = shape().arena(TestPlatform::heap(4096));
    let mut rig = Sim::new(&arena, shape().bytes);
    let storages = Storages::default();
    let (_, mut tenure) = opened(&mut rig, scratch.path(), &storages);
    let fills = [1, 3, 5].map(|key| request(Op::Fill, key));
    drive(&mut rig, scratch.path(), &mut tenure, &fills);
    let control = rig.control().unwrap().clone();
    let waited = tenure.volume().report().reads_waited;
    let classes = shape().classes;
    let mut ops = Local::new(&mut rig, &mut tenure, SEED, &classes).unwrap();
    let refusal = |reason| SubmitRefusal { reason, code: None };
    control.refuse_next(refusal(RefusalReason::InvalidRange));
    assert_eq!(ops.start(0, request(Op::Get, 1)), Some(Outcome::Error));
    control.refuse_next(refusal(RefusalReason::QueueFull));
    let started = [1, 3, 5].map(|key| ops.start(key, request(Op::Get, key)));
    assert_eq!(
        started,
        [None, None, Some(Outcome::Refused)],
        "two read operations"
    );
    let read = drained(&mut ops, || {});
    assert_eq!(read, [(1, Outcome::Hit), (3, Outcome::Hit)]);
    drop(ops);
    assert_eq!(tenure.volume().report().reads_waited, waited + 1);
    stop(&mut rig, tenure).unwrap();
}

#[test]
fn an_operation_pending_when_the_volume_is_lost_reads_error() {
    for op in [Op::Fill, Op::Invalidate] {
        let scratch = Scratch::new();
        let arena = shape().arena(TestPlatform::heap(4096));
        let mut rig = Sim::new(&arena, shape().bytes);
        let storages = Storages::default();
        let (_, mut tenure) = opened(&mut rig, scratch.path(), &storages);
        let control = rig.control().unwrap().clone();
        let classes = shape().classes;
        let mut ops = Local::new(&mut rig, &mut tenure, SEED, &classes).unwrap();
        assert_eq!(ops.start(0, request(Op::Fill, 0)), None);
        assert_eq!(drained(&mut ops, || {}), [(0, Outcome::Acked)]);
        assert_eq!(ops.start(1, request(Op::Fill, 3)), None);
        control.set_gone();
        let pending = request(op, 2 * u64::from(op == Op::Fill));
        let started = ops.start(2, pending);
        let ended = drained(&mut ops, || {});
        let mut read: Vec<(u64, Outcome)> =
            started.map(|outcome| (2, outcome)).into_iter().collect();
        read.extend(ended);
        read.sort_unstable_by_key(|&(id, _)| id);
        assert_eq!(read, [(1, Outcome::Error), (2, Outcome::Error)], "{op:?}");
        drop(ops);
        assert!(tenure.volume().is_lost(), "{op:?}");
        let _ = stop(&mut rig, tenure);
    }
}

#[test]
fn a_preparation_marked_ready_does_not_pass_a_standing_owner_file() {
    let scratch = Scratch::new();
    let dir = scratch.path();
    let arena = shape().arena(TestPlatform::heap(4096));
    let mut rig = Sim::new(&arena, shape().bytes);
    let storages = Storages::default();
    let (_, mut tenure) = opened(&mut rig, dir, &storages);
    drive(&mut rig, dir, &mut tenure, &all(Op::Fill));
    clean_stop(&mut rig, tenure).unwrap();
    let line = state::read(dir, state::OWNER).unwrap();
    let storages = Storages::default();
    let (warm, mut tenure) = opened(&mut rig, dir, &storages);
    assert_eq!(warm.open, Opened::Warm);
    let classes = shape().classes;
    let mut ops = Local::new(&mut rig, &mut tenure, SEED, &classes).unwrap();
    for (id, written) in [
        request(Op::Invalidate, KEYS + 1),
        request(Op::Fill, KEYS + 1),
    ]
    .into_iter()
    .enumerate()
    {
        ops.write_prepared(written, None);
        assert_eq!(
            ops.start(id as u64, written),
            Some(Outcome::Error),
            "{written:?}"
        );
        assert_eq!(ops.in_flight(), 0);
    }
    ops.write_prepared(request(Op::Get, 0), None);
    assert_eq!(ops.start(2, request(Op::Get, 0)), None);
    assert_eq!(drained(&mut ops, || {}), [(2, Outcome::Hit)]);
    drop(ops);
    assert!(!tenure.marks().retired());
    assert_eq!(state::read(dir, state::OWNER).unwrap(), line);
    stop(&mut rig, tenure).unwrap();
}

#[test]
fn a_store_cleanup_admits_the_live_store_ahead_of_clearing_the_retired_one() {
    let scratch = Scratch::new();
    let dir = scratch.path();
    let store = dir.join(crate::soak::STORE_DIR);
    let removed = dir.join("soak-store.removed");
    let free = |_: &std::fs::File| Ok(false);
    private(&removed);
    put(&removed.join("watermark"), b"kept").unwrap();
    retiring(&scratch.anchored(), &removed);
    let marker = state::read(dir, RETIRING).unwrap();
    private(&store);
    for name in ["watermark", "notes"] {
        put(&store.join(name), b"kept").unwrap();
    }
    let cut = remove_store_with(dir, &free).unwrap_err();
    assert_eq!(
        cut.what,
        "soak-store holds notes, which is no record of the store"
    );
    assert_eq!(std::fs::read(removed.join("watermark")).unwrap(), b"kept");
    for name in ["watermark", "notes"] {
        assert_eq!(std::fs::read(store.join(name)).unwrap(), b"kept");
    }
    assert_eq!(state::read(dir, RETIRING).unwrap(), marker);
    std::fs::remove_file(store.join("notes")).unwrap();
    remove_store_with(dir, &free).unwrap();
    assert!(!store.exists() && !removed.exists());
}

#[test]
fn a_second_preparation_holds_one_body() {
    let scratch = Scratch::new();
    let arena = shape().arena(TestPlatform::heap(4096));
    let mut rig = Sim::new(&arena, shape().bytes);
    let storages = Storages::default();
    let (_, mut tenure) = opened(&mut rig, scratch.path(), &storages);
    let classes = shape().classes;
    let mut ops = Local::new(&mut rig, &mut tenure, SEED, &classes).unwrap();
    ops.staged_limit = 300_000;
    let (first, second) = (request(Op::Fill, 1), request(Op::Fill, 3));
    ops.prepare(first);
    ops.prepare(second);
    assert_eq!(ops.prepared(), Some((second, true, Some(200_256))));
    assert_eq!(ops.start(0, second), None);
    assert!(ops.prepared().is_none());
    assert_eq!(drained(&mut ops, || {}), [(0, Outcome::Acked)]);
    drop(ops);
    stop(&mut rig, tenure).unwrap();
}

#[test]
fn a_store_cleanup_refuses_a_directory_of_another_owner_or_with_group_or_other_bits() {
    use std::os::unix::fs::{MetadataExt, PermissionsExt};
    let scratch = Scratch::new();
    let dir = scratch.path();
    let free = |_: &std::fs::File| Ok(false);
    let owner = std::fs::metadata(dir).unwrap().uid();
    let refused = "soak-store is no private directory of its owner";
    let mode = |path: &std::path::Path, mode| {
        std::fs::set_permissions(path, std::fs::Permissions::from_mode(mode)).unwrap();
    };
    for name in [crate::soak::STORE_DIR, "soak-store.removed"] {
        let planted = dir.join(name);
        private(&planted);
        put(&planted.join("watermark"), b"kept").unwrap();
        if name != crate::soak::STORE_DIR {
            retiring(&scratch.anchored(), &planted);
        }
        let kept = || std::fs::read(planted.join("watermark")).unwrap();
        for open in [0o750, 0o705] {
            mode(&planted, open);
            let cut = remove_store_with(dir, &free).unwrap_err();
            assert_eq!(
                (cut.what.as_str(), kept()),
                (refused, b"kept".to_vec()),
                "{name} {open:o}"
            );
        }
        mode(&planted, 0o700);
        let cut = remove_store_owned(dir, &free, owner + 1).unwrap_err();
        assert_eq!(
            (cut.what.as_str(), kept()),
            (refused, b"kept".to_vec()),
            "{name}"
        );
        remove_store_owned(dir, &free, owner).unwrap();
        assert!(!planted.exists(), "{name}");
    }
}

#[test]
fn an_open_admits_ahead_of_the_session_and_observes_directly_ahead_of_each_attach() {
    use std::cell::RefCell;
    use std::rc::Rc;
    struct Logged {
        log: Rc<RefCell<Vec<(&'static str, bool)>>>,
        owner: std::path::PathBuf,
    }
    impl owner::Attach for Logged {
        fn admit(&mut self) -> Result<(), Cut> {
            self.log.borrow_mut().push(("admit", self.owner.exists()));
            Ok(())
        }

        fn observe(&mut self) {
            self.log.borrow_mut().push(("observe", self.owner.exists()));
        }
    }
    let scratch = Scratch::new();
    let dir = scratch.path();
    let arena = shape().arena(TestPlatform::heap(4096));
    let mut rig = Sim::new(&arena, shape().bytes);
    let log = Rc::new(RefCell::new(Vec::new()));
    let owner = dir.join(state::OWNER);
    let seen = log.clone();
    let standing = owner.clone();
    rig.watch = Some(Box::new(move |control| {
        if control.is_some() {
            seen.borrow_mut().push(("driver", standing.exists()));
        }
    }));
    let opened = |rig: &mut Sim<'_>| {
        log.borrow_mut().clear();
        let mut hook = Logged {
            log: log.clone(),
            owner: owner.clone(),
        };
        let storages = Storages::default();
        let (record, tenure) = open(rig, dir, &shape(), &storages, &mut hook);
        let file = tenure.map(|tenure| clean_stop(rig, tenure).unwrap());
        (record.open, record.reason_code, file, log.borrow().clone())
    };
    let attach = |before: bool, at: bool| [("admit", before), ("observe", at), ("driver", at)];

    rig.store_refuses = true;
    let (open_, reason, _, read) = opened(&mut rig);
    assert_eq!((open_, reason.as_str()), (Opened::Refused, "store"));
    assert_eq!(
        read,
        [("admit", false)],
        "no observation behind a refused session"
    );
    rig.store_refuses = false;

    state::publish(&scratch.anchored(), state::OWNER, b"another form\n").unwrap();
    let (open_, reason, _, read) = opened(&mut rig);
    assert_eq!((open_, reason.as_str()), (Opened::Cold, "OwnerFile"));
    assert_eq!(
        read,
        attach(true, false),
        "a cold attach behind the removal"
    );

    let (open_, _, file, read) = opened(&mut rig);
    assert_eq!(open_, Opened::Warm);
    assert_eq!(read, attach(true, true), "a warm attach");

    let file = file.unwrap();
    let unit = shape().layout().unwrap();
    let unit = unit.prefix_unit(file.captured.named.slot, 0).unwrap() as usize;
    rig.media.borrow_mut()[unit * crate::storage::IO_UNIT + 64] ^= 0xFF;
    let (open_, reason, _, read) = opened(&mut rig);
    assert_eq!((open_, reason.as_str()), (Opened::Cold, "Damage"));
    let both = [attach(true, true), attach(true, false)].concat();
    assert_eq!(read, both, "the refused warm load and its fallback");
}

#[test]
fn a_fill_whose_preparation_found_no_room_reads_refused_at_its_start() {
    let scratch = Scratch::new();
    let arena = shape().arena(TestPlatform::heap(4096));
    let mut rig = Sim::new(&arena, shape().bytes);
    let storages = Storages::default();
    let (_, mut tenure) = opened(&mut rig, scratch.path(), &storages);
    let classes = shape().classes;
    let mut ops = Local::new(&mut rig, &mut tenure, SEED, &classes).unwrap();
    ops.staged_limit = 300_000;
    let (first, second) = (request(Op::Fill, 1), request(Op::Fill, 3));
    assert_eq!(ops.start(0, first), None);
    ops.prepare(second);
    assert_eq!(ops.prepared(), Some((second, true, None)));
    assert_eq!(drained(&mut ops, || {}), [(0, Outcome::Acked)]);
    assert_eq!(
        ops.start(1, second),
        Some(Outcome::Refused),
        "no body was prepared"
    );
    assert_eq!(
        ops.start(2, second),
        None,
        "a start with no preparation builds its body"
    );
    assert_eq!(drained(&mut ops, || {}), [(2, Outcome::Acked)]);
    drop(ops);
    stop(&mut rig, tenure).unwrap();
}

#[test]
fn a_preparation_whose_retirement_failed_builds_no_body() {
    let scratch = Scratch::new();
    let dir = scratch.path();
    let arena = shape().arena(TestPlatform::heap(4096));
    let mut rig = Sim::new(&arena, shape().bytes);
    let storages = Storages::default();
    let (_, mut tenure) = opened(&mut rig, dir, &storages);
    drive(&mut rig, dir, &mut tenure, &all(Op::Fill));
    clean_stop(&mut rig, tenure).unwrap();
    let storages = Storages::default();
    let (warm, mut tenure) = opened(&mut rig, dir, &storages);
    assert_eq!(warm.open, Opened::Warm);
    let classes = shape().classes;
    let mut ops = Local::new(&mut rig, &mut tenure, SEED, &classes).unwrap();
    let fill = request(Op::Fill, KEYS + 1);
    failing_unlinks(1, || ops.prepare(fill));
    assert_eq!(ops.prepared(), Some((fill, false, None)));
    assert_eq!(ops.start(0, fill), Some(Outcome::Error));
    drop(ops);
    stop(&mut rig, tenure).unwrap();
}

#[test]
fn a_checkpoint_unit_that_waits_for_its_submit_reads_the_gate_ahead_of_each_further_tick() {
    use crate::storage::device::sim::Origin;
    use crate::storage::{RefusalReason, SubmitRefusal};
    let scratch = Scratch::new();
    let dir = scratch.path();
    let arena = shape().arena(TestPlatform::heap(4096));
    let mut rig = Sim::new(&arena, shape().bytes);
    let full = SubmitRefusal {
        reason: RefusalReason::QueueFull,
        code: None,
    };
    let accepted = |rig: &Sim<'_>| rig.control().unwrap().accepted(Operation::Write);
    for (passes, deferred) in [(u32::MAX, 0), (u32::MAX, 3), (3, 3), (4, 3)] {
        zero(&mut rig, dir, &shape()).unwrap();
        let storages = Storages::default();
        let (_, mut tenure) = opened(&mut rig, dir, &storages);
        drive(&mut rig, dir, &mut tenure, &all(Op::Fill));
        let before = accepted(&rig);
        for _ in 0..deferred {
            rig.control().unwrap().refuse_next(full);
        }
        let scoped = state::read(dir, state::SCOPE).unwrap();
        let control = rig.control().unwrap().clone();
        let tried = || control.accepted(Operation::Write) + control.refused(Origin::Script);
        let mut calls = 0;
        let mut read = Vec::new();
        let mut gate = || {
            calls += 1;
            read.push(tried());
            match calls > passes {
                true => Err(Cut::new("limit")),
                false => Ok(()),
            }
        };
        let (stopped, marks) = marked(&mut rig, dir, Vec::new(), |rig| {
            owner::clean_stop(rig, tenure, &mut gate)
        });
        let steps: Vec<usize> = read.windows(2).map(|pair| pair[1] - pair[0]).collect();
        assert!(steps.iter().all(|&step| step <= 1), "{read:?}");
        let tail = tried() - read.last().copied().unwrap_or(0);
        let ended = stopped.is_ok();
        assert!(
            tail <= usize::from(ended),
            "{tail} submits behind the last reading"
        );
        let wrote = (marks.iter()).find_map(|mark| match mark {
            Mark::Stop { writes, .. } => Some(*writes - before),
            _ => None,
        });
        let wrote = wrote.unwrap_or_else(|| panic!("no driver stop: {marks:?}"));
        assert!(!rig.attached());
        match stopped {
            Ok(file) => {
                let units = file.captured.named.units;
                assert_eq!(passes, u32::MAX);
                assert_eq!(calls, 1 + units + deferred, "{deferred} deferred submits");
            }
            Err(cut) => {
                assert_eq!(cut, Cut::new("limit"));
                assert_eq!(
                    (calls, wrote),
                    (passes + 1, 0),
                    "refused while the unit waited"
                );
                assert_eq!(state::read(dir, state::OWNER).unwrap(), None);
                assert_eq!(state::read(dir, state::SCOPE).unwrap(), scoped);
            }
        }
    }
}

#[test]
fn a_store_cleanup_holds_each_record_and_the_state_directory_to_the_store_owners_modes() {
    use std::os::unix::fs::PermissionsExt;
    let scratch = Scratch::new();
    let dir = scratch.path();
    let store = dir.join(crate::soak::STORE_DIR);
    let free = |_: &std::fs::File| Ok(false);
    let mode = |path: &std::path::Path, mode| {
        std::fs::set_permissions(path, std::fs::Permissions::from_mode(mode)).unwrap();
    };
    private(&store);
    for name in ["watermark", "shard-1"] {
        put(&store.join(name), b"kept").unwrap();
    }
    let kept = || ["watermark", "shard-1"].map(|name| std::fs::read(store.join(name)).ok());
    let whole = [Some(b"kept".to_vec()), Some(b"kept".to_vec())];
    // A directory can hand its group down to a file made in it, and a change of mode clears the set-group-ID bit on a file whose group the caller is no member of, so the record takes the process's effective group first.
    // SAFETY: `getegid` takes no argument and cannot fail.
    let group = unsafe { libc::getegid() };
    std::os::unix::fs::chown(store.join("shard-1"), None, Some(group)).unwrap();
    for open in [0o644, 0o640, 0o700, 0o1600, 0o2600, 0o4600] {
        mode(&store.join("shard-1"), open);
        let set = std::fs::metadata(store.join("shard-1")).unwrap();
        assert_eq!(
            set.permissions().mode() & 0o7777,
            open,
            "premise: the record's mode is set"
        );
        let cut = remove_store_with(dir, &free).unwrap_err();
        let refused = "soak-store holds shard-1, which is no record of the store";
        assert_eq!(
            (cut.what.as_str(), kept()),
            (refused, whole.clone()),
            "{open:o}"
        );
    }
    mode(&store.join("shard-1"), 0o600);
    let owner = {
        use std::os::unix::fs::MetadataExt;
        std::fs::metadata(dir).unwrap().uid()
    };
    let cut = remove_store_owned(dir, &free, owner + 1).unwrap_err();
    assert_eq!(cut.what, "soak-store is no private directory of its owner");
    for open in [0o750, 0o701] {
        mode(dir, open);
        let cut = remove_store_with(dir, &free).unwrap_err();
        let refused = "the state directory is no private directory";
        assert_eq!(
            (cut.what.as_str(), kept()),
            (refused, whole.clone()),
            "{open:o}"
        );
    }
    mode(dir, 0o700);
    remove_store_with(dir, &free).unwrap();
    assert!(!store.exists());
}

#[test]
fn an_empty_owner_file_reads_as_absent_and_the_cold_open_removes_it() {
    let scratch = Scratch::new();
    let dir = scratch.path();
    let arena = shape().arena(TestPlatform::heap(4096));
    let mut rig = Sim::new(&arena, shape().bytes);
    let storages = Storages::default();
    let (_, mut tenure) = opened(&mut rig, dir, &storages);
    drive(&mut rig, dir, &mut tenure, &all(Op::Fill));
    stop(&mut rig, tenure).unwrap();
    state::publish(&scratch.anchored(), state::OWNER, b"").unwrap();
    let storages = Storages::default();
    let (record, tenure) = opened(&mut rig, dir, &storages);
    let read = (record.open, record.reason_code.as_str());
    assert_eq!(read, (Opened::Cold, "Open"));
    assert_eq!((record.owner_file, record.fallback), (false, false));
    assert!(
        !dir.join(state::OWNER).exists(),
        "the cold open removed the empty file"
    );
    stop(&mut rig, tenure).unwrap();

    state::publish(&scratch.anchored(), state::OWNER, b"\n").unwrap();
    let storages = Storages::default();
    let (record, tenure) = opened(&mut rig, dir, &storages);
    let read = (record.open, record.reason_code.as_str());
    assert_eq!(
        read,
        (Opened::Cold, "OwnerFile"),
        "a file with bytes stands"
    );
    assert_eq!((record.owner_file, record.fallback), (true, true));
    stop(&mut rig, tenure).unwrap();
}

#[test]
fn a_zeroing_refuses_a_store_the_cleanup_would_refuse_ahead_of_every_change() {
    let scratch = Scratch::new();
    let dir = scratch.path();
    let arena = shape().arena(TestPlatform::heap(4096));
    let mut rig = Sim::new(&arena, shape().bytes);
    let prefix = shape().prefix().unwrap() as usize;
    let store = dir.join(crate::soak::STORE_DIR);
    private(&store);
    for name in ["watermark", "notes"] {
        put(&store.join(name), b"kept").unwrap();
    }
    rig.media.borrow_mut()[..prefix].fill(0xA5);
    state::publish(&scratch.anchored(), state::OWNER, b"another form\n").unwrap();
    let mut calls = 0;
    let mut gate = || {
        calls += 1;
        Ok(())
    };
    let (zeroed, marks) = marked(&mut rig, dir, Vec::new(), |rig| {
        owner::zero(rig, dir, &shape(), &mut gate)
    });
    let refused = "soak-store holds notes, which is no record of the store";
    assert_eq!(zeroed, Err(Cut::new(refused)));
    assert_eq!(
        (calls, marks),
        (0, Vec::new()),
        "no gate call, step or driver"
    );
    let standing = state::read(dir, state::OWNER).unwrap();
    assert_eq!(standing.as_deref(), Some("another form\n"));
    assert!(
        rig.media.borrow()[..prefix]
            .iter()
            .all(|&byte| byte == 0xA5)
    );
    for name in ["watermark", "notes"] {
        assert_eq!(std::fs::read(store.join(name)).unwrap(), b"kept");
    }
}

/// How the zeroing of [`refused_as`] runs: by the state directory's path, through the directory the scratch holds, or by path under a mount reader of the case.
enum Zeroing<'m> {
    Named,
    Held,
    Under(&'m dyn Fn(&std::fs::File) -> std::io::Result<bool>),
}

/// `refused_as` puts a device prefix of other bytes and, where `owned` is set, an owner file beside the entries a case planted in the state directory of `scratch`, and runs a zeroing over it as `how` states. It asserts that the zeroing returns `refusal` with no gate reading, no record step and no driver, and that every entry of the directory, the owner file among them where one stands, and the device's prefix read as they did ahead of it. It then runs the zeroing's cleanup over the same directory, `remove_store` or, for a zeroing under a reader, `remove_store_with` under that reader, and asserts the same refusal and the same entries. `row` opens the message of each assertion.
fn refused_as(scratch: &Scratch, how: &Zeroing<'_>, owned: bool, refusal: &str, row: &str) {
    let dir = scratch.path();
    let arena = shape().arena(TestPlatform::heap(4096));
    let mut rig = Sim::new(&arena, shape().bytes);
    let prefix = shape().prefix().unwrap() as usize;
    rig.media.borrow_mut()[..prefix].fill(0xA5);
    if owned {
        state::publish(&scratch.anchored(), state::OWNER, b"another form\n").unwrap();
    }
    let before = standing(dir);
    let mut calls = 0;
    let mut gate = || {
        calls += 1;
        Ok(())
    };
    let (zeroed, marks) = marked(&mut rig, dir, Vec::new(), |rig| match how {
        Zeroing::Held => owner::zero_held(rig, &scratch.anchored(), &shape(), &mut gate),
        Zeroing::Named => owner::zero(rig, dir, &shape(), &mut gate),
        Zeroing::Under(mounted) => owner::zero_with(rig, dir, &shape(), *mounted, &mut gate),
    });
    assert_eq!(zeroed, Err(Cut::new(refusal)), "{row}");
    assert_eq!(
        (calls, marks),
        (0, Vec::new()),
        "{row}: no gate call, step or driver"
    );
    assert_eq!(
        standing(dir),
        before,
        "{row}: the owner file, both stores' entries and the markers"
    );
    let unwritten = |&byte: &u8| byte == 0xA5;
    assert!(rig.media.borrow()[..prefix].iter().all(unwritten), "{row}");
    let removed = match how {
        Zeroing::Under(mounted) => remove_store_with(dir, *mounted),
        Zeroing::Named | Zeroing::Held => owner::remove_store(dir),
    };
    assert_eq!(
        removed,
        Err(Cut::new(refusal)),
        "{row}: the cleanup behind the writes refuses the same directory in the same words"
    );
    assert_eq!(standing(dir), before, "{row}: behind the cleanup's refusal");
}

/// `refused_ahead` is [`refused_as`] for a zeroing by path or, where `held` is set, through the directory the scratch holds. It names both flags behind `row` in the message of each assertion.
fn refused_ahead(scratch: &Scratch, (held, owned): (bool, bool), refusal: &str, row: &str) {
    let how = match held {
        true => Zeroing::Held,
        false => Zeroing::Named,
    };
    let row = format!("{row}, held {held}, an owner file {owned}");
    refused_as(scratch, &how, owned, refusal, &row);
}

/// The zeroing runs its cleanup's store admission at the kept name ahead of its first gate reading. For each entry that the admission refuses and a case plants with no mount, standing at the kept name, a zeroing by path and one through a held directory return the refusal the cleanup behind the writes would return, and change no entry and no byte of the device. Each entry stands in three directories: beside a live store and an owner file, with no live store, and with no owner file. The cleanup refuses the entry in each of the three, and so does the admission ahead.
#[test]
fn a_zeroing_refuses_a_kept_entry_its_cleanup_would_refuse_ahead_of_every_change() {
    let planted = foreign().into_iter().filter(|(_, _, mounted, _)| !mounted);
    let mut rows = 0;
    for (what, plant, _, reason) in planted {
        for (live, owned) in [(true, true), (false, true), (true, false)] {
            for held in [false, true] {
                let scratch = Scratch::new();
                let dir = scratch.path();
                if live {
                    store_at(&dir.join(crate::soak::STORE_DIR), b"the live store");
                }
                plant(&dir.join(owner::KEPT));
                let row = format!("{what}, a live store {live}");
                refused_ahead(&scratch, (held, owned), reason, &row);
            }
        }
        rows += 1;
    }
    assert_eq!(rows, 7, "each entry the admission refuses with no mount");
}

/// The zeroing runs its cleanup's check of the retirement marker ahead of its first gate reading. Beside a kept store, a live store and a retirement marker that names the kept store, with an owner file and with none, a zeroing by path and one through a held directory return the cleanup's refusal and change no entry and no byte of the device.
#[test]
fn a_zeroing_refuses_ahead_of_every_change_while_the_retirement_marker_names_the_kept_store() {
    let refused = "the retirement marker names the kept soak-store, and the soak-store stands until that removal ends";
    for (held, owned) in [(false, true), (true, true), (false, false), (true, false)] {
        let scratch = Scratch::new();
        let dir = scratch.path();
        kept_at(dir, b"the kept store");
        store_at(&dir.join(crate::soak::STORE_DIR), b"the live store");
        retiring(&scratch.anchored(), &dir.join(owner::KEPT));
        refused_ahead(
            &scratch,
            (held, owned),
            refused,
            "a marker that names the kept store",
        );
    }
}

/// The admission ahead refuses what the cleanup refuses and no more. A store at the kept name that no keep marker
/// names, beside a live store, passes the cleanup and passes ahead: the zeroing runs to its end, retires the owner
/// file, zeroes the device's prefix and removes the live store, and the store at the kept name keeps its record.
#[test]
fn a_zeroing_beside_a_kept_store_that_no_keep_marker_names_runs_to_its_end_and_leaves_that_store() {
    for held in [false, true] {
        let scratch = Scratch::new();
        let dir = scratch.path();
        let arena = shape().arena(TestPlatform::heap(4096));
        let mut rig = Sim::new(&arena, shape().bytes);
        let prefix = shape().prefix().unwrap() as usize;
        let (store, kept) = (dir.join(crate::soak::STORE_DIR), dir.join(owner::KEPT));
        store_at(&store, b"the live store");
        store_at(&kept, b"a store no keep moved aside");
        rig.media.borrow_mut()[..prefix].fill(0xA5);
        state::publish(&scratch.anchored(), state::OWNER, b"another form\n").unwrap();
        let zeroed = match held {
            true => owner::zero_held(&mut rig, &scratch.anchored(), &shape(), &mut || Ok(())),
            false => zero(&mut rig, dir, &shape()),
        };
        assert_eq!(zeroed, Ok(()), "held {held}");
        assert_eq!(state::read(dir, state::OWNER).unwrap(), None, "held {held}");
        assert!(!store.exists(), "held {held}: the live store is removed");
        let zero = |&byte: &u8| byte == 0;
        assert!(rig.media.borrow()[..prefix].iter().all(zero), "held {held}");
        assert_eq!(
            std::fs::read(kept.join("watermark")).unwrap(),
            b"a store no keep moved aside",
            "held {held}"
        );
    }
}

/// The cleanup behind the zeroing's writes runs its admissions anew, on the directory as it then stands. A file
/// that takes the kept name behind the admission ahead, at the zeroing's first gate reading, is refused by that
/// cleanup: the zeroing returns the cleanup's refusal behind the owner file's retirement and the device's
/// writes, and the live store and the file at the kept name stay as they stood.
#[test]
fn a_zeroing_s_cleanup_refuses_an_entry_that_took_the_kept_name_behind_the_admission_ahead() {
    for held in [false, true] {
        let scratch = Scratch::new();
        let dir = scratch.path();
        let arena = shape().arena(TestPlatform::heap(4096));
        let mut rig = Sim::new(&arena, shape().bytes);
        let prefix = shape().prefix().unwrap() as usize;
        let (store, kept) = (dir.join(crate::soak::STORE_DIR), dir.join(owner::KEPT));
        store_at(&store, b"the live store");
        rig.media.borrow_mut()[..prefix].fill(0xA5);
        state::publish(&scratch.anchored(), state::OWNER, b"another form\n").unwrap();
        let mut calls = 0;
        let mut gate = || {
            calls += 1;
            if calls == 1 {
                put(&kept, b"foreign").unwrap();
            }
            Ok(())
        };
        let zeroed = match held {
            true => owner::zero_held(&mut rig, &scratch.anchored(), &shape(), &mut gate),
            false => owner::zero(&mut rig, dir, &shape(), &mut gate),
        };
        assert_eq!(
            zeroed,
            Err(Cut::new("soak-store is no directory")),
            "held {held}: the cleanup's own admission refuses the entry"
        );
        assert!(calls >= 1, "held {held}: the gate was read");
        assert_eq!(state::read(dir, state::OWNER).unwrap(), None, "held {held}");
        let zero = |&byte: &u8| byte == 0;
        assert!(rig.media.borrow()[..prefix].iter().all(zero), "held {held}");
        assert_eq!(
            std::fs::read(store.join("watermark")).unwrap(),
            b"the live store",
            "held {held}: the live store stays"
        );
        assert_eq!(
            std::fs::read(&kept).unwrap(),
            b"foreign",
            "held {held}: the file at the kept name stays"
        );
    }
}

/// `refused_under` is [`refused_as`] for a zeroing by path under the mount reader `mounted`, beside an owner file. The cleanup that it holds to the same refusal runs under the same reader.
fn refused_under(
    scratch: &Scratch,
    mounted: &dyn Fn(&std::fs::File) -> std::io::Result<bool>,
    refusal: &str,
    row: &str,
) {
    refused_as(scratch, &Zeroing::Under(mounted), true, refusal, row);
}

/// The store admission hands each record of the live store and of the staged store, and the retirement marker, to the mount reader, and it refuses every entry at the marker's staging name. An unlink of a file that is a mount point fails, and so does a rename over one, so each of the first three would stop the cleanup behind the zeroing's writes. Beside a live store and a staged store that the marker names, a reader keyed on one entry's inode reads that entry as a mount point: the zeroing returns the entry's refusal with no gate reading, no record step and no driver, and the cleanup refuses the directory in the same words. The entry at the staging name is refused by its name: the admission hands it to no reader.
#[test]
fn a_zeroing_refuses_a_mounted_record_a_mounted_marker_and_an_entry_at_the_staging_name_ahead_of_every_change()
 {
    let record = "soak-store's record watermark is a mount point";
    let rows = [
        ("the live store's watermark", "soak-store/watermark", record),
        (
            "the staged store's watermark",
            "soak-store.removed/watermark",
            record,
        ),
        (
            "the retirement marker",
            RETIRING,
            "the retirement marker is a mount point",
        ),
        (
            "an entry at the staging name",
            "soak-store.retiring.tmp",
            "soak-store.retiring.tmp, the retirement marker's staging name, holds an entry",
        ),
    ];
    for (what, entry, refusal) in rows {
        let scratch = Scratch::new();
        let dir = scratch.path();
        let removed = dir.join("soak-store.removed");
        store_at(&dir.join(crate::soak::STORE_DIR), b"the live store");
        store_at(&removed, b"the staged store");
        retiring(&scratch.anchored(), &removed);
        if entry == "soak-store.retiring.tmp" {
            put(&dir.join(entry), b"a cut publish's file\n").unwrap();
        }
        let entry = dir.join(entry);
        let mounted = mount_at(&entry, true);
        refused_under(&scratch, &mounted, refusal, what);
    }
}

/// The admission reads every record that the store lists, whatever its name: a record of another name than the watermark's, read as a mount point, refuses the zeroing under its own name.
#[test]
fn a_zeroing_refuses_a_mounted_record_of_another_name_than_the_watermark_s() {
    for name in ["label", "shard-1"] {
        let scratch = Scratch::new();
        let store = scratch.path().join(crate::soak::STORE_DIR);
        store_at(&store, b"the live store");
        put(&store.join(name), b"kept").unwrap();
        let refusal = format!("soak-store's record {name} is a mount point");
        let record = store.join(name);
        let mounted = mount_at(&record, true);
        refused_under(&scratch, &mounted, &refusal, name);
    }
}

/// The reading of a record stands in the store admission, which a keep and a recovery run as a removal does. A keep beside a live store whose record reads as a mount point, and a recovery beside a kept store whose record does, return the refusal and change no entry.
#[test]
fn a_keep_and_a_recovery_refuse_a_mounted_record_and_change_no_entry() {
    let record = "soak-store's record watermark is a mount point";
    let scratch = Scratch::new();
    let dir = scratch.path();
    let store = dir.join(crate::soak::STORE_DIR);
    store_at(&store, b"the live store");
    let before = standing(dir);
    let kept = owner::keep_store_with(dir, &mount_at(&store.join("watermark"), true));
    assert_eq!(kept, Err(Cut::new(record)), "a keep");
    assert_eq!(standing(dir), before, "a keep");

    let scratch = Scratch::new();
    let dir = scratch.path();
    kept_at(dir, b"the kept store");
    let mark = dir.join(owner::KEPT).join("watermark");
    let before = standing(dir);
    let recovered = owner::recover_store_with(dir, &mount_at(&mark, true));
    let refused = format!("{KEPT_REFUSED}: {record}");
    assert_eq!(recovered, Err(Cut::new(refused)), "a recovery");
    assert_eq!(standing(dir), before, "a recovery");
}

/// The admission refuses a mount point and an entry at the staging name, and no other entry that it opens. A zeroing over a live store of two records, with no marker and no entry at the staging name, under a reader that reads no entry as a mount point, runs to its end: the owner file is retired, the device's prefix reads zero and the state directory holds no entry.
#[test]
fn a_zeroing_over_a_store_with_no_mounted_entry_no_marker_and_no_staging_entry_runs_to_its_end() {
    let scratch = Scratch::new();
    let dir = scratch.path();
    let arena = shape().arena(TestPlatform::heap(4096));
    let mut rig = Sim::new(&arena, shape().bytes);
    let prefix = shape().prefix().unwrap() as usize;
    let store = dir.join(crate::soak::STORE_DIR);
    store_at(&store, b"the live store");
    put(&store.join("label"), b"kept").unwrap();
    rig.media.borrow_mut()[..prefix].fill(0xA5);
    state::publish(&scratch.anchored(), state::OWNER, b"another form\n").unwrap();
    let unmounted = |_: &std::fs::File| Ok(false);
    let zeroed = owner::zero_with(&mut rig, dir, &shape(), &unmounted, &mut || Ok(()));
    assert_eq!(zeroed, Ok(()));
    let zero = |&byte: &u8| byte == 0;
    assert!(rig.media.borrow()[..prefix].iter().all(zero));
    assert_eq!(standing(dir), Vec::<String>::new());
}

/// The readings of a zeroing's admission, counted by entry. A removal's admission runs the store admission at the kept name and then at the live name, and each of the two reads the retirement marker. Ahead of its first gate reading, a zeroing over a live store of two records beside a marker that names it has handed the reader the store's directory once, each record once and the marker twice, and no other entry. The cleanup behind the writes runs the same admission under the same reader, ahead of the marker's publish, so behind the zeroing the reader has read each record twice and the marker four times.
#[test]
fn a_zeroing_reads_each_record_once_and_the_marker_in_each_store_admission_ahead_of_its_first_gate_reading()
 {
    use std::os::unix::fs::MetadataExt;
    let scratch = Scratch::new();
    let dir = scratch.path();
    let arena = shape().arena(TestPlatform::heap(4096));
    let mut rig = Sim::new(&arena, shape().bytes);
    let store = dir.join(crate::soak::STORE_DIR);
    store_at(&store, b"the live store");
    put(&store.join("label"), b"kept").unwrap();
    retiring(&scratch.anchored(), &store);
    let inode = |path: std::path::PathBuf| std::fs::metadata(path).unwrap().ino();
    let entries = [
        inode(store.clone()),
        inode(store.join("watermark")),
        inode(store.join("label")),
        inode(dir.join(RETIRING)),
    ];
    let read = std::cell::RefCell::new(Vec::new());
    let counting = |entry: &std::fs::File| {
        read.borrow_mut().push(entry.metadata()?.ino());
        Ok(false)
    };
    let mut ahead = None;
    let mut gate = || {
        ahead.get_or_insert_with(|| read.borrow().clone());
        Ok(())
    };
    let zeroed = owner::zero_with(&mut rig, dir, &shape(), &counting, &mut gate);
    assert_eq!(zeroed, Ok(()));
    let ahead = ahead.expect("the zeroing read its gate");
    let times =
        |read: &[u64]| entries.map(|entry| read.iter().filter(|&&seen| seen == entry).count());
    assert_eq!(
        times(&ahead),
        [1, 1, 1, 2],
        "the store's directory, its two records and the marker"
    );
    assert_eq!(ahead.len(), 5, "the reader's calls ahead of the gate");
    let [_, watermark, label, marker] = times(&read.borrow());
    assert_eq!(
        (watermark, label, marker),
        (2, 2, 4),
        "the cleanup behind the writes runs its two store admissions under the same reader"
    );
}

/// The record writer refuses a publish of the retirement marker over a file with bytes at the marker's staging name, so a zeroing that passed such a file would fail at its cleanup, behind the owner file's retirement and the device's writes. The admission refuses the file: beside a live store, with an owner file and with none, a zeroing by path and one through a held directory return the refusal with no gate reading and no driver, every entry and the device's prefix stand, the file's bytes among them, and the store's removal refuses in the same words.
#[test]
fn a_zeroing_refuses_a_regular_file_at_the_retirement_marker_s_staging_name_ahead_of_every_change()
{
    let refused = "soak-store.retiring.tmp, the retirement marker's staging name, holds an entry";
    for (held, owned) in [(false, true), (true, true), (false, false), (true, false)] {
        let scratch = Scratch::new();
        let dir = scratch.path();
        store_at(&dir.join(crate::soak::STORE_DIR), b"the live store");
        put(
            &dir.join(format!("{RETIRING}.tmp")),
            b"a cut publish's file\n",
        )
        .unwrap();
        refused_ahead(&scratch, (held, owned), refused, "a file with bytes");
    }
}

/// The record writer removes an empty file of its user at a marker's staging name and publishes, by its own judgment of the file's type, user, links, length and lock. The admission holds no copy of that judgment and refuses an empty file as it refuses every other entry there: beside a live store, a zeroing by path and one through a held directory return the refusal with no gate reading and no driver, and every entry and the device's prefix stand.
#[test]
fn a_zeroing_refuses_an_empty_file_at_the_retirement_marker_s_staging_name_ahead_of_every_change() {
    let refused = "soak-store.retiring.tmp, the retirement marker's staging name, holds an entry";
    for held in [false, true] {
        let scratch = Scratch::new();
        let dir = scratch.path();
        store_at(&dir.join(crate::soak::STORE_DIR), b"the live store");
        put(&dir.join(format!("{RETIRING}.tmp")), b"").unwrap();
        refused_ahead(&scratch, (held, true), refused, "an empty file");
    }
}

/// The admission reads the entry at the staging name itself, with no link followed, so a link there is an entry whatever it names. A link to an absent name, at which a reading through the link finds no entry, refuses a zeroing by path and one through a held directory with no gate reading and no driver, and every entry and the device's prefix stand.
#[test]
fn a_zeroing_refuses_a_link_to_an_absent_name_at_the_retirement_marker_s_staging_name() {
    let refused = "soak-store.retiring.tmp, the retirement marker's staging name, holds an entry";
    for held in [false, true] {
        let scratch = Scratch::new();
        let dir = scratch.path();
        store_at(&dir.join(crate::soak::STORE_DIR), b"the live store");
        std::os::unix::fs::symlink("absent", dir.join(format!("{RETIRING}.tmp"))).unwrap();
        refused_ahead(&scratch, (held, true), refused, "a link to an absent name");
    }
}

/// A record or a retirement marker whose mount state does not read is refused with the error's kind, as a directory is: the admission then does not know that the entry's unlink will pass. Under a reader that answers for a directory and fails for every other entry, a zeroing over a live store, and one beside a marker alone, return the refusal with no gate reading, no record step and no driver, and the cleanup refuses in the same words.
#[test]
fn a_zeroing_refuses_a_record_or_a_marker_whose_mount_state_does_not_read() {
    for what in ["a record", "the marker"] {
        let scratch = Scratch::new();
        let dir = scratch.path();
        match what {
            "a record" => store_at(&dir.join(crate::soak::STORE_DIR), b"the live store"),
            _ => state::publish(&scratch.anchored(), RETIRING, b"7 11\n").unwrap(),
        }
        let unread = |entry: &std::fs::File| match entry.metadata()?.is_dir() {
            true => Ok(false),
            false => Err(std::io::ErrorKind::Unsupported.into()),
        };
        refused_under(&scratch, &unread, "soak-store Unsupported", what);
    }
}

/// The keep marker is read as the retirement marker is: a recovery unlinks it behind its install's rename, and an unlink of a mount point fails. Beside a kept store whose keep marker reads as a mount point, a recovery, and a keep of a newer live store, return the refusal and change no entry.
#[test]
fn a_recovery_and_a_keep_refuse_a_mounted_keep_marker_and_change_no_entry() {
    let refused = format!("{KEPT_REFUSED}: the keep marker is a mount point");
    for recovery in [true, false] {
        let scratch = Scratch::new();
        let dir = scratch.path();
        kept_at(dir, b"the kept store");
        if !recovery {
            store_at(&dir.join(crate::soak::STORE_DIR), b"the live store");
        }
        let marker = dir.join(owner::KEEPING);
        let mounted = mount_at(&marker, true);
        let before = standing(dir);
        let done = match recovery {
            true => owner::recover_store_with(dir, &mounted),
            false => owner::keep_store_with(dir, &mounted),
        };
        assert_eq!(done, Err(Cut::new(&refused)), "a recovery {recovery}");
        assert_eq!(standing(dir), before, "a recovery {recovery}");
    }
}

/// The keep marker's staging name is held to the rule of the retirement marker's, by the same function. A regular file at `soak-store.keeping.tmp` refuses a keep beside a live store and a recovery beside a kept store, and no entry changes.
#[test]
fn a_keep_and_a_recovery_refuse_a_regular_file_at_the_keep_marker_s_staging_name() {
    let staging = format!("{}.tmp", owner::KEEPING);
    let refused = format!(
        "{KEPT_REFUSED}: soak-store.keeping.tmp, the keep marker's staging name, holds an entry"
    );
    let scratch = Scratch::new();
    let dir = scratch.path();
    store_at(&dir.join(crate::soak::STORE_DIR), b"the live store");
    put(&dir.join(&staging), b"a cut publish's file\n").unwrap();
    let before = standing(dir);
    assert_eq!(owner::keep_store(dir), Err(Cut::new(&refused)), "a keep");
    assert_eq!(standing(dir), before, "a keep");

    let scratch = Scratch::new();
    let dir = scratch.path();
    kept_at(dir, b"the kept store");
    put(&dir.join(&staging), b"a cut publish's file\n").unwrap();
    let before = standing(dir);
    let recovered = owner::recover_store(dir);
    assert_eq!(recovered, Err(Cut::new(&refused)), "a recovery");
    assert_eq!(standing(dir), before, "a recovery");
}

/// A writer killed between link and rename leaves a complete marker file at its staging name. Either marker's staging file blocks `recover_store` where the recovery reaches that marker's admission, until an operator removes the file: a recovery beside neither a kept store nor a keep marker returns ahead of that admission and reads no staging name. The retirement marker's staging file also blocks `zero` before its first gate read. Each refusal preserves all directory entries.
#[test]
fn a_whole_marker_file_a_killed_writer_left_at_a_staging_name_refuses_a_zeroing_and_a_recovery_until_it_is_removed()
 {
    let (live, kept) = (crate::soak::STORE_DIR, owner::KEPT);
    let mark = |dir: &std::path::Path| std::fs::read(dir.join(live).join("watermark")).unwrap();

    let scratch = Scratch::new();
    let dir = scratch.path();
    kept_at(dir, b"the kept store");
    let staging = dir.join(format!("{RETIRING}.tmp"));
    put(&staging, identity_of(&dir.join(kept)).as_bytes()).unwrap();
    let refused = "soak-store.retiring.tmp, the retirement marker's staging name, holds an entry";
    let before = standing(dir);
    let recovered = owner::recover_store(dir);
    assert_eq!(recovered, Err(Cut::new(refused)), "row 1: a recovery");
    assert_eq!(standing(dir), before, "row 1: a recovery");
    refused_ahead(&scratch, (false, true), refused, "row 1");
    std::fs::remove_file(&staging).unwrap();
    let arena = shape().arena(TestPlatform::heap(4096));
    let mut rig = Sim::new(&arena, shape().bytes);
    let prefix = shape().prefix().unwrap() as usize;
    rig.media.borrow_mut()[..prefix].fill(0xA5);
    assert_eq!(zero(&mut rig, dir, &shape()), Ok(()), "row 1: a zeroing");
    let zero = |&byte: &u8| byte == 0;
    assert!(rig.media.borrow()[..prefix].iter().all(zero), "row 1");
    let left = Stores {
        live: None,
        staged: None,
        kept: Some(b"the kept store".to_vec()),
        marker: true,
    };
    assert_eq!(stores(dir), left, "row 1: behind the zeroing");
    assert_eq!(named(dir), [owner::KEEPING, kept], "row 1: the owner file");
    assert_eq!(owner::recover_store(dir), Ok(()), "row 1: a recovery");
    assert_eq!(named(dir), [live], "row 1: behind the recovery");
    assert_eq!(mark(dir), b"the kept store", "row 1: the installed store");

    let scratch = Scratch::new();
    let dir = scratch.path();
    kept_at(dir, b"the kept store");
    store_at(&dir.join(live), b"the live store");
    let staging = dir.join(format!("{}.tmp", owner::KEEPING));
    let lines = [live, kept].map(|name| identity_of(&dir.join(name)));
    put(&staging, lines.concat().as_bytes()).unwrap();
    let refused = format!(
        "{KEPT_REFUSED}: soak-store.keeping.tmp, the keep marker's staging name, holds an entry"
    );
    let before = standing(dir);
    let recovered = owner::recover_store(dir);
    assert_eq!(recovered, Err(Cut::new(&refused)), "row 2: a recovery");
    assert_eq!(standing(dir), before, "row 2: a recovery");
    std::fs::remove_file(&staging).unwrap();
    assert_eq!(owner::recover_store(dir), Ok(()), "row 2: a recovery");
    assert_eq!(named(dir), [live], "row 2: behind the recovery");
    assert_eq!(mark(dir), b"the kept store", "row 2: the installed store");
}

#[test]
fn a_preparation_of_a_class_outside_the_seams_keeps_the_owner_file() {
    let scratch = Scratch::new();
    let dir = scratch.path();
    let arena = shape().arena(TestPlatform::heap(4096));
    let mut rig = Sim::new(&arena, shape().bytes);
    let storages = Storages::default();
    let (_, mut tenure) = opened(&mut rig, dir, &storages);
    drive(&mut rig, dir, &mut tenure, &all(Op::Fill));
    clean_stop(&mut rig, tenure).unwrap();
    let line = state::read(dir, state::OWNER).unwrap();
    let storages = Storages::default();
    let (warm, mut tenure) = opened(&mut rig, dir, &storages);
    assert_eq!(warm.open, Opened::Warm);
    let classes = shape().classes;
    let mut ops = Local::new(&mut rig, &mut tenure, SEED, &classes).unwrap();
    for (id, op) in [Op::Fill, Op::Invalidate].into_iter().enumerate() {
        let outside = Request {
            class: classes.len(),
            ..request(op, KEYS + 1)
        };
        ops.prepare(outside);
        assert_eq!(ops.prepared(), Some((outside, false, None)), "{op:?}");
        assert_eq!(state::read(dir, state::OWNER).unwrap(), line, "{op:?}");
        assert_eq!(
            ops.start(id as u64, outside),
            Some(Outcome::Error),
            "{op:?}"
        );
        assert_eq!(state::read(dir, state::OWNER).unwrap(), line, "{op:?}");
    }
    drop(ops);
    assert!(!tenure.marks().retired());
    stop(&mut rig, tenure).unwrap();
}

#[test]
fn a_clean_stop_whose_capture_changed_behind_its_collection_publishes_no_owner_file() {
    use super::ops::{TRIES, budget, key_bytes};
    let scratch = Scratch::new();
    let dir = scratch.path();
    let arena = shape().arena(TestPlatform::heap(4096));
    let mut rig = Sim::new(&arena, shape().bytes);
    let storages = Storages::default();
    let (_, mut tenure) = opened(&mut rig, dir, &storages);
    let small = |key| Request {
        class: 0,
        ..request(Op::Fill, key)
    };
    let fills: Vec<Request> = (0..shape().keys).map(small).collect();
    drive(&mut rig, dir, &mut tenure, &fills);
    let storage = tenure.volume().storage();
    let mut calls = 0;
    let mut gate = || {
        calls += 1;
        if calls == 3 {
            let removed = storage.invalidate(&key_bytes(0), TRIES, &mut budget());
            assert!(removed.is_ok(), "{removed:?}");
        }
        Ok(())
    };
    let stopped = owner::clean_stop(&mut rig, tenure, &mut gate);
    assert!(calls >= 3, "the gate ran between two units");
    let cut = stopped.unwrap_err();
    assert!(cut.what.starts_with("capture "), "{cut:?}");
    assert_eq!(state::read(dir, state::OWNER).unwrap(), None);
    assert_eq!(state::read(dir, state::SCOPE).unwrap(), None);
    assert!(!rig.attached());
    let storages = Storages::default();
    let (record, tenure) = opened(&mut rig, dir, &storages);
    assert_eq!((record.open, record.owner_file), (Opened::Cold, false));
    stop(&mut rig, tenure).unwrap();
}

#[test]
fn an_open_and_a_zeroing_refuse_a_state_directory_that_is_no_absolute_path() {
    let arena = shape().arena(TestPlatform::heap(4096));
    let mut rig = Sim::new(&arena, shape().bytes);
    let relative = std::path::Path::new("cell-state-of-a-relative-path");
    let whole = rig.media.borrow().to_vec();
    let sessions = rig.sessions();
    let mut calls = 0;
    let mut gate = || {
        calls += 1;
        Ok(())
    };
    let storages = Storages::default();
    let (record, tenure) = open(&mut rig, relative, &shape(), &storages, &mut gate);
    assert!(tenure.is_none());
    let read = (record.open, record.reason_code.as_str(), record.session);
    assert_eq!(read, (Opened::Refused, "state-directory", None));
    let zeroed = owner::zero(&mut rig, relative, &shape(), &mut gate);
    assert_eq!(zeroed, Err(Cut::new("state-directory")));
    assert_eq!((calls, rig.sessions(), rig.stops), (0, sessions, 0));
    assert!(rig.media.borrow()[..] == whole[..]);
    assert!(!relative.exists());
}

#[test]
fn a_pending_operation_reads_error_on_a_tenure_whose_suffix_log_is_open() {
    let scratch = Scratch::new();
    let arena = shape().arena(TestPlatform::heap(4096));
    let mut rig = Sim::new(&arena, shape().bytes);
    let storages = Storages::default();
    let (_, mut tenure) = opened(&mut rig, scratch.path(), &storages);
    let storage = tenure.volume().storage();
    let session = tenure.volume().session();
    let limits = super::binding::suffix_limits(1, 8, 2, 1 << 20);
    let suffix = crate::failover::records::Suffix {
        session,
        start: 5,
        certified: 5,
        end: 20,
    };
    let identity = (
        crate::storage::Crc32c::detect(),
        crate::storage::store_tests::shard(),
    );
    let layout = shape().layout().unwrap();
    let opened_log = {
        let mut capture = super::binding::membership(storage).unwrap();
        capture.suffix.open(identity, (limits, &layout), suffix, 0)
    };
    assert!(opened_log, "the suffix log opened");
    let classes = shape().classes;
    let mut ops = Local::new(&mut rig, &mut tenure, SEED, &classes).unwrap();
    assert_eq!(ops.start(0, request(Op::Invalidate, KEYS + 1)), None);
    assert_eq!(drained(&mut ops, || {}), [(0, Outcome::Error)]);
    drop(ops);
    let _ = stop(&mut rig, tenure);
}

#[test]
fn a_zeroing_whose_write_buffer_cannot_be_staged_ends_ahead_of_that_writes_gate_reading() {
    use crate::storage::PoolKind;
    let scratch = Scratch::new();
    let dir = scratch.path();
    let arena = shape().arena(TestPlatform::heap(4096));
    let mut rig = Sim::new(&arena, shape().bytes);
    let prefix = shape().prefix().unwrap() as usize;
    let store = dir.join(crate::soak::STORE_DIR);
    private(&store);
    put(&store.join("watermark"), b"kept").unwrap();
    rig.media.borrow_mut()[..prefix].fill(0xA5);
    let count = arena.report(PoolKind::ReceiveWrite).count;
    let held: Vec<_> = (0..count)
        .map(|_| arena.acquire(PoolKind::ReceiveWrite).unwrap())
        .collect();
    let mut calls = 0;
    let mut gate = || {
        calls += 1;
        Ok(())
    };
    let stops = rig.stops;
    let cut = owner::zero(&mut rig, dir, &shape(), &mut gate).unwrap_err();
    assert!(cut.what.starts_with("zero 0 buffer "), "{cut:?}");
    assert_eq!(calls, 2, "the removal's reading and the attach's");
    assert_eq!((rig.stops, rig.attached()), (stops + 1, false));
    assert!(
        rig.media.borrow()[..prefix]
            .iter()
            .all(|&byte| byte == 0xA5)
    );
    assert_eq!(std::fs::read(store.join("watermark")).unwrap(), b"kept");
    drop(held);
    zero(&mut rig, dir, &shape()).unwrap();
    assert!(!store.exists());
}

#[test]
fn an_open_over_storages_that_hold_a_storage_names_its_cause() {
    let scratch = Scratch::new();
    let dir = scratch.path();
    let arena = shape().arena(TestPlatform::heap(4096));
    let mut rig = Sim::new(&arena, shape().bytes);
    let storages = Storages::default();
    let (_, tenure) = opened(&mut rig, dir, &storages);
    stop(&mut rig, tenure).unwrap();
    let sessions = rig.sessions();
    let (record, tenure) = open(&mut rig, dir, &shape(), &storages, &mut || {
        panic!("the open reached its attach hook")
    });
    assert!(tenure.is_none());
    let read = (record.reason_code.as_str(), record.reason.as_deref());
    assert_eq!(read, ("shape", Some("storages: the cell holds a storage")));
    assert_eq!((record.session, rig.sessions()), (None, sessions));
}

#[test]
fn a_zeroing_refuses_a_marker_or_a_mode_the_cleanup_would_fail_on_ahead_of_every_change() {
    use std::os::unix::fs::PermissionsExt;
    let mode = |path: &std::path::Path, mode| {
        std::fs::set_permissions(path, std::fs::Permissions::from_mode(mode)).unwrap();
    };
    for input in 0..5 {
        let scratch = Scratch::new();
        let dir = scratch.path();
        let arena = shape().arena(TestPlatform::heap(4096));
        let mut rig = Sim::new(&arena, shape().bytes);
        let prefix = shape().prefix().unwrap() as usize;
        rig.media.borrow_mut()[..prefix].fill(0xA5);
        state::publish(&scratch.anchored(), state::OWNER, b"another form\n").unwrap();
        let store = dir.join(crate::soak::STORE_DIR);
        let marker = dir.join(RETIRING);
        if input >= 2 {
            private(&store);
            put(&store.join("watermark"), b"kept").unwrap();
        }
        let refused = match input {
            0 => {
                put(&marker, &[0xff]).unwrap();
                "soak-store InvalidData"
            }
            1 => {
                private(&marker);
                "soak-store InvalidData"
            }
            2 => {
                private(&dir.join(format!("{RETIRING}.tmp")));
                "soak-store.retiring.tmp, the retirement marker's staging name, holds an entry"
            }
            3 => {
                mode(&store, 0o500);
                "soak-store is no private directory of its owner"
            }
            _ => {
                mode(dir, 0o500);
                "the state directory is no private directory"
            }
        };
        let mut calls = 0;
        let mut gate = || {
            calls += 1;
            Ok(())
        };
        let (zeroed, marks) = marked(&mut rig, dir, Vec::new(), |rig| {
            owner::zero(rig, dir, &shape(), &mut gate)
        });
        assert_eq!(zeroed, Err(Cut::new(refused)), "input {input}");
        assert_eq!((calls, marks), (0, Vec::new()), "input {input}");
        let standing = state::read(dir, state::OWNER).unwrap();
        assert_eq!(standing.as_deref(), Some("another form\n"), "input {input}");
        let kept = |&byte: &u8| byte == 0xA5;
        assert!(
            rig.media.borrow()[..prefix].iter().all(kept),
            "input {input}"
        );
        if input >= 2 {
            let record = std::fs::read(store.join("watermark")).unwrap();
            assert_eq!(record, b"kept", "input {input}");
            mode(&store, 0o700);
        }
        mode(dir, 0o700);
    }
}

#[test]
fn a_fill_whose_body_cannot_be_reserved_keeps_the_owner_file_of_a_warm_tenure() {
    let scratch = Scratch::new();
    let dir = scratch.path();
    let arena = shape().arena(TestPlatform::heap(4096));
    let mut rig = Sim::new(&arena, shape().bytes);
    let storages = Storages::default();
    let (_, mut tenure) = opened(&mut rig, dir, &storages);
    drive(&mut rig, dir, &mut tenure, &all(Op::Fill));
    clean_stop(&mut rig, tenure).unwrap();
    let line = state::read(dir, state::OWNER).unwrap();
    assert!(line.is_some());
    let storages = Storages::default();
    let (warm, mut tenure) = opened(&mut rig, dir, &storages);
    assert_eq!(warm.open, Opened::Warm);
    let classes = shape().classes;
    let vast = [Class {
        metadata: 64,
        body: isize::MAX as usize - 64,
    }];
    let mut ops = Local::new(&mut rig, &mut tenure, SEED, &classes).unwrap();
    ops.classes = &vast;
    ops.staged_limit = usize::MAX;
    let fill = Request {
        class: 0,
        ..request(Op::Fill, KEYS + 1)
    };
    for prepares in [true, false] {
        if prepares {
            ops.prepare(fill);
            assert_eq!(ops.prepared(), Some((fill, false, None)));
            assert_eq!(state::read(dir, state::OWNER).unwrap(), line);
        }
        assert_eq!(ops.start(0, fill), Some(Outcome::Error), "{prepares}");
        assert_eq!(state::read(dir, state::OWNER).unwrap(), line, "{prepares}");
        assert!(ops.prepared().is_none());
    }
    drop(ops);
    assert!(!tenure.marks().retired());
    stop(&mut rig, tenure).unwrap();
}

const CLEANUP_ALONE: &str = concat!(
    "storage::device::spdk::hardware_tests::cell::owner_tests::",
    "a_store_cleanup_on_a_thread_with_a_descriptor_table_of_its_own_removes_the_store",
);
const TABLE_REFUSED: &str = "KESTRIKE_CELL_CASE_TABLE_REFUSED";

#[test]
fn a_store_cleanup_on_a_thread_with_a_descriptor_table_of_its_own_removes_the_store() {
    super::tools_tests::on_a_table_of_its_own_in_a_child(
        CLEANUP_ALONE,
        &[(TABLE_REFUSED, std::ffi::OsStr::new("0"))],
        removed_on_a_thread_with_a_descriptor_table_of_its_own,
    );
}

#[test]
fn a_store_cleanup_on_a_thread_refused_a_descriptor_table_of_its_own_is_told_as_not_run() {
    let env = [(TABLE_REFUSED, std::ffi::OsStr::new("1"))];
    assert!(
        !super::tools_tests::ran_in_a_child_this_process_reaps(CLEANUP_ALONE, &env),
        "a child whose thread removed nothing counts as a cleanup"
    );
}

#[test]
fn a_store_cleanup_whose_starter_inherits_the_refusal_marker_ends_as_one_whose_starter_holds_none()
{
    const SPLIT_ALONE: &str = concat!(
        "storage::device::spdk::hardware_tests::cell::device_tests::",
        "a_build_scratch_dropped_on_a_thread_with_a_descriptor_table_of_its_own_",
        "removes_its_tree_and_leaves_the_leader_s_directory",
    );
    assert_eq!(super::tools::children_awaited(), Ok(()));
    let scratch = Scratch::new();
    let skips = |case: &str, marker: Option<&str>, stream: &str| {
        let said = scratch.path().join(stream);
        let mut starter = super::tools_tests::launcher(case, &said);
        starter.arg("--nocapture");
        starter.envs(marker.map(|mode| (TABLE_REFUSED, mode)));
        let limit = super::tools_tests::outlasting(super::tools_tests::CHILD_WAIT);
        let ran = super::units_tests::ran_within(case, starter, true, limit);
        let said = std::fs::read_to_string(&said).unwrap();
        let (status, printed) = ran.unwrap_or_else(|ran| panic!("{}\n{said}", String::from(ran)));
        let passed = status.success() && printed.contains("test result: ok. 1 passed; 0 failed");
        assert!(passed, "{case} {marker:?}: {status:?}\n{printed}\n{said}");
        said.lines()
            .filter(|line| line.starts_with("not run"))
            .count()
    };
    let host = skips(SPLIT_ALONE, None, "split");
    assert!(host <= 1, "a starter tells one end: {host}");
    let unmarked = skips(CLEANUP_ALONE, None, "unmarked");
    assert_eq!(
        unmarked, host,
        "a store cleanup with no marker asks the host"
    );
    let marked = skips(CLEANUP_ALONE, Some("1"), "marked");
    assert_eq!(
        marked, host,
        "the starter's marker reached its cleanup's child"
    );
    if host == 1 {
        eprintln!("not run: this host refuses `unshare(CLONE_FILES)` to each starter");
    }
}

fn removed_on_a_thread_with_a_descriptor_table_of_its_own() -> bool {
    let scratch = Scratch::new();
    let dir = scratch.path().to_owned();
    let store = dir.join(crate::soak::STORE_DIR);
    private(&store);
    put(&store.join("watermark"), b"kept").unwrap();
    let forced = std::env::var_os(TABLE_REFUSED).is_some_and(|mode| mode == "1");
    let unshared = move || {
        let mut quiet = super::binding::spawn_quiet();
        let status = match forced {
            true => -1,
            // SAFETY: `unshare` takes a single integer flag mask by value. On success, `CLONE_FILES` gives the calling thread a private file descriptor table.
            false => unsafe { super::binding::unshared(&mut quiet, libc::CLONE_FILES) },
        };
        (status == 0).then(|| owner::remove_store(&dir))
    };
    match std::thread::spawn(unshared).join().unwrap() {
        None => {
            assert!(store.exists(), "a thread refused its table removes nothing");
            false
        }
        Some(removed) => {
            assert_eq!(removed, Ok(()));
            let left = std::fs::read_dir(scratch.path()).unwrap().count();
            assert_eq!(
                left, 0,
                "the removal leaves the store, its staged copy or its marker"
            );
            true
        }
    }
}

#[test]
fn a_settling_under_a_busy_capture_lock_leaves_its_operations_pending() {
    let scratch = Scratch::new();
    let arena = shape().arena(TestPlatform::heap(4096));
    let mut rig = Sim::new(&arena, shape().bytes);
    let storages = Storages::default();
    let (_, mut tenure) = opened(&mut rig, scratch.path(), &storages);
    let storage = tenure.volume().storage();
    let classes = shape().classes;
    let mut ops = Local::new(&mut rig, &mut tenure, SEED, &classes).unwrap();
    assert_eq!(ops.start(0, request(Op::Invalidate, KEYS + 1)), None);
    let held = super::binding::membership(storage).unwrap();
    let mut ended = Vec::new();
    for _ in 0..4 {
        ops.step(&mut ended);
    }
    assert_eq!(ended, [], "pending while the lock is busy");
    drop(held);
    assert_eq!(drained(&mut ops, || {}), [(0, Outcome::Acked)]);
    drop(ops);
    stop(&mut rig, tenure).unwrap();
}

fn store_at(root: &std::path::Path, mark: &[u8]) {
    private(root);
    put(&root.join("watermark"), mark).unwrap();
}

/// A store with the watermark `mark` at the kept name of `dir`, moved there from the live name by a keep, with the keep marker that keep published.
fn kept_at(dir: &std::path::Path, mark: &[u8]) {
    store_at(&dir.join(crate::soak::STORE_DIR), mark);
    assert_eq!(owner::keep_store(dir), Ok(()));
    assert!(!dir.join(crate::soak::STORE_DIR).exists());
}

fn identity_of(root: &std::path::Path) -> String {
    owner::identity(&std::fs::File::open(root).unwrap())
        .unwrap()
        .1
}

fn keep_marker(dir: &std::path::Path) -> Option<String> {
    state::read(dir, owner::KEEPING).unwrap()
}

/// Every entry of `dir` with its kind and mode: a directory with its entries' names and bytes, a file with its bytes, a link with its target.
fn standing(dir: &std::path::Path) -> Vec<String> {
    use std::os::unix::fs::MetadataExt;
    let mut found = Vec::new();
    for entry in std::fs::read_dir(dir).unwrap() {
        let path = entry.unwrap().path();
        let meta = std::fs::symlink_metadata(&path).unwrap();
        let kind = meta.file_type();
        let held = if kind.is_dir() {
            let mut records = Vec::new();
            for record in std::fs::read_dir(&path).unwrap() {
                let record = record.unwrap();
                records.push((record.file_name(), std::fs::read(record.path()).ok()));
            }
            records.sort();
            format!("{records:?}")
        } else if kind.is_symlink() {
            format!("{:?}", std::fs::read_link(&path).unwrap())
        } else if kind.is_file() {
            format!("{:?}", std::fs::read(&path).unwrap())
        } else {
            format!("{kind:?}")
        };
        found.push(format!("{path:?} {:o} {held}", meta.mode()));
    }
    found.sort();
    found
}

/// One entry that is no store, by what it is: the function that plants it at a path, whether the mount check reads it as a mount point, and the reason the store admission gives for it.
type Foreign = (&'static str, fn(&std::path::Path), bool, &'static str);

fn foreign() -> [Foreign; 8] {
    use std::os::unix::fs::PermissionsExt;
    fn mode(path: &std::path::Path, mode: u32) {
        std::fs::set_permissions(path, PermissionsExt::from_mode(mode)).unwrap();
    }
    fn fifo(at: &std::path::Path) {
        use std::os::unix::ffi::OsStrExt;
        let name = std::ffi::CString::new(at.as_os_str().as_bytes()).unwrap();
        // SAFETY: `name` owns the NUL-terminated path for the duration of the `mkfifo` call.
        assert_eq!(unsafe { libc::mkfifo(name.as_ptr(), 0o600) }, 0);
    }
    fn link(at: &std::path::Path) {
        let target = at.with_file_name("elsewhere");
        store_at(&target, b"linked");
        std::os::unix::fs::symlink(&target, at).unwrap();
    }
    let none = "soak-store is no directory";
    let open = "soak-store is no private directory of its owner";
    let notes = "soak-store holds notes, which is no record of the store";
    let mark = "soak-store holds watermark, which is no record of the store";
    [
        ("a file", |at| put(at, b"foreign").unwrap(), false, none),
        ("a FIFO", fifo, false, none),
        ("a link to a store", link, false, none),
        (
            "a directory with a group bit",
            |at| {
                store_at(at, b"foreign");
                mode(at, 0o750);
            },
            false,
            open,
        ),
        (
            "a store that holds a file of another name",
            |at| {
                store_at(at, b"foreign");
                put(&at.join("notes"), b"foreign").unwrap();
            },
            false,
            notes,
        ),
        (
            "a store that holds a directory",
            |at| {
                store_at(at, b"foreign");
                private(&at.join("notes"));
            },
            false,
            notes,
        ),
        (
            "a store whose record others read",
            |at| {
                store_at(at, b"foreign");
                mode(&at.join("watermark"), 0o644);
            },
            false,
            mark,
        ),
        (
            "a mount point",
            |at| store_at(at, b"foreign"),
            true,
            "soak-store is a mount point",
        ),
    ]
}

/// The mount check of a case: it reads the entry at `at` as a mount point where `mounted` is set and every other directory as none.
fn mount_at(
    at: &std::path::Path,
    mounted: bool,
) -> impl Fn(&std::fs::File) -> std::io::Result<bool> {
    use std::os::unix::fs::MetadataExt;
    let inode = (std::fs::metadata(at).ok()).filter(|_| mounted);
    let inode = inode.map(|meta| meta.ino());
    move |root| Ok(Some(root.metadata()?.ino()) == inode)
}

const KEPT_REFUSED: &str =
    "the kept soak-store is refused, and it and the soak-store stand as they were";

/// The mount checks use `refreshed` to simulate a mount point when a later check sees the same directory through a different descriptor.
pub(crate) fn refreshed(
    seen: &std::cell::RefCell<Vec<(u64, u64, i32)>>,
    root: &std::fs::File,
) -> std::io::Result<bool> {
    use std::os::fd::AsRawFd;
    use std::os::unix::fs::MetadataExt;
    let meta = root.metadata()?;
    let (device, inode, number) = (meta.dev(), meta.ino(), root.as_raw_fd());
    let mut seen = seen.borrow_mut();
    let first = seen
        .iter()
        .find(|(on, of, _)| (*on, *of) == (device, inode));
    match first {
        Some((_, _, first)) => Ok(*first != number),
        None => {
            seen.push((device, inode, number));
            Ok(false)
        }
    }
}

/// A recovery admits the entry at the kept name by the store admission before it changes an entry. An entry that is no store is refused by name, and the live store's records, a staged retirement with its marker, the kept entry and every other entry of the state directory stand as they stood, with a live store and with none.
#[test]
fn a_recovery_refuses_a_kept_entry_that_is_no_store_and_leaves_the_live_store_and_the_kept_entry() {
    for (what, plant, mounted, reason) in foreign() {
        for (live, staged) in [(true, false), (false, false), (true, true), (false, true)] {
            let scratch = Scratch::new();
            let dir = scratch.path();
            let (store, kept) = (dir.join(crate::soak::STORE_DIR), dir.join(owner::KEPT));
            if live {
                store_at(&store, b"the live store");
            }
            if staged {
                let removed = dir.join("soak-store.removed");
                store_at(&removed, b"the retired store");
                retiring(&scratch.anchored(), &removed);
            }
            plant(&kept);
            let before = standing(dir);
            let cut = owner::recover_store_with(dir, &mount_at(&kept, mounted)).unwrap_err();
            assert_eq!(cut.what, format!("{KEPT_REFUSED}: {reason}"), "{what}");
            assert_eq!(standing(dir), before, "{what}, {live}, {staged}");
        }
    }
}

/// A recovery beside a live store that the store admission refuses changes no entry: the kept store stays at the kept name with its records.
#[test]
fn a_recovery_refuses_a_live_entry_that_is_no_store_and_leaves_the_kept_store() {
    for (what, plant, mounted, reason) in foreign() {
        let scratch = Scratch::new();
        let dir = scratch.path();
        let (store, kept) = (dir.join(crate::soak::STORE_DIR), dir.join(owner::KEPT));
        kept_at(dir, b"the kept store");
        plant(&store);
        let before = standing(dir);
        let cut = owner::recover_store_with(dir, &mount_at(&store, mounted)).unwrap_err();
        assert_eq!(cut.what, reason, "{what}");
        assert_eq!(standing(dir), before, "{what}");
        assert_eq!(
            std::fs::read(kept.join("watermark")).unwrap(),
            b"the kept store"
        );
    }
}

/// A store is moved to the kept name only where the store admission admits it and the entry that stands at the kept name. A refusal of either leaves both as they stood: the kept store keeps its records beside a live entry that is no store, and the live store keeps its name beside a kept entry that is no store.
#[test]
fn a_store_is_kept_aside_only_where_the_admission_admits_the_live_and_the_kept_entry() {
    for (what, plant, mounted, reason) in foreign() {
        let scratch = Scratch::new();
        let dir = scratch.path();
        let store = dir.join(crate::soak::STORE_DIR);
        kept_at(dir, b"the kept store");
        plant(&store);
        let before = standing(dir);
        let cut = owner::keep_store_with(dir, &mount_at(&store, mounted)).unwrap_err();
        assert_eq!(cut.what, reason, "{what} at the live name");
        assert_eq!(standing(dir), before, "{what} at the live name");

        let scratch = Scratch::new();
        let dir = scratch.path();
        let (store, kept) = (dir.join(crate::soak::STORE_DIR), dir.join(owner::KEPT));
        store_at(&store, b"the live store");
        plant(&kept);
        let before = standing(dir);
        let cut = owner::keep_store_with(dir, &mount_at(&kept, mounted)).unwrap_err();
        let refused = format!("{KEPT_REFUSED}: {reason}");
        assert_eq!(cut.what, refused, "{what} at the kept name");
        assert_eq!(standing(dir), before, "{what} at the kept name");
    }
    let scratch = Scratch::new();
    let dir = scratch.path();
    let (store, kept) = (dir.join(crate::soak::STORE_DIR), dir.join(owner::KEPT));
    kept_at(dir, b"the kept store");
    store_at(&store, b"the live store");
    assert_eq!(owner::keep_store(dir), Ok(()));
    assert!(!store.exists());
    let mark = std::fs::read(kept.join("watermark")).unwrap();
    assert_eq!(mark, b"the live store");
    let first = keep_marker(dir).unwrap();
    let (moved, earlier) = first.split_at(identity_of(&kept).len());
    assert_eq!(moved, identity_of(&kept));
    assert!(earlier.ends_with('\n') && earlier != moved, "{first:?}");
    assert_eq!(std::fs::read_dir(dir).unwrap().count(), 2);
}

/// A recovery, a keep and the removal of a kept store take the store at the kept name only where the keep marker states that directory's identity. A well-shaped store that no keep moved there, beside a marker of another directory or beside none, is refused by name with every entry of the state directory as it stood, with a live store and with none.
#[test]
fn a_kept_store_that_no_keep_moved_aside_is_refused_and_every_entry_stands() {
    let absent = "no keep marker stands, so no keep moved it aside";
    let other = "the keep marker names another directory";
    type Taken = fn(&std::path::Path) -> Result<(), Cut>;
    let takers: [(&str, Taken); 3] = [
        ("a recovery", owner::recover_store),
        ("a keep", owner::keep_store),
        ("a removal", owner::remove_kept_store),
    ];
    for (taker, take) in takers {
        for (live, moved, empty) in [
            (true, false, false),
            (false, false, true),
            (true, true, false),
        ] {
            let scratch = Scratch::new();
            let dir = scratch.path();
            let (store, kept) = (dir.join(crate::soak::STORE_DIR), dir.join(owner::KEPT));
            if moved {
                kept_at(dir, b"a store a keep moved aside");
                std::fs::rename(&kept, dir.join("elsewhere")).unwrap();
            }
            match empty {
                true => private(&kept),
                false => store_at(&kept, b"the store of another volume"),
            }
            if live || taker == "a keep" {
                store_at(&store, b"the live store");
            }
            let before = standing(dir);
            let reason = if moved { other } else { absent };
            let refused = Cut::new(format!("{KEPT_REFUSED}: {reason}"));
            assert_eq!(take(dir), Err(refused), "{taker} {live} {moved} {empty}");
            assert_eq!(standing(dir), before, "{taker} {live} {moved} {empty}");
        }
    }
}

/// A keep publishes the identity of the store it moves aside as the keep marker, and reads no record of it: a store whose watermark does not decode is kept, and a recovery puts it back over the store that was drawn since. The marker stands while the store stands at the kept name and is gone behind the recovery, and behind the removal of a kept store.
#[test]
fn a_store_a_keep_moved_aside_is_installed_or_removed_and_the_keep_marker_goes_behind_it() {
    let undecoded = b"\xff\xfe no watermark of a store";
    for recovered in [true, false] {
        let scratch = Scratch::new();
        let dir = scratch.path();
        let (store, kept) = (dir.join(crate::soak::STORE_DIR), dir.join(owner::KEPT));
        store_at(&store, undecoded);
        let line = identity_of(&store);
        assert_eq!(owner::keep_store(dir), Ok(()));
        assert_eq!(keep_marker(dir), Some(line.clone()));
        assert_eq!(identity_of(&kept), line);
        store_at(&store, b"the store drawn since");
        if recovered {
            assert_eq!(owner::recover_store(dir), Ok(()));
            assert_eq!(std::fs::read(store.join("watermark")).unwrap(), undecoded);
            assert_eq!(identity_of(&store), line);
        } else {
            assert_eq!(owner::settle_store(dir, true), Ok(()));
            let drawn = std::fs::read(store.join("watermark")).unwrap();
            assert_eq!(drawn, b"the store drawn since");
        }
        assert_eq!(keep_marker(dir), None);
        assert!(!kept.exists());
        assert_eq!(std::fs::read_dir(dir).unwrap().count(), 1);
    }
}

/// A keep whose directory sync fails, behind the marker's rename or behind the store's, leaves the store's records at the live or the kept name with the marker of that store, and the recovery that follows leaves the store at the live name with no marker and no other entry.
#[test]
fn a_keep_cut_at_either_sync_leaves_a_store_the_next_recovery_puts_back() {
    let sync = RecordStep::DirectorySync;
    for passed in 0..2 {
        let scratch = Scratch::new();
        let dir = scratch.path();
        let (store, kept) = (dir.join(crate::soak::STORE_DIR), dir.join(owner::KEPT));
        store_at(&store, b"the live store");
        let line = identity_of(&store);
        let mut script = vec![(sync, Scripted::Pass); passed];
        script.push((sync, Scripted::Errno(libc::EIO)));
        let (cut, reached) = scripted(script, Box::new(|_| {}), || owner::keep_store(dir));
        assert!(cut.is_err(), "{passed}");
        assert!(reached.contains(&(sync, Some(Scripted::Errno(libc::EIO)))));
        assert_eq!(keep_marker(dir), Some(line.clone()), "{passed}");
        assert_eq!((store.exists(), kept.exists()), (passed == 0, passed == 1));
        assert_eq!(owner::recover_store(dir), Ok(()), "{passed}");
        assert_eq!(
            std::fs::read(store.join("watermark")).unwrap(),
            b"the live store"
        );
        assert_eq!(
            (identity_of(&store), keep_marker(dir)),
            (line, None),
            "{passed}"
        );
        assert_eq!(std::fs::read_dir(dir).unwrap().count(), 1, "{passed}");
    }
}

/// What a reader of the state directory finds: the watermark at the live, the staging and the kept name, and whether the keep marker stands.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Stores {
    live: Option<Vec<u8>>,
    staged: Option<Vec<u8>>,
    kept: Option<Vec<u8>>,
    marker: bool,
}

fn stores(dir: &std::path::Path) -> Stores {
    let mark = |name: &str| std::fs::read(dir.join(name).join("watermark")).ok();
    Stores {
        live: mark(crate::soak::STORE_DIR),
        staged: mark("soak-store.removed"),
        kept: mark(owner::KEPT),
        marker: dir.join(owner::KEEPING).exists(),
    }
}

/// One record step that `act` reached, with the outcome scripted for it and what stood in the state directory as it was reached.
type Reached = (RecordStep, Option<Scripted>, Stores);

/// Runs `act` with the first directory sync it reaches behind `passed` of them failing, where `passed` is given. It returns `act`'s result with every step it reached.
fn store_cut_behind(
    dir: &std::path::Path,
    passed: Option<usize>,
    act: impl FnOnce() -> Result<(), Cut>,
) -> (Result<(), Cut>, Vec<Reached>) {
    let sync = RecordStep::DirectorySync;
    let mut script = vec![(sync, Scripted::Pass); passed.unwrap_or(0)];
    script.extend(passed.map(|_| (sync, Scripted::Errno(libc::EIO))));
    let views = std::rc::Rc::new(std::cell::RefCell::new(Vec::new()));
    let (seen, root) = (views.clone(), dir.to_path_buf());
    let observe = move |_| seen.borrow_mut().push(stores(&root));
    let (done, reached) = scripted(script, Box::new(observe), act);
    let reached = reached.into_iter().zip(views.take());
    (
        done,
        reached
            .map(|((step, outcome), view)| (step, outcome, view))
            .collect(),
    )
}

/// The step of `reached` that failed, where one did.
fn cut_step(reached: &[Reached]) -> Option<&Reached> {
    let failed = |(_, outcome, _): &&Reached| matches!(outcome, Some(Scripted::Errno(_)));
    reached.iter().find(failed)
}

/// The oracle of a recovery that puts the store `new` in place of the store `old`. `durable` is set once a directory sync returned with `new` at the live name.
struct Replaced {
    old: Vec<u8>,
    new: Vec<u8>,
    durable: bool,
}

impl Replaced {
    /// The records of `new` read at the kept or the live name. Until the install is durable, the records of `old` read at the live or the staging name and the keep marker stands.
    fn holds(&self, view: &Stores, at: &str) {
        let new = Some(&self.new);
        assert!(
            view.live.as_ref() == new || view.kept.as_ref() == new,
            "{at} {view:?}"
        );
        let old = Some(&self.old);
        let standing = view.live.as_ref() == old || view.staged.as_ref() == old;
        assert!(standing || self.durable, "{at} {view:?}");
        assert!(view.marker || self.durable, "{at} {view:?}");
    }

    /// Holds every step of one call, in order, and then the state the call left.
    fn call(&mut self, dir: &std::path::Path, reached: &[Reached], at: &str) {
        for (step, outcome, view) in reached {
            self.holds(view, at);
            let returned = !matches!(outcome, Some(Scripted::Errno(_)));
            let installed = view.live.as_ref() == Some(&self.new);
            self.durable |= *step == RecordStep::DirectorySync && returned && installed;
        }
        self.holds(&stores(dir), at);
    }
}

/// A recovery that runs behind one whose directory sync behind the install failed finds the keep marker with no entry at the kept name. It syncs the state directory while the replaced store's records still stand at the staging name, then unlinks them and removes both markers, so its `Ok` leaves the installed store alone. Where its own first sync fails it returns the failure and every entry stands.
#[test]
fn a_recovery_retried_behind_a_failed_install_sync_syncs_and_then_empties_the_replaced_store() {
    let (live, kept) = (b"the live store".to_vec(), b"the kept store".to_vec());
    let scratch = Scratch::new();
    let dir = scratch.path();
    kept_at(dir, &kept);
    store_at(&dir.join(crate::soak::STORE_DIR), &live);
    let recover = || owner::recover_store(dir);
    let replaced = Stores {
        live: Some(kept.clone()),
        staged: Some(live.clone()),
        kept: None,
        marker: true,
    };
    let (recovered, reached) = store_cut_behind(dir, Some(2), recover);
    assert!(recovered.is_err() && cut_step(&reached).is_some());
    assert_eq!(stores(dir), replaced);
    let before = standing(dir);

    let (retried, reached) = store_cut_behind(dir, Some(0), recover);
    assert!(retried.is_err() && cut_step(&reached).is_some());
    assert_eq!(standing(dir), before);

    let (retried, reached) = store_cut_behind(dir, None, recover);
    assert_eq!(retried, Ok(()));
    let sync = |step: &&Reached| step.0 == RecordStep::DirectorySync;
    let first = reached.iter().find(sync).expect("the retry syncs");
    assert_eq!(first.2, replaced);
    let installed = Stores {
        live: Some(kept.clone()),
        staged: None,
        kept: None,
        marker: false,
    };
    assert_eq!(stores(dir), installed);
    assert_eq!(std::fs::read_dir(dir).unwrap().count(), 1);
}

/// A recovery replaces the live store with the kept one. Cut at any directory sync, and cut again at any directory sync of the recovery that follows, it leaves the kept store's records at the kept or the live name. At every record step of each call and behind each call, the live store's records read at the live or the staging name and the keep marker stands, until a directory sync has returned with the kept store at the live name. A recovery that then runs to its end leaves the kept store at the live name, where the store admission admits it and a removal empties the state directory.
#[test]
fn a_recovery_cut_at_any_sync_keeps_the_live_records_until_the_kept_store_stands_at_the_live_name()
{
    let (live, kept) = (b"the live store".to_vec(), b"the kept store".to_vec());
    let (mut first_cuts, mut second_cuts) = (0, 0);
    for (passed, again) in (0..10).flat_map(|passed| (0..10).map(move |again| (passed, again))) {
        let scratch = Scratch::new();
        let dir = scratch.path();
        kept_at(dir, &kept);
        store_at(&dir.join(crate::soak::STORE_DIR), &live);
        let (old, new) = (live.clone(), kept.clone());
        let mut oracle = Replaced {
            old,
            new,
            durable: false,
        };
        let recover = || owner::recover_store(dir);
        let (recovered, reached) = store_cut_behind(dir, Some(passed), recover);
        let cut = cut_step(&reached).is_some();
        assert_eq!(recovered.is_err(), cut, "{passed}");
        oracle.call(dir, &reached, &format!("{passed}"));
        first_cuts += usize::from(cut && again == 0);
        let (recovered, reached) = store_cut_behind(dir, Some(again), recover);
        let cut = cut_step(&reached).is_some();
        assert_eq!(recovered.is_err(), cut, "{passed} {again}");
        oracle.call(dir, &reached, &format!("{passed} {again}"));
        second_cuts += usize::from(cut);
        let (recovered, reached) = store_cut_behind(dir, None, recover);
        assert_eq!(recovered, Ok(()), "{passed} {again}");
        oracle.call(dir, &reached, &format!("{passed} {again} to the end"));
        assert!(oracle.durable, "{passed} {again}");
        let ended = Stores {
            live: Some(kept.clone()),
            staged: None,
            kept: None,
            marker: false,
        };
        assert_eq!(stores(dir), ended, "{passed} {again}");
        assert_eq!(owner::admit_store(dir), Ok(()), "{passed} {again}");
        assert_eq!(owner::remove_store(dir), Ok(()), "{passed} {again}");
        assert_eq!(
            std::fs::read_dir(dir).unwrap().count(),
            0,
            "{passed} {again}"
        );
    }
    assert!(
        first_cuts >= 6,
        "{first_cuts} syncs of a first recovery were cut"
    );
    assert!(
        second_cuts >= 6,
        "{second_cuts} syncs of a second recovery were cut"
    );
}

/// A recovery whose directory sync behind the rename of the kept store to the live name fails leaves the replaced store's records at the staging name: the store that was live as the recovery started, and the store an earlier cut recovery staged. The failed sync is the one the recovery reaches first with the kept store at the live name.
#[test]
fn a_recovery_cut_at_the_sync_behind_the_install_leaves_the_replaced_records_at_the_staging_name() {
    let (live, kept) = (b"the live store".to_vec(), b"the kept store".to_vec());
    let installed = |view: &Stores| view.live.as_ref() == Some(&kept) && view.kept.is_none();
    let behind_install = |reached: &[Reached]| {
        let failed = cut_step(reached).expect("the scripted sync is reached");
        assert_eq!(failed.0, RecordStep::DirectorySync);
        assert!(installed(&failed.2), "{failed:?}");
        let sync = |step: &&Reached| step.0 == RecordStep::DirectorySync;
        let first = reached.iter().filter(sync).find(|step| installed(&step.2));
        let first = first.expect("a sync is reached behind the install");
        assert!(
            first.1.is_some_and(|outcome| outcome != Scripted::Pass),
            "{first:?}"
        );
    };
    let replaced = Stores {
        live: Some(kept.clone()),
        staged: Some(live.clone()),
        kept: None,
        marker: true,
    };
    let recover = |dir: &std::path::Path, passed| {
        store_cut_behind(dir, Some(passed), || owner::recover_store(dir))
    };

    let scratch = Scratch::new();
    let dir = scratch.path();
    kept_at(dir, &kept);
    store_at(&dir.join(crate::soak::STORE_DIR), &live);
    let (recovered, reached) = recover(dir, 2);
    assert!(recovered.is_err());
    behind_install(&reached);
    assert_eq!(stores(dir), replaced);

    let scratch = Scratch::new();
    let dir = scratch.path();
    kept_at(dir, &kept);
    store_at(&dir.join(crate::soak::STORE_DIR), &live);
    let (recovered, reached) = recover(dir, 1);
    assert!(recovered.is_err() && cut_step(&reached).is_some());
    let staged = Stores {
        live: None,
        staged: Some(live.clone()),
        kept: Some(kept.clone()),
        marker: true,
    };
    assert_eq!(stores(dir), staged);
    let (recovered, reached) = recover(dir, 0);
    assert!(recovered.is_err());
    behind_install(&reached);
    assert_eq!(stores(dir), replaced);
}

fn held_at(dir: &std::path::Path, name: &str) -> Option<(Vec<u8>, String)> {
    let root = dir.join(name);
    let mark = std::fs::read(root.join("watermark")).ok()?;
    Some((mark, identity_of(&root)))
}

fn named(dir: &std::path::Path) -> Vec<String> {
    let names = std::fs::read_dir(dir).unwrap();
    let mut names: Vec<_> = names
        .map(|entry| entry.unwrap().file_name().into_string().unwrap())
        .collect();
    names.sort();
    names
}

fn substituted(
    dir: &std::path::Path,
    name: &'static str,
    place: usize,
) -> Box<dyn FnMut(RecordStep)> {
    let (state, mut reached) = (dir.to_path_buf(), 0);
    Box::new(move |_| {
        if reached == place {
            std::fs::rename(state.join(name), state.join("moved-store")).unwrap();
            std::fs::rename(state.join("other-store"), state.join(name)).unwrap();
        }
        reached += 1;
    })
}

/// If a substitute takes the kept name during any of the nine live-store retirement steps, `recover_store` refuses the substitute and preserves the keep marker's bytes. `soak-store.removed` holds the original live store, and `RETIRING` records its identity. The substitute retains the kept name, and `moved-store` holds the admitted kept store. A retry refuses the substitute and preserves the directory state.
#[test]
fn a_directory_that_takes_the_kept_name_during_a_recovery_is_refused_and_the_keep_marker_stands() {
    let (live, kept, other) = (
        b"the live store".to_vec(),
        b"the kept store".to_vec(),
        b"another directory".to_vec(),
    );
    for place in 0..=8 {
        let scratch = Scratch::new();
        let dir = scratch.path();
        kept_at(dir, &kept);
        store_at(&dir.join(crate::soak::STORE_DIR), &live);
        store_at(&dir.join("other-store"), &other);
        let admitted = held_at(dir, owner::KEPT);
        let retired = held_at(dir, crate::soak::STORE_DIR);
        let substitute = held_at(dir, "other-store");
        let marker = keep_marker(dir);
        assert!(marker.is_some(), "premise: the keep marker stands");
        let observe = substituted(dir, owner::KEPT, place);
        let (recovered, reached) = scripted(Vec::new(), observe, || owner::recover_store(dir));
        assert_eq!(
            recovered,
            Err(Cut::new(
                "soak-store.kept is another directory than the admitted store"
            )),
            "{place}"
        );
        assert_eq!(reached.len(), 9, "the live store's move alone ran: {place}");
        let left = [
            "moved-store",
            owner::KEEPING,
            owner::KEPT,
            "soak-store.removed",
            RETIRING,
        ];
        assert_eq!(named(dir), left, "{place}");
        assert_eq!(held_at(dir, "soak-store.removed"), retired, "{place}");
        assert_eq!(held_at(dir, owner::KEPT), substitute, "{place}");
        assert_eq!(held_at(dir, "moved-store"), admitted, "{place}");
        assert_eq!(keep_marker(dir), marker, "{place}");
        let retiring = state::read(dir, RETIRING).unwrap();
        assert_eq!(retiring, retired.map(|(_, line)| line), "{place}");
        let before = standing(dir);
        let again = owner::recover_store(dir).unwrap_err();
        let refused = format!("{KEPT_REFUSED}: the keep marker names another directory");
        assert_eq!(again.what, refused, "{place}");
        assert_eq!(standing(dir), before, "{place}");
    }
}

/// If a substitute takes `soak-store.removed` during recovery, a second `recover_store` refuses the substitute and preserves the directory state.
#[test]
fn a_directory_that_takes_the_staging_name_during_a_recovery_is_refused_and_the_replaced_store_keeps_its_records()
 {
    let staged = "soak-store.removed";
    for (at_install, steps) in [(false, 9), (true, 11)] {
        let scratch = Scratch::new();
        let dir = scratch.path();
        kept_at(dir, b"the kept store");
        store_at(&dir.join(crate::soak::STORE_DIR), b"the live store");
        store_at(&dir.join("other-store"), b"another directory");
        let kept = held_at(dir, owner::KEPT);
        let replaced = held_at(dir, crate::soak::STORE_DIR);
        let substitute = held_at(dir, "other-store");
        let marker = keep_marker(dir);
        assert!(marker.is_some(), "premise: the keep marker stands");
        let observe = match at_install {
            true => substituted(dir, staged, 10),
            false => {
                let state = dir.to_path_buf();
                owner::STAGED.set(Some(Box::new(move || {
                    std::fs::rename(state.join(staged), state.join("moved-store")).unwrap();
                    std::fs::rename(state.join("other-store"), state.join(staged)).unwrap();
                })));
                Box::new(|_| {})
            }
        };
        let (recovered, reached) = scripted(Vec::new(), observe, || owner::recover_store(dir));
        assert!(owner::STAGED.take().is_none(), "premise: the seam ran");
        let refused = "soak-store.removed is another directory than the admitted store";
        assert_eq!(recovered, Err(Cut::new(refused)), "{at_install}");
        assert_eq!(reached.len(), steps, "{at_install}");
        let installed = match at_install {
            true => crate::soak::STORE_DIR,
            false => owner::KEPT,
        };
        let mut left = ["moved-store", owner::KEEPING, installed, staged, RETIRING];
        left.sort_unstable();
        assert_eq!(named(dir), left, "{at_install}");
        assert_eq!(held_at(dir, installed), kept, "{at_install}");
        assert_eq!(held_at(dir, staged), substitute, "{at_install}");
        assert_eq!(held_at(dir, "moved-store"), replaced, "{at_install}");
        assert_eq!(keep_marker(dir), marker, "{at_install}");
        let retiring = state::read(dir, RETIRING).unwrap();
        assert_eq!(retiring, replaced.map(|(_, line)| line), "{at_install}");
        let before = standing(dir);
        let again = owner::recover_store(dir).unwrap_err();
        let unnamed = "the removed soak-store is no retirement of this owner";
        assert_eq!(again.what, unnamed, "{at_install}");
        assert_eq!(standing(dir), before, "{at_install}");
    }
}

/// `recover_store_with` and `keep_store_with` detect a substitution at `from` if it occurs during admission's mount check, or at `to` if it occurs during the mount check after source identity verification. Recovery returns a substitute detected at `to` to `from`. The keep marker still identifies the admitted store at `moved-store`, so a second recovery refuses the substitute at the kept name and preserves the directory state.
#[test]
fn a_directory_that_takes_a_store_s_name_at_a_mount_check_is_refused_at_the_next_check_of_its_rename()
 {
    let (live, kept) = (crate::soak::STORE_DIR, owner::KEPT);
    let rows = [
        (true, kept, live, 1, 0),
        (true, kept, live, 2, 2),
        (false, live, kept, 1, 7),
        (false, live, kept, 2, 7),
    ];
    for (recovery, from, to, swap, steps) in rows {
        let case = format!("recovery {recovery}, swap at mount check {swap}");
        let scratch = Scratch::new();
        let dir = scratch.path();
        match recovery {
            true => kept_at(dir, b"the admitted store"),
            false => store_at(&dir.join(live), b"the admitted store"),
        }
        store_at(&dir.join("other-store"), b"another directory");
        let admitted = held_at(dir, from);
        let substitute = held_at(dir, "other-store");
        let checks = std::cell::Cell::new(0);
        let mounted = |root: &std::fs::File| {
            // The admission hands this reader each record and the marker as well; the count is of a directory's readings.
            if !root.metadata()?.is_dir() {
                return Ok(false);
            }
            checks.set(checks.get() + 1);
            if checks.get() == swap {
                std::fs::rename(dir.join(from), dir.join("moved-store"))?;
                std::fs::rename(dir.join("other-store"), dir.join(from))?;
            }
            Ok(false)
        };
        let call = || match recovery {
            true => owner::recover_store_with(dir, &mounted),
            false => owner::keep_store_with(dir, &mounted),
        };
        let (done, reached) = scripted(Vec::new(), Box::new(|_| {}), call);
        let taken = if swap == 1 { from } else { to };
        let refused = format!("{taken} is another directory than the admitted store");
        assert_eq!(done, Err(Cut::new(refused)), "{case}");
        assert_eq!(checks.get(), swap, "the mount checks the call made: {case}");
        assert_eq!(reached.len(), steps, "{case}");
        let stands = if recovery { from } else { taken };
        let mut left = ["moved-store", stands, owner::KEEPING];
        left.sort_unstable();
        assert_eq!(named(dir), left, "{case}");
        assert_eq!(held_at(dir, stands), substitute, "{case}");
        assert_eq!(held_at(dir, "moved-store"), admitted, "{case}");
        let line = admitted.map(|(_, line)| line);
        assert_eq!(keep_marker(dir), line, "{case}");
        if recovery {
            let before = standing(dir);
            let again = owner::recover_store(dir);
            let other = format!("{KEPT_REFUSED}: the keep marker names another directory");
            assert_eq!(again, Err(Cut::new(other)), "{case}");
            assert_eq!(standing(dir), before, "{case}");
        }
    }
}

/// A substitute takes the kept name at the mount reader's fifth call, the install's check of that name, beside a live store. The first recovery returns the mismatch at the live name, and the second refuses the substitute at the kept name. The replaced store keeps its records at `soak-store.removed` under `RETIRING`, and `moved-store` holds the admitted kept store.
#[test]
fn a_substitute_the_install_moved_returns_to_the_kept_name_and_the_replaced_store_keeps_its_records()
 {
    let staged = "soak-store.removed";
    let scratch = Scratch::new();
    let dir = scratch.path();
    kept_at(dir, b"the kept store");
    store_at(&dir.join(crate::soak::STORE_DIR), b"the live store");
    store_at(&dir.join("other-store"), b"another directory");
    let kept = held_at(dir, owner::KEPT);
    let replaced = held_at(dir, crate::soak::STORE_DIR);
    let substitute = held_at(dir, "other-store");
    let marker = keep_marker(dir);
    assert!(marker.is_some(), "premise: the keep marker stands");
    let checks = std::cell::Cell::new(0);
    let mounted = |root: &std::fs::File| {
        // The admission hands this reader each record and the marker as well; the count is of a directory's readings.
        if !root.metadata()?.is_dir() {
            return Ok(false);
        }
        checks.set(checks.get() + 1);
        if checks.get() == 5 {
            std::fs::rename(dir.join(owner::KEPT), dir.join("moved-store"))?;
            std::fs::rename(dir.join("other-store"), dir.join(owner::KEPT))?;
        }
        Ok(false)
    };
    let first = owner::recover_store_with(dir, &mounted);
    let refused = "soak-store is another directory than the admitted store";
    assert_eq!(first, Err(Cut::new(refused)));
    assert_eq!(checks.get(), 5, "premise: the swap ran");
    let before = standing(dir);
    let again = owner::recover_store(dir);
    let other = format!("{KEPT_REFUSED}: the keep marker names another directory");
    assert_eq!(again, Err(Cut::new(other)));
    assert_eq!(standing(dir), before);
    let mut left = ["moved-store", owner::KEEPING, owner::KEPT, staged, RETIRING];
    left.sort_unstable();
    assert_eq!(named(dir), left);
    assert_eq!(held_at(dir, owner::KEPT), substitute);
    assert_eq!(held_at(dir, staged), replaced);
    assert_eq!(held_at(dir, "moved-store"), kept);
    assert_eq!(keep_marker(dir), marker);
    let retiring = state::read(dir, RETIRING).unwrap();
    assert_eq!(retiring, replaced.map(|(_, line)| line));
}

/// After a cut at any directory sync, recovery empties the state directory whether the superseded store remains at the kept name, remains at the staging name, or has already been removed.
#[test]
fn a_recovery_cut_while_it_retires_a_superseded_kept_store_is_ended_by_the_next_recovery_beside_no_live_store()
 {
    let mut staged = 0;
    for passed in 0..5 {
        let scratch = Scratch::new();
        let dir = scratch.path();
        let (store, kept) = (dir.join(crate::soak::STORE_DIR), dir.join(owner::KEPT));
        kept_at(dir, b"the earlier kept store");
        store_at(&store, b"the live store");
        let keeping = format!("{}{}", identity_of(&store), identity_of(&kept));
        state::publish(&scratch.anchored(), owner::KEEPING, keeping.as_bytes()).unwrap();
        assert_eq!(owner::remove_store(dir), Ok(()), "premise: {passed}");
        let recover = || owner::recover_store(dir);
        let (recovered, reached) = store_cut_behind(dir, Some(passed), recover);
        let cut = cut_step(&reached).is_some();
        assert_eq!(recovered.is_err(), cut, "{passed}");
        let left = stores(dir);
        assert_eq!(left.live, None, "{passed}");
        staged += usize::from(cut && left.staged.is_some() && left.kept.is_none());
        if cut {
            assert_eq!(owner::recover_store(dir), Ok(()), "behind cut {passed}");
        }
        let ended = Stores {
            live: None,
            staged: None,
            kept: None,
            marker: false,
        };
        assert_eq!(stores(dir), ended, "{passed}");
        assert_eq!(std::fs::read_dir(dir).unwrap().count(), 0, "{passed}");
    }
    assert_eq!(staged, 1, "one cut leaves the store at the staging name");
}

#[test]
fn a_recovery_with_the_keep_marker_s_store_at_neither_name_keeps_the_staged_store_and_both_markers()
{
    for substitute in [true, false] {
        let scratch = Scratch::new();
        let dir = scratch.path();
        let removed = dir.join("soak-store.removed");
        kept_at(dir, b"the kept store");
        store_at(&removed, b"the replaced store");
        retiring(&scratch.anchored(), &removed);
        let held = scratch.anchored();
        std::fs::rename(held.join(owner::KEPT), held.join("moved-store")).unwrap();
        if substitute {
            store_at(&dir.join(crate::soak::STORE_DIR), b"another directory");
        }
        let before = standing(dir);
        let recovered = owner::recover_store(dir);
        assert_eq!(recovered, Err(Cut::new(owner::UNINSTALLED)), "{substitute}");
        assert_eq!(standing(dir), before, "{substitute}");
    }
}

#[test]
fn a_refusal_behind_the_install_s_rename_names_a_failed_rename_back_and_a_failed_sync() {
    let (live, kept) = (crate::soak::STORE_DIR, owner::KEPT);
    let mount = "soak-store is a mount point";
    let other = "soak-store is another directory than the admitted store";
    let rows = [
        ("a mount point", mount.to_owned(), 2, kept),
        ("a mount point behind the sync", mount.to_owned(), 4, kept),
        (
            "a taken kept name",
            format!("{mount}; soak-store AlreadyExists"),
            0,
            live,
        ),
        (
            "a failed sync",
            format!("{other}; soak-store InputOutputError"),
            2,
            "moved-store",
        ),
    ];
    for (case, refused, steps, stands) in rows {
        let scratch = Scratch::new();
        let dir = scratch.path();
        kept_at(dir, b"the admitted store");
        store_at(&dir.join("other-store"), b"another directory");
        let admitted = held_at(dir, kept);
        let substitute = held_at(dir, "other-store");
        let (checks, seen) = (std::cell::Cell::new(0), std::cell::RefCell::new(Vec::new()));
        let mounted = |root: &std::fs::File| {
            // The admission hands this reader each record and the marker as well; the count is of a directory's readings.
            if !root.metadata()?.is_dir() {
                return Ok(false);
            }
            checks.set(checks.get() + 1);
            let fresh = refreshed(&seen, root)?;
            match (case, checks.get()) {
                ("a failed sync", 2) => {
                    std::fs::rename(dir.join(kept), dir.join("moved-store"))?;
                    std::fs::rename(dir.join("other-store"), dir.join(kept))?;
                    Ok(false)
                }
                ("a taken kept name", 3) => {
                    std::fs::rename(dir.join("other-store"), dir.join(kept))?;
                    Ok(fresh)
                }
                ("a mount point", 3) | ("a mount point behind the sync", 4) => Ok(fresh),
                _ => Ok(false),
            }
        };
        let script = match case {
            "a failed sync" => vec![(RecordStep::DirectorySync, Scripted::Errno(libc::EIO))],
            _ => Vec::new(),
        };
        let call = || owner::recover_store_with(dir, &mounted);
        let (done, reached) = scripted(script, Box::new(|_| {}), call);
        assert_eq!(done, Err(Cut::new(refused)), "{case}");
        assert_eq!(reached.len(), steps, "{case}");
        assert_eq!(held_at(dir, stands), admitted, "{case}");
        let line = admitted.map(|(_, line)| line);
        assert_eq!(keep_marker(dir), line, "{case}");
        if case.starts_with("a mount point") {
            let left = ["other-store", owner::KEEPING, kept];
            assert_eq!(named(dir), left, "{case}");
            assert_eq!(owner::recover_store(dir), Ok(()), "{case}");
            assert_eq!(named(dir), ["other-store", live], "{case}");
            let installed = held_at(dir, live).map(|(_, line)| line);
            assert_eq!(installed, line, "{case}");
        } else {
            assert_eq!(held_at(dir, kept), substitute, "{case}");
            let before = standing(dir);
            let again = owner::recover_store(dir);
            let unnamed = format!("{KEPT_REFUSED}: the keep marker names another directory");
            assert_eq!(again, Err(Cut::new(unnamed)), "{case}");
            assert_eq!(standing(dir), before, "{case}");
        }
    }
}

#[test]
fn a_kept_name_that_reads_as_a_mount_point_behind_the_keep_s_rename_is_refused_under_the_keep_marker()
 {
    let (live, kept) = (crate::soak::STORE_DIR, owner::KEPT);
    for (check, steps) in [(3, 7), (4, 9)] {
        let scratch = Scratch::new();
        let dir = scratch.path();
        store_at(&dir.join(live), b"the admitted store");
        let admitted = held_at(dir, live);
        let (checks, seen) = (std::cell::Cell::new(0), std::cell::RefCell::new(Vec::new()));
        let mounted = |root: &std::fs::File| {
            // The admission hands this reader each record and the marker as well; the count is of a directory's readings.
            if !root.metadata()?.is_dir() {
                return Ok(false);
            }
            checks.set(checks.get() + 1);
            let fresh = refreshed(&seen, root)?;
            Ok(checks.get() == check && fresh)
        };
        let call = || owner::keep_store_with(dir, &mounted);
        let (done, reached) = scripted(Vec::new(), Box::new(|_| {}), call);
        let refused = "soak-store.kept is a mount point";
        assert_eq!(done, Err(Cut::new(refused)), "{check}");
        assert_eq!(checks.get(), check, "the keep's mount checks: {check}");
        assert_eq!(reached.len(), steps, "{check}");
        assert_eq!(named(dir), [owner::KEEPING, kept], "{check}");
        assert_eq!(held_at(dir, kept), admitted, "{check}");
        let line = admitted.map(|(_, line)| line);
        assert_eq!(keep_marker(dir), line, "{check}");
        assert_eq!(owner::recover_store(dir), Ok(()), "{check}");
        assert_eq!(named(dir), [live], "{check}");
        let installed = held_at(dir, live).map(|(_, line)| line);
        assert_eq!(installed, line, "{check}");
    }
}

/// If a substitute takes the live name during any of the seven record steps that publish the keep marker, `keep_store` refuses the substitute. The substitute retains the live name, `moved-store` holds the original live store, and the keep marker records that store's identity.
#[test]
fn a_directory_that_takes_the_live_name_during_a_keep_is_refused_and_stays_at_the_live_name() {
    let (live, other) = (b"the live store".to_vec(), b"another directory".to_vec());
    for place in 0..=6 {
        let scratch = Scratch::new();
        let dir = scratch.path();
        store_at(&dir.join(crate::soak::STORE_DIR), &live);
        store_at(&dir.join("other-store"), &other);
        let admitted = held_at(dir, crate::soak::STORE_DIR);
        let substitute = held_at(dir, "other-store");
        let observe = substituted(dir, crate::soak::STORE_DIR, place);
        let (kept, reached) = scripted(Vec::new(), observe, || owner::keep_store(dir));
        assert_eq!(
            kept,
            Err(Cut::new(
                "soak-store is another directory than the admitted store"
            )),
            "{place}"
        );
        assert_eq!(
            reached.len(),
            7,
            "the marker's publication alone ran: {place}"
        );
        let left = ["moved-store", crate::soak::STORE_DIR, owner::KEEPING];
        assert_eq!(named(dir), left, "{place}");
        assert_eq!(held_at(dir, crate::soak::STORE_DIR), substitute, "{place}");
        assert_eq!(held_at(dir, "moved-store"), admitted, "{place}");
        assert_eq!(keep_marker(dir), admitted.map(|(_, line)| line), "{place}");
    }
}

/// A keep beside an earlier kept store, cut at any directory sync, leaves the live store's records at the live or the kept name. The recovery that follows leaves those records at the live name with no kept entry, no staged store and no marker. A keep that is tried again in place of the recovery leaves them at the kept name under the marker. Neither installs the earlier kept store.
#[test]
fn a_keep_cut_at_any_sync_beside_an_earlier_kept_store_never_lets_that_store_be_installed() {
    let (earlier, live) = (
        b"the earlier kept store".to_vec(),
        b"the live store".to_vec(),
    );
    let mut cuts = 0;
    for (passed, recovered) in (0..8).flat_map(|passed| [(passed, true), (passed, false)]) {
        let scratch = Scratch::new();
        let dir = scratch.path();
        kept_at(dir, &earlier);
        store_at(&dir.join(crate::soak::STORE_DIR), &live);
        let keep = || owner::keep_store(dir);
        let (cut, reached) = store_cut_behind(dir, Some(passed), keep);
        let failed = cut_step(&reached).is_some();
        assert_eq!(cut.is_err(), failed, "{passed}");
        cuts += usize::from(failed && recovered);
        let view = stores(dir);
        let held = [&view.live, &view.kept].contains(&&Some(live.clone()));
        assert!(held, "{passed} {view:?}");
        let ended = match recovered {
            true => {
                assert_eq!(owner::recover_store(dir), Ok(()), "{passed}");
                Stores {
                    live: Some(live.clone()),
                    staged: None,
                    kept: None,
                    marker: false,
                }
            }
            false => {
                assert_eq!(owner::keep_store(dir), Ok(()), "{passed}");
                Stores {
                    live: None,
                    staged: None,
                    kept: Some(live.clone()),
                    marker: true,
                }
            }
        };
        assert_eq!(stores(dir), ended, "{passed} {recovered}");
        let entries = if recovered { 1 } else { 2 };
        assert_eq!(std::fs::read_dir(dir).unwrap().count(), entries, "{passed}");
    }
    assert!(cuts >= 6, "{cuts} syncs of a keep were cut");
}

/// A draw's read of the marker admits the entry at the kept and at the staging name before it compares the entry's identity with the marker. An entry that is a mount point or no directory refuses the read under the entry's own name, and one whose mount state does not read refuses it as `soak-store` with the error's kind. The marker and the entry stand with no live store made. A removal's read of a leftover marker admits the kept entry the same way. With the entry read as a directory that is no mount point, the same read removes the marker, which names no directory.
#[test]
fn a_side_entry_that_is_a_mount_point_or_no_directory_refuses_the_marker_s_read_and_keeps_the_marker()
 {
    // The marker reads as no mount point, so the refusal under this reader is the side entry's, in `names`.
    let unknown = |root: &std::fs::File| match root.metadata()?.is_dir() {
        true => Err(std::io::ErrorKind::Unsupported.into()),
        false => Ok(false),
    };
    let sides = [
        (owner::KEPT, "the kept soak-store"),
        ("soak-store.removed", "the removed soak-store"),
    ];
    for (name, what) in sides {
        let scratch = Scratch::new();
        let dir = scratch.path();
        let (side, live) = (dir.join(name), dir.join(crate::soak::STORE_DIR));
        state::publish(&scratch.anchored(), RETIRING, b"7 11\n").unwrap();
        let marker = || state::read(dir, RETIRING).unwrap();
        let orphan = Some("7 11\n".to_owned());

        put(&side, b"no directory\n").unwrap();
        let cut = owner::condemned_at_draw(dir).unwrap_err();
        assert_eq!(cut.what, format!("{what} is no directory"));
        assert_eq!((marker(), live.exists()), (orphan.clone(), false), "{name}");
        std::fs::remove_file(&side).unwrap();

        private(&side);
        let mounted = mount_at(&side, true);
        let cut = owner::condemned_at_draw_with(dir, &mounted).unwrap_err();
        assert_eq!(cut.what, format!("{what} is a mount point"));
        let cut = owner::condemned_at_draw_with(dir, &unknown).unwrap_err();
        assert_eq!(cut.what, "soak-store Unsupported", "{name}");
        if name == owner::KEPT {
            let cut = remove_store_with(dir, &mounted).unwrap_err();
            assert_eq!(cut.what, "soak-store is a mount point");
        }
        assert_eq!((marker(), live.exists()), (orphan, false), "{name}");
        assert!(side.is_dir(), "{name}");

        let unmounted = mount_at(&side, false);
        assert_eq!(owner::condemned_at_draw_with(dir, &unmounted), Ok(false));
        assert_eq!((marker(), live.exists()), (None, false), "{name}");
    }
}

/// A draw's read of the marker holds the entry at the live name to the rule of the side entries. A live store that is a mount point, or whose mount state does not read, refuses the read whether or not the marker holds its identity, since a mount covers the directory the marker may name. Read as a directory that is no mount point, the live store reads as named where the marker holds its identity and as unnamed where it holds another, and the marker stands in both.
#[test]
fn a_live_store_that_is_a_mount_point_refuses_a_draw_s_read_of_the_marker() {
    // The marker reads as no mount point, so the refusal under this reader is the live store's, in `names`.
    let unknown = |root: &std::fs::File| match root.metadata()?.is_dir() {
        true => Err(std::io::ErrorKind::Unsupported.into()),
        false => Ok(false),
    };
    let scratch = Scratch::new();
    let dir = scratch.path();
    let live = dir.join(crate::soak::STORE_DIR);
    private(&live);
    let (mounted, unmounted) = (mount_at(&live, true), mount_at(&live, false));
    for (marker, named) in [("7 11\n".to_owned(), false), (identity_of(&live), true)] {
        state::publish(&scratch.anchored(), RETIRING, marker.as_bytes()).unwrap();
        let cut = owner::condemned_at_draw_with(dir, &mounted).unwrap_err();
        assert_eq!(cut.what, "soak-store is a mount point", "{named}");
        let cut = owner::condemned_at_draw_with(dir, &unknown).unwrap_err();
        assert_eq!(cut.what, "soak-store Unsupported", "{named}");
        let read = owner::condemned_at_draw_with(dir, &unmounted);
        assert_eq!(read, Ok(named));
        assert_eq!(state::read(dir, RETIRING).unwrap(), Some(marker), "{named}");
    }
}

/// A file bound over the retirement marker covers the line that a removal published, so a draw's read hands the opened marker to the mount reader ahead of the marker's line. Under a reader that reads the marker as a mount point the read returns `the retirement marker is a mount point`, and under one that fails for the marker it returns `soak-store Unsupported`. Both hold beside a live store of another identity than the line's, which the line alone reads as unnamed, and with no store, where the line alone has the read remove the marker. Both hold as well for a marker whose text is no identity line: the mount reading comes ahead of the text's, so the refusal is the mount's and not the text's. Each refusal leaves every entry as it stood, with no store at the live name where none stood. Under a reader that reads no entry as a mount point, the same read of the same directory returns what the marker's text alone gives: `Ok(false)`, or the text's refusal.
#[test]
fn a_draw_s_read_refuses_a_retirement_marker_that_is_a_mount_point_and_changes_no_entry() {
    use std::os::unix::fs::MetadataExt;
    let text = Cut::new("the retirement marker is not one identity line");
    let markers = [("7 11\n", Ok(false)), ("no identity line", Err(text))];
    let rows = [(true, 0), (true, 1), (false, 0), (false, 1)];
    for (stored, at) in rows {
        let (line, unmounted) = &markers[at];
        let scratch = Scratch::new();
        let dir = scratch.path();
        if stored {
            store_at(&dir.join(crate::soak::STORE_DIR), b"the live store");
        }
        state::publish(&scratch.anchored(), RETIRING, line.as_bytes()).unwrap();
        let marker = dir.join(RETIRING);
        let inode = std::fs::metadata(&marker).unwrap().ino();
        let unread = |entry: &std::fs::File| match entry.metadata()?.ino() == inode {
            true => Err(std::io::ErrorKind::Unsupported.into()),
            false => Ok(false),
        };
        let row = format!("a store {stored}, the marker {line:?}");
        let before = standing(dir);
        let read = owner::condemned_at_draw_with(dir, &mount_at(&marker, true));
        let refused = Cut::new("the retirement marker is a mount point");
        assert_eq!(read, Err(refused), "mounted, {row}");
        assert_eq!(standing(dir), before, "mounted, {row}");
        let read = owner::condemned_at_draw_with(dir, &unread);
        let refused = Cut::new("soak-store Unsupported");
        assert_eq!(read, Err(refused), "unread, {row}");
        assert_eq!(standing(dir), before, "unread, {row}");
        let read = owner::condemned_at_draw_with(dir, &mount_at(&marker, false));
        assert_eq!(&read, unmounted, "no mount, {row}");
    }
}

/// A removal beside a retirement marker that names the live store, with no store at the staging name, leaves that marker in place until the store has left the live name. At every record step of a removal cut at any directory sync, and behind the removal, the store reads condemned or stands at the live name no longer.
#[test]
fn a_removal_cut_at_any_sync_keeps_the_marker_that_names_the_live_store_while_it_stands() {
    let sync = RecordStep::DirectorySync;
    let mut cuts = 0;
    for passed in 0..8 {
        let scratch = Scratch::new();
        let dir = scratch.path();
        let store = dir.join(crate::soak::STORE_DIR);
        store_at(&store, b"the condemned store");
        retiring(&scratch.anchored(), &store);
        assert_eq!(owner::condemned(dir), Ok(true));
        let mut script = vec![(sync, Scripted::Pass); passed];
        script.push((sync, Scripted::Errno(libc::EIO)));
        let views = std::rc::Rc::new(std::cell::RefCell::new(Vec::new()));
        let (seen, root, live) = (views.clone(), dir.to_path_buf(), store.clone());
        let marked = move || !live.exists() || owner::condemned(&root) == Ok(true);
        let observed = marked.clone();
        let observe = move |_| seen.borrow_mut().push(observed());
        let remove = || owner::remove_store(dir);
        let (removed, reached) = scripted(script, Box::new(observe), remove);
        let failed = |(_, outcome): &(RecordStep, Option<Scripted>)| {
            matches!(outcome, Some(Scripted::Errno(_)))
        };
        let cut = reached.iter().any(failed);
        assert_eq!(removed.is_err(), cut, "{passed}");
        cuts += usize::from(cut);
        let views = views.take();
        assert_eq!(views.len(), reached.len());
        for (held, step) in views.iter().zip(&reached) {
            assert!(held, "{passed}: unmarked at {step:?} of {reached:?}");
        }
        assert!(marked(), "{passed}: unmarked behind the removal");
        assert_eq!(owner::remove_store(dir), Ok(()), "{passed}");
        assert_eq!(std::fs::read_dir(dir).unwrap().count(), 0, "{passed}");
    }
    assert!(cuts >= 4, "{cuts} syncs of a removal were cut");
}

/// A recovery that finds the keep marker with no entry at the kept name removes the keep marker and leaves a retirement marker that names the live store, so that store still reads condemned.
#[test]
fn a_recovery_with_no_kept_entry_leaves_the_retirement_marker_that_names_the_live_store() {
    let scratch = Scratch::new();
    let dir = scratch.path();
    let store = dir.join(crate::soak::STORE_DIR);
    store_at(&store, b"the condemned store");
    state::publish(
        &scratch.anchored(),
        owner::KEEPING,
        identity_of(&store).as_bytes(),
    )
    .unwrap();
    retiring(&scratch.anchored(), &store);
    assert_eq!(owner::recover_store(dir), Ok(()));
    assert_eq!(keep_marker(dir), None);
    assert_eq!(owner::condemned(dir), Ok(true));
    assert_eq!(
        state::read(dir, RETIRING).unwrap(),
        Some(identity_of(&store))
    );
}

#[test]
fn a_retirement_marker_that_is_not_one_identity_line_is_a_cut_for_each_of_its_readers() {
    let refused = Cut::new("the retirement marker is not one identity line");
    let scratch = Scratch::new();
    let dir = scratch.path();
    let store = dir.join(crate::soak::STORE_DIR);
    store_at(&store, b"the condemned store");
    let line = identity_of(&store);
    let short = line.strip_suffix('\n').expect("an identity line's newline");
    let (inode, born) = short
        .split_once(' ')
        .expect("an identity line's two fields");
    let markers = [
        ("no newline", short.to_owned()),
        ("a second line", format!("{line}{line}")),
        ("a line of another store behind it", format!("{line}1 2\n")),
        ("an empty line behind it", format!("{line}\n")),
        ("a third field", format!("{short} 3\n")),
        ("two spaces", format!("{inode}  {born}\n")),
        ("a space ahead of the newline", format!("{short} \n")),
        ("one field", format!("{inode}\n")),
        ("a leading zero", format!("0{inode} {born}\n")),
        ("a sign", format!("+{inode} {born}\n")),
        ("a letter in the birth time", format!("{inode} {born}x\n")),
        (
            "an inode number above u64",
            format!("18446744073709551616 {born}\n"),
        ),
        ("a carriage return", format!("{short}\r\n")),
        ("no text", String::new()),
    ];
    type Read = fn(&std::path::Path) -> Result<bool, Cut>;
    let reads: [(&str, Read); 3] = [
        ("the read-only check", owner::condemned),
        ("the draw's read", owner::condemned_at_draw),
        ("the named draw's read", owner::condemned_at_named_draw),
    ];
    let bare = Scratch::new();
    for (row, marker) in &markers {
        state::publish(&scratch.anchored(), RETIRING, marker.as_bytes()).unwrap();
        for (reader, read) in reads {
            assert_eq!(read(dir), Err(refused.clone()), "{row}: {reader}");
        }
        assert_eq!(owner::remove_store(dir), Err(refused.clone()), "{row}");
        let stands = state::read(dir, RETIRING).unwrap();
        assert_eq!(stands.as_deref(), Some(marker.as_str()), "{row}");
        assert_eq!(identity_of(&store), line, "{row}: the store stands");

        state::publish(&bare.anchored(), RETIRING, marker.as_bytes()).unwrap();
        let read = owner::condemned_at_draw(bare.path());
        assert_eq!(
            read,
            Err(refused.clone()),
            "{row}: no store at the live name"
        );
        let kept = state::read(bare.path(), RETIRING).unwrap();
        assert_eq!(
            kept.as_deref(),
            Some(marker.as_str()),
            "{row}: the marker stays"
        );
    }

    state::publish(&scratch.anchored(), RETIRING, line.as_bytes()).unwrap();
    assert_eq!(owner::condemned_at_draw(dir), Ok(true), "the whole line");
    assert_eq!(owner::remove_store(dir), Ok(()));
    assert_eq!(std::fs::read_dir(dir).unwrap().count(), 0);
}

/// While a retirement marker names the live store, the removal of a kept store and a keep are refused with every entry of the state directory as it stood, so the one retirement marker keeps naming the live store.
#[test]
fn a_kept_store_is_not_retired_and_no_store_is_kept_while_the_marker_names_the_live_store() {
    type Taken = fn(&std::path::Path) -> Result<(), Cut>;
    let takers: [(&str, Taken); 2] = [
        ("a removal of the kept store", owner::remove_kept_store),
        ("a keep", owner::keep_store),
    ];
    for (taker, take) in takers {
        let scratch = Scratch::new();
        let dir = scratch.path();
        let store = dir.join(crate::soak::STORE_DIR);
        kept_at(dir, b"the kept store");
        store_at(&store, b"the condemned store");
        retiring(&scratch.anchored(), &store);
        let before = standing(dir);
        let cut = take(dir).unwrap_err();
        let named = "the retirement marker names the soak-store";
        assert!(cut.what.starts_with(named), "{taker}: {cut:?}");
        assert_eq!(standing(dir), before, "{taker}");
        assert_eq!(owner::condemned(dir), Ok(true), "{taker}");
    }
}

/// A settlement that is cut at a directory sync has published its retirement marker for the kept store, or has ended. The recovery that follows ends that retirement: the kept store is removed and is never installed, the records of a store drawn since the keep stand at the live name, and no marker and no other entry stays, with a live store present and with none.
#[test]
fn a_settlement_cut_at_any_sync_is_ended_by_the_next_recovery_which_never_installs_the_kept_store()
{
    let (kept, drawn) = (
        b"the kept store".to_vec(),
        b"the store drawn since".to_vec(),
    );
    let (mut cuts, mut recut) = (0, 0);
    for (passed, present) in (0..8).flat_map(|passed| [(passed, true), (passed, false)]) {
        let scratch = Scratch::new();
        let dir = scratch.path();
        kept_at(dir, &kept);
        if present {
            store_at(&dir.join(crate::soak::STORE_DIR), &drawn);
        }
        let settle = || owner::settle_store(dir, true);
        let (cut, reached) = store_cut_behind(dir, Some(passed), settle);
        let failed = cut_step(&reached).is_some();
        assert_eq!(cut.is_err(), failed, "{passed} {present}");
        cuts += usize::from(failed);
        let at = format!("{passed} {present} {:?}", stores(dir));
        if passed == 0 && present {
            // The marker names the kept store, so a removal of the live store, which would publish the one
            // marker for the live store, is refused with every entry as it stood.
            let before = standing(dir);
            let refused = owner::remove_store(dir).unwrap_err();
            let named = "the retirement marker names the kept soak-store";
            assert!(refused.what.starts_with(named), "{refused:?}");
            assert_eq!(standing(dir), before, "{at}");
        }
        // The recovery is cut at each of its own directory syncs in turn, by the cut's index over the rows, and
        // a recovery behind it ends the retirement; at no step of either does the kept store stand at the live
        // name.
        let recover = || owner::recover_store(dir);
        let (recovered, steps) = store_cut_behind(dir, Some(passed % 4), recover);
        recut += usize::from(cut_step(&steps).is_some());
        for (_, _, view) in &steps {
            assert_ne!(view.live.as_ref(), Some(&kept), "{at}: {view:?}");
        }
        if recovered.is_err() {
            assert_eq!(
                owner::recover_store(dir),
                Ok(()),
                "{at}: behind a cut recovery"
            );
        }
        let ended = Stores {
            live: present.then(|| drawn.clone()),
            staged: None,
            kept: None,
            marker: false,
        };
        assert_eq!(stores(dir), ended, "{at}");
        assert_eq!(state::read(dir, RETIRING).unwrap(), None, "{at}");
        let entries = std::fs::read_dir(dir).unwrap().count();
        assert_eq!(entries, usize::from(present), "{at}");
    }
    assert!(cuts >= 10, "{cuts} syncs of a settlement were cut");
    assert!(recut >= 6, "{recut} syncs of a recovery were cut");
}

/// A recovery that finds a superseded kept store beside a retirement marker that names the live store leaves every entry as it stands and returns `Ok`, so a tenure begins and its zeroing ends the live store's removal. The recovery behind that removal retires the superseded store and removes the keep marker.
#[test]
fn a_recovery_beside_a_condemned_live_store_leaves_a_superseded_kept_store_to_the_recovery_behind_the_removal()
 {
    let scratch = Scratch::new();
    let dir = scratch.path();
    let (store, kept) = (dir.join(crate::soak::STORE_DIR), dir.join(owner::KEPT));
    kept_at(dir, b"the earlier kept store");
    store_at(&store, b"the condemned store");
    let keeping = format!("{}{}", identity_of(&store), identity_of(&kept));
    state::publish(&scratch.anchored(), owner::KEEPING, keeping.as_bytes()).unwrap();
    retiring(&scratch.anchored(), &store);
    let before = standing(dir);
    assert_eq!(owner::recover_store(dir), Ok(()));
    assert_eq!(standing(dir), before, "every entry stands");
    assert_eq!(owner::condemned(dir), Ok(true));
    assert_eq!(owner::recover_store(dir), Ok(()), "a second recovery");
    assert_eq!(standing(dir), before, "every entry stands");

    assert_eq!(owner::remove_store(dir), Ok(()), "the marked removal");
    assert_eq!(owner::recover_store(dir), Ok(()));
    let ended = Stores {
        live: None,
        staged: None,
        kept: None,
        marker: false,
    };
    assert_eq!(stores(dir), ended);
    assert_eq!(std::fs::read_dir(dir).unwrap().count(), 0);
}

/// If a substitute takes the destination during the post-rename `DirectorySync`, recovery and keep return a `Cut` naming that destination. The keep marker still identifies the admitted store at `moved-store`. Only recovery beside a live store leaves the replaced store at `soak-store.removed` with its record in `RETIRING`. A subsequent recovery refuses the substitute at `soak-store.kept` and preserves the directory state.
#[test]
fn a_directory_that_takes_the_destination_at_the_sync_behind_a_rename_is_refused_behind_that_sync()
{
    let (live, kept, staged) = (crate::soak::STORE_DIR, owner::KEPT, "soak-store.removed");
    let rows = [
        ("a recovery beside a live store", 10, 13),
        ("a recovery beside no live store", 1, 4),
        ("a keep", 8, 9),
    ];
    for (case, place, steps) in rows {
        let recovery = case != "a keep";
        let scratch = Scratch::new();
        let dir = scratch.path();
        let (from, to) = if recovery { (kept, live) } else { (live, kept) };
        match recovery {
            true => kept_at(dir, b"the admitted store"),
            false => store_at(&dir.join(live), b"the admitted store"),
        }
        if case == "a recovery beside a live store" {
            store_at(&dir.join(live), b"the replaced store");
        }
        store_at(&dir.join("other-store"), b"another directory");
        let admitted = held_at(dir, from);
        let replaced = held_at(dir, live).filter(|_| recovery);
        let substitute = held_at(dir, "other-store");
        let opened = std::rc::Rc::new(std::cell::RefCell::new(Vec::new()));
        let (state, notes) = (dir.to_path_buf(), opened.clone());
        let (mut swap, mut at) = (substituted(dir, to, place), 0);
        let observe = Box::new(move |step| {
            if at + 1 == place || at == place {
                let on = super::device_tests::descriptors_on(&state);
                notes.borrow_mut().push(on);
            }
            at += 1;
            swap(step);
        });
        let call = || match recovery {
            true => owner::recover_store(dir),
            false => owner::keep_store(dir),
        };
        let (done, reached) = scripted(Vec::new(), observe, call);
        let swapped = reached.get(place).map(|(step, _)| *step);
        let sync = Some(RecordStep::DirectorySync);
        assert_eq!(swapped, sync, "premise: the swap's step: {case}");
        let opened = opened.take();
        let [ahead, held] = &opened[..] else {
            panic!("the observer read {} steps: {case}", opened.len());
        };
        let added = held.iter().filter(|number| !ahead.contains(number));
        assert_eq!(
            added.count(),
            1,
            "the descriptors the sync's open added on the state directory: {case}"
        );
        let refused = format!("{to} is another directory than the admitted store");
        assert_eq!(done, Err(Cut::new(refused)), "{case}");
        assert_eq!(reached.len(), steps, "{case}");
        let mut left = vec!["moved-store", owner::KEEPING, kept];
        if replaced.is_some() {
            left.extend([staged, RETIRING]);
        }
        left.sort_unstable();
        assert_eq!(named(dir), left, "{case}");
        assert_eq!(held_at(dir, kept), substitute, "{case}");
        assert_eq!(held_at(dir, "moved-store"), admitted, "{case}");
        let line = admitted.map(|(_, line)| line);
        assert_eq!(keep_marker(dir), line, "{case}");
        if let Some(replaced) = replaced {
            assert_eq!(held_at(dir, staged), Some(replaced.clone()), "{case}");
            let retiring = state::read(dir, RETIRING).unwrap();
            assert_eq!(retiring, Some(replaced.1), "{case}");
        }
        let before = standing(dir);
        let again = owner::recover_store(dir);
        let other = format!("{KEPT_REFUSED}: the keep marker names another directory");
        assert_eq!(again, Err(Cut::new(other)), "{case}");
        assert_eq!(standing(dir), before, "{case}");
    }
}

/// A recovery that resumes an install checks the live name again behind its first directory sync. With a substitute at the live name at that sync, it renames the substitute to the kept name and returns a `Cut`. The replaced store keeps its records at `soak-store.removed` under `RETIRING`, and the keep marker identifies the installed store at `moved-store`.
#[test]
fn a_directory_that_takes_the_live_name_at_the_first_sync_of_a_recovery_that_resumes_an_install_is_refused()
 {
    let (live, kept, staged) = (crate::soak::STORE_DIR, owner::KEPT, "soak-store.removed");
    let scratch = Scratch::new();
    let dir = scratch.path();
    kept_at(dir, b"the installed store");
    store_at(&dir.join(live), b"the replaced store");
    let (installed, replaced) = (held_at(dir, kept), held_at(dir, live));
    let (cut, _) = store_cut_behind(dir, Some(2), || owner::recover_store(dir));
    assert!(cut.is_err(), "premise: the sync behind the install failed");
    let stands = (held_at(dir, live), held_at(dir, staged), held_at(dir, kept));
    let resumable = (installed.clone(), replaced.clone(), None);
    assert_eq!(stands, resumable, "premise: an install to resume");
    store_at(&dir.join("other-store"), b"another directory");
    let substitute = held_at(dir, "other-store");

    let observe = substituted(dir, live, 1);
    let (recovered, reached) = scripted(Vec::new(), observe, || owner::recover_store(dir));
    let records = held_at(dir, staged);
    assert_eq!(records, replaced, "the replaced store's records");
    let refused = "soak-store is another directory than the admitted store";
    assert_eq!(recovered, Err(Cut::new(refused)));
    let steps: Vec<_> = reached.iter().map(|(step, _)| *step).collect();
    let sync = [RecordStep::DirectoryOpen, RecordStep::DirectorySync];
    assert_eq!(
        steps,
        [sync, sync].concat(),
        "the swap's sync, then the sync behind the rename back"
    );
    let mut left = ["moved-store", owner::KEEPING, kept, staged, RETIRING];
    left.sort_unstable();
    assert_eq!(named(dir), left);
    let retiring = state::read(dir, RETIRING).unwrap();
    assert_eq!(retiring, replaced.map(|(_, line)| line));
    assert_eq!(held_at(dir, kept), substitute);
    assert_eq!(held_at(dir, "moved-store"), installed);
    assert_eq!(keep_marker(dir), installed.map(|(_, line)| line));
    let before = standing(dir);
    let again = owner::recover_store(dir);
    let other = format!("{KEPT_REFUSED}: the keep marker names another directory");
    assert_eq!(again, Err(Cut::new(other)));
    assert_eq!(standing(dir), before);
}

/// The mount reader substitutes `other-store` at `name` on call `swap` and restores both entries on call `swap + 1`. It returns `Ok(false)` on success and propagates rename errors.
fn swapped_for_one_check<'a>(
    dir: &'a std::path::Path,
    name: &'static str,
    swap: usize,
    checks: &'a std::cell::Cell<usize>,
) -> impl Fn(&std::fs::File) -> std::io::Result<bool> + 'a {
    move |root| {
        // The admission hands this reader each record and the marker as well; the count is of a directory's readings.
        if !root.metadata()?.is_dir() {
            return Ok(false);
        }
        checks.set(checks.get() + 1);
        let (at, aside, other) = (
            dir.join(name),
            dir.join("moved-store"),
            dir.join("other-store"),
        );
        if checks.get() == swap {
            std::fs::rename(&at, &aside)?;
            std::fs::rename(&other, &at)?;
        } else if checks.get() == swap + 1 {
            std::fs::rename(&at, &other)?;
            std::fs::rename(&aside, &at)?;
        }
        Ok(false)
    }
}

#[test]
fn a_recovery_retires_a_kept_store_the_retirement_marker_names_though_a_substitute_holds_its_name_for_one_check()
 {
    let drawn = b"the store drawn since".to_vec();
    let scratch = Scratch::new();
    let dir = scratch.path();
    let (store, kept) = (dir.join(crate::soak::STORE_DIR), dir.join(owner::KEPT));
    kept_at(dir, b"the condemned kept store");
    store_at(&store, &drawn);
    retiring(&scratch.anchored(), &kept);
    store_at(&dir.join("other-store"), b"another directory");
    let substitute = held_at(dir, "other-store");
    let checks = std::cell::Cell::new(0);
    let mounted = swapped_for_one_check(dir, owner::KEPT, 2, &checks);
    let recovered = owner::recover_store_with(dir, &mounted);
    assert!(checks.get() >= 3, "premise: both swaps ran");
    let ended = Stores {
        live: Some(drawn),
        staged: None,
        kept: None,
        marker: false,
    };
    assert_eq!(stores(dir), ended);
    assert_eq!(recovered, Ok(()));
    assert_eq!(state::read(dir, RETIRING).unwrap(), None);
    assert_eq!(named(dir), ["other-store", crate::soak::STORE_DIR]);
    assert_eq!(held_at(dir, "other-store"), substitute);
}

#[test]
fn a_live_store_the_retirement_marker_names_reads_condemned_though_a_substitute_takes_its_name_behind_its_admission()
 {
    let live = crate::soak::STORE_DIR;
    for recovery in [true, false] {
        let scratch = Scratch::new();
        let dir = scratch.path();
        let (store, kept) = (dir.join(live), dir.join(owner::KEPT));
        if recovery {
            kept_at(dir, b"the earlier kept store");
        }
        store_at(&store, b"the condemned store");
        if recovery {
            let keeping = format!("{}{}", identity_of(&store), identity_of(&kept));
            state::publish(&scratch.anchored(), owner::KEEPING, keeping.as_bytes()).unwrap();
        }
        retiring(&scratch.anchored(), &store);
        let (marked, keeping) = (held_at(dir, live), keep_marker(dir));
        let earlier = held_at(dir, owner::KEPT);
        store_at(&dir.join("other-store"), b"another directory");
        let checks = std::cell::Cell::new(0);
        let swap = if recovery { 2 } else { 1 };
        let mounted = swapped_for_one_check(dir, live, swap, &checks);
        let done = match recovery {
            true => owner::recover_store_with(dir, &mounted),
            false => owner::keep_store_with(dir, &mounted),
        };
        assert!(checks.get() >= swap, "premise: the swap ran: {recovery}");
        let line = marked.map(|(_, line)| line);
        let retiring = state::read(dir, RETIRING).unwrap();
        assert_eq!(retiring, line, "the marker's line: {recovery}");
        assert_eq!(keep_marker(dir), keeping, "{recovery}");
        assert_eq!(held_at(dir, owner::KEPT), earlier, "{recovery}");
        let named = "the retirement marker names the soak-store, which stays at its name until that removal ends";
        let wanted = match recovery {
            true => Ok(()),
            false => Err(Cut::new(named)),
        };
        assert_eq!(done, wanted, "{recovery}");
    }
}

#[test]
fn a_recovery_with_no_kept_entry_leaves_the_retirement_marker_of_the_admitted_live_store_though_a_substitute_takes_its_name_behind_its_admission()
 {
    let live = crate::soak::STORE_DIR;
    for condemned in [true, false] {
        let scratch = Scratch::new();
        let dir = scratch.path();
        let store = dir.join(live);
        store_at(&store, b"the installed store");
        state::publish(
            &scratch.anchored(),
            owner::KEEPING,
            identity_of(&store).as_bytes(),
        )
        .unwrap();
        match condemned {
            true => retiring(&scratch.anchored(), &store),
            false => state::publish(&scratch.anchored(), RETIRING, b"7 11\n").unwrap(),
        }
        store_at(&dir.join("other-store"), b"another directory");
        let admitted = held_at(dir, live).expect("the live store's records");
        let substitute = held_at(dir, "other-store").expect("the substitute's records");
        assert_ne!(admitted.1, "7 11\n", "premise: {condemned}");
        let checks = std::cell::Cell::new(0);
        let mounted = swapped_for_one_check(dir, live, 1, &checks);
        let recovered = owner::recover_store_with(dir, &mounted);
        assert!(checks.get() >= 1, "premise: the swap ran: {condemned}");
        let wanted = condemned.then(|| admitted.1.clone());
        let retiring = state::read(dir, RETIRING).unwrap();
        assert_eq!(retiring, wanted, "the marker's line: {condemned}");
        assert_eq!(recovered, Ok(()), "{condemned}");
        assert_eq!(keep_marker(dir), None, "{condemned}");
        let names = named(dir);
        let held: Vec<_> = names.iter().filter_map(|name| held_at(dir, name)).collect();
        assert!(held.contains(&admitted), "the store's records: {condemned}");
        assert!(held.contains(&substitute), "the substitute: {condemned}");
    }
}

/// At the first directory mount check, a substitute takes the path of the store `RETIRING` identifies and holds it until removal returns. The admitted store's identity must still cause removal of the other store to fail, preserving both stores and both markers.
#[test]
fn a_removal_beside_a_store_the_retirement_marker_names_is_refused_though_a_substitute_takes_that_store_s_name_behind_its_admission()
 {
    let (live, kept) = (crate::soak::STORE_DIR, owner::KEPT);
    let rows = [
        (
            "the live store's removal",
            kept,
            "the retirement marker names the kept soak-store, and the soak-store stands until that removal ends",
        ),
        (
            "the kept store's removal",
            live,
            "the retirement marker names the soak-store, and the kept soak-store stands until that removal ends",
        ),
    ];
    for (case, marked, refused) in rows {
        let scratch = Scratch::new();
        let dir = scratch.path();
        kept_at(dir, b"the kept store");
        store_at(&dir.join(live), b"the live store");
        retiring(&scratch.anchored(), &dir.join(marked));
        store_at(&dir.join("other-store"), b"another directory");
        let stores = (held_at(dir, live), held_at(dir, kept));
        let (line, keeping) = (identity_of(&dir.join(marked)), keep_marker(dir));
        let substitute = held_at(dir, "other-store");
        let checks = std::cell::Cell::new(0);
        let mounted = |root: &std::fs::File| {
            if !root.metadata()?.is_dir() {
                return Ok(false);
            }
            checks.set(checks.get() + 1);
            if checks.get() == 1 {
                std::fs::rename(dir.join(marked), dir.join("moved-store"))?;
                std::fs::rename(dir.join("other-store"), dir.join(marked))?;
            }
            Ok(false)
        };
        let removed = match marked == kept {
            true => remove_store_with(dir, &mounted),
            false => owner::remove_kept_store_with(dir, &mounted),
        };
        assert!(checks.get() >= 2, "premise: the swap ran: {case}");
        assert_eq!(
            held_at(dir, marked),
            substitute,
            "premise: the substitute holds the marked name as the removal returns: {case}"
        );
        std::fs::rename(dir.join(marked), dir.join("other-store")).unwrap();
        std::fs::rename(dir.join("moved-store"), dir.join(marked)).unwrap();
        let retiring = state::read(dir, RETIRING).unwrap();
        assert_eq!(retiring, Some(line), "the marker's line: {case}");
        assert_eq!((held_at(dir, live), held_at(dir, kept)), stores, "{case}");
        assert_eq!(keep_marker(dir), keeping, "{case}");
        assert_eq!(held_at(dir, "other-store"), substitute, "{case}");
        assert_eq!(removed, Err(Cut::new(refused)), "{case}");
    }
}

#[test]
fn a_keep_marker_that_is_not_one_identity_line_or_two_is_a_cut_for_each_of_its_readers() {
    let refused = Cut::new(format!("{KEPT_REFUSED}: {}", owner::KEEPING_REFUSED));
    let scratch = Scratch::new();
    let dir = scratch.path();
    let (store, kept) = (dir.join(crate::soak::STORE_DIR), dir.join(owner::KEPT));
    kept_at(dir, b"the kept store");
    store_at(&store, b"the live store");
    let line = identity_of(&kept);
    let short = line.strip_suffix('\n').expect("an identity line's newline");
    let markers = [
        ("a malformed first line", format!("x\n{line}")),
        ("an empty first line", format!("\n{line}")),
        ("no newline", short.to_owned()),
        ("a third line", format!("{line}1 2\n3 4\n")),
        ("an empty second line", format!("{line}\n")),
        ("a second line with no newline", format!("{line}1 2")),
        ("a third field in the second line", format!("{line}1 2 3\n")),
        ("a leading zero in the second line", format!("{line}01 2\n")),
        ("a carriage return", format!("{short}\r\n")),
        ("no text", String::new()),
    ];
    type Taken = fn(&std::path::Path) -> Result<(), Cut>;
    let takers: [(&str, Taken); 3] = [
        ("a recovery", owner::recover_store),
        ("a keep", owner::keep_store),
        ("a removal", owner::remove_kept_store),
    ];
    for (row, marker) in &markers {
        state::publish(&scratch.anchored(), owner::KEEPING, marker.as_bytes()).unwrap();
        let before = standing(dir);
        for (taker, take) in takers {
            assert_eq!(take(dir), Err(refused.clone()), "{row}: {taker}");
            assert_eq!(standing(dir), before, "{row}: {taker}");
        }
    }
    let kept_stands = |stores: &[String]| stores.iter().any(|name| name == owner::KEPT);
    let stores = named(&scratch.anchored());
    assert!(kept_stands(&stores), "premise: the kept store: {stores:?}");
    let live = held_at(&scratch.anchored(), crate::soak::STORE_DIR);
    assert!(live.is_some(), "premise: the live store ahead of the reset");
    renew(&scratch, &kept, false);
    let behind = held_at(&scratch.anchored(), crate::soak::STORE_DIR);
    assert_eq!(behind, live, "the live store's watermark and identity");
    let stores = named(&scratch.anchored());
    assert!(
        !kept_stands(&stores),
        "the kept store in the held directory behind its reset: {stores:?}"
    );
    state::publish(
        &scratch.anchored(),
        owner::KEEPING,
        format!("x\n{line}").as_bytes(),
    )
    .unwrap();
    let before = standing(dir);
    assert_eq!(owner::recover_store(dir), Err(refused), "no kept store");
    assert_eq!(standing(dir), before, "no kept store");

    state::publish(
        &scratch.anchored(),
        owner::KEEPING,
        format!("{line}1 2\n").as_bytes(),
    )
    .unwrap();
    assert_eq!(owner::recover_store(dir), Ok(()), "two identity lines");
    assert_eq!(keep_marker(dir), None);
}

/// The usage text states the helper pool's wait as the tenures of this harness hold it: the 60 seconds bound one receive of a terminal, and one poll of the owner makes as many receives as the adoption bound of a cold and of a warm plan.
#[test]
fn the_usage_text_states_the_helper_wait_for_one_receive_and_the_receives_of_one_owner_poll() {
    let usage = super::inputs::USAGE;
    for warm in [false, true] {
        let (_, config, _) = shape().plan(warm).unwrap();
        let adopt = config.volume().recovery.adopt;
        let stated = format!(
            "waits up to 60 seconds at each receive of a running job's terminal,\nand one poll of the owner makes up to {adopt} such receives back to back, the tenure's adoption bound,"
        );
        assert!(usage.contains(&stated), "{stated}");
    }
    assert!(!usage.contains("at each poll of the owner, up to 60 seconds"));
    assert!(usage.contains("shipped build's receive returns at once"));
}

#[test]
fn a_get_submits_commands_ahead_only_under_a_record_with_a_read_ahead() {
    use crate::storage::device::sim::Captured as Seen;
    let cap = u64::from(crate::storage::MAX_READ_AHEAD);
    for ahead in [0u64, 2, 4].into_iter().filter(|&ahead| ahead <= cap) {
        let text = format!(
            r#"{{"read_ops":2,"read_commands":6,"read_ahead":{ahead},"buffer_bytes":16384,"table_depth":12,"metadata_commands":1}}"#
        );
        let tuned = Shape {
            record: Some(super::shape::Record::parse(text.as_bytes()).unwrap()),
            ..shape()
        };
        let scratch = Scratch::new();
        let arena = tuned.arena(TestPlatform::heap(4096));
        let mut rig = Sim::shaped(&arena, &tuned);
        let storages = Storages::default();
        let (record, tenure) = open(&mut rig, scratch.path(), &tuned, &storages, &mut || Ok(()));
        let mut tenure = tenure.unwrap_or_else(|| panic!("{record:?}"));
        let fill = [request(Op::Fill, 1)];
        let acked = together(&mut rig, scratch.path(), &mut tenure, (&tuned, &fill));
        assert_eq!(acked, [Outcome::Acked]);
        let control = rig.control().unwrap().clone();
        let mut ops = Local::new(&mut rig, &mut tenure, SEED, &tuned.classes).unwrap();
        let before = ops.report();
        control.clear_capture();
        assert_eq!(ops.start(0, request(Op::Get, 1)), None);
        assert_eq!(ops.report().reads_ahead, ahead, "ahead of the first poll");
        let mut ended = Vec::new();
        let mut polls = 0;
        while ahead == 0 && ops.report().validated_bytes == before.validated_bytes {
            ops.poll();
            let submitted = ops.report().reads_submitted - before.reads_submitted;
            assert_eq!(submitted, 1, "up to the first chunk, at poll {polls}");
            ops.settle(&mut ended);
            polls += 1;
            assert!(polls < 65536, "no chunk was validated");
        }
        assert_eq!(polls > 0, ahead == 0);
        for _ in 0..65536 {
            if ops.in_flight() == 0 {
                break;
            }
            ops.step(&mut ended);
        }
        assert_eq!(ended, [(0, Outcome::Hit)]);
        let capture = control.capture();
        assert!(!capture.overflow);
        let (mut outstanding, mut most) = (std::collections::HashSet::new(), 0);
        for event in &capture.events {
            match *event {
                Seen::Submitted {
                    token,
                    operation: Operation::Read,
                    ..
                } => outstanding.insert(token),
                Seen::Delivered { token, .. } => outstanding.remove(&token),
                Seen::Submitted { .. } => false,
            };
            most = most.max(outstanding.len());
        }
        let whole = usize::try_from(1 + ahead).unwrap();
        assert_eq!(most, whole, "the get's read commands on the device at once");
        drop(ops);
        let get = [request(Op::Get, 1)];
        let hit = together(&mut rig, scratch.path(), &mut tenure, (&tuned, &get));
        assert_eq!(hit, [Outcome::Hit]);
        let submitted = tenure.volume().report().reads_ahead;
        assert_eq!(
            submitted >= 2 * ahead,
            submitted > 0 || ahead == 0,
            "{submitted}"
        );
        assert_eq!(submitted == 0, ahead == 0, "{submitted}");
        let short = [request(Op::Fill, 0)];
        let acked = together(&mut rig, scratch.path(), &mut tenure, (&tuned, &short));
        assert_eq!(acked, [Outcome::Acked]);
        let get = [request(Op::Get, 0)];
        let hit = together(&mut rig, scratch.path(), &mut tenure, (&tuned, &get));
        assert_eq!(hit, [Outcome::Hit]);
        assert_eq!(tenure.volume().report().reads_ahead, submitted);
        stop(&mut rig, tenure).unwrap();
    }
}

/// The first get occupies all three read commands: one for its current read and two for read-ahead. The second get waits, then submits read-ahead commands after the first get finishes.
#[test]
fn a_reading_whose_grants_merged_at_its_get_reads_ahead_behind_later_deliveries() {
    let text = r#"{"read_ops":2,"read_commands":3,"read_ahead":2,"buffer_bytes":16384,"table_depth":8,"metadata_commands":1}"#;
    let mut tuned = Shape {
        record: Some(super::shape::Record::parse(text.as_bytes()).unwrap()),
        ..shape()
    };
    tuned.classes.push(Class {
        metadata: 256,
        body: 1_000_000,
    });
    let long = |op| Request {
        op,
        key: 2,
        version: 1,
        class: 2,
    };
    let scratch = Scratch::new();
    let arena = tuned.arena(TestPlatform::heap(4096));
    let mut rig = Sim::shaped(&arena, &tuned);
    let storages = Storages::default();
    let (record, tenure) = open(&mut rig, scratch.path(), &tuned, &storages, &mut || Ok(()));
    let mut tenure = tenure.unwrap_or_else(|| panic!("{record:?}"));
    let fills = [request(Op::Fill, 1), long(Op::Fill)];
    let acked = together(&mut rig, scratch.path(), &mut tenure, (&tuned, &fills));
    assert_eq!(acked, [Outcome::Acked; 2]);
    let mut ops = Local::new(&mut rig, &mut tenure, SEED, &tuned.classes).unwrap();
    assert_eq!(ops.start(0, request(Op::Get, 1)), None);
    assert_eq!(ops.start(1, long(Op::Get)), None);
    assert_eq!(ops.report().reads_ahead, 2, "the first get's two commands");
    let mut ended = Vec::new();
    for _ in 0..65536 {
        if !ended.is_empty() {
            break;
        }
        ops.step(&mut ended);
    }
    assert_eq!(ended, [(0, Outcome::Hit)]);
    let alone = ops.report().reads_ahead;
    for _ in 0..65536 {
        if ops.in_flight() == 0 {
            break;
        }
        ops.step(&mut ended);
    }
    assert_eq!(ended, [(0, Outcome::Hit), (1, Outcome::Hit)]);
    assert!(ops.report().reads_ahead > alone, "{alone}");
    drop(ops);
    assert_eq!(tenure.volume().report().reads_waited, 1);
    stop(&mut rig, tenure).unwrap();
}

/// The next get submits its first command during `start` and hits. The corrupt get ahead of it ends `Error` behind a second read of its command in the head form, and in the turn that decides its read in the start form, whose volume reads a failed command once: `verify` of the start commit's `volume/tick.rs` ends a read at its first failed check.
#[test]
fn a_get_due_behind_an_ended_get_starts_at_once_at_a_read_ahead_of_0() {
    use crate::storage::device::sim::{Fault, Stage};
    let text = r#"{"read_ops":1,"read_commands":4,"read_ahead":0,"buffer_bytes":16384,"table_depth":8,"metadata_commands":1}"#;
    let tuned = Shape {
        record: Some(super::shape::Record::parse(text.as_bytes()).unwrap()),
        concurrency: 1,
        ..shape()
    };
    let scratch = Scratch::new();
    let arena = tuned.arena(TestPlatform::heap(4096));
    let mut rig = Sim::shaped(&arena, &tuned);
    let storages = Storages::default();
    let (record, tenure) = open(&mut rig, scratch.path(), &tuned, &storages, &mut || Ok(()));
    let mut tenure = tenure.unwrap_or_else(|| panic!("{record:?}"));
    for key in [1, 3] {
        let fill = [request(Op::Fill, key)];
        let acked = together(&mut rig, scratch.path(), &mut tenure, (&tuned, &fill));
        assert_eq!(acked, [Outcome::Acked]);
    }
    let control = rig.control().unwrap().clone();
    let mut ops = Local::new(&mut rig, &mut tenure, SEED, &tuned.classes).unwrap();
    assert_eq!(ops.start(0, request(Op::Get, 1)), None);
    let commands = control.ready(Stage::Execute);
    assert_eq!(commands.len(), 1, "the get's command at its start");
    control.fault(commands[0], Fault::CorruptSuccess);
    let decided = mismatches(&ops);
    let mut ended = Vec::new();
    for _ in 0..65536 {
        if mismatches(&ops) > decided {
            break;
        }
        ops.step(&mut ended);
    }
    let head = include_str!("binding.rs") != include_str!("binding_start.rs");
    let in_flight = match head {
        true => (0, 1),
        false => (1, 0),
    };
    assert_eq!((ended.len(), ops.in_flight()), in_flight);
    read_twice(&mut ops, &control, 0, &mut ended);
    assert_eq!(control.pending(), 0, "no command is held");
    assert_eq!(
        (ended.as_slice(), ops.in_flight()),
        (&[(0, Outcome::Error)][..], 0)
    );
    ended.clear();
    let submitted = ops.report().reads_submitted;
    assert_eq!(ops.start(1, request(Op::Get, 3)), None);
    let started = ops.report().reads_submitted > submitted;
    assert_eq!((started, ended.len(), ops.in_flight()), (true, 0, 1));
    assert_eq!(drained(&mut ops, || {}), [(1, Outcome::Hit)]);
    drop(ops);
    stop(&mut rig, tenure).unwrap();
}

/// `alone` returns the peak number of submitted but undelivered read commands of the get of key 2 after the gets of `others` end. All gets share `commands` read commands.
fn alone(commands: u32, ahead: u8, others: &[u64]) -> usize {
    use crate::storage::device::sim::{Captured as Seen, Stage};
    let gets = others.len() + 1;
    let text = format!(
        r#"{{"read_ops":{gets},"read_commands":{commands},"read_ahead":{ahead},"buffer_bytes":16384,"table_depth":12,"metadata_commands":1}}"#
    );
    let mut tuned = Shape {
        record: Some(super::shape::Record::parse(text.as_bytes()).unwrap()),
        concurrency: gets as u32,
        ..shape()
    };
    tuned.classes.push(Class {
        metadata: 256,
        body: 1_000_000,
    });
    let long = |op| Request {
        op,
        key: 2,
        version: 1,
        class: 2,
    };
    let scratch = Scratch::new();
    let arena = tuned.arena(TestPlatform::heap(4096));
    let mut rig = Sim::shaped(&arena, &tuned);
    let storages = Storages::default();
    let (record, tenure) = open(&mut rig, scratch.path(), &tuned, &storages, &mut || Ok(()));
    let mut tenure = tenure.unwrap_or_else(|| panic!("{record:?}"));
    let fills = (others.iter()).map(|&key| request(Op::Fill, key));
    for fill in std::iter::once(long(Op::Fill)).chain(fills) {
        let acked = together(&mut rig, scratch.path(), &mut tenure, (&tuned, &[fill]));
        assert_eq!(acked, [Outcome::Acked]);
    }
    let control = rig.control().unwrap().clone();
    let mut ops = Local::new(&mut rig, &mut tenure, SEED, &tuned.classes).unwrap();
    control.clear_capture();
    assert_eq!(ops.start(0, long(Op::Get)), None);
    for (id, &key) in (1..).zip(others) {
        assert_eq!(ops.start(id, request(Op::Get, key)), None);
    }
    let (mut ended, mut held) = (Vec::new(), std::collections::VecDeque::new());
    let mut shared = None;
    for turn in 0..65536 {
        if ops.in_flight() == 0 {
            break;
        }
        if shared.is_none() && ended.len() == others.len() {
            shared = Some(control.capture().events.len());
        }
        for token in control.ready(Stage::Execute) {
            control.hold(token);
            held.push_back((turn + 4, token));
        }
        while held.front().is_some_and(|&(due, _)| due <= turn + 1) {
            let (_, token) = held.pop_front().unwrap();
            control.release(token);
        }
        ops.step(&mut ended);
    }
    let last = ended.pop();
    assert_eq!(last, Some((0, Outcome::Hit)), "the long get ends last");
    assert_eq!(ended.len(), others.len());
    assert!(ended.iter().all(|&(_, outcome)| outcome == Outcome::Hit));
    let capture = control.capture();
    assert!(!capture.overflow);
    let mut outstanding = std::collections::HashSet::new();
    let mut most = 0;
    for (at, event) in capture.events.iter().enumerate() {
        match *event {
            Seen::Submitted {
                token,
                operation: Operation::Read,
                ..
            } => outstanding.insert(token),
            Seen::Delivered { token, .. } => outstanding.remove(&token),
            Seen::Submitted { .. } => false,
        };
        if at >= shared.expect("the other gets ended first") {
            most = most.max(outstanding.len());
        }
    }
    drop(ops);
    stop(&mut rig, tenure).unwrap();
    most
}

/// Three gets share three read commands at a read-ahead of 2, and four gets share four at a read-ahead of 3. After the other gets end, the long get holds `1 + read_ahead` commands on the device at once. At a read-ahead of 0 it holds one.
#[test]
fn a_long_get_holds_its_read_ahead_once_the_gets_it_shared_the_read_commands_with_end() {
    assert_eq!(alone(3, 2, &[1, 3]), 3);
    assert_eq!(alone(4, 3, &[1, 3, 5]), 4);
    assert_eq!(alone(2, 0, &[1, 3]), 1);
}

fn wide(ahead: u8) -> Shape {
    let text = format!(
        r#"{{"read_ops":3,"read_commands":6,"read_ahead":{ahead},"buffer_bytes":16384,"table_depth":12,"metadata_commands":1}}"#
    );
    Shape {
        record: Some(super::shape::Record::parse(text.as_bytes()).unwrap()),
        concurrency: 1,
        ..shape()
    }
}

fn mismatches<'a>(ops: &Local<'_, '_, 'a, Sim<'a>>) -> u64 {
    let report = ops.report();
    report.header_mismatch + report.chunk_mismatch
}

/// The head's volume reads a command whose bytes failed once more: behind the turn that decides the first read one more command is out, and the next turn ends it. The start commit's volume reads a failed command once, since `verify` of its `volume/tick.rs` ends a read at its first failed check, so in the start form this helper asks nothing and steps nothing.
fn read_twice<'a>(
    ops: &mut Local<'_, '_, 'a, Sim<'a>>,
    control: &crate::storage::device::sim::SimControl,
    held: usize,
    ended: &mut Vec<(u64, Outcome)>,
) {
    if include_str!("binding.rs") == include_str!("binding_start.rs") {
        return;
    }
    let out = "the failed command is out once more";
    assert_eq!(control.pending(), held + 1, "{out}");
    ops.step(ended);
    assert_eq!(control.pending(), held, "the second command ended");
}

/// Corrupt bytes decide the get's `Error` at `Done`. With `read_ahead = 1`, the get remains in flight for all 64 turns that the command ahead is held; `settle` reports `Error` on the first turn after release. The head form holds the get in flight across the second read of its failed command. The start form makes no second read, since `verify` of the start commit's `volume/tick.rs` ends a read at its first failed check: with `read_ahead = 0` its get ends in the turn that decides the read, and with `read_ahead = 1` it drains nothing until the release, since the start commit's `Volume::read_drained` answers false while the command ahead is held.
#[test]
fn a_get_that_ends_in_error_is_reported_in_the_turn_its_read_drains() {
    use crate::storage::device::sim::{Fault, Stage};
    for ahead in [1u8, 0] {
        let tuned = wide(ahead);
        let scratch = Scratch::new();
        let arena = tuned.arena(TestPlatform::heap(4096));
        let mut rig = Sim::shaped(&arena, &tuned);
        let storages = Storages::default();
        let (record, tenure) = open(&mut rig, scratch.path(), &tuned, &storages, &mut || Ok(()));
        let mut tenure = tenure.unwrap_or_else(|| panic!("{record:?}"));
        let fill = [request(Op::Fill, 1)];
        let acked = together(&mut rig, scratch.path(), &mut tenure, (&tuned, &fill));
        assert_eq!(acked, [Outcome::Acked]);
        let control = rig.control().unwrap().clone();
        let mut ops = Local::new(&mut rig, &mut tenure, SEED, &tuned.classes).unwrap();
        let decided = mismatches(&ops);
        assert_eq!(ops.start(0, request(Op::Get, 1)), None);
        let commands = control.ready(Stage::Execute);
        assert_eq!(commands.len(), 1 + usize::from(ahead), "at {ahead}");
        control.fault(commands[0], Fault::CorruptSuccess);
        if let Some(&held) = commands.get(1) {
            control.hold(held);
        }
        let mut ended = Vec::new();
        for turn in 0..65536 {
            if mismatches(&ops) > decided {
                break;
            }
            assert_eq!((ended.len(), ops.in_flight()), (0, 1), "at turn {turn}");
            ops.step(&mut ended);
        }
        assert_eq!(
            mismatches(&ops),
            decided + 1,
            "the read's `Done` is decided"
        );
        let head = include_str!("binding.rs") != include_str!("binding_start.rs");
        assert_eq!(ops.drained(), Drained::default(), "at {ahead}");
        let in_flight = match head || ahead > 0 {
            true => (0, 1),
            false => (1, 0),
        };
        assert_eq!((ended.len(), ops.in_flight()), in_flight, "at {ahead}");
        read_twice(&mut ops, &control, usize::from(ahead), &mut ended);
        for turn in 0..64 * usize::from(ahead) {
            let read = (ended.len(), ops.in_flight(), control.pending());
            assert_eq!(read, (0, 1, 1), "held at turn {turn}");
            ops.step(&mut ended);
        }
        if let Some(&held) = commands.get(1) {
            assert_eq!(
                (ended.len(), ops.in_flight()),
                (0, 1),
                "ahead of the release"
            );
            control.release(held);
            ops.step(&mut ended);
        }
        assert_eq!(
            (ended.as_slice(), ops.in_flight()),
            (&[(0, Outcome::Error)][..], 0)
        );
        let read = Drained {
            hit: 0,
            other: match head {
                true => 1,
                false => u64::from(ahead),
            },
        };
        assert_eq!(ops.drained(), read, "at {ahead}");
        drop(ops);
        stop(&mut rig, tenure).unwrap();
    }
}

type Looped = (
    Result<u64, Cut>,
    Vec<super::timed::Sample>,
    Result<(), Cut>,
    Option<u64>,
    Option<u64>,
);

/// `looped` runs one closed section with one get per key and one get in flight, then stops the tenure. Each clock reading advances time by 1. When the device first has all `1 + ahead` commands for the first get, the clock corrupts the first command and holds the command ahead, if present. `release` sets the optional release reading; `cut_us` sets the cut reading. The last two members are the first readings at which the device had delivered the corrupted command's completion and the held command's completion.
fn looped(ahead: u8, keys: &[u64], release: Option<u64>, cut_us: u64) -> Looped {
    use super::timed::{Bounds, Ends, Mode, Row, run};
    use crate::storage::device::sim::{Captured as Seen, Fault, Stage};
    let tuned = wide(ahead);
    let scratch = Scratch::new();
    let arena = tuned.arena(TestPlatform::heap(4096));
    let mut rig = Sim::shaped(&arena, &tuned);
    let storages = Storages::default();
    let (record, tenure) = open(&mut rig, scratch.path(), &tuned, &storages, &mut || Ok(()));
    let mut tenure = tenure.unwrap_or_else(|| panic!("{record:?}"));
    for key in [1, 3] {
        let fill = [request(Op::Fill, key)];
        let acked = together(&mut rig, scratch.path(), &mut tenure, (&tuned, &fill));
        assert_eq!(acked, [Outcome::Acked]);
    }
    let control = rig.control().unwrap().clone();
    let mut ops = Local::new(&mut rig, &mut tenure, SEED, &tuned.classes).unwrap();
    let rows: Vec<Row> = (keys.iter())
        .map(|&key| Row {
            offset_us: None,
            request: request(Op::Get, key),
        })
        .collect();
    let (mut at, mut faulted, mut held) = (0u64, None, None);
    let (mut processed, mut terminal) = (None, None);
    control.clear_capture();
    let mut clock = || {
        at += 1;
        let commands = control.ready(Stage::Execute);
        if faulted.is_none() && commands.len() == 1 + usize::from(ahead) {
            faulted = Some(commands[0]);
            control.fault(commands[0], Fault::CorruptSuccess);
            held = commands.get(1).copied();
            if let Some(held) = held {
                control.hold(held);
            }
        }
        let delivered = |command| {
            let ended =
                |event: &Seen| matches!(*event, Seen::Delivered { token, .. } if token == command);
            control.capture().events.iter().any(ended)
        };
        if let (None, Some(faulted)) = (processed, faulted) {
            processed = delivered(faulted).then_some(at);
        }
        if let (None, Some(held)) = (terminal, held) {
            terminal = delivered(held).then_some(at);
        }
        if let (true, Some(held)) = (Some(at) == release, held) {
            control.release(held);
        }
        Some(at)
    };
    let bounds = Bounds {
        concurrency: std::num::NonZeroUsize::MIN,
        cut_us,
        cut: "hard",
        phase: "drain",
        filling: false,
        ends: Ends::AtPoll,
    };
    let mut samples = Vec::new();
    let ran = run(
        &mut ops,
        &mut clock,
        (&rows, &tuned.classes),
        Mode::Closed,
        bounds,
        &mut |sample| {
            samples.push(sample);
            Ok(())
        },
    );
    drop(ops);
    let stopped = stop(&mut rig, tenure);
    (ran, samples, stopped, processed, terminal)
}

/// With `read_ahead = 1` and the release at reading 400, the first get's `Error` sample ends after reading 400, the second get starts after reading 400, and a one-get section ends at that sample's end. With `read_ahead = 0`, the second get starts two readings after the first get's end.
#[test]
fn the_timed_loop_starts_no_get_and_closes_no_section_while_an_ended_get_drains() {
    const RELEASE: u64 = 400;
    const CUT: u64 = 100_000;
    let (ran, samples, stopped, processed, terminal) = looped(1, &[1, 3], Some(RELEASE), CUT);
    assert!(processed.is_some_and(|at| at < RELEASE), "{processed:?}");
    let read: Vec<_> = (samples.iter())
        .map(|sample| (sample.key, sample.outcome))
        .collect();
    assert_eq!(read, [(1, Outcome::Error), (3, Outcome::Hit)]);
    assert!(samples[0].end_us > RELEASE, "{:?}", samples[0]);
    assert_eq!(Some(samples[0].end_us), terminal, "{:?}", samples[0]);
    assert!(samples[1].start_us > RELEASE, "{:?}", samples[1]);
    assert_eq!((ran, stopped), (Ok(samples[1].end_us), Ok(())));
    let (ran, samples, stopped, processed, terminal) = looped(1, &[1], Some(RELEASE), CUT);
    assert!(processed.is_some_and(|at| at < RELEASE), "{processed:?}");
    let read: Vec<_> = (samples.iter())
        .map(|sample| (sample.key, sample.outcome))
        .collect();
    assert_eq!(read, [(1, Outcome::Error)]);
    assert!(samples[0].end_us > RELEASE, "{:?}", samples[0]);
    assert_eq!(Some(samples[0].end_us), terminal, "{:?}", samples[0]);
    assert_eq!((ran, stopped), (Ok(samples[0].end_us), Ok(())));
    let (ran, samples, stopped, processed, _) = looped(0, &[1, 3], None, CUT);
    assert!(processed.is_some(), "the corrupted command was delivered");
    let read: Vec<_> = (samples.iter())
        .map(|sample| (sample.key, sample.outcome))
        .collect();
    assert_eq!(read, [(1, Outcome::Error), (3, Outcome::Hit)]);
    assert_eq!(samples[1].start_us, samples[0].end_us + 2, "{samples:?}");
    assert_eq!((ran, stopped), (Ok(samples[1].end_us), Ok(())));
}

/// The command ahead stays held, so the loop ends with its cut at reading 300 and an empty sample list, and the stop reads an unproven close with one command outstanding.
#[test]
fn a_get_whose_command_ahead_never_ends_holds_the_section_to_its_cut() {
    let (ran, samples, stopped, processed, terminal) = looped(1, &[1, 3], None, 300);
    assert!(processed.is_some_and(|at| at < 300), "{processed:?}");
    assert_eq!(terminal, None, "the held command is never delivered");
    assert_eq!(ran, Err(Cut::new("hard")));
    assert_eq!(samples, []);
    let close = Cut::unproven("close Draining { outstanding: 1 }");
    assert_eq!(stopped, Err(close));
}

/// The draining get retains the sole `read_ops` slot until its command ahead drains, so the same `Local` returns `Refused` for a competing get.
#[test]
fn a_get_beyond_the_read_operations_reads_refused_while_an_ended_get_drains() {
    use crate::storage::device::sim::{Fault, Stage};
    let text = r#"{"read_ops":1,"read_commands":4,"read_ahead":1,"buffer_bytes":16384,"table_depth":8,"metadata_commands":1}"#;
    let tuned = Shape {
        record: Some(super::shape::Record::parse(text.as_bytes()).unwrap()),
        concurrency: 1,
        ..shape()
    };
    let scratch = Scratch::new();
    let arena = tuned.arena(TestPlatform::heap(4096));
    let mut rig = Sim::shaped(&arena, &tuned);
    let storages = Storages::default();
    let (record, tenure) = open(&mut rig, scratch.path(), &tuned, &storages, &mut || Ok(()));
    let mut tenure = tenure.unwrap_or_else(|| panic!("{record:?}"));
    for key in [1, 3] {
        let fill = [request(Op::Fill, key)];
        let acked = together(&mut rig, scratch.path(), &mut tenure, (&tuned, &fill));
        assert_eq!(acked, [Outcome::Acked]);
    }
    let control = rig.control().unwrap().clone();
    let mut ops = Local::new(&mut rig, &mut tenure, SEED, &tuned.classes).unwrap();
    let decided = mismatches(&ops);
    assert_eq!(ops.start(0, request(Op::Get, 1)), None);
    let commands = control.ready(Stage::Execute);
    assert_eq!(commands.len(), 2, "the get's command and its command ahead");
    control.fault(commands[0], Fault::CorruptSuccess);
    control.hold(commands[1]);
    let mut ended = Vec::new();
    for _ in 0..65536 {
        if mismatches(&ops) > decided {
            break;
        }
        ops.step(&mut ended);
    }
    assert_eq!((ended.len(), ops.in_flight()), (0, 1), "the get drains");
    let submitted = ops.report().reads_submitted;
    assert_eq!(ops.start(1, request(Op::Get, 3)), Some(Outcome::Refused));
    assert_eq!(ops.report().reads_submitted, submitted);
    control.release(commands[1]);
    ops.step(&mut ended);
    assert_eq!(
        (ended.as_slice(), ops.in_flight()),
        (&[(0, Outcome::Error)][..], 0)
    );
    assert_eq!(ops.start(2, request(Op::Get, 3)), None);
    assert_eq!(drained(&mut ops, || {}), [(2, Outcome::Hit)]);
    drop(ops);
    stop(&mut rig, tenure).unwrap();
}

#[test]
fn two_gets_that_end_in_error_are_each_reported_in_the_turn_their_own_read_drains() {
    use crate::storage::device::sim::{Fault, Stage};
    let tuned = Shape {
        concurrency: 2,
        ..wide(1)
    };
    let scratch = Scratch::new();
    let arena = tuned.arena(TestPlatform::heap(4096));
    let mut rig = Sim::shaped(&arena, &tuned);
    let storages = Storages::default();
    let (record, tenure) = open(&mut rig, scratch.path(), &tuned, &storages, &mut || Ok(()));
    let mut tenure = tenure.unwrap_or_else(|| panic!("{record:?}"));
    for key in [1, 3] {
        let fill = [request(Op::Fill, key)];
        let acked = together(&mut rig, scratch.path(), &mut tenure, (&tuned, &fill));
        assert_eq!(acked, [Outcome::Acked]);
    }
    let control = rig.control().unwrap().clone();
    let mut ops = Local::new(&mut rig, &mut tenure, SEED, &tuned.classes).unwrap();
    let (mut ended, mut held) = (Vec::new(), Vec::new());
    for (id, key) in [(0, 1), (1, 3)] {
        let decided = mismatches(&ops);
        assert_eq!(ops.start(id, request(Op::Get, key)), None);
        let commands = control.ready(Stage::Execute);
        assert_eq!(commands.len(), 2, "the get's command and its command ahead");
        control.fault(commands[0], Fault::CorruptSuccess);
        control.hold(commands[1]);
        held.push(commands[1]);
        for _ in 0..65536 {
            if mismatches(&ops) > decided {
                break;
            }
            ops.step(&mut ended);
        }
        assert_eq!(
            mismatches(&ops),
            decided + 1,
            "the read's `Done` is decided"
        );
        read_twice(&mut ops, &control, held.len(), &mut ended);
    }
    for turn in 0..64 {
        let read = (ended.len(), ops.in_flight(), control.pending());
        assert_eq!(read, (0, 2, 2), "both held at turn {turn}");
        ops.step(&mut ended);
    }
    let others = |other| Drained { hit: 0, other };
    assert_eq!(ops.drained(), others(0));
    control.release(held[1]);
    ops.step(&mut ended);
    assert_eq!(ops.drained(), others(1));
    for turn in 0..64 {
        let read = (ended.as_slice(), ops.in_flight(), control.pending());
        assert_eq!(read, (&[(1, Outcome::Error)][..], 1, 1), "at turn {turn}");
        ops.step(&mut ended);
    }
    control.release(held[0]);
    ops.step(&mut ended);
    assert_eq!(
        (ended.as_slice(), ops.in_flight()),
        (&[(1, Outcome::Error), (0, Outcome::Error)][..], 0)
    );
    assert_eq!(ops.drained(), others(2));
    drop(ops);
    stop(&mut rig, tenure).unwrap();
}

#[test]
fn a_get_under_keep_hits_panics_at_its_start_while_another_get_drains() {
    use crate::storage::device::sim::{Fault, Stage};
    let tuned = wide(1);
    let scratch = Scratch::new();
    let arena = tuned.arena(TestPlatform::heap(4096));
    let mut rig = Sim::shaped(&arena, &tuned);
    let storages = Storages::default();
    let (record, tenure) = open(&mut rig, scratch.path(), &tuned, &storages, &mut || Ok(()));
    let mut tenure = tenure.unwrap_or_else(|| panic!("{record:?}"));
    let fill = [request(Op::Fill, 1)];
    let acked = together(&mut rig, scratch.path(), &mut tenure, (&tuned, &fill));
    assert_eq!(acked, [Outcome::Acked]);
    let control = rig.control().unwrap().clone();
    let mut ops = Local::new(&mut rig, &mut tenure, SEED, &tuned.classes).unwrap();
    ops.keep_hits = true;
    let decided = mismatches(&ops);
    assert_eq!(ops.start(0, request(Op::Get, 1)), None);
    let commands = control.ready(Stage::Execute);
    assert_eq!(commands.len(), 2, "the get's command and its command ahead");
    control.fault(commands[0], Fault::CorruptSuccess);
    control.hold(commands[1]);
    let mut ended = Vec::new();
    for _ in 0..65536 {
        if mismatches(&ops) > decided {
            break;
        }
        ops.step(&mut ended);
    }
    assert_eq!((ended.len(), ops.in_flight()), (0, 1), "the get drains");
    let submitted = ops.report().reads_submitted;
    let absent = request(Op::Get, 5);
    let start = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| ops.start(1, absent)));
    let panic = start.expect_err("the start panics");
    assert_eq!(
        panic.downcast_ref::<&str>().copied(),
        Some("a get starts under `keep_hits` while another get reads or drains")
    );
    let read = (ops.report().reads_submitted, ops.in_flight());
    assert_eq!(read, (submitted, 1));
    ops.keep_hits = false;
    assert_eq!(ops.start(2, absent), Some(Outcome::Miss));
    control.release(commands[1]);
    ops.step(&mut ended);
    assert_eq!(
        (ended.as_slice(), ops.in_flight()),
        (&[(0, Outcome::Error)][..], 0)
    );
    drop(ops);
    stop(&mut rig, tenure).unwrap();
}

#[test]
fn a_get_through_a_new_local_reads_refused_while_a_dropped_locals_read_drains() {
    use crate::storage::device::sim::{Fault, Stage};
    let text = r#"{"read_ops":1,"read_commands":4,"read_ahead":1,"buffer_bytes":16384,"table_depth":8,"metadata_commands":1}"#;
    let tuned = Shape {
        record: Some(super::shape::Record::parse(text.as_bytes()).unwrap()),
        concurrency: 1,
        ..shape()
    };
    let scratch = Scratch::new();
    let arena = tuned.arena(TestPlatform::heap(4096));
    let mut rig = Sim::shaped(&arena, &tuned);
    let storages = Storages::default();
    let (record, tenure) = open(&mut rig, scratch.path(), &tuned, &storages, &mut || Ok(()));
    let mut tenure = tenure.unwrap_or_else(|| panic!("{record:?}"));
    for key in [1, 3] {
        let fill = [request(Op::Fill, key)];
        let acked = together(&mut rig, scratch.path(), &mut tenure, (&tuned, &fill));
        assert_eq!(acked, [Outcome::Acked]);
    }
    let control = rig.control().unwrap().clone();
    let mut ops = Local::new(&mut rig, &mut tenure, SEED, &tuned.classes).unwrap();
    let decided = mismatches(&ops);
    assert_eq!(ops.start(0, request(Op::Get, 1)), None);
    let commands = control.ready(Stage::Execute);
    assert_eq!(commands.len(), 2, "the get's command and its command ahead");
    control.fault(commands[0], Fault::CorruptSuccess);
    control.hold(commands[1]);
    let mut ended = Vec::new();
    for _ in 0..65536 {
        if mismatches(&ops) > decided {
            break;
        }
        ops.step(&mut ended);
    }
    assert_eq!(
        mismatches(&ops),
        decided + 1,
        "the read's `Done` is decided"
    );
    read_twice(&mut ops, &control, 1, &mut ended);
    let read = (ended.len(), ops.in_flight(), control.pending());
    assert_eq!(read, (0, 1, 1), "the get drains");
    drop(ops);
    let mut ops = Local::new(&mut rig, &mut tenure, SEED, &tuned.classes).unwrap();
    let submitted = ops.report().reads_submitted;
    assert_eq!(ops.start(1, request(Op::Get, 3)), Some(Outcome::Refused));
    let read = (ops.report().reads_submitted, ops.in_flight());
    assert_eq!(read, (submitted, 0), "the refused get submits nothing");
    control.release(commands[1]);
    ops.step(&mut ended);
    assert_eq!((ended.len(), ops.in_flight(), control.pending()), (0, 0, 0));
    assert_eq!(ops.start(2, request(Op::Get, 3)), None);
    let started = ops.report().reads_submitted > submitted;
    assert_eq!((started, ops.in_flight()), (true, 1));
    assert_eq!(drained(&mut ops, || {}), [(2, Outcome::Hit)]);
    drop(ops);
    stop(&mut rig, tenure).unwrap();
}

#[test]
fn a_get_under_keep_hits_panics_at_its_start_while_another_get_reads() {
    let tuned = wide(1);
    let scratch = Scratch::new();
    let arena = tuned.arena(TestPlatform::heap(4096));
    let mut rig = Sim::shaped(&arena, &tuned);
    let storages = Storages::default();
    let (record, tenure) = open(&mut rig, scratch.path(), &tuned, &storages, &mut || Ok(()));
    let mut tenure = tenure.unwrap_or_else(|| panic!("{record:?}"));
    let fill = [request(Op::Fill, 1)];
    let acked = together(&mut rig, scratch.path(), &mut tenure, (&tuned, &fill));
    assert_eq!(acked, [Outcome::Acked]);
    let mut ops = Local::new(&mut rig, &mut tenure, SEED, &tuned.classes).unwrap();
    ops.keep_hits = true;
    assert_eq!(ops.start(0, request(Op::Get, 1)), None);
    let submitted = ops.report().reads_submitted;
    let absent = request(Op::Get, 5);
    let start = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| ops.start(1, absent)));
    let panic = start.expect_err("the start panics");
    assert_eq!(
        panic.downcast_ref::<&str>().copied(),
        Some("a get starts under `keep_hits` while another get reads or drains")
    );
    let read = (ops.report().reads_submitted, ops.in_flight());
    assert_eq!(read, (submitted, 1));
    assert_eq!(drained(&mut ops, || {}), [(0, Outcome::Hit)]);
    let kept = ops.verified.take().unwrap();
    let whole = content(SEED, 1, 1, tuned.classes[1].staged());
    assert_eq!((kept.version, kept.bytes == whole), (1, true));
    drop(ops);
    stop(&mut rig, tenure).unwrap();
}

#[test]
fn a_grant_that_fits_four_commands_and_not_the_shape_s_depth_is_refused_ahead_of_the_first_zeroing_write()
 {
    let deep = r#"{"read_ops":2,"read_commands":4,"read_ahead":0,"buffer_bytes":16384,"table_depth":16,"metadata_commands":1}"#;
    let deep = Shape {
        record: Some(super::shape::Record::parse(deep.as_bytes()).unwrap()),
        ..shape()
    };
    let cases = [
        (&deep, 16, 8),
        (&deep, 16, 15),
        (&shape(), 8, 4),
        (&shape(), 8, 7),
    ];
    for (shaped, depth, grant) in cases {
        let scratch = Scratch::new();
        let arena = shaped.arena(TestPlatform::heap(4096));
        let mut rig = Sim::shaped(&arena, shaped);
        rig.grant = Some(grant);
        let asked = (rig.planner().table_depth, shaped.values().table_depth);
        assert_eq!(asked, (depth, depth), "{grant:?}");
        let store = scratch.path().join(crate::soak::STORE_DIR);
        private(&store);
        put(&store.join("watermark"), b"x").unwrap();
        rig.media.borrow_mut().fill(0xA5);
        let cut = zero(&mut rig, scratch.path(), shaped).unwrap_err();
        let named = format!("table DepthExceedsDevice {{ depth: {depth}, queue_depth: {grant} }}");
        assert_eq!(cut.what, named);
        assert!(
            rig.media.borrow().iter().all(|&byte| byte == 0xA5),
            "{grant:?}"
        );
        assert!(
            !rig.attached() && store.join("watermark").is_file(),
            "{grant:?}"
        );
        rig.grant = Some(u32::from(depth));
        zero(&mut rig, scratch.path(), shaped).unwrap();
        assert!(!store.exists(), "{grant:?}");
    }
}

pub(crate) struct Exchange<'a> {
    stage: Exchanging<'a>,
    held_turns: usize,
    lends: bool,
}

enum Exchanging<'a> {
    /// Holds the two commands of the first get once they are at the device. Where reads leave side by side, those of a second get of the same turn come at the volume's tick.
    Armed(Option<[CommandToken; 2]>),
    Corrupted {
        ahead: CommandToken,
        lender: [CommandToken; 2],
    },
    Lending {
        ahead: CommandToken,
        host: ReadOp,
        own: ReadEvent<'a>,
    },
    Held {
        ahead: CommandToken,
        turns: usize,
    },
    Released,
}

impl<'a> Exchange<'a> {
    pub(crate) fn lending(held_turns: usize) -> Self {
        Self {
            stage: Exchanging::Armed(None),
            held_turns,
            lends: true,
        }
    }

    pub(crate) fn corrupting(held_turns: usize) -> Self {
        Self {
            lends: false,
            ..Self::lending(held_turns)
        }
    }

    pub(crate) fn released(&self) -> bool {
        matches!(self.stage, Exchanging::Released)
    }

    fn ahead_of_step(&mut self, control: &SimControl) {
        use crate::storage::device::sim::{Fault, Stage};
        match &mut self.stage {
            Exchanging::Armed(earlier) => {
                let Ok(lender) = <[CommandToken; 2]>::try_from(control.ready(Stage::Execute))
                else {
                    return;
                };
                lender.iter().for_each(|&held| control.hold(held));
                let Some([first, ahead]) = earlier.replace(lender) else {
                    return;
                };
                control.fault(first, Fault::CorruptSuccess);
                control.release(first);
                let turns = self.held_turns;
                self.stage = match self.lends {
                    true => Exchanging::Corrupted { ahead, lender },
                    false => {
                        lender.iter().for_each(|&held| control.release(held));
                        Exchanging::Held { ahead, turns }
                    }
                };
            }
            Exchanging::Held { ahead, turns } => match turns.checked_sub(1) {
                Some(left) => *turns = left,
                None => {
                    control.release(*ahead);
                    self.stage = Exchanging::Released;
                }
            },
            _ => {}
        }
    }

    fn behind_step(&mut self, control: &SimControl, out: &mut Vec<ReadEvent<'a>>, from: usize) {
        let failed = |event: &ReadEvent<'a>| matches!(event, ReadEvent::Done { status, .. } if *status != ReadStatus::Complete);
        self.stage = match std::mem::replace(&mut self.stage, Exchanging::Released) {
            Exchanging::Corrupted { ahead, lender } => match out[from..].iter().position(failed) {
                Some(at) => {
                    let own = out.remove(from + at);
                    let (ReadEvent::Chunk { op: host, .. } | ReadEvent::Done { op: host, .. }) =
                        own;
                    lender.iter().for_each(|&held| control.release(held));
                    Exchanging::Lending { ahead, host, own }
                }
                None => Exchanging::Corrupted { ahead, lender },
            },
            Exchanging::Lending {
                ahead,
                host,
                mut own,
            } => {
                let mut lent = None;
                for (at, event) in out.iter_mut().enumerate().skip(from) {
                    let done = matches!(event, ReadEvent::Done { .. });
                    let (ReadEvent::Chunk { op, .. } | ReadEvent::Done { op, .. }) = event;
                    let lender = std::mem::replace(op, host);
                    if done {
                        lent = Some((at, lender));
                        break;
                    }
                }
                match lent {
                    Some((at, lender)) => {
                        let (ReadEvent::Chunk { op, .. } | ReadEvent::Done { op, .. }) = &mut own;
                        *op = lender;
                        out.insert(at + 1, own);
                        let turns = self.held_turns;
                        Exchanging::Held { ahead, turns }
                    }
                    None => Exchanging::Lending { ahead, host, own },
                }
            }
            other => other,
        };
    }

    pub(crate) fn step(
        &mut self,
        sim: &mut Sim<'a>,
        volume: &mut RigVolume<'_, 'a, Capped<SimDisk>>,
        out: &mut Vec<ReadEvent<'a>>,
    ) {
        let control = sim.control().cloned().expect("an attached disk");
        self.ahead_of_step(&control);
        let from = out.len();
        sim.step(volume, out);
        self.behind_step(&control, out, from);
    }
}

struct Exchanged<'r, 'a> {
    sim: &'r mut Sim<'a>,
    exchange: Exchange<'a>,
}

impl<'a> Rig<'a> for Exchanged<'_, 'a> {
    type Disk = Capped<SimDisk>;

    const PATIENCE: Patience = <Sim<'a> as Rig<'a>>::PATIENCE;

    fn attach<'s>(
        &mut self,
        storage: &'s Storage<TestPlatform>,
        authority: ServingAuthority,
    ) -> RigVolume<'s, 'a, Self::Disk> {
        self.sim.attach(storage, authority)
    }

    fn step(&mut self, volume: &mut RigVolume<'_, 'a, Self::Disk>, out: &mut Vec<ReadEvent<'a>>) {
        self.exchange.step(self.sim, volume, out);
    }

    fn fault(&mut self, volume: RigVolume<'_, 'a, Self::Disk>, captured: Captured) {
        self.sim.fault(volume, captured);
    }

    fn close(&mut self, volume: RigVolume<'_, 'a, Self::Disk>) {
        self.sim.close(volume);
    }
}

pub(crate) const TWO_COMMANDS: Class = Class {
    metadata: 64,
    body: 20_000,
};

const RESPLIT: Class = Class {
    metadata: 128,
    body: 19_936,
};

/// `Relabel` selects how [`Relabeled`] modifies outgoing read events.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Relabel {
    /// `first` replaces `info` on a read's first chunk.
    first: Option<VerifiedReadInfo>,
    /// `later` replaces `info` on each chunk behind a read's first chunk.
    later: Option<VerifiedReadInfo>,
    /// `done` replaces `info` on `ReadEvent::Done`, and `Some(None)` removes it.
    done: Option<Option<VerifiedReadInfo>>,
    /// `status` replaces `status` on `ReadEvent::Done`.
    status: Option<ReadStatus>,
    /// `first_range` adds 1 to both ends of the range of a read's first chunk.
    first_range: bool,
    /// `later_range` adds 1 to both ends of the range of each chunk behind a read's first chunk.
    later_range: bool,
    /// `unread` removes each `ReadEvent::Chunk`.
    unread: bool,
}

const PLAIN: Relabel = Relabel {
    first: None,
    later: None,
    done: None,
    status: None,
    first_range: false,
    later_range: false,
    unread: false,
};

/// `first` holds the `info` that the newest read's first chunk carried. `own` holds each replaced `info`, and `moved` counts the changed ranges.
struct Relabeled<'r, 'a> {
    sim: &'r mut Sim<'a>,
    relabel: Relabel,
    last: Option<ReadOp>,
    first: Option<VerifiedReadInfo>,
    own: Vec<VerifiedReadInfo>,
    moved: usize,
}

impl<'a> Rig<'a> for Relabeled<'_, 'a> {
    type Disk = Capped<SimDisk>;

    const PATIENCE: Patience = <Sim<'a> as Rig<'a>>::PATIENCE;

    fn attach<'s>(
        &mut self,
        storage: &'s Storage<TestPlatform>,
        authority: ServingAuthority,
    ) -> RigVolume<'s, 'a, Self::Disk> {
        self.sim.attach(storage, authority)
    }

    fn step(&mut self, volume: &mut RigVolume<'_, 'a, Self::Disk>, out: &mut Vec<ReadEvent<'a>>) {
        let from = out.len();
        self.sim.step(volume, out);
        let relabel = self.relabel;
        for event in &mut out[from..] {
            match event {
                ReadEvent::Chunk {
                    op, info, range, ..
                } => {
                    let behind = self.last.replace(*op) == Some(*op);
                    if !behind {
                        self.first = Some(*info);
                    }
                    let (lent, moves) = match behind {
                        false => (relabel.first, relabel.first_range),
                        true => (relabel.later, relabel.later_range),
                    };
                    if let Some(lent) = lent {
                        self.own.push(std::mem::replace(info, lent));
                    }
                    if moves {
                        *range = range.start + 1..range.end + 1;
                        self.moved += 1;
                    }
                }
                ReadEvent::Done { info, status, .. } => {
                    if let Some(lent) = relabel.done {
                        self.own.extend(std::mem::replace(info, lent));
                    }
                    if let Some(failed) = relabel.status {
                        *status = failed;
                    }
                }
            }
        }
        if relabel.unread {
            let chunk = |event: &ReadEvent<'a>| matches!(event, ReadEvent::Chunk { .. });
            let kept: Vec<_> = out.drain(from..).filter(|event| !chunk(event)).collect();
            out.extend(kept);
        }
    }

    fn fault(&mut self, volume: RigVolume<'_, 'a, Self::Disk>, captured: Captured) {
        self.sim.fault(volume, captured);
    }

    fn close(&mut self, volume: RigVolume<'_, 'a, Self::Disk>) {
        self.sim.close(volume);
    }
}

#[test]
fn a_later_chunk_of_right_bytes_under_another_version_makes_its_get_mismatched() {
    let lender = Read {
        version: 2,
        ..OBJECT
    };
    lent_to_later_chunks(lender, &["version"]);
}

#[test]
fn a_later_chunk_of_right_bytes_under_another_key_at_one_version_makes_its_get_mismatched() {
    lent_to_later_chunks(Read { key: 3, ..OBJECT }, &["key"]);
}

#[test]
fn a_later_chunk_of_right_bytes_under_another_allocation_makes_its_get_mismatched() {
    lent_to_later_chunks(Read { ahead: 1, ..OBJECT }, &["allocation"]);
}

#[test]
fn a_later_chunk_of_right_bytes_under_another_split_makes_its_get_mismatched() {
    assert_eq!(RESPLIT.staged(), TWO_COMMANDS.staged());
    let lender = Read { class: 3, ..OBJECT };
    lent_to_later_chunks(lender, &["metadata_len", "body_len"]);
}

#[test]
fn a_done_under_another_allocation_than_its_chunks_makes_its_get_mismatched() {
    let own = relabeled(PLAIN, OBJECT).first;
    let lent = relabeled(PLAIN, Read { ahead: 1, ..OBJECT }).first;
    assert_eq!(differing(&lent, &own), ["allocation"]);
    let relabel = Relabel {
        done: Some(Some(lent)),
        ..PLAIN
    };
    let judged = relabeled(relabel, OBJECT);
    assert_eq!(judged.own, [own]);
    assert_eq!(judged.outcome, Outcome::Mismatched);
}

#[test]
fn a_complete_done_with_no_info_behind_a_right_chunk_makes_its_get_mismatched() {
    uninformed(None);
}

#[test]
fn a_failed_done_with_no_info_behind_a_right_chunk_makes_its_get_mismatched() {
    uninformed(Some(ReadStatus::DeviceError));
}

fn uninformed(status: Option<ReadStatus>) {
    let own = relabeled(PLAIN, OBJECT).first;
    let relabel = Relabel {
        done: Some(None),
        status,
        ..PLAIN
    };
    let judged = relabeled(relabel, OBJECT);
    assert_eq!(judged.own, [own], "{status:?}");
    assert_eq!(judged.outcome, Outcome::Mismatched, "{status:?}");
}

#[test]
fn a_failed_done_with_no_info_and_no_chunk_reads_error() {
    let small = Read { class: 0, ..OBJECT };
    let plain = relabeled(PLAIN, small);
    assert_eq!(plain.outcome, Outcome::Hit);
    let relabel = Relabel {
        unread: true,
        done: Some(None),
        status: Some(ReadStatus::DeviceError),
        ..PLAIN
    };
    let judged = relabeled(relabel, small);
    assert_eq!(judged.own, [plain.first]);
    assert_eq!(judged.outcome, Outcome::Error);
}

#[test]
fn a_failed_read_whose_chunk_passes_the_payload_its_info_states_is_mismatched() {
    let failed = Relabel {
        status: Some(ReadStatus::DeviceError),
        ..PLAIN
    };
    assert_eq!(relabeled(failed, OBJECT).outcome, Outcome::Error);
    let own = relabeled(PLAIN, OBJECT).first;
    let short = relabeled(PLAIN, Read { class: 0, ..OBJECT }).first;
    assert_eq!(differing(&short, &own), ["body_len"]);
    assert!(short.payload_len() < own.payload_len());
    let relabel = Relabel {
        first: Some(short),
        later: Some(short),
        done: Some(Some(short)),
        ..failed
    };
    let judged = relabeled(relabel, OBJECT);
    assert_eq!(judged.own, [own; 3]);
    assert_eq!(judged.outcome, Outcome::Mismatched);
}

#[test]
fn under_keep_hits_a_get_whose_chunk_states_another_range_leaves_no_verified_bytes() {
    let keeps = Read {
        keep: true,
        ..OBJECT
    };
    let plain = relabeled(PLAIN, keeps);
    let whole = Some(TWO_COMMANDS.staged());
    assert_eq!((plain.outcome, plain.kept), (Outcome::Hit, whole));
    let relabel = Relabel {
        later_range: true,
        ..PLAIN
    };
    let judged = relabeled(relabel, keeps);
    assert_eq!(judged.moved, 1);
    assert_eq!((judged.outcome, judged.kept), (Outcome::Mismatched, None));
}

#[test]
fn a_later_chunk_of_right_bytes_that_states_another_range_makes_its_get_mismatched() {
    moved_range(false, OBJECT);
}

#[test]
fn under_the_pool_a_later_chunk_of_right_bytes_that_states_another_range_makes_its_get_mismatched()
{
    let pooled = Read {
        pooled: true,
        ..OBJECT
    };
    moved_range(false, pooled);
}

#[test]
fn a_first_chunk_of_right_bytes_that_states_another_range_makes_its_get_mismatched() {
    moved_range(true, OBJECT);
}

fn moved_range(first: bool, read: Read) {
    assert_eq!(relabeled(PLAIN, read).outcome, Outcome::Hit, "{read:?}");
    let relabel = Relabel {
        first_range: first,
        later_range: !first,
        ..PLAIN
    };
    let judged = relabeled(relabel, read);
    assert_eq!(judged.moved, 1, "first {first}, {read:?}");
    assert_eq!(
        judged.outcome,
        Outcome::Mismatched,
        "first {first}, {read:?}"
    );
}

/// `lent_to_later_chunks` requires `Mismatched` for the get of [`OBJECT`] whose later chunks carry the first-chunk `info` of `lender`'s get. The two infos must differ in exactly `members`.
fn lent_to_later_chunks(lender: Read, members: &[&str]) {
    let plain = relabeled(PLAIN, OBJECT);
    assert_eq!(plain.outcome, Outcome::Hit, "{members:?}");
    let lent = relabeled(PLAIN, lender).first;
    assert_eq!(differing(&lent, &plain.first), members);
    let relabel = Relabel {
        later: Some(lent),
        ..PLAIN
    };
    let judged = relabeled(relabel, OBJECT);
    assert_eq!(judged.own, [plain.first], "{members:?}");
    assert_eq!(judged.outcome, Outcome::Mismatched, "{members:?}");
}

fn differing(one: &VerifiedReadInfo, other: &VerifiedReadInfo) -> Vec<&'static str> {
    let (left, right) = (one.identity(), other.identity());
    [
        ("key", left.key != right.key),
        ("allocation", left.allocation != right.allocation),
        ("session", left.session != right.session),
        ("version", left.version != right.version),
        ("metadata_len", one.metadata_len() != other.metadata_len()),
        ("body_len", one.body_len() != other.body_len()),
    ]
    .into_iter()
    .filter_map(|(member, differs)| differs.then_some(member))
    .collect()
}

/// `ahead` counts the fills of other keys that precede the object's fill on a fresh rig.
#[derive(Debug, Clone, Copy)]
struct Read {
    ahead: u64,
    key: u64,
    version: u64,
    class: usize,
    pooled: bool,
    keep: bool,
}

const OBJECT: Read = Read {
    ahead: 0,
    key: 2,
    version: 1,
    class: 2,
    pooled: false,
    keep: false,
};

struct Judged {
    outcome: Outcome,
    first: VerifiedReadInfo,
    own: Vec<VerifiedReadInfo>,
    moved: usize,
    kept: Option<usize>,
}

fn relabeled(relabel: Relabel, read: Read) -> Judged {
    // With three slots, `window_of` returns `None` because `WINDOW` is four.
    let mut tuned = Shape { keys: 2, ..wide(1) };
    assert!(tuned.keys + 1 < crate::storage::free::WINDOW as u64);
    tuned.classes.extend([TWO_COMMANDS, RESPLIT]);
    let scratch = Scratch::new();
    let arena = tuned.arena(TestPlatform::heap(4096));
    let mut rig = Sim::shaped(&arena, &tuned);
    let storages = Storages::default();
    let (record, tenure) = open(&mut rig, scratch.path(), &tuned, &storages, &mut || Ok(()));
    let mut tenure = tenure.unwrap_or_else(|| panic!("{record:?}"));
    let pool = Pool::drawn(SEED, TWO_COMMANDS.staged(), super::ops::BLOCKS * 1024).unwrap();
    let edges = (0..).find(|id| !pool.whole(*id)).unwrap();
    let mut relabeled = Relabeled {
        sim: &mut rig,
        relabel,
        last: None,
        first: None,
        own: Vec::new(),
        moved: 0,
    };
    let mut ops = Local::new(&mut relabeled, &mut tenure, SEED, &tuned.classes).unwrap();
    let Read {
        ahead,
        key,
        version,
        class,
        pooled,
        keep,
    } = read;
    ops.pool = pooled.then_some(&pool);
    ops.keep_hits = keep;
    let fills = (0..ahead).map(|other| Request {
        op: Op::Fill,
        key: 100 + other,
        version: 1,
        class: 0,
    });
    let own = [Op::Fill, Op::Get].map(|op| Request {
        op,
        key,
        version,
        class,
    });
    let mut outcome = Outcome::Error;
    for request in fills.chain(own) {
        assert_eq!(ops.start(edges, request), None, "{request:?}");
        let mut ended = Vec::new();
        for _ in 0..65536 {
            if !ended.is_empty() {
                break;
            }
            ops.step(&mut ended);
        }
        let [(_, ended)] = ended[..] else {
            panic!("{request:?}: {ended:?}");
        };
        assert!(
            request.op == Op::Get || ended == Outcome::Acked,
            "{request:?}: {ended:?}"
        );
        outcome = ended;
    }
    let kept = ops.verified.take().map(|verified| verified.bytes.len());
    drop(ops);
    let Relabeled {
        first, own, moved, ..
    } = relabeled;
    let _ = stop(&mut rig, tenure);
    Judged {
        outcome,
        first: first.expect("the get's first chunk"),
        own,
        moved,
        kept,
    }
}

super::binding::head_form! {
#[test]
fn a_hit_reported_from_the_draining_state_is_counted_and_a_get_reported_at_its_done_is_not() {
    const HELD: usize = 8;
    let mut tuned = Shape {
        concurrency: 2,
        ..wide(1)
    };
    tuned.classes.push(TWO_COMMANDS);
    let short = |op| Request {
        op,
        key: 2,
        version: 1,
        class: 2,
    };
    let scratch = Scratch::new();
    let arena = tuned.arena(TestPlatform::heap(4096));
    let mut rig = Sim::shaped(&arena, &tuned);
    let storages = Storages::default();
    let (record, tenure) = open(&mut rig, scratch.path(), &tuned, &storages, &mut || Ok(()));
    let mut tenure = tenure.unwrap_or_else(|| panic!("{record:?}"));
    let fill = [short(Op::Fill)];
    let acked = together(&mut rig, scratch.path(), &mut tenure, (&tuned, &fill));
    assert_eq!(acked, [Outcome::Acked]);
    let control = rig.control().unwrap().clone();
    let mut exchanged = Exchanged {
        sim: &mut rig,
        exchange: Exchange::lending(HELD),
    };
    let mut ops = Local::new(&mut exchanged, &mut tenure, SEED, &tuned.classes).unwrap();
    assert_eq!(ops.drained(), Drained::default());
    assert_eq!(ops.start(0, short(Op::Get)), None);
    assert_eq!(ops.start(1, short(Op::Get)), None);
    let mut ended = Vec::new();
    for _ in 0..65536 {
        if !ended.is_empty() {
            break;
        }
        ops.step(&mut ended);
    }
    let none = Drained::default();
    let second = [(1, Outcome::Error)];
    assert_eq!(
        (ended.as_slice(), ops.in_flight(), ops.drained()),
        (&second[..], 1, none),
        "the second get ends at its `Done`"
    );
    for turn in 0..HELD {
        ops.step(&mut ended);
        let read = (ended.as_slice(), ops.in_flight(), control.pending());
        assert_eq!(read, (&second[..], 1, 1), "held at turn {turn}");
        assert_eq!(ops.drained(), none, "held at turn {turn}");
    }
    ops.step(&mut ended);
    let both = [(1, Outcome::Error), (0, Outcome::Hit)];
    assert_eq!((ended.as_slice(), ops.in_flight()), (&both[..], 0));
    let one = Drained { hit: 1, other: 0 };
    assert_eq!(ops.drained(), one);
    assert_eq!(ops.start(2, short(Op::Get)), None);
    for _ in 0..65536 {
        if ops.in_flight() == 0 {
            break;
        }
        ops.step(&mut ended);
    }
    assert_eq!(ended.last(), Some(&(2, Outcome::Hit)));
    assert_eq!(ops.drained(), one, "a hit at its `Done` is not counted");
    drop(ops);
    assert!(exchanged.exchange.released());
    stop(&mut rig, tenure).unwrap();
}
}

fn kept(rig: &Sim<'_>, dir: &std::path::Path) -> (Option<String>, Option<String>, Vec<u8>) {
    let owner = state::read(dir, state::OWNER).unwrap();
    let scope = state::read(dir, state::SCOPE).unwrap();
    (owner, scope, rig.media.borrow().clone())
}

fn refusal(rig: &mut Sim<'_>, dir: &std::path::Path, shape: &Shape) -> (String, Option<String>) {
    let (sessions, stops) = (rig.sessions(), rig.stops);
    let storages = Storages::default();
    let mut admissions = 0;
    let mut admit = || {
        admissions += 1;
        Ok(())
    };
    let (record, tenure) = open(rig, dir, shape, &storages, &mut admit);
    assert!(tenure.is_none(), "{record:?}");
    assert_eq!(admissions, 0, "no admission ahead of the refusal");
    assert_eq!((record.open, record.owner_file), (Opened::Refused, true));
    assert_eq!((record.session, record.generation), (None, None));
    assert!(!record.fallback && !record.unproven && record.stop.is_none());
    assert_eq!((rig.sessions(), rig.stops), (sessions, stops), "no draw");
    assert!(!rig.attached());
    (record.reason_code, record.reason)
}

/// After a clean stop, a mismatch in `run`, `cycle`, `bytes`, or `owner_sha256` yields `Opened::Refused` with reason code `owner-scope` and the mismatched member as the reason. The rig stays detached and retains its session count, owner file, scope line, and medium bytes. The stop's own scope then opens warm and every filled key reads a hit.
#[test]
fn an_owner_file_of_another_run_cycle_byte_count_or_digest_is_refused_with_nothing_changed() {
    let scratch = Scratch::new();
    let dir = scratch.path();
    let arena = shape().arena(TestPlatform::heap(4096));
    let mut rig = Sim::new(&arena, shape().bytes);
    let home = (super::sim::RUN.to_owned(), 7);
    rig.cycle = home.1;
    zero(&mut rig, dir, &shape()).unwrap();
    let storages = Storages::default();
    let (_, mut tenure) = opened(&mut rig, dir, &storages);
    drive(&mut rig, dir, &mut tenure, &all(Op::Fill));
    let file = clean_stop(&mut rig, tenure).unwrap();
    let standing = kept(&rig, dir);
    let scope = OwnerScope::parse(standing.1.as_deref().unwrap()).unwrap();
    let bound = OwnerScope {
        run: super::sim::RUN.to_owned(),
        cycle: 7,
        bytes: shape().bytes,
        owner_sha256: super::tools::sha256_of(file.line().as_bytes()),
    };
    assert_eq!(
        (standing.0.as_deref(), &scope),
        (Some(&*file.line()), &bound)
    );

    let lower = shape().bytes - (1 << 20);
    let [lowered, raised, wrapped] = [lower, shape().bytes + (1 << 20), shape().bytes + (1 << 32)]
        .map(|bytes| Shape { bytes, ..shape() });
    type Change = fn(&mut Sim<'_>, u64);
    let changes: [(&str, Change, &Shape); 9] = [
        ("run", |rig, _| rig.run = "another-run".to_owned(), &shape()),
        ("run", |rig, _| rig.run.push('2'), &shape()),
        ("run", |rig, _| rig.run.truncate(1), &shape()),
        ("cycle", |rig, _| rig.cycle += 1, &shape()),
        ("cycle", |rig, _| rig.cycle -= 1, &shape()),
        ("cycle", |rig, _| rig.cycle += 1 << 32, &shape()),
        ("bytes", |rig, bytes| rig.bytes = bytes, &lowered),
        ("bytes", |rig, bytes| rig.bytes = bytes, &raised),
        ("bytes", |rig, bytes| rig.bytes = bytes, &wrapped),
    ];
    for (member, change, shape) in changes {
        change(&mut rig, shape.bytes);
        let refused = refusal(&mut rig, dir, shape);
        assert_eq!(refused, ("owner-scope".to_owned(), Some(member.to_owned())));
        assert!(kept(&rig, dir) == standing, "{member}: nothing changed");
        let again = refusal(&mut rig, dir, shape);
        assert_eq!(again.1.as_deref(), Some(member), "the next open");
        (rig.run, rig.cycle) = home.clone();
        rig.bytes = self::shape().bytes;
    }

    (rig.run, rig.cycle) = ("another-run".to_owned(), home.1 + 1);
    let first = refusal(&mut rig, dir, &shape());
    assert_eq!(first.1.as_deref(), Some("run"), "run ahead of cycle");
    (rig.run, rig.bytes) = (super::sim::RUN.to_owned(), lower);
    let first = refusal(&mut rig, dir, &lowered);
    assert_eq!(first.1.as_deref(), Some("cycle"), "cycle ahead of bytes");
    rig.run = "another-run".to_owned();

    let unguarded = Shape {
        bytes: 5 << 40,
        ..shape()
    };
    assert_eq!(unguarded.guard(), Ok(None));
    (rig.bytes, rig.cap) = (shape().bytes, Some(unguarded.bytes));
    let first = refusal(&mut rig, dir, &unguarded);
    let run = ("owner-scope".to_owned(), Some("run".to_owned()));
    assert_eq!(first, run, "a shape with no warm guard");
    assert!(kept(&rig, dir) == standing);
    (rig.bytes, rig.cap) = (lower, None);

    let mut other = file.clone();
    other.captured.entries += 1;
    state::publish(&scratch.anchored(), state::OWNER, other.line().as_bytes()).unwrap();
    let first = refusal(&mut rig, dir, &lowered);
    assert_eq!(first.1.as_deref(), Some("owner_sha256"), "digest first");
    (rig.run, rig.cycle) = home;
    rig.bytes = shape().bytes;
    let refused = refusal(&mut rig, dir, &shape());
    let digest = ("owner-scope".to_owned(), Some("owner_sha256".to_owned()));
    assert_eq!(refused, digest);
    let read = state::read(dir, state::OWNER).unwrap();
    assert_eq!(read, Some(other.line()), "the other line stands");
    state::publish(&scratch.anchored(), state::OWNER, file.line().as_bytes()).unwrap();
    assert!(kept(&rig, dir) == standing);

    let mut tail = bound.clone();
    let last = tail.owner_sha256.pop().unwrap();
    tail.owner_sha256.push(if last == '0' { '1' } else { '0' });
    state::publish(&scratch.anchored(), state::SCOPE, tail.line().as_bytes()).unwrap();
    assert_eq!(refusal(&mut rig, dir, &shape()), digest, "the last digit");
    let read = state::read(dir, state::SCOPE).unwrap();
    assert_eq!(read, Some(tail.line()), "the differing scope line stands");
    state::publish(&scratch.anchored(), state::SCOPE, bound.line().as_bytes()).unwrap();
    assert!(kept(&rig, dir) == standing);
    let whole = &bound.owner_sha256;
    assert_eq!(whole.len(), 64);
    let digests = [
        ("shortened", whole[..63].to_owned()),
        ("empty", String::new()),
        ("lengthened", format!("{whole}0")),
    ];
    for (row, owner_sha256) in digests {
        let differing = OwnerScope {
            owner_sha256,
            ..bound.clone()
        };
        let line = differing.line();
        assert_eq!(OwnerScope::parse(&line), Some(differing), "{row}");
        state::publish(&scratch.anchored(), state::SCOPE, line.as_bytes()).unwrap();
        assert_eq!(refusal(&mut rig, dir, &shape()), digest, "{row}");
        let read = state::read(dir, state::SCOPE).unwrap();
        assert_eq!(read, Some(line), "{row}: the differing scope line stands");
        state::publish(&scratch.anchored(), state::SCOPE, bound.line().as_bytes()).unwrap();
        assert!(kept(&rig, dir) == standing, "{row}");
    }

    let storages = Storages::default();
    let (record, mut tenure) = opened(&mut rig, dir, &storages);
    assert_eq!(
        (record.open, record.reason_code.as_str(), record.fallback),
        (Opened::Warm, "Open", false)
    );
    let hits = drive(&mut rig, dir, &mut tenure, &all(Op::Get));
    assert!(hits.iter().all(|&hit| hit == Outcome::Hit), "{hits:?}");
    stop(&mut rig, tenure).unwrap();
}

/// With a canonical owner file of this device present, a missing or empty scope line, a dropped final newline, an extra space before `"run"`, an extra `more` member, or a line longer than `state::SCOPE_LIMIT` yields `Opened::Refused` with reason code `owner-unbound`. Refusal preserves the owner file, scope state, and medium bytes. A directory at `state::SCOPE` yields `owner-file`. The next open after zeroing is cold. A scope line alone also yields `Opened::Cold`.
#[test]
fn an_owner_file_with_no_canonical_scope_line_is_refused_and_kept_until_a_zeroing() {
    let scratch = Scratch::new();
    let dir = scratch.path();
    let arena = shape().arena(TestPlatform::heap(4096));
    let mut rig = Sim::new(&arena, shape().bytes);
    zero(&mut rig, dir, &shape()).unwrap();
    let storages = Storages::default();
    let (_, mut tenure) = opened(&mut rig, dir, &storages);
    drive(&mut rig, dir, &mut tenure, &all(Op::Fill));
    let file = clean_stop(&mut rig, tenure).unwrap();
    let scope = state::read(dir, state::SCOPE).unwrap().unwrap();
    let unbound = ("owner-unbound".to_owned(), None);

    state::remove(dir, state::SCOPE).unwrap();
    let standing = kept(&rig, dir);
    assert_eq!(standing.1, None);
    assert_eq!(refusal(&mut rig, dir, &shape()), unbound, "absent");
    assert_eq!(refusal(&mut rig, dir, &shape()), unbound, "the next open");
    assert!(kept(&rig, dir) == standing);

    let long = format!("{}\n", " ".repeat(state::SCOPE_LIMIT));
    let spaced = scope.replace("\"run\"", " \"run\"");
    let unknown = scope.replace("{", "{\"more\":1,");
    let texts = ["", &scope[..scope.len() - 1], &spaced, &unknown, &long];
    for text in texts {
        state::publish(&scratch.anchored(), state::SCOPE, text.as_bytes()).unwrap();
        let standing = kept(&rig, dir);
        assert_eq!(refusal(&mut rig, dir, &shape()), unbound, "{text:?}");
        assert!(kept(&rig, dir) == standing, "{text:?}");
        assert_eq!(standing.0, Some(file.line()), "the owner file stands");
    }
    let mut invalid = scope.clone().into_bytes();
    invalid[scope.find(super::sim::RUN).unwrap()] = 0xff;
    state::publish(&scratch.anchored(), state::SCOPE, &invalid).unwrap();
    let medium = rig.media.borrow().clone();
    assert_eq!(refusal(&mut rig, dir, &shape()), unbound, "no UTF-8");
    assert_eq!(std::fs::read(dir.join(state::SCOPE)).unwrap(), invalid);
    assert_eq!(state::read(dir, state::OWNER).unwrap(), Some(file.line()));
    assert!(*rig.media.borrow() == medium);
    state::remove(dir, state::SCOPE).unwrap();
    std::fs::create_dir(dir.join(state::SCOPE)).unwrap();
    let medium = rig.media.borrow().clone();
    let unread = refusal(&mut rig, dir, &shape());
    assert_eq!(unread.0, "owner-file", "{unread:?}");
    assert!(unread.1.unwrap().starts_with("scope "));
    assert_eq!(state::read(dir, state::OWNER).unwrap(), Some(file.line()));
    assert!(*rig.media.borrow() == medium);
    std::fs::remove_dir(dir.join(state::SCOPE)).unwrap();

    let line_of = |run: &str| {
        let scope = OwnerScope {
            run: run.to_owned(),
            cycle: super::sim::CYCLE,
            bytes: shape().bytes,
            owner_sha256: super::tools::sha256_of(file.line().as_bytes()),
        };
        scope.line()
    };
    let pad = state::SCOPE_LIMIT - line_of("").len();
    for (extra, bound) in [(1, false), (0, true)] {
        rig.run = "r".repeat(pad + extra);
        let line = line_of(&rig.run);
        assert_eq!(line.len(), state::SCOPE_LIMIT + extra);
        state::publish(&scratch.anchored(), state::SCOPE, line.as_bytes()).unwrap();
        let standing = kept(&rig, dir);
        if !bound {
            assert_eq!(refusal(&mut rig, dir, &shape()), unbound, "past the bound");
            assert!(kept(&rig, dir) == standing);
            continue;
        }
        let storages = Storages::default();
        let (record, tenure) = opened(&mut rig, dir, &storages);
        assert_eq!(record.open, Opened::Warm, "a line of the bound's length");
        let again = clean_stop(&mut rig, tenure).unwrap();
        let written = OwnerScope {
            owner_sha256: super::tools::sha256_of(again.line().as_bytes()),
            ..OwnerScope::parse(&line).unwrap()
        };
        assert_ne!(again, file, "the stop publishes its own capture");
        let owner = state::read(dir, state::OWNER).unwrap();
        assert_eq!(owner, Some(again.line()), "the stop's owner line");
        assert_eq!(written.line().len(), state::SCOPE_LIMIT);
        let read = state::read(dir, state::SCOPE).unwrap();
        assert_eq!(read, Some(written.line()), "the writer admits its bound");
    }
    let storages = Storages::default();
    let (record, tenure) = opened(&mut rig, dir, &storages);
    assert_eq!((record.open, record.fallback), (Opened::Warm, false));
    rig.run = "r".repeat(pad + 1);
    let scoped = state::read(dir, state::SCOPE).unwrap();
    let owned = state::read(dir, state::OWNER).unwrap();
    assert!(owned.is_some(), "the earlier stop's owner file");
    let authorization = rig.device_path.join(owner::entry(&rig.serial));
    let authorized = std::fs::read(&authorization).unwrap();
    let held = kept(&rig, dir);
    let cut = clean_stop(&mut rig, tenure).unwrap_err();
    let past = format!("owner-scope {} bytes", state::SCOPE_LIMIT + 1);
    assert_eq!(cut, Cut::new(past), "the writer's bound");
    assert!(!rig.attached());
    let standing = state::read(dir, state::OWNER).unwrap();
    assert_eq!(standing, owned, "the earlier owner file stands");
    assert_eq!(state::read(dir, state::SCOPE).unwrap(), scoped);
    assert!(
        kept(&rig, dir) == held,
        "the medium holds no unit of the stop"
    );
    let republished = "the authorization stands";
    assert_eq!(
        std::fs::read(&authorization).unwrap(),
        authorized,
        "{republished}"
    );
    rig.run = "r".repeat(pad);
    let storages = Storages::default();
    let (record, mut tenure) = opened(&mut rig, dir, &storages);
    assert_eq!((record.open, record.fallback), (Opened::Warm, false));
    let hits = drive(&mut rig, dir, &mut tenure, &all(Op::Get));
    assert!(hits.iter().all(|&hit| hit == Outcome::Hit), "{hits:?}");
    stop(&mut rig, tenure).unwrap();
    rig.run = super::sim::RUN.to_owned();

    let layout = shape().admitted().unwrap();
    let mut outside = file.clone();
    outside.captured.entries = layout.entries as usize + 1;
    state::publish(&scratch.anchored(), state::OWNER, outside.line().as_bytes()).unwrap();
    state::remove(dir, state::SCOPE).unwrap();
    assert_eq!(
        refusal(&mut rig, dir, &shape()),
        unbound,
        "ahead of `placed`"
    );
    let read = state::read(dir, state::OWNER).unwrap();
    assert_eq!(read, Some(outside.line()), "the file stands");

    zero(&mut rig, dir, &shape()).unwrap();
    let storages = Storages::default();
    let (record, mut tenure) = opened(&mut rig, dir, &storages);
    assert_eq!(
        (record.open, record.reason_code.as_str(), record.fallback),
        (Opened::Cold, "Open", false)
    );
    assert!(!record.owner_file);
    drive(&mut rig, dir, &mut tenure, &all(Op::Fill));
    state::remove(dir, state::SCOPE).unwrap();
    std::fs::create_dir(dir.join(state::SCOPE)).unwrap();
    let cut = clean_stop(&mut rig, tenure).unwrap_err();
    assert_eq!(cut, Cut::new("owner-scope AlreadyExists"));
    assert_eq!(state::read(dir, state::OWNER).unwrap(), None);
    assert!(!rig.attached());
    std::fs::remove_dir(dir.join(state::SCOPE)).unwrap();
    let (device, name) = (rig.device_path.clone(), owner::entry(rig.serial()));
    let records = [
        ("owner-authorization", device.as_path(), name.as_str()),
        ("owner-scope", dir, state::SCOPE),
        ("owner-file", dir, state::OWNER),
    ];
    let start_form = include_str!("binding.rs") == include_str!("binding_start.rs");
    for (code, held, record) in records {
        let storages = Storages::default();
        let (_, mut tenure) = opened(&mut rig, dir, &storages);
        drive(&mut rig, dir, &mut tenure, &all(Op::Fill));
        owner::revoke(owner::held_device(&device).unwrap().as_ref(), rig.serial()).unwrap();
        let staging = held.join(format!("{record}.tmp"));
        std::fs::write(&staging, b"another").unwrap();
        let cut = clean_stop(&mut rig, tenure).unwrap_err();
        let text = match start_form {
            true => "File exists (os error 17)".to_owned(),
            false => format!(
                "the staging name \"{record}.tmp\" in {} holds an entry this write did not make: a file of 7 \
                 bytes, where the write removes an empty file alone; the write leaves that entry and the \
                 record as they stand",
                held.display()
            ),
        };
        assert_eq!(cut, Cut::new(format!("{code} AlreadyExists: {text}")));
        assert_eq!(std::fs::read(&staging).unwrap(), b"another", "{code}");
        assert_eq!(state::read(dir, state::OWNER).unwrap(), None, "{code}");
        assert!(!rig.attached(), "{code}");
        std::fs::remove_file(&staging).unwrap();
    }
    let storages = Storages::default();
    let (record, mut tenure) = opened(&mut rig, dir, &storages);
    assert_eq!((record.open, record.owner_file), (Opened::Cold, false));
    drive(&mut rig, dir, &mut tenure, &all(Op::Fill));
    clean_stop(&mut rig, tenure).unwrap();

    state::remove(dir, state::OWNER).unwrap();
    let alone = state::read(dir, state::SCOPE).unwrap();
    assert!(alone.is_some());
    let storages = Storages::default();
    let (record, tenure) = opened(&mut rig, dir, &storages);
    assert_eq!(state::read(dir, state::SCOPE).unwrap(), alone);
    assert_eq!(
        (record.open, record.reason_code.as_str(), record.fallback),
        (Opened::Cold, "Open", false)
    );
    assert!(!record.owner_file, "a scope line alone");
    stop(&mut rig, tenure).unwrap();
}

fn broad() -> Shape {
    Shape {
        keys: 400,
        classes: vec![Class {
            metadata: 64,
            body: 4096,
        }],
        ..shape()
    }
}

fn broad_fills() -> Vec<Request> {
    let fill = |key| Request {
        op: Op::Fill,
        key,
        version: 1,
        class: 0,
    };
    (0..broad().keys - 4).map(fill).collect()
}

fn filled(rig: &mut Sim<'_>, dir: &std::path::Path, budget: usize) -> Result<OwnerFile, Cut> {
    rig.budget = budget;
    let storages = Storages::default();
    let (record, tenure) = open(rig, dir, &broad(), &storages, &mut || Ok(()));
    assert_eq!(record.open, Opened::Cold, "{record:?}");
    assert!(!record.fallback && !record.owner_file);
    let mut tenure = tenure.unwrap();
    let run = (SEED, &broad().classes[..]);
    let acked = drive_with(rig, dir, &mut tenure, run, &broad_fills());
    assert!(acked.iter().all(|&outcome| outcome == Outcome::Acked));
    clean_stop(rig, tenure)
}

fn charge_of(rig: &mut Sim<'_>, file: &OwnerFile) -> Result<usize, Cut> {
    let disk = rig.driver().unwrap();
    let layout = broad().admitted().unwrap();
    let dry = super::shape::Dry::of(&disk);
    let charge = owner::enveloped(rig, &dry, (&broad(), layout), file);
    rig.stop_driver(disk).unwrap();
    charge.map(Option::unwrap)
}

fn reopened(rig: &mut Sim<'_>, dir: &std::path::Path) -> OpenRecord {
    let storages = Storages::default();
    let (record, tenure) = open(rig, dir, &broad(), &storages, &mut || Ok(()));
    if let Some(tenure) = tenure {
        stop(rig, tenure).unwrap();
    }
    record
}

/// The multi-window capture isolates the warm-attach budget boundary. At `charge`, `clean_stop` publishes the owner file and the next open is warm. At `charge - 1`, the cold open and a one-unit source still fit, but the full capture exceeds the budget and `clean_stop` cuts before publication. One more read-response buffer of the same length in the rig's arena raises the charge.
#[test]
fn a_clean_stop_whose_warm_attach_passes_the_budget_is_cut_and_publishes_nothing() {
    let read = broad().values().read_buffers().unwrap();
    let one_more = pools_with(
        TestPlatform::heap(4096),
        (read + 1, BUFFER_BYTES),
        (2 * read, BUFFER_BYTES),
        BUFFER_BYTES,
        2,
    );
    let of_shape = broad().arena(TestPlatform::heap(4096));
    for kind in PoolKind::ALL {
        let (made, shaped) = (one_more.report(kind), of_shape.report(kind));
        let more = u32::from(kind == PoolKind::ReadResponse);
        assert_eq!(
            (made.count, made.buffer_len),
            (shaped.count + more, shaped.buffer_len),
            "{kind:?}"
        );
    }
    let wider = pools_with(
        TestPlatform::heap(4096),
        (read, BUFFER_BYTES),
        (2 * read, BUFFER_BYTES),
        2 * BUFFER_BYTES,
        2,
    );
    for kind in PoolKind::ALL {
        let (made, shaped) = (wider.report(kind), of_shape.report(kind));
        let wide = match kind == PoolKind::Maintenance {
            true => 2,
            false => 1,
        };
        assert_eq!(
            (made.count, made.buffer_len),
            (shaped.count, wide * shaped.buffer_len),
            "{kind:?}"
        );
    }
    let narrower = pools_with(
        TestPlatform::heap(4096),
        (read, BUFFER_BYTES),
        (2 * read, BUFFER_BYTES),
        BUFFER_BYTES / 2,
        2,
    );
    let (made, shaped) = (PoolKind::Maintenance, PoolKind::Maintenance);
    let (made, shaped) = (narrower.report(made), of_shape.report(shaped));
    assert_eq!(
        (made.count, 2 * made.buffer_len),
        (shaped.count, shaped.buffer_len)
    );
    let rows = [
        ("the shape's pools", &of_shape),
        ("one more", &one_more),
        ("a wider maintenance stride", &wider),
    ];
    let charges = rows.map(|(row, arena)| {
        println!("{row}");
        cut_below(arena)
    });
    assert!(
        charges[0] < charges[1],
        "one more read-response buffer of the same length moves the charge: {charges:?}"
    );
    assert_eq!(
        charges[2], charges[0],
        "a stride past the device's transfer charges as the shape's: {charges:?}"
    );
    let (_, narrow) = attach_held(&narrower);
    assert!(
        narrow < charges[0],
        "a stride below the device's transfer lowers the charge: {narrow} {charges:?}"
    );
}

#[test]
fn the_input_check_charges_a_shape_as_the_clean_stop_of_its_keys_does() {
    use super::shape::{Arena, Dry, REFUSED, charged, held, stop_units};
    let heap = || TestPlatform::heap(4096);
    let shape = broad();
    let layout = shape.admitted().unwrap();
    let limits = super::device::limits().unwrap();
    let rows = [
        (Arena::Cell, shape.cell_arena(heap())),
        (Arena::Stand, shape.arena(heap())),
    ];
    let charges = rows.map(|(arena, pools)| {
        let (file, live) = attach_held(&pools);
        let units = file.captured.named.units;
        assert_eq!(Ok(units), stop_units(&shape), "{arena:?}");
        assert!(units > 1, "{arena:?}: {file:?}");
        let rig = Sim::new(&pools, shape.bytes);
        let dry = Dry::new(shape.bytes, &shape.values(), limits).unwrap();
        let stop = owner::enveloped(&rig, &dry, (&shape, layout), &file);
        let stop = stop.unwrap().expect("a warm guard");
        assert_eq!(charged(&shape, arena), Ok(stop), "{arena:?}");
        assert_eq!(held(&shape, stop, arena), Ok(()), "{arena:?}");
        let over = Err(format!("{REFUSED}: Envelope"));
        assert_eq!(held(&shape, stop - 1, arena), over, "{arena:?}");
        assert!(live <= stop, "{arena:?}: {live} {stop}");
        stop
    });
    let head_form = include_str!("binding.rs") != include_str!("binding_start.rs");
    assert_eq!(charges[1] < charges[0], head_form, "{charges:?}");
}

fn attach_held(arena: &BufferArena<TestPlatform>) -> (OwnerFile, usize) {
    let reference = Scratch::new();
    let mut rig = Sim::new(arena, broad().bytes);
    let file = filled(&mut rig, reference.path(), super::owner::ENGINE_BUDGET).unwrap();
    let charge = charge_of(&mut rig, &file).unwrap();

    let control = Scratch::new();
    let mut rig = Sim::new(arena, broad().bytes);
    let fitted = filled(&mut rig, control.path(), charge).unwrap();
    assert_eq!(fitted.captured, file.captured);
    rig.budget = charge;
    let record = reopened(&mut rig, control.path());
    assert_eq!(
        (record.open, record.reason_code.as_str(), record.fallback),
        (Opened::Warm, "Open", false)
    );
    rig.budget = charge - 1;
    let storages = Storages::default();
    let (record, tenure) = open(
        &mut rig,
        control.path(),
        &broad(),
        &storages,
        &mut || Ok(()),
    );
    let head_form = include_str!("binding.rs") != include_str!("binding_start.rs");
    let below = match head_form {
        true => (Opened::Cold, "Unloadable", true),
        false => (Opened::Refused, "Envelope", false),
    };
    assert_eq!(
        (record.open, record.reason_code.as_str(), record.fallback),
        below,
        "the attach's own charge is the planned one"
    );
    if !head_form {
        assert!(tenure.is_none(), "a refused attach opens no tenure");
        return (file, charge);
    }
    let mut tenure = tenure.expect("the cold tenure");
    let run = (SEED, &broad().classes[..]);
    let get = |fill: Request| Request {
        op: Op::Get,
        ..fill
    };
    let gets: Vec<Request> = broad_fills().into_iter().map(get).collect();
    let missed = drive_with(&mut rig, control.path(), &mut tenure, run, &gets[..1]);
    assert_eq!(missed, [Outcome::Miss], "the cold tenure holds no object");
    let acked = drive_with(&mut rig, control.path(), &mut tenure, run, &broad_fills());
    let hits = drive_with(&mut rig, control.path(), &mut tenure, run, &gets);
    assert!(
        acked.iter().all(|&outcome| outcome == Outcome::Acked)
            && hits.iter().all(|&outcome| outcome == Outcome::Hit),
        "the cold tenure serves each fill and its hit: {acked:?} {hits:?}"
    );
    stop(&mut rig, tenure).unwrap();
    (file, charge)
}

fn cut_below(arena: &BufferArena<TestPlatform>) -> usize {
    let (file, charge) = attach_held(arena);
    let window = u64::from(BUFFER_BYTES) / crate::storage::IO_UNIT as u64;
    assert!(u64::from(file.captured.named.units) > window, "{file:?}");
    let mut single = file.clone();
    single.captured.named.units = 1;
    let mut rig = Sim::new(arena, broad().bytes);
    let one = charge_of(&mut rig, &single).unwrap();
    assert!(one < charge, "{one} {charge}");

    let scratch = Scratch::new();
    let dir = scratch.path();
    let mut rig = Sim::new(arena, broad().bytes);
    rig.budget = charge - 1;
    assert_eq!(charge_of(&mut rig, &single), Ok(one));
    let storages = Storages::default();
    let (record, tenure) = open(&mut rig, dir, &broad(), &storages, &mut || Ok(()));
    assert_eq!(record.open, Opened::Cold, "{record:?}");
    let mut tenure = tenure.unwrap();
    let run = (SEED, &broad().classes[..]);
    drive_with(&mut rig, dir, &mut tenure, run, &broad_fills());
    let (standing, stops) = (kept(&rig, dir), rig.stops);
    let cut = clean_stop(&mut rig, tenure).unwrap_err();
    assert_eq!(cut, Cut::new("warm-envelope Envelope"));
    assert_eq!((rig.stops, rig.attached()), (stops + 1, false));
    assert!(kept(&rig, dir) == standing, "nothing retired or written");
    assert_eq!((&standing.0, &standing.1), (&None, &None));
    let record = reopened(&mut rig, dir);
    assert_eq!(
        (record.open, record.reason_code.as_str(), record.fallback),
        (Opened::Cold, "Open", false)
    );
    assert!(!record.owner_file);
    charge
}

#[test]
fn a_clean_stop_over_an_arena_on_node_one_charges_as_the_same_pools_on_node_zero() {
    use crate::storage::device::{BufferConfig, PoolSpec};
    use crate::storage::placement::NodeMask;
    let shaped = broad().pools().unwrap();
    let specs: Vec<PoolSpec> = (PoolKind::ALL.into_iter())
        .map(|kind| shaped.pool(kind))
        .filter(|spec| spec.count > 0)
        .collect();
    let one = NodeMask::from_nodes(&[1]).unwrap();
    let validated = BufferConfig {
        hugepage: shaped.hugepage(),
        nodes: one,
        pools: &specs,
    }
    .validate()
    .unwrap();
    let platform = TestPlatform::heap(4096);
    platform.fake_page_nodes(vec![1]);
    let arena = super::shape::unbudgeted_arena(&validated, platform).unwrap();
    assert_eq!(arena.placement().nodes, one);
    let of_shape = broad().arena(TestPlatform::heap(4096));
    for kind in PoolKind::ALL {
        let (made, shaped) = (arena.report(kind), of_shape.report(kind));
        assert_eq!(
            (made.count, made.buffer_len),
            (shaped.count, shaped.buffer_len)
        );
    }
    assert_eq!(cut_below(&arena), cut_below(&of_shape));
}

#[test]
fn the_planner_charges_an_arena_of_1_gib_pages_and_one_with_an_empty_pool_as_their_warm_attach() {
    use crate::storage::device::{BufferConfig, PoolSpec};
    use crate::storage::os::HugepageSize;
    let shaped = broad().pools().unwrap();
    let arena = |hugepage, specs: &[PoolSpec]| {
        let nodes = *shaped.nodes();
        let validated = BufferConfig {
            hugepage,
            nodes,
            pools: specs,
        }
        .validate()
        .unwrap();
        super::shape::unbudgeted_arena(&validated, TestPlatform::heap(4096)).unwrap()
    };
    let specs: Vec<PoolSpec> = (PoolKind::ALL.into_iter())
        .map(|kind| shaped.pool(kind))
        .filter(|spec| spec.count > 0)
        .collect();
    let held = [
        PoolKind::ReadResponse,
        PoolKind::ReceiveWrite,
        PoolKind::Maintenance,
        PoolKind::Reservation,
    ];
    assert_eq!(specs.iter().map(|spec| spec.kind).collect::<Vec<_>>(), held);
    let large: Vec<PoolSpec> = (specs.iter())
        .map(|&spec| match spec.kind {
            PoolKind::Maintenance => PoolSpec {
                buffer_len: 4 << 20,
                ..spec
            },
            _ => spec,
        })
        .collect();
    let paged = arena(HugepageSize::OneGiB, &large);
    assert_eq!(paged.config().hugepage(), HugepageSize::OneGiB);
    let two_mib = BufferConfig {
        hugepage: HugepageSize::TwoMiB,
        nodes: *shaped.nodes(),
        pools: &large,
    };
    assert!(
        two_mib.validate().is_err(),
        "no 2 MiB page holds the buffer"
    );
    let kept: Vec<PoolSpec> = (specs.into_iter())
        .filter(|spec| spec.kind != PoolKind::Reservation)
        .collect();
    let emptied = arena(shaped.hugepage(), &kept);
    assert_eq!(emptied.config().pool(PoolKind::Reservation).count, 0);
    let of_shape = broad().arena(TestPlatform::heap(4096));
    let shaped_charge = cut_below(&of_shape);
    cut_below(&paged);
    assert_eq!(cut_below(&emptied), shaped_charge);
}

/// A warm tenure that only read keeps its owner file, scope line and checkpoint units through a clean stop that the budget cuts: with the budget restored, the next open is warm and every filled key reads a hit.
#[test]
fn a_warm_tenure_that_only_read_keeps_its_owner_file_through_a_refused_charge() {
    let arena = broad().arena(TestPlatform::heap(4096));
    let scratch = Scratch::new();
    let dir = scratch.path();
    let mut rig = Sim::new(&arena, broad().bytes);
    let file = filled(&mut rig, dir, super::owner::ENGINE_BUDGET).unwrap();
    let charge = charge_of(&mut rig, &file).unwrap();
    let storages = Storages::default();
    let (record, tenure) = open(&mut rig, dir, &broad(), &storages, &mut || Ok(()));
    assert_eq!(record.open, Opened::Warm, "{record:?}");
    let mut tenure = tenure.unwrap();
    let gets: Vec<Request> = (broad_fills().into_iter())
        .map(|fill| Request {
            op: Op::Get,
            ..fill
        })
        .collect();
    let run = (SEED, &broad().classes[..]);
    let hits = drive_with(&mut rig, dir, &mut tenure, run, &gets);
    assert!(hits.iter().all(|&hit| hit == Outcome::Hit));
    let standing = kept(&rig, dir);
    assert_eq!(standing.0, Some(file.line()));
    rig.budget = charge - 1;
    let cut = clean_stop(&mut rig, tenure).unwrap_err();
    assert_eq!(cut, Cut::new("warm-envelope Envelope"));
    assert!(kept(&rig, dir) == standing, "the files and the units stand");
    assert!(!rig.attached());

    for (passes, cut) in [(0, "limit"), (1, "warm-envelope Envelope")] {
        rig.budget = charge;
        let storages = Storages::default();
        let (record, tenure) = open(&mut rig, dir, &broad(), &storages, &mut || Ok(()));
        assert_eq!(record.open, Opened::Warm, "{record:?}");
        rig.budget = charge - 1;
        let stopped = owner::clean_stop(&mut rig, tenure.unwrap(), &mut admitting(passes));
        assert_eq!(stopped, Err(Cut::new(cut)), "{passes} readings pass");
        assert!(kept(&rig, dir) == standing, "{passes} readings pass");
        assert!(!rig.attached());
    }

    rig.budget = charge;
    let storages = Storages::default();
    let (record, tenure) = open(&mut rig, dir, &broad(), &storages, &mut || Ok(()));
    assert_eq!(
        (record.open, record.reason_code.as_str(), record.fallback),
        (Opened::Warm, "Open", false)
    );
    let mut tenure = tenure.unwrap();
    let hits = drive_with(&mut rig, dir, &mut tenure, run, &gets);
    assert!(hits.iter().all(|&hit| hit == Outcome::Hit));
    let again = clean_stop(&mut rig, tenure).unwrap();
    assert!(again.session > file.session);
}

#[test]
fn the_planner_names_a_charge_past_the_budget_a_refused_plan_and_the_last_session() {
    use crate::storage::recovery::session_at;
    let layout = shape().admitted().unwrap();
    let arena = shape().arena(TestPlatform::heap(4096));
    let scratch = Scratch::new();
    let dir = scratch.path();
    let mut rig = Sim::new(&arena, shape().bytes);
    let top = u64::from(u32::MAX) - 1;
    rig.generation = top;
    let storages = Storages::default();
    let (_, mut tenure) = opened(&mut rig, dir, &storages);
    drive(&mut rig, dir, &mut tenure, &all(Op::Fill));
    let file = clean_stop(&mut rig, tenure).unwrap();
    assert_eq!(file.session >> 32, top, "the last generation publishes");
    let storages = Storages::default();
    let (record, tenure) = opened(&mut rig, dir, &storages);
    assert_eq!(record.open, Opened::Warm, "{record:?}");
    stop(&mut rig, tenure).unwrap();

    let disk = rig.driver().unwrap();
    let dry = super::shape::Dry::of(&disk);
    let planned = |rig: &Sim<'_>, shape: &Shape, file: &OwnerFile| {
        owner::enveloped(rig, &dry, (shape, layout), file)
    };
    let charge = planned(&rig, &shape(), &file).unwrap().unwrap();
    rig.budget = charge - 1;
    let over = Err(Cut::new("warm-envelope Envelope"));
    assert_eq!(planned(&rig, &shape(), &file), over);
    let large = Shape {
        bytes: 5 << 40,
        ..shape()
    };
    assert_eq!(large.guard(), Ok(None));
    assert_eq!(
        planned(&rig, &large, &file),
        Ok(None),
        "no guard, no charge"
    );
    let oversized = Shape {
        keys: u64::MAX,
        ..shape()
    };
    let why = oversized.guard().unwrap_err();
    let failed = Err(Cut::new(format!("warm-envelope {why}")));
    assert_eq!(planned(&rig, &oversized, &file), failed, "a failed guard");
    rig.budget = charge;
    let depth = std::mem::replace(&mut rig.depth, 0);
    let refused = Err(Cut::new("warm-envelope Table"));
    assert_eq!(
        planned(&rig, &shape(), &file),
        refused,
        "the plan's own check"
    );
    rig.depth = depth;
    let last = u64::from(crate::net::ownership::ActivatedEpoch::MAX);
    let mut ended = file.clone();
    ended.session = top << 32 | last;
    ended.captured.named.session = ended.session;
    assert_eq!(OwnerFile::parse(&ended.line()).as_ref(), Some(&ended));
    let unnamed = Err(Cut::new("warm-envelope Session"));
    assert_eq!(planned(&rig, &shape(), &ended), unnamed);
    let unguarded = planned(&rig, &large, &ended);
    assert_eq!(unguarded, Ok(None), "no guard ahead of the session");
    let ahead = planned(&rig, &oversized, &ended);
    assert_eq!(ahead, failed, "a failed guard ahead of the session");
    ended.session = top << 32 | (last - 2);
    ended.captured.named.session = ended.session;
    assert_eq!(OwnerFile::parse(&ended.line()).as_ref(), Some(&ended));
    assert_eq!(
        planned(&rig, &shape(), &ended),
        Ok(Some(charge)),
        "the last attempt that a later one of its generation follows"
    );
    ended.session = (top - 1) << 32 | last;
    ended.captured.named.session = ended.session;
    assert_eq!(OwnerFile::parse(&ended.line()).as_ref(), Some(&ended));
    assert_eq!(planned(&rig, &shape(), &ended), Ok(Some(charge)));
    rig.stop_driver(disk).unwrap();

    let final_scratch = Scratch::new();
    let mut final_rig = Sim::new(&arena, shape().bytes);
    final_rig.generation = top;
    final_rig.attempts = crate::failover::records::ATTEMPTS_MAX - 2;
    let storages = Storages::default();
    let (record, mut tenure) = opened(&mut final_rig, final_scratch.path(), &storages);
    assert_eq!(
        record.session,
        Some(top << 32 | last),
        "the tenure of the final attempt"
    );
    drive(
        &mut final_rig,
        final_scratch.path(),
        &mut tenure,
        &all(Op::Fill),
    );
    let standing = kept(&final_rig, final_scratch.path());
    let cut = clean_stop(&mut final_rig, tenure).unwrap_err();
    assert_eq!(cut, Cut::new("warm-envelope Session"));
    assert!(kept(&final_rig, final_scratch.path()) == standing);
    assert_eq!((&standing.0, &standing.1), (&None, &None));
    assert!(!final_rig.attached());

    let limits = super::device::limits().unwrap();
    let reserving = super::shape::Dry::new(shape().bytes, &shape().values(), limits).unwrap();
    let next = session_at(top, (file.session as u32) / 2);
    let authority = ServingAuthority::fixture_limits_under(limits, next);
    let source = owner::sourced(layout, &file, &authority).unwrap();
    let expected = crate::storage::Volume::attach_charge(
        &shape().storage(true).unwrap(),
        &arena,
        &reserving,
        &*crate::storage::portable::scripted::ScriptedClock::trusted(),
        &crate::storage::warm_cycle::warmed(authority, source),
        rig.depth,
        crate::storage::volume_fixture::TICK,
    )
    .unwrap();
    assert_ne!(expected, charge, "the reservation limits are charged");
    let held: Vec<_> = std::iter::from_fn(|| arena.acquire(PoolKind::Reservation).ok()).collect();
    let free = arena.report(PoolKind::Reservation).free;
    assert_eq!(free, 0, "{}", held.len());
    let dry = super::shape::Dry::of(&reserving);
    rig.budget = expected;
    let fits = owner::enveloped(&rig, &dry, (&shape(), layout), &file);
    assert_eq!(fits, Ok(Some(expected)));
    rig.budget = expected - 1;
    let short = owner::enveloped(&rig, &dry, (&shape(), layout), &file);
    assert_eq!(short, Err(Cut::new("warm-envelope Envelope")));
}

/// While the live table holds reservation buffers, `owner::enveloped` over `Dry::attached` must match `Volume::attach_charge` computed with all reservation buffers free, using the same driver geometry, attach facts, and reservation limits. A budget one byte below that charge yields `Cut::new("warm-envelope Envelope")`.
#[test]
fn the_stop_s_snapshot_of_a_table_that_reports_reservation_limits_plans_the_build_s_charge() {
    use crate::storage::device::sim::{SimConfig, sim_attached};
    use crate::storage::portable::scripted::ScriptedClock;
    use crate::storage::recovery::session_at;
    use crate::storage::volume_fixture::{TICK, config_for, facts_for};
    use crate::storage::{Disk, EngineBudget, Volume, gate_fixture};
    let layout = shape().admitted().unwrap();
    let arena = shape().arena(TestPlatform::heap(4096));
    let scratch = Scratch::new();
    let dir = scratch.path();
    let mut rig = Sim::new(&arena, shape().bytes);
    let storages = Storages::default();
    let (_, mut tenure) = opened(&mut rig, dir, &storages);
    drive(&mut rig, dir, &mut tenure, &all(Op::Fill));
    let file = clean_stop(&mut rig, tenure).unwrap();
    let plain = rig.driver().unwrap();
    let dry = super::shape::Dry::of(&plain);
    let unreserved = owner::enveloped(&rig, &dry, (&shape(), layout), &file);
    let unreserved = unreserved.unwrap().unwrap();
    rig.stop_driver(plain).unwrap();

    let limits = crate::storage::ReservationLimits::new(16, 2, 250, 400).unwrap();
    let fixture = gate_fixture::limits();
    assert_ne!(limits.registrants(), fixture.registrants());
    assert_ne!(limits.report_timeout(), fixture.report_timeout());
    assert_ne!(limits.preempt_timeout(), fixture.preempt_timeout());
    let (media, depth) = (std::rc::Rc::clone(&rig.media), rig.depth);
    let transfer = arena.config().pool(PoolKind::ReadResponse).buffer_len;
    let driver = || {
        let base = config_for(7);
        let config = SimConfig {
            capacity: shape().bytes,
            max_transfer: transfer,
            queue_depth: base.queue_depth.max(u32::from(depth)),
            ..base
        };
        let facts = facts_for(shape().bytes, transfer);
        let (disk, _) = sim_attached(config, std::rc::Rc::clone(&media), facts);
        gate_fixture::reserving(disk).0.with_limits(limits)
    };
    let next = || session_at(file.session >> 32, (file.session as u32) / 2);
    let authority = ServingAuthority::fixture_limits_under(limits, next());
    let source = owner::sourced(layout, &file, &authority).unwrap();
    let reference = driver();
    let all_free = arena.report(PoolKind::Reservation);
    assert_eq!(all_free.free, all_free.count);
    let expected = Volume::attach_charge(
        &shape().storage(true).unwrap(),
        &arena,
        &reference,
        &*ScriptedClock::trusted(),
        &crate::storage::warm_cycle::warmed(authority, source),
        depth,
        TICK,
    )
    .unwrap();
    assert_ne!(expected, unreserved, "the reservation limits are charged");

    let cold = shape().storage(false).unwrap();
    let attached = Volume::attach(
        &cold,
        &arena,
        driver(),
        ScriptedClock::trusted(),
        ServingAuthority::fixture_limits_under(limits, next()),
        depth,
        TICK,
        &mut EngineBudget::new(super::owner::ENGINE_BUDGET),
    );
    let mut volume = attached.map_err(|(error, _)| error).expect("attach");
    let held = arena.report(PoolKind::Reservation);
    assert!(held.free < held.count, "the live table holds {held:?}");
    let dry = super::shape::Dry::attached(&mut volume);
    assert_eq!(dry.reservation_limits(), Some(limits));
    assert_eq!(dry.geometry(), reference.geometry());
    assert_eq!(dry.attach_facts(), reference.attach_facts());
    assert!(dry.attach_facts().is_some());
    let geometry = crate::storage::DeviceGeometry {
        capacity: 1 << 26,
        max_transfer: 16384,
        block_size: 512,
        queue_depth: 8,
    };
    assert_eq!(dry.geometry(), geometry);
    let facts = dry.attach_facts().unwrap();
    let identity = crate::storage::AttachedIdentity {
        serial: "vol0123456789abcdef0".to_owned(),
        nsid: 1,
        sector_size: 512,
        capacity: 1 << 26,
    };
    assert_eq!(facts.identity, identity);
    let start = include_str!("binding.rs") == include_str!("binding_start.rs");
    let shown = format!("{facts:?}");
    assert!(start || shown.contains("block_write: Atomic"), "{shown}");
    let decoded = facts.identify.decoded().unwrap();
    assert_eq!(
        (decoded.sectors, decoded.sector_size, decoded.awupf),
        ((1 << 26) / 512, 512, 7)
    );
    let transfer = crate::storage::device::TransferLimits {
        namespace_max: 16384,
        boundary: 0,
        command: 16384,
    };
    assert_eq!(facts.identify.transfer(), transfer);
    rig.budget = expected;
    let fits = owner::enveloped(&rig, &dry, (&shape(), layout), &file);
    assert_eq!(fits, Ok(Some(expected)));
    rig.budget = expected - 1;
    let short = owner::enveloped(&rig, &dry, (&shape(), layout), &file);
    assert_eq!(short, Err(Cut::new("warm-envelope Envelope")));
    drop(volume);
}

fn stopped_clean_in<'a>(rig: &mut Sim<'a>, dir: &std::path::Path) -> OwnerFile {
    let storages = Storages::default();
    let (_, mut tenure) = opened(rig, dir, &storages);
    drive(rig, dir, &mut tenure, &all(Op::Fill));
    clean_stop(rig, tenure).unwrap()
}

/// `superseded` returns A's clean-stop owner file from `first` after a later cold tenure on the same device acknowledges every request in `second` and stops through `stop`.
fn superseded<'a>(
    rig: &mut Sim<'a>,
    (first, second): (&std::path::Path, &std::path::Path),
    requests: &[Request],
) -> OwnerFile {
    let file = stopped_clean_in(rig, first);
    let storages = Storages::default();
    let (record, mut tenure) = opened(rig, second, &storages);
    let read = (record.open, record.reason_code.as_str(), record.fallback);
    assert_eq!(read, (Opened::Cold, "Open", false));
    assert!(record.session.unwrap() > file.session);
    let acked = drive(rig, second, &mut tenure, requests);
    assert!(
        acked.iter().all(|&outcome| outcome == Outcome::Acked),
        "{acked:?}"
    );
    stop(rig, tenure).unwrap();
    file
}

/// After B invalidates key 3, the device rejects A's owner file as `Unauthorized` even in A's original directory with its scope present.
#[test]
fn an_open_behind_a_later_tenures_acknowledged_invalidation_reads_cold_and_misses_the_key() {
    let (a, b) = (Scratch::new(), Scratch::new());
    let arena = shape().arena(TestPlatform::heap(4096));
    let mut rig = Sim::new(&arena, shape().bytes);
    let invalidated = [request(Op::Invalidate, 3)];
    let file = superseded(&mut rig, (a.path(), b.path()), &invalidated);
    let owner = state::read(a.path(), state::OWNER).unwrap();
    assert_eq!(owner, Some(file.line()), "A's owner file stands");
    assert!(state::read(a.path(), state::SCOPE).unwrap().is_some());

    let stops = rig.stops;
    let storages = Storages::default();
    let (record, mut tenure) = opened(&mut rig, a.path(), &storages);
    let read = (record.open, record.reason_code.as_str(), record.fallback);
    assert_eq!(read, (Opened::Cold, "Unauthorized", true));
    assert_eq!((rig.stops, rig.attached()), (stops, true), "no warm attach");
    assert!(record.owner_file);
    assert_eq!(record.json()["fallback"], "harness");
    let read = drive(&mut rig, a.path(), &mut tenure, &[request(Op::Get, 3)]);
    assert_eq!(read, [Outcome::Miss]);
    assert_eq!(state::read(a.path(), state::OWNER).unwrap(), None);
    stop(&mut rig, tenure).unwrap();
}

/// The device's authorization stays revoked when B's directory holds A's restored owner file and matching scope.
#[test]
fn an_owner_file_restored_alone_behind_a_later_tenure_reads_cold_and_misses_the_key() {
    let (a, b) = (Scratch::new(), Scratch::new());
    let arena = shape().arena(TestPlatform::heap(4096));
    let mut rig = Sim::new(&arena, shape().bytes);
    let invalidated = [request(Op::Invalidate, 3)];
    let file = superseded(&mut rig, (a.path(), b.path()), &invalidated);
    let scope = state::read(a.path(), state::SCOPE).unwrap().unwrap();
    state::publish(&b.anchored(), state::SCOPE, scope.as_bytes()).unwrap();
    state::publish(&b.anchored(), state::OWNER, file.line().as_bytes()).unwrap();

    let stops = rig.stops;
    let storages = Storages::default();
    let (record, mut tenure) = opened(&mut rig, b.path(), &storages);
    let read = (record.open, record.reason_code.as_str(), record.fallback);
    assert_eq!(read, (Opened::Cold, "Unauthorized", true));
    assert_eq!((rig.stops, rig.attached()), (stops, true), "no warm attach");
    let read = drive(&mut rig, b.path(), &mut tenure, &[request(Op::Get, 3)]);
    assert_eq!(read, [Outcome::Miss]);
    stop(&mut rig, tenure).unwrap();
}

/// After zeroing, B matches A's session and checkpoint counters with a different key set. Even with A's owner file and scope present, A reopens cold as `Unauthorized`, and keys unique to either fill set miss.
#[test]
fn an_owner_file_behind_a_zeroing_opens_cold_where_a_later_clean_stop_repeats_its_session_and_counters()
 {
    let (a, b) = (Scratch::new(), Scratch::new());
    let arena = shape().arena(TestPlatform::heap(4096));
    let mut rig = Sim::new(&arena, shape().bytes);
    repeated(&mut rig, (a.path(), b.path()));

    let stops = rig.stops;
    let storages = Storages::default();
    let (record, mut tenure) = opened(&mut rig, a.path(), &storages);
    let read = (record.open, record.reason_code.as_str(), record.fallback);
    assert_eq!(read, (Opened::Cold, "Unauthorized", true));
    assert_eq!((rig.stops, rig.attached()), (stops, true), "no warm attach");
    let gets = [request(Op::Get, 3), request(Op::Get, 5)];
    let read = drive(&mut rig, a.path(), &mut tenure, &gets);
    assert_eq!(read, [Outcome::Miss, Outcome::Miss]);
    assert_eq!(state::read(a.path(), state::OWNER).unwrap(), None);
    stop(&mut rig, tenure).unwrap();
}

/// After zeroing, the clean stop in `second` reproduces the `session` and `captured` values from `first` with a different key set: `first` skips key 5; `second` skips key 3. The original owner file and scope remain in `first`.
fn repeated<'a>(
    rig: &mut Sim<'a>,
    (first, second): (&std::path::Path, &std::path::Path),
) -> (OwnerFile, OwnerFile) {
    let sessions = rig.attempts;
    let stopped_without = |rig: &mut Sim<'a>, dir: &std::path::Path, key: u64| {
        let fills: Vec<_> = (all(Op::Fill).into_iter())
            .filter(|fill| fill.key != key)
            .collect();
        let storages = Storages::default();
        let (record, mut tenure) = opened(rig, dir, &storages);
        let read = (record.open, record.reason_code.as_str(), record.fallback);
        assert_eq!(read, (Opened::Cold, "Open", false));
        let acked = drive(rig, dir, &mut tenure, &fills);
        assert!(acked.iter().all(|&outcome| outcome == Outcome::Acked));
        clean_stop(rig, tenure).unwrap()
    };
    let file = stopped_without(rig, first, 5);
    zero(rig, second, &shape()).unwrap();
    rig.attempts = sessions;
    let later = stopped_without(rig, second, 3);
    assert_eq!(
        (later.session, later.captured),
        (file.session, file.captured)
    );
    let owner = state::read(first, state::OWNER).unwrap();
    assert_eq!(owner, Some(file.line()), "A's owner file stands");
    assert!(state::read(first, state::SCOPE).unwrap().is_some());
    (file, later)
}

#[test]
fn a_volume_formatted_anew_opens_cold_as_other_device_under_the_first_format_s_owner_line_and_entry()
 {
    let (a, b) = (Scratch::new(), Scratch::new());
    let arena = shape().arena(TestPlatform::heap(4096));
    let mut rig = Sim::new(&arena, shape().bytes);
    let (file, later) = repeated(&mut rig, (a.path(), b.path()));
    let compared = super::binding::FORMAT_IDS;
    assert_eq!(later.format != file.format, compared, "one ID a format");
    let first = owner::Authorization {
        serial: rig.serial().to_owned(),
        owner_sha256: super::tools::sha256_of(file.line().as_bytes()),
    };
    let name = owner::entry(rig.serial());
    state::publish(&rig.device_path, &name, first.line().as_bytes()).unwrap();

    let storages = Storages::default();
    let (record, mut tenure) = opened(&mut rig, a.path(), &storages);
    let read = (record.open, record.reason_code.as_str(), record.fallback);
    let gets = [request(Op::Get, 3), request(Op::Get, 5)];
    let served = drive(&mut rig, a.path(), &mut tenure, &gets);
    match compared {
        true => {
            assert_eq!(read, (Opened::Cold, "OtherDevice", true));
            assert_eq!(served, [Outcome::Miss, Outcome::Miss]);
            assert_eq!(state::read(a.path(), state::OWNER).unwrap(), None);
        }
        false => assert_eq!(read, (Opened::Warm, "Open", false)),
    }
    stop(&mut rig, tenure).unwrap();
}

#[test]
fn an_owner_line_that_states_no_format_id_opens_cold_once_and_warm_behind_the_next_clean_stop() {
    let scratch = Scratch::new();
    let dir = scratch.path();
    let arena = shape().arena(TestPlatform::heap(4096));
    let mut rig = Sim::new(&arena, shape().bytes);
    let file = stopped_clean_in(&mut rig, dir);
    let compared = super::binding::FORMAT_IDS;
    assert_eq!(file.format.is_some(), compared);
    let earlier = OwnerFile {
        format: None,
        ..file
    };
    authorized_owned(&rig, dir, earlier.line(), shape().bytes);

    let (sessions, stops) = (rig.sessions(), rig.stops);
    let storages = Storages::default();
    let (record, mut tenure) = opened(&mut rig, dir, &storages);
    let read = (record.open, record.reason_code.as_str(), record.fallback);
    match compared {
        true => assert_eq!(read, (Opened::Cold, "Unauthorized", true)),
        false => assert_eq!(read, (Opened::Warm, "Open", false)),
    }
    let attached = (rig.sessions(), rig.stops, rig.attached());
    assert_eq!(attached, (sessions + 1, stops, true), "one attach");
    drive(&mut rig, dir, &mut tenure, &all(Op::Fill));
    let later = clean_stop(&mut rig, tenure).unwrap();
    assert_eq!(later.format.is_some(), compared);
    let storages = Storages::default();
    let (record, mut tenure) = opened(&mut rig, dir, &storages);
    let read = (record.open, record.reason_code.as_str(), record.fallback);
    assert_eq!(read, (Opened::Warm, "Open", false));
    let hits = drive(&mut rig, dir, &mut tenure, &all(Op::Get));
    assert_eq!(hits, [Outcome::Hit; KEYS as usize]);
    stop(&mut rig, tenure).unwrap();
}

/// `launched` opens `dir` under the hooks of a fixture owner's launch. `in_service` is what the launch's words answer: whether they name the exercise `volume-in-service`.
fn launched<'s, 'a>(
    rig: &mut Sim<'a>,
    dir: &std::path::Path,
    storages: &'s Storages,
    in_service: bool,
) -> (OpenRecord, Tenure<'s, 'a, Capped<SimDisk>>) {
    let (mut clock, running) = (|| Some(0), || false);
    let mut hooks = super::commands::Windowed::of(&mut clock, 1, &running);
    hooks.in_service = in_service;
    let (record, tenure) = open(rig, dir, &shape(), storages, &mut hooks);
    let tenure = tenure.unwrap_or_else(|| panic!("{record:?}"));
    (record, tenure)
}

/// Rejects an open that takes a line without an ID in no launch, a load that compares such a line's absent ID, an open record that leaves out what the line stated or the volume's ID, and a clean stop behind it that writes no ID.
#[test]
fn volume_in_service_opens_an_authorized_line_without_an_id_warm_and_records_the_volume_s_id() {
    let scratch = Scratch::new();
    let dir = scratch.path();
    let arena = shape().arena(TestPlatform::heap(4096));
    let mut rig = Sim::new(&arena, shape().bytes);
    let storages = Storages::default();
    let (_, mut tenure) = opened(&mut rig, dir, &storages);
    let versioned = |op: Op, key: u64| Request {
        version: if key == 3 { 2 } else { 1 },
        ..request(op, key)
    };
    let again = [versioned(Op::Fill, 3)];
    for fills in [all(Op::Fill).as_slice(), &again] {
        let acked = drive(&mut rig, dir, &mut tenure, fills);
        assert!(acked.iter().all(|&outcome| outcome == Outcome::Acked));
    }
    let earlier = OwnerFile {
        format: None,
        ..clean_stop(&mut rig, tenure).unwrap()
    };
    authorized_owned(&rig, dir, earlier.line(), shape().bytes);
    // The format's ID stands at bytes 24 to 39 of the root block in slot A.
    let root: String = (rig.media.borrow()[24..40].iter())
        .map(|byte| format!("{byte:02x}"))
        .collect();

    let storages = Storages::default();
    let (record, mut tenure) = launched(&mut rig, dir, &storages, true);
    let read = (record.open, record.reason_code.as_str(), record.fallback);
    assert_eq!(read, (Opened::Warm, "Open", false));
    let row = owner::opened_row(&record, Some(&tenure));
    let compared = super::binding::FORMAT_IDS;
    let stated = serde_json::json!({"owner_line": "stated none", "volume": root});
    assert_eq!(row.get("format_id"), compared.then_some(&stated));
    let line = super::exercise::open_row(&super::exercise_tests::base(dir), 1, row);
    let opening = super::rules::Opening::parse(&line).expect(&line);
    assert_eq!((opening.open, opening.owner_file), (Opened::Warm, true));
    let classes = shape().classes;
    let mut ops = Local::new(&mut rig, &mut tenure, SEED, &classes).unwrap();
    ops.holds_version = true;
    for key in 0..KEYS {
        assert_eq!(ops.start(key, versioned(Op::Get, key)), None);
        assert_eq!(drained(&mut ops, || {}), [(key, Outcome::Hit)]);
    }
    drop(ops);

    let later = clean_stop(&mut rig, tenure).unwrap();
    let written = later.format.map(|id| format!("{id:032x}"));
    assert_eq!(written, compared.then_some(root));
    let storages = Storages::default();
    let (record, tenure) = launched(&mut rig, dir, &storages, false);
    assert_eq!((record.open, record.fallback), (Opened::Warm, false));
    let row = owner::opened_row(&record, Some(&tenure));
    assert_eq!(row.get("format_id"), None, "the line states its ID");
    stop(&mut rig, tenure).unwrap();
}

super::binding::head_form! {
/// Rejects, row by row, an open that takes a line without an ID in every launch, one that compares no ID under the exercise's word, one that takes such a line with no authorization of its digest, and one that takes it over a volume that read no ID.
#[test]
fn beside_the_line_of_volume_in_service_each_line_and_launch_opens_cold_as_before() {
    struct Row {
        what: &'static str,
        other: bool,
        authorized: bool,
        in_service: bool,
        rooted: bool,
        code: &'static str,
        loads: u32,
    }
    let taken = Row {
        what: "",
        other: false,
        authorized: true,
        in_service: true,
        rooted: true,
        code: "Unauthorized",
        loads: 0,
    };
    let rows = [
        Row {
            what: "another launch",
            in_service: false,
            ..taken
        },
        Row {
            what: "another ID",
            other: true,
            code: "OtherDevice",
            loads: 1,
            ..taken
        },
        Row {
            what: "no authorization",
            authorized: false,
            ..taken
        },
        Row {
            what: "no ID on the volume",
            rooted: false,
            code: "OtherDevice",
            loads: 1,
            ..taken
        },
    ];
    let compared = super::binding::FORMAT_IDS;
    for row in rows {
        let scratch = Scratch::new();
        let dir = scratch.path();
        let arena = shape().arena(TestPlatform::heap(4096));
        let mut rig = Sim::new(&arena, shape().bytes);
        let file = stopped_clean_in(&mut rig, dir);
        let format = file.format.filter(|_| row.other).map(|id| id ^ 1);
        let line = OwnerFile { format, ..file }.line();
        match row.authorized {
            true => authorized_owned(&rig, dir, &line, shape().bytes),
            false => owned(dir, &line, shape().bytes),
        }
        if !row.rooted {
            rig.media.borrow_mut()[..2 * crate::storage::IO_UNIT].fill(0);
        }
        let stops = rig.stops;
        let storages = Storages::default();
        let (record, mut tenure) = launched(&mut rig, dir, &storages, row.in_service);
        let read = (record.open, record.reason_code.as_str(), record.fallback);
        let stated = owner::opened_row(&record, Some(&tenure));
        assert_eq!(stated.get("format_id"), None, "{}", row.what);
        let gets = drive(&mut rig, dir, &mut tenure, &[request(Op::Get, 3)]);
        if compared || !row.authorized {
            assert_eq!(read, (Opened::Cold, row.code, true), "{}", row.what);
            assert_eq!(rig.stops - stops, row.loads, "{}: warm loads", row.what);
            assert_eq!(gets, [Outcome::Miss], "{}", row.what);
        }
        stop(&mut rig, tenure).unwrap();
    }
}
}

/// Rejects an answer to `Attach::unstated` by the hook of any other caller of `open`: the two measures' gates, the batch cell's limit, or one added later. A type without the method keeps the trait's `false`.
#[test]
fn the_fixture_owner_s_hook_alone_answers_for_a_line_without_an_id() {
    let cells = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("src/storage/device/spdk/hardware_tests");
    let mut tree = Vec::new();
    crate::oracle::guard_tests::sources(&cells, &cells, &mut tree);
    let holding = |text: &str| {
        let held = tree.iter().filter(|(_, source)| source.contains(text));
        let mut paths: Vec<_> = held.map(|(path, _)| path.as_str()).collect();
        paths.sort_unstable();
        paths
    };
    let answers = holding(concat!("fn unst", "ated(&self)"));
    assert_eq!(answers, ["cell/commands.rs", "cell/owner.rs"]);
    let commands = include_str!("commands.rs");
    let (_, hook) = (commands.split_once("\nimpl Attach for Windowed<'_> {\n")).unwrap();
    let (hook, _) = hook.split_once("\n}\n").unwrap();
    let answer = concat!("fn unst", "ated(&self)");
    assert_eq!(
        (
            hook.matches(answer).count(),
            commands.matches(answer).count()
        ),
        (1, 1)
    );
    let default = format!("{answer} -> bool {{\n        false\n    }}");
    let owner = include_str!("owner.rs");
    assert_eq!(
        (
            owner.matches(&default).count(),
            owner.matches(answer).count()
        ),
        (1, 1)
    );
    // The start tree holds no batch cell.
    if super::binding::FORMAT_IDS {
        let hooks = holding(concat!("> Attach ", "for "));
        let read = [
            "batch/run.rs",
            "cell/owner.rs",
            "cell/phases.rs",
            "cell/plan_tests/composed/run.rs",
        ];
        assert_eq!(hooks, read, "premise: the walk reads each other hook");
    }
}

#[test]
fn an_owner_line_whose_format_id_differs_from_the_root_blocks_in_one_byte_opens_cold_as_other_device()
 {
    let compared = super::binding::FORMAT_IDS;
    for byte in [0, 15] {
        let scratch = Scratch::new();
        let dir = scratch.path();
        let arena = shape().arena(TestPlatform::heap(4096));
        let mut rig = Sim::new(&arena, shape().bytes);
        let file = stopped_clean_in(&mut rig, dir);
        if let Some(format) = file.format {
            let id = format.to_be_bytes();
            let unit = crate::storage::IO_UNIT;
            let media = rig.media.borrow();
            for slot in [&media[..unit], &media[unit..2 * unit]] {
                let stored = slot.windows(id.len()).any(|window| window == id);
                assert!(stored, "a root block holds the line's 16 bytes in order");
            }
        }
        let drawn = 0x0123_4567_89ab_cdef_0011_2233_4455_6677;
        let mut other = file.format.unwrap_or(drawn).to_be_bytes();
        other[byte] ^= 1;
        let stated = OwnerFile {
            format: Some(u128::from_be_bytes(other)),
            ..file
        };
        authorized_owned(&rig, dir, stated.line(), shape().bytes);
        let storages = Storages::default();
        let (record, tenure) = opened(&mut rig, dir, &storages);
        let read = (record.open, record.reason_code.as_str(), record.fallback);
        match compared {
            true => assert_eq!(read, (Opened::Cold, "OtherDevice", true), "{byte}"),
            false => assert_eq!(read, (Opened::Warm, "Open", false), "{byte}"),
        }
        stop(&mut rig, tenure).unwrap();
    }
}

#[test]
fn a_clean_stop_refused_at_the_authorization_s_staging_name_names_the_device_directory_by_its_path()
{
    let scratch = Scratch::new();
    let dir = scratch.path();
    let arena = shape().arena(TestPlatform::heap(4096));
    let mut rig = Sim::new(&arena, shape().bytes);
    let file = stopped_clean_in(&mut rig, dir);
    let (device, name) = (rig.device_path.clone(), owner::entry(rig.serial()));
    let storages = Storages::default();
    let (record, mut tenure) = opened(&mut rig, dir, &storages);
    assert_eq!((record.open, record.fallback), (Opened::Warm, false));
    let hits = drive(&mut rig, dir, &mut tenure, &all(Op::Get));
    assert_eq!(hits, [Outcome::Hit; KEYS as usize]);
    let staging = device.join(format!("{name}.tmp"));
    std::fs::write(&staging, b"another").unwrap();
    let cut = clean_stop(&mut rig, tenure).unwrap_err();
    let text = match include_str!("binding.rs") == include_str!("binding_start.rs") {
        true => "File exists (os error 17)".to_owned(),
        false => format!(
            "the staging name \"{name}.tmp\" in {} holds an entry this write did not make: a file of 7 \
             bytes, where the write removes an empty file alone; the write leaves that entry and the \
             record as they stand",
            device.display()
        ),
    };
    assert_eq!(cut, Cut::new(format!("owner-file AlreadyExists: {text}")));
    assert_eq!(std::fs::read(&staging).unwrap(), b"another");
    assert_eq!(state::read(dir, state::OWNER).unwrap(), Some(file.line()));
}

fn submitted(rig: &Sim<'_>) -> Vec<(Operation, u64, u32)> {
    use crate::storage::device::sim::Captured as Seen;
    let capture = rig.control().unwrap().capture();
    assert!(!capture.overflow);
    let submitted = |event: &Seen| match event {
        Seen::Submitted {
            operation, device, ..
        } => Some((*operation, device.start(), device.byte_len())),
        Seen::Delivered { .. } => None,
    };
    let commands: Vec<_> = capture.events.iter().filter_map(submitted).collect();
    let whole = "the capture holds every command the attached device accepted";
    assert_eq!(capture.accepted, commands.len() as u64, "{whole}");
    commands
}

#[test]
fn a_warm_restart_reads_the_two_root_slots_and_its_checkpoint_slot_and_writes_nothing() {
    let scratch = Scratch::new();
    let dir = scratch.path();
    let arena = shape().arena(TestPlatform::heap(4096));
    let mut rig = Sim::new(&arena, shape().bytes);
    stopped_clean_in(&mut rig, dir);
    let storages = Storages::default();
    let (record, tenure) = opened(&mut rig, dir, &storages);
    assert_eq!((record.open, record.fallback), (Opened::Warm, false));
    let commands = submitted(&rig);
    let read = |start, len| (Operation::Read, start, len);
    let restart = [read(0, 4096), read(4096, 4096), read(36864, 8192)];
    assert_eq!(commands, restart);
    stop(&mut rig, tenure).unwrap();
}

#[test]
fn a_clean_stop_whose_draw_fails_is_cut_with_the_owner_file_its_scope_line_and_the_authorization_as_they_stood()
 {
    let scratch = Scratch::new();
    let dir = scratch.path();
    let arena = shape().arena(TestPlatform::heap(4096));
    let mut rig = Sim::new(&arena, shape().bytes);
    let file = stopped_clean_in(&mut rig, dir);
    let (device, name) = (rig.device_path.clone(), owner::entry(rig.serial()));
    let read = |rig: &Sim<'_>| {
        let (owner, scope, media) = kept(rig, dir);
        ((owner, scope, state::read(&device, &name).unwrap()), media)
    };
    let storages = Storages::default();
    let (warm, tenure) = opened(&mut rig, dir, &storages);
    assert_eq!((warm.open, warm.fallback), (Opened::Warm, false));
    let standing = read(&rig);
    let (owner, scope, authorization) = &standing.0;
    assert_eq!(owner, &Some(file.line()));
    assert!(scope.is_some() && authorization.is_some());

    let (mut admissions, mut draws) = (0, 0);
    let mut admit = || {
        admissions += 1;
        Ok(())
    };
    let failing = |_: &mut [u8; 16]| {
        draws += 1;
        Err(crate::entropy::EntropyError::Unavailable { code: 5 })
    };
    let cut = owner::clean_stop_by(&mut rig, tenure, &mut admit, failing).unwrap_err();
    assert_eq!(cut, Cut::new("owner-nonce Unavailable { code: 5 }"));
    assert_eq!((admissions, draws), (1, 1), "no unit's admission");
    let after = read(&rig);
    assert_eq!(
        after.0, standing.0,
        "the owner file, the scope line, the authorization"
    );
    assert!(after.1 == standing.1, "the medium stands");
    assert!(!rig.attached());

    let storages = Storages::default();
    let (warm, tenure) = opened(&mut rig, dir, &storages);
    assert_eq!((warm.open, warm.fallback), (Opened::Warm, false));
    stop(&mut rig, tenure).unwrap();
}

/// A clean stop binds the device serial to the SHA-256 of the owner line. A read-only warm tenure ending in `stop` preserves that binding for the next warm open.
#[test]
fn a_warm_tenure_that_only_reads_keeps_the_authorization_of_the_next_warm_open() {
    let scratch = Scratch::new();
    let dir = scratch.path();
    let arena = shape().arena(TestPlatform::heap(4096));
    let mut rig = Sim::new(&arena, shape().bytes);
    let file = stopped_clean_in(&mut rig, dir);
    let (device, name) = (rig.device_path.clone(), owner::entry(rig.serial()));
    let standing = owner::Authorization {
        serial: super::sim::SERIAL.to_owned(),
        owner_sha256: super::tools::sha256_of(file.line().as_bytes()),
    };
    let authorization = state::read(&device, &name).unwrap();
    assert_eq!(authorization, Some(standing.line()));
    for _ in 0..2 {
        let storages = Storages::default();
        let ((), reached) = scripted(Vec::new(), Box::new(|_| {}), || {
            let (warm, mut tenure) = opened(&mut rig, dir, &storages);
            assert_eq!((warm.open, warm.fallback), (Opened::Warm, false));
            let hits = drive(&mut rig, dir, &mut tenure, &all(Op::Get));
            assert_eq!(hits, [Outcome::Hit; KEYS as usize]);
            stop(&mut rig, tenure).unwrap();
        });
        assert_eq!(reached, [], "a read-only tenure reaches no record step");
        assert_eq!(state::read(&device, &name).unwrap(), authorization);
    }
}

/// The first clean stop creates the device directory with mode 0700 and the serial's authorization as its sole entry.
#[test]
fn the_first_clean_stop_makes_the_device_directory() {
    use std::os::unix::fs::PermissionsExt;
    let scratch = Scratch::new();
    let dir = scratch.path();
    let arena = shape().arena(TestPlatform::heap(4096));
    let mut rig = Sim::new(&arena, shape().bytes);
    let device = rig.device_path.clone();
    assert!(std::fs::symlink_metadata(&device).is_err());
    let storages = Storages::default();
    let (record, tenure) = opened(&mut rig, dir, &storages);
    assert_eq!((record.open, record.fallback), (Opened::Cold, false));
    stop(&mut rig, tenure).unwrap();
    zero(&mut rig, dir, &shape()).unwrap();
    assert!(std::fs::symlink_metadata(&device).is_err());

    stopped_clean_in(&mut rig, dir);
    let meta = std::fs::symlink_metadata(&device).unwrap();
    assert!(meta.is_dir());
    assert_eq!(meta.permissions().mode() & 0o7777, 0o700);
    let names: Vec<_> = (std::fs::read_dir(&device).unwrap())
        .map(|entry| entry.unwrap().file_name().into_string().unwrap())
        .collect();
    assert_eq!(names, [owner::entry(super::sim::SERIAL)]);
}

/// After the device's authorization is revoked, the next open reports `Unauthorized`, opens cold and retires the owner file. The following open is an ordinary cold open.
#[test]
fn an_owner_file_with_no_authorization_opens_cold_and_the_cold_open_retires_it() {
    let scratch = Scratch::new();
    let dir = scratch.path();
    let arena = shape().arena(TestPlatform::heap(4096));
    let mut rig = Sim::new(&arena, shape().bytes);
    let file = stopped_clean_in(&mut rig, dir);
    let name = owner::entry(rig.serial());
    let sibling = owner::entry("another-serial");
    state::publish(&rig.device_path, &sibling, b"kept\n").unwrap();
    state::publish(&rig.device_path, "unrelated", b"other\n").unwrap();
    owner::revoke(
        owner::held_device(&rig.device_path).unwrap().as_ref(),
        rig.serial(),
    )
    .unwrap();
    assert_eq!(state::read(&rig.device_path, &name).unwrap(), None);
    let kept = state::read(&rig.device_path, &sibling).unwrap();
    assert_eq!(kept.as_deref(), Some("kept\n"));
    let other = state::read(&rig.device_path, "unrelated").unwrap();
    assert_eq!(other.as_deref(), Some("other\n"));
    std::fs::remove_file(rig.device_path.join(&sibling)).unwrap();
    std::fs::remove_file(rig.device_path.join("unrelated")).unwrap();
    assert_eq!(state::read(dir, state::OWNER).unwrap(), Some(file.line()));

    let storages = Storages::default();
    let (record, tenure) = opened(&mut rig, dir, &storages);
    let read = (record.open, record.reason_code.as_str(), record.fallback);
    assert_eq!(read, (Opened::Cold, "Unauthorized", true));
    assert!(record.owner_file);
    assert_eq!(state::read(dir, state::OWNER).unwrap(), None);
    stop(&mut rig, tenure).unwrap();
    let storages = Storages::default();
    let (record, tenure) = opened(&mut rig, dir, &storages);
    let read = (record.open, record.reason_code.as_str(), record.fallback);
    assert_eq!(read, (Opened::Cold, "Open", false));
    assert!(!record.owner_file);
    stop(&mut rig, tenure).unwrap();
}

#[test]
fn the_authorization_line_of_a_fixed_value_is_one_literal() {
    let authorization = owner::Authorization {
        serial: "vol0made".to_owned(),
        owner_sha256: "ab".repeat(32),
    };
    let line = concat!(
        r#"{"form":1,"owner_sha256":"#,
        r#""abababababababababababababababababababababababababababababababab","#,
        r#""serial":"vol0made"}"#,
        "\n"
    );
    assert_eq!(authorization.line(), line);
    let entry = owner::entry("vol0made");
    assert_eq!(entry, super::tools::sha256_of(b"vol0made"));
    assert_eq!(entry.len(), 64);
}

/// A warm open requires a canonical authorization within `AUTHORIZATION_LIMIT` that matches the device serial and the owner file's digest. Each invalid record here opens cold as the `Unauthorized` fallback with `record.owner_file` true; the clean stop's own record opens warm.
#[test]
fn an_authorization_of_another_serial_digest_or_form_opens_cold_as_the_fallback() {
    let limit = state::AUTHORIZATION_LIMIT;
    const ROWS: usize = 12;
    let rows = |file: &OwnerFile| -> [(Vec<u8>, Opened, &str); ROWS] {
        let digest = super::tools::sha256_of(file.line().as_bytes());
        let of = |serial: &str, owner_sha256: &str| owner::Authorization {
            serial: serial.to_owned(),
            owner_sha256: owner_sha256.to_owned(),
        };
        let own = of(super::sim::SERIAL, &digest).line();
        let mut long = own.clone().into_bytes();
        long.resize(limit + 1, b' ');
        let mut binary = own.clone().into_bytes();
        binary[2] = 0xff;
        [
            (own.clone().into_bytes(), Opened::Warm, "Open"),
            (Vec::new(), Opened::Cold, "Unauthorized"),
            (
                of("vol0another", &digest).line().into_bytes(),
                Opened::Cold,
                "Unauthorized",
            ),
            (
                of(super::sim::SERIAL, &"0".repeat(64)).line().into_bytes(),
                Opened::Cold,
                "Unauthorized",
            ),
            (
                own.replace("\"form\":1", "\"form\":2").into_bytes(),
                Opened::Cold,
                "Unauthorized",
            ),
            (format!("{own} ").into_bytes(), Opened::Cold, "Unauthorized"),
            (
                own.replace("\"form\":1,", "").into_bytes(),
                Opened::Cold,
                "Unauthorized",
            ),
            (
                own.replace(",\"serial\"", ",\"serial\":\"a\",\"serial\"")
                    .into_bytes(),
                Opened::Cold,
                "Unauthorized",
            ),
            (
                format!("{own}{own}").into_bytes(),
                Opened::Cold,
                "Unauthorized",
            ),
            (
                own.trim_end().as_bytes().to_vec(),
                Opened::Cold,
                "Unauthorized",
            ),
            (long, Opened::Cold, "Unauthorized"),
            (binary, Opened::Cold, "Unauthorized"),
        ]
    };
    for row in 0..ROWS {
        let scratch = Scratch::new();
        let dir = scratch.path();
        let arena = shape().arena(TestPlatform::heap(4096));
        let mut rig = Sim::new(&arena, shape().bytes);
        let file = stopped_clean_in(&mut rig, dir);
        let (bytes, open, label) = rows(&file)[row].clone();
        let name = owner::entry(rig.serial());
        state::publish(&rig.device_path, &name, &bytes).unwrap();
        let stops = rig.stops;
        let storages = Storages::default();
        let (record, tenure) = opened(&mut rig, dir, &storages);
        let read = (record.open, record.reason_code.as_str(), record.fallback);
        assert_eq!(read, (open, label, open == Opened::Cold), "row {row}");
        assert!(record.owner_file, "row {row}");
        assert_eq!((rig.stops, rig.attached()), (stops, true), "row {row}");
        if open == Opened::Cold {
            let standing = state::read_bounded(&rig.device_path, &name, 0).unwrap();
            assert_eq!(standing, None, "row {row}");
            assert_eq!(state::read(dir, state::OWNER).unwrap(), None, "row {row}");
        }
        stop(&mut rig, tenure).unwrap();
    }
}

#[test]
fn an_unreadable_authorization_refuses_the_open_the_zeroing_and_the_clean_stop() {
    use std::os::unix::fs::PermissionsExt;
    let scratch = Scratch::new();
    let dir = scratch.path();
    let arena = shape().arena(TestPlatform::heap(4096));
    let mut rig = Sim::new(&arena, shape().bytes);
    let file = stopped_clean_in(&mut rig, dir);
    let (device, name) = (rig.device_path.clone(), owner::entry(rig.serial()));
    let mode = |bits| std::fs::set_permissions(&device, std::fs::Permissions::from_mode(bits));
    let entry = device.join(&name);
    let directory = || {
        std::fs::remove_file(&entry).unwrap();
        std::fs::create_dir(&entry).unwrap();
    };
    type Refusal<'r> = (&'r dyn Fn(), &'r dyn Fn(), (&'r str, &'r str), &'r str);
    let aside = device.with_file_name("aside");
    let linked = || {
        std::fs::rename(&device, &aside).unwrap();
        std::os::unix::fs::symlink(&aside, &device).unwrap();
    };
    let unlinked = || {
        std::fs::remove_file(&device).unwrap();
        std::fs::rename(&aside, &device).unwrap();
    };
    let shared = format!("owner {} mode 755", own_uid());
    let refusals: [Refusal<'_>; 3] = [
        (
            &|| mode(0o755).unwrap(),
            &|| mode(0o700).unwrap(),
            ("device-directory", &shared),
            &format!("device-directory {shared}"),
        ),
        (
            &directory,
            &|| std::fs::remove_dir(&entry).unwrap(),
            ("owner-file", "authorization InvalidData"),
            "owner-file AlreadyExists",
        ),
        (
            &linked,
            &unlinked,
            ("device-directory", "view NotADirectory"),
            "device-directory view NotADirectory",
        ),
    ];
    for (refuse, restore, (code, reason), zeroing) in refusals {
        let line = state::read(&device, &name).unwrap();
        refuse();
        let sessions = rig.sessions();
        let storages = Storages::default();
        let (record, tenure) = open(&mut rig, dir, &shape(), &storages, &mut || Ok(()));
        assert!(tenure.is_none());
        let read = (
            record.open,
            record.reason_code.as_str(),
            record.reason.as_deref(),
        );
        assert_eq!(read, (Opened::Refused, code, Some(reason)));
        assert_eq!((rig.sessions(), rig.attached()), (sessions, false));
        let cut = zero(&mut rig, dir, &shape()).unwrap_err();
        assert_eq!(cut.what, zeroing);
        assert_eq!(state::read(dir, state::OWNER).unwrap(), Some(file.line()));
        restore();
        if let Some(line) = line {
            state::publish(&device, &name, line.as_bytes()).unwrap();
        }
    }
    let storages = Storages::default();
    let (warm, mut tenure) = opened(&mut rig, dir, &storages);
    assert_eq!(warm.open, Opened::Warm);
    drive(&mut rig, dir, &mut tenure, &[request(Op::Get, 0)]);
    mode(0o755).unwrap();
    let cut = clean_stop(&mut rig, tenure).unwrap_err();
    assert_eq!(cut.what, format!("device-directory {shared}"));
    assert_eq!(state::read(dir, state::OWNER).unwrap(), Some(file.line()));
    mode(0o700).unwrap();
}

/// `owner::authorize` and `owner::authorized` each hold an authorization line to the owner file's inclusive byte limit.
#[test]
fn an_authorization_at_its_bound_admits_and_one_byte_past_it_does_not() {
    let scratch = Scratch::new();
    let dir = scratch.path();
    let arena = shape().arena(TestPlatform::heap(4096));
    let mut rig = Sim::new(&arena, shape().bytes);
    let file = stopped_clean_in(&mut rig, dir);
    let limit = state::AUTHORIZATION_LIMIT;
    assert_eq!(limit, state::OWNER_LIMIT);
    let line = file.line();
    let of = |serial: &str| owner::Authorization {
        serial: serial.to_owned(),
        owner_sha256: super::tools::sha256_of(line.as_bytes()),
    };
    let pad = limit - of(super::sim::SERIAL).line().len();
    for extra in [0, 1] {
        rig.serial = format!("{}{}", super::sim::SERIAL, "a".repeat(pad + extra));
        let record = of(&rig.serial).line();
        assert_eq!(record.len(), limit + extra);
        let published = owner::authorize(&rig, rig.device_dir().unwrap(), line.as_bytes());
        if extra == 0 {
            published.unwrap();
        } else {
            let cut = published.unwrap_err();
            assert_eq!(cut.what, format!("owner-authorization {} bytes", limit + 1));
            let name = owner::entry(&rig.serial);
            assert_eq!(
                state::read_bounded(&rig.device_path, &name, limit).unwrap(),
                None
            );
            state::publish(&rig.device_path, &name, record.as_bytes()).unwrap();
        }
        assert_eq!(
            owner::authorized(
                owner::held_device(&rig.device_path).unwrap().as_ref(),
                rig.serial(),
                &file
            ),
            Ok(extra == 0),
            "{extra}"
        );
    }
}

#[test]
fn a_clean_stop_cut_at_an_authorization_publish_step_publishes_no_scope_or_owner_file() {
    let scratch = Scratch::new();
    let dir = scratch.path();
    let arena = shape().arena(TestPlatform::heap(4096));
    let mut rig = Sim::new(&arena, shape().bytes);
    zero(&mut rig, dir, &shape()).unwrap();
    let (device, name) = (rig.device_path.clone(), owner::entry(rig.serial()));
    let (pass, failed) = (Scripted::Pass, Scripted::Errno(libc::EIO));
    let rows = [
        (RecordStep::Create, 0),
        (RecordStep::Write, 0),
        (RecordStep::FileSync, 0),
        (RecordStep::Rename, 0),
        (RecordStep::DirectorySync, 1),
    ];
    for (step, passes) in rows {
        let storages = Storages::default();
        let (record, mut tenure) = opened(&mut rig, dir, &storages);
        assert_eq!((record.open, record.owner_file), (Opened::Cold, false));
        drive(&mut rig, dir, &mut tenure, &all(Op::Fill));
        state::remove(dir, state::SCOPE).unwrap();
        let mut script = vec![(step, pass); passes];
        script.push((step, failed));
        let (stopped, reached) =
            scripted(script, Box::new(|_| {}), || clean_stop(&mut rig, tenure));
        let stopped = stopped.unwrap_err();
        assert!(
            stopped.what.starts_with("owner-authorization "),
            "{stopped:?}"
        );
        assert!(reached.contains(&(step, Some(failed))), "{reached:?}");
        assert_eq!(state::read(dir, state::OWNER).unwrap(), None, "{step:?}");
        assert_eq!(state::read(dir, state::SCOPE).unwrap(), None, "{step:?}");
        assert!(!device.join(format!("{name}.tmp")).exists(), "{step:?}");
        assert!(!rig.attached());
    }
    let storages = Storages::default();
    let (record, tenure) = opened(&mut rig, dir, &storages);
    assert_eq!((record.open, record.owner_file), (Opened::Cold, false));
    assert!(!record.fallback);
    stop(&mut rig, tenure).unwrap();
}

type Trace = Vec<(RecordStep, Option<Scripted>)>;

/// `script` and `observe` apply only to `clean_stop`; `observe` runs at each record step.
fn read_and_stopped<'a>(
    rig: &mut Sim<'a>,
    dir: &std::path::Path,
    script: Vec<(RecordStep, Scripted)>,
    observe: Box<dyn FnMut(RecordStep)>,
) -> (Result<OwnerFile, Cut>, Trace) {
    let storages = Storages::default();
    let (warm, mut tenure) = opened(rig, dir, &storages);
    assert_eq!((warm.open, warm.fallback), (Opened::Warm, false));
    let hits = drive(rig, dir, &mut tenure, &all(Op::Get));
    assert_eq!(hits, [Outcome::Hit; KEYS as usize]);
    scripted(script, observe, || clean_stop(rig, tenure))
}

/// A clean stop publishes the owner file last, so the final occurrence of each selected `RecordStep` in the uncut trace identifies the owner-file operation to fail.
#[test]
fn a_clean_stop_that_fails_ahead_of_renaming_its_owner_file_leaves_none_and_the_device_opens_cold()
{
    let scratch = Scratch::new();
    let dir = scratch.path();
    let arena = shape().arena(TestPlatform::heap(4096));
    let mut rig = Sim::new(&arena, shape().bytes);
    let (device, name) = (rig.device_path.clone(), owner::entry(rig.serial()));
    let failed = Scripted::Errno(libc::EIO);
    let kind = std::io::Error::from_raw_os_error(libc::EIO).kind();
    let mut uncut = None;
    let rows = [
        None,
        Some(RecordStep::Create),
        Some(RecordStep::Write),
        Some(RecordStep::FileSync),
        Some(RecordStep::Rename),
    ];
    for row in rows {
        zero(&mut rig, dir, &shape()).unwrap();
        let earlier = stopped_clean_in(&mut rig, dir);
        let Some((step, uncut)) = row.zip(uncut.as_ref()) else {
            let (whole, reached) = read_and_stopped(&mut rig, dir, Vec::new(), Box::new(|_| {}));
            assert!(whole.is_ok(), "{whole:?}");
            uncut = Some(reached);
            continue;
        };
        let reaches = |(at, _): &&(RecordStep, Option<Scripted>)| *at == step;
        let passes = uncut.iter().filter(reaches).count().checked_sub(1);
        let passes = passes.unwrap_or_else(|| panic!("an uncut stop reaches no {step:?}"));
        let mut script = vec![(step, Scripted::Pass); passes];
        script.push((step, failed));
        let (stopped, reached) = read_and_stopped(&mut rig, dir, script, Box::new(|_| {}));
        let cut = Cut::new(format!("owner-file {kind:?}"));
        assert_eq!(stopped.err(), Some(cut), "{step:?}");
        let last = reached.iter().rev().find(reaches);
        assert_eq!(last, Some(&(step, Some(failed))), "{step:?}");
        assert!(!rig.attached(), "{step:?}");
        assert_eq!(state::read(dir, state::OWNER).unwrap(), None, "{step:?}");
        assert!(!state::staged(dir, state::OWNER), "{step:?}");
        let scope = state::read(dir, state::SCOPE).unwrap();
        let scope = scope.and_then(|line| OwnerScope::parse(&line));
        let scope = scope.unwrap_or_else(|| panic!("{step:?}: no scope line"));
        let stood = super::tools::sha256_of(earlier.line().as_bytes());
        assert_ne!(scope.owner_sha256, stood, "{step:?}: the cut stop's line");
        let authorization = owner::Authorization {
            serial: super::sim::SERIAL.to_owned(),
            owner_sha256: scope.owner_sha256,
        };
        let published = state::read(&device, &name).unwrap();
        assert_eq!(published, Some(authorization.line()), "{step:?}");

        let storages = Storages::default();
        let (record, mut tenure) = opened(&mut rig, dir, &storages);
        let read = (
            record.open,
            record.reason_code.as_str(),
            record.owner_file,
            record.fallback,
        );
        assert_eq!(read, (Opened::Cold, "Open", false, false), "{step:?}");
        assert_eq!(state::read(&device, &name).unwrap(), None, "{step:?}");
        let missed = drive(&mut rig, dir, &mut tenure, &[request(Op::Get, 0)]);
        assert_eq!(missed, [Outcome::Miss], "{step:?}");
        stop(&mut rig, tenure).unwrap();
    }
}

#[test]
fn a_clean_stop_that_fails_syncing_its_renamed_owner_file_leaves_it_authorized_and_the_device_opens_warm()
 {
    use std::cell::RefCell;
    use std::rc::Rc;
    let scratch = Scratch::new();
    let dir = scratch.path();
    let arena = shape().arena(TestPlatform::heap(4096));
    let mut rig = Sim::new(&arena, shape().bytes);
    let (device, name) = (rig.device_path.clone(), owner::entry(rig.serial()));
    let earlier = stopped_clean_in(&mut rig, dir).line();
    let syncs = Rc::new(RefCell::new(Vec::new()));
    let (seen, read) = (syncs.clone(), dir.to_owned());
    let observe = move |step| {
        if step == RecordStep::DirectorySync {
            let line = state::read(&read, state::OWNER).unwrap();
            let new = line.is_some_and(|line| !line.is_empty() && line != earlier);
            seen.borrow_mut().push(new);
        }
    };
    let (whole, _) = read_and_stopped(&mut rig, dir, Vec::new(), Box::new(observe));
    let whole = whole.unwrap();
    let ahead = syncs.borrow().iter().position(|&new| new);
    let ahead = ahead.unwrap_or_else(|| panic!("no sync behind a new owner line: {syncs:?}"));

    let failed = Scripted::Errno(libc::EIO);
    let kind = std::io::Error::from_raw_os_error(libc::EIO).kind();
    let mut script = vec![(RecordStep::DirectorySync, Scripted::Pass); ahead];
    script.push((RecordStep::DirectorySync, failed));
    let (stopped, reached) = read_and_stopped(&mut rig, dir, script, Box::new(|_| {}));
    let cut = Cut::new(format!("owner-file {kind:?}"));
    assert_eq!(stopped.err(), Some(cut));
    assert!(
        reached.contains(&(RecordStep::DirectorySync, Some(failed))),
        "{reached:?}"
    );
    assert!(!rig.attached());
    let line = state::read(dir, state::OWNER).unwrap().unwrap_or_default();
    let file = OwnerFile::parse(&line).unwrap_or_else(|| panic!("the owner file: {line:?}"));
    assert!(file.session > whole.session);
    assert_eq!(
        (file.serial.as_str(), file.captured.entries),
        (super::sim::SERIAL, KEYS as usize)
    );
    let digest = super::tools::sha256_of(line.as_bytes());
    let scope = OwnerScope {
        run: super::sim::RUN.to_owned(),
        cycle: super::sim::CYCLE,
        bytes: shape().bytes,
        owner_sha256: digest.clone(),
    };
    assert_eq!(state::read(dir, state::SCOPE).unwrap(), Some(scope.line()));
    let authorization = owner::Authorization {
        serial: super::sim::SERIAL.to_owned(),
        owner_sha256: digest,
    };
    let published = state::read(&device, &name).unwrap();
    assert_eq!(published, Some(authorization.line()));
    assert!(!state::staged(dir, state::OWNER));

    let storages = Storages::default();
    let (record, mut tenure) = opened(&mut rig, dir, &storages);
    let read = (
        record.open,
        record.reason_code.as_str(),
        record.owner_file,
        record.fallback,
    );
    assert_eq!(read, (Opened::Warm, "Open", true, false));
    assert!(record.session > Some(file.session));
    let hits = drive(&mut rig, dir, &mut tenure, &all(Op::Get));
    assert_eq!(hits, [Outcome::Hit; KEYS as usize]);
    stop(&mut rig, tenure).unwrap();
}

#[test]
fn both_usage_texts_state_the_device_directory_and_the_authorization_s_limits() {
    let folded = |text: &str| text.split_whitespace().collect::<Vec<_>>().join(" ");
    let directory = format!("the device directory {}", super::device::DEVICE_DIR);
    let stated = [
        directory.as_str(),
        "under the hex SHA-256 of the volume's serial",
        "opens cold as the fallback with the reason Unauthorized",
        "revoke the line durably ahead of their first write",
        "no lock spans two state directories",
        "A state directory at, inside or holding the device directory is refused (state-directory)",
        "and an unreadable line refuses the open (owner-file)",
        "A device directory that is no directory of mode 0700 of the cell's user refuses an open, a clean stop and a zeroing alike (device-directory)",
        "none that overlap",
        "A tenure on another host revokes nothing here",
        "or a line restored from a copy, lie outside the claim",
        "a medium and line rolled back together",
        "The state directory's owner lock holds one user of the device from the line's read through each revocation inside that directory",
        "any other owner file that passes those checks and fits the shape's layout opens cold",
        "by its spelling or by its resolved path",
        "Every tenure must see the host's device directory",
        "is refused (device-directory) ahead of any use of the device directory",
        "or by its device and inode where a bind mount gives one directory two names",
        "as is one at or inside a staging name /var/lib/.kestrike-cell.staging.<pid>",
        "These checks read the two directories and their ancestors alone: a mount of the device directory below the state directory is read by none of them, and the host's layout must not make one",
        "the caller's root must be the same mount as process 1's root, by its mount id",
        "whose mount namespace, root, /var/lib or /var/lib/kestrike-cell is not the one process 1 of the host sees, or cannot be compared with it",
        "or whose /var/lib or an ancestor of it is owned by a user other than root or writable by its group or others",
        "The operator's precondition: /var/lib and its ancestors stay in place and visible during each tenure and between successive tenures of the device, across reboots too, with no host mount that redirects or hides /var/lib or the device directory. The cell does not detect a breach of that precondition, and the claim holds only while it is kept",
        "An open, a clean stop and a zeroing each open the device directory once, with no link followed at its name, read its type, owner and mode on that descriptor, and read, remove and write the line through it",
        "The open's descriptor lives as long as its tenure, and the tenure's first fill or invalidation revokes the line through it",
        "A device directory that is moved away between two tenures takes its line along, and the next open goes cold (Unauthorized)",
        "A directory that was moved away or replaced must not be put back once a tenure or a zeroing ran without it: that tenure or zeroing revoked nothing in it, and the line it kept would name an owner file of an earlier tenure again",
        "The holds cover an exchange during one open, clean stop, zeroing or tenure, and no time between two tenures",
        "One that is moved away or replaced between a tenure's open and its clean stop cuts the stop (`device-directory moved`) ahead of the owner file's retirement and of the checkpoint's writes: the owner file, its scope line and the line stay as they stood, and the stop writes no line elsewhere",
        "A clean stop makes the device directory only where its tenure's open found none and none stands at the stop",
        "Another ID, or a device that holds none, shuts the warm volume and opens cold as the fallback with the reason OtherDevice, on a volume of the kind ebs as on nvme and hdd, whose root gate answers that word for another label",
        "An owner line without the ID, as an earlier build wrote it, opens cold once with the reason Unauthorized, and the clean stop behind it writes a line with the ID",
        "A build of the binding file's start form writes no ID and compares none; it loads a line that states one by the line's digest, which holds the ID",
        "A load that its root gate or its checkpoint refuses keeps that refusal's reason, whatever ID its volume read",
        "A build ahead of the ID reads a line that states one as no canonical owner line and opens cold as the fallback with the reason OwnerFile",
        "Every build that runs a tenure on the device must hold the authorization: a tenure that a build without it runs in another state directory revokes nothing, and the first directory's next open then attempts a warm load behind it; the load's own checks of the session and of the checkpoint it reads from the medium decide whether that open is warm",
        "A creator tries the lock up to 100 times and pauses 10 ms between a try that finds it held and the next; where the hundredth try still finds it held, the clean stop is cut with `owner-authorization WouldBlock`",
        "A device directory that is a symbolic link, or that holds an entry that is itself a directory, is refused the same way (device-directory)",
        "A staging directory a process left when it ended stays until the operator removes it with `rmdir /var/lib/.kestrike-cell.staging.<pid>`, or until a later process given the same ID removes it at a first creation of its own, while it stands empty",
        "a file or a non-empty directory there, or a lock file that is no private regular file of the cell's user, cuts the stop (owner-authorization)",
        "while it holds the lock of the file /var/lib/.kestrike-cell.staging.lock, which it creates with mode 0600 and leaves in place",
        "The owner line holds 128 bits drawn at that stop: a later clean stop draws its own 128 bits, so its owner line differs from an earlier one's unless the two draws are equal",
        "A failed draw cuts the stop with `owner-nonce` ahead of the warm-envelope charge and of the checkpoint's writes: the owner file, its scope line and the authorization stay as they stood. The stop still runs the volume's shutdown",
    ];
    for usage in [super::exercise::USAGE, super::inputs::USAGE] {
        let usage = folded(usage);
        for sentence in stated {
            assert_eq!(usage.matches(sentence).count(), 1, "{sentence}");
        }
    }
    let own = [
        (
            super::exercise::USAGE,
            "each command refuses such a KESTRIKE_CELL_STATE ahead of any act",
        ),
        (
            super::inputs::USAGE,
            "the run refuses such a KESTRIKE_CELL_STATE as it reads its inputs, ahead of any act",
        ),
        (
            super::exercise::USAGE,
            "Where a check cannot read the device directory or /var/lib, for a cause other than an absent entry, each command but stop exits 2 (`device-directory view <kind>`). stop goes on there to end the unit and release the device, unless the checks that need no such read show such a KESTRIKE_CELL_STATE.",
        ),
        (
            super::inputs::USAGE,
            "Where a check cannot read the device directory or /var/lib, for a cause other than an absent entry, the run is refused as it reads its inputs (`device-directory view <kind>`).",
        ),
        (
            super::inputs::USAGE,
            "A run cut there ends with exit 1 and that cut in RECORD: the rows of load, steady and saturation stay in its samples file as measured, and it holds no restart and no refill row, so no warm row of that run counts.",
        ),
    ];
    for (usage, sentence) in own {
        assert_eq!(folded(usage).matches(sentence).count(), 1, "{sentence}");
    }
}

#[test]
fn an_open_and_a_zeroing_refuse_a_state_directory_that_holds_or_lies_inside_the_device_directory() {
    let arena = shape().arena(TestPlatform::heap(4096));
    let mut rig = Sim::new(&arena, shape().bytes);
    let device = rig.device_path.clone();
    let holding = device.parent().unwrap().to_owned();
    private(&device);
    let inside = device.join("state");
    private(&inside);
    let unmade = holding.join("unmade");
    let later = unmade.join("device");
    let rows = [
        (&device, device.clone()),
        (&device, holding.clone()),
        (&device, inside.clone()),
        (&later, unmade.clone()),
        (&later, later.clone()),
        (&later, later.join("state")),
    ];
    for (device, dir) in &rows {
        rig.device_path = (*device).clone();
        let sessions = rig.sessions();
        let storages = Storages::default();
        let (record, tenure) = open(&mut rig, dir, &shape(), &storages, &mut || Ok(()));
        assert!(tenure.is_none(), "{dir:?}");
        assert_eq!(record.reason_code, "state-directory", "{dir:?}");
        assert_eq!((rig.sessions(), rig.attached()), (sessions, false));
        let cut = zero(&mut rig, dir, &shape()).unwrap_err();
        assert_eq!(cut.what, "state-directory", "{dir:?}");
    }
    assert!(std::fs::symlink_metadata(&unmade).is_err());
    let names: Vec<_> = (std::fs::read_dir(&device).unwrap())
        .map(|entry| entry.unwrap().file_name().into_string().unwrap())
        .collect();
    assert_eq!(names, ["state"]);
}

fn first_retired(marks: &[Mark]) -> usize {
    synced_behind(marks, (marks.iter()).position(at(RecordStep::Unlink)))
}

fn unlinks(marks: &[Mark]) -> usize {
    let unlink = |mark: &&Mark| matches!(mark, Mark::Step(RecordStep::Unlink, _));
    marks.iter().filter(unlink).count()
}

#[test]
fn the_authorization_s_revocation_is_synced_ahead_of_the_cold_attach_and_the_first_accepted_write()
{
    let scratch = Scratch::new();
    let dir = scratch.path();
    let arena = shape().arena(TestPlatform::heap(4096));
    let mut rig = Sim::new(&arena, shape().bytes);
    let accepted = |rig: &Sim<'_>| rig.control().unwrap().accepted(Operation::Write);
    stopped_clean_in(&mut rig, dir);
    let (device, name) = (rig.device_path.clone(), owner::entry(rig.serial()));
    state::remove(dir, state::OWNER).unwrap();
    let sibling = owner::entry("vol0another");
    let canonical = owner::Authorization {
        serial: "vol0another".to_owned(),
        owner_sha256: "ab".repeat(32),
    }
    .line();
    state::publish(&device, &sibling, canonical.as_bytes()).unwrap();
    state::publish(&device, "unrelated", b"other\n").unwrap();
    let storages = Storages::default();
    let ((record, tenure), marks) = marked(&mut rig, dir, Vec::new(), |rig| {
        open(rig, dir, &shape(), &storages, &mut || Ok(()))
    });
    assert_eq!((record.open, record.fallback), (Opened::Cold, false));
    let kept = (
        state::read(&device, &sibling).unwrap(),
        state::read(&device, "unrelated").unwrap(),
    );
    assert_eq!(
        kept,
        (Some(canonical), Some("other\n".to_owned())),
        "the bystanders"
    );
    std::fs::remove_file(device.join(&sibling)).unwrap();
    std::fs::remove_file(device.join("unrelated")).unwrap();
    let driver = (marks.iter()).position(|mark| matches!(mark, Mark::Driver { .. }));
    let driver = driver.unwrap_or_else(|| panic!("{marks:?}"));
    assert!(first_retired(&marks) <= driver, "{marks:?}");
    assert_eq!(unlinks(&marks[..driver]), 2, "{marks:?}");
    assert!(
        marks[..driver]
            .iter()
            .all(|mark| matches!(mark, Mark::Step(_, None)))
    );
    assert_eq!(state::read(&device, &name).unwrap(), None);
    stop(&mut rig, tenure.unwrap()).unwrap();

    let first = [
        (request(Op::Fill, KEYS + 1), Outcome::Refused),
        (request(Op::Invalidate, KEYS + 5), Outcome::Acked),
    ];
    for (mutation, outcome) in first {
        let storages = (Storages::default(), Storages::default());
        let mut tenure = standing_warm(&mut rig, dir, (&storages.0, &storages.1));
        assert!(state::read(&device, &name).unwrap().is_some());
        let before = accepted(&rig);
        let image = rig.media.borrow().to_vec();
        let (ended, marks) = marked(&mut rig, dir, Vec::new(), |rig| {
            drive(rig, dir, &mut tenure, &[mutation])
        });
        assert_eq!(ended, [outcome], "{mutation:?}");
        let end = first_retired(&marks);
        let ahead = |mark: &Mark| matches!(mark, Mark::Step(_, seen) if *seen == Some(before));
        assert!(marks[..end].iter().all(ahead), "{marks:?}");
        assert_eq!(unlinks(&marks), 2, "{marks:?}");
        // Neither mutation reaches a write under the head's tenure: the fill is refused, and the invalidation ends `Acked`. The start commit's accepts the `START_FILL_WRITES` commands of the fill's record behind the sync and leaves that record in `START_FILL` and no other change; its invalidation writes nothing.
        match include_str!("binding.rs") != include_str!("binding_start.rs") {
            true => assert_eq!(accepted(&rig), before, "{mutation:?} reaches no write"),
            false if mutation.op == Op::Fill => {
                assert_eq!(accepted(&rig), before + START_FILL_WRITES);
                start_fill_written(&image, &rig.media.borrow(), tenure.volume().session());
            }
            false => {
                assert_eq!(accepted(&rig), before, "{mutation:?}");
                let changed = changed_outside(&image, &rig.media.borrow(), 0..0);
                assert_eq!(changed, None, "{mutation:?}");
            }
        }
        assert_eq!(state::read(&device, &name).unwrap(), None);
        stop(&mut rig, tenure).unwrap();
    }
}

#[test]
fn a_cold_open_behind_a_refused_warm_load_revokes_the_authorization_ahead_of_its_cold_attach() {
    let scratch = Scratch::new();
    let dir = scratch.path();
    let arena = shape().arena(TestPlatform::heap(4096));
    let mut rig = Sim::new(&arena, shape().bytes);
    let mut more = stopped_clean_in(&mut rig, dir);
    more.captured.entries += 1;
    authorized_owned(&rig, &scratch.anchored(), more.line(), shape().bytes);
    let (device, name) = (rig.device_path.clone(), owner::entry(rig.serial()));
    let standing = owner::Authorization {
        serial: super::sim::SERIAL.to_owned(),
        owner_sha256: super::tools::sha256_of(more.line().as_bytes()),
    };
    let authorization = state::read(&device, &name).unwrap();
    assert_eq!(authorization, Some(standing.line()));

    let storages = Storages::default();
    let ((record, tenure), marks) = marked(&mut rig, dir, Vec::new(), |rig| {
        open(rig, dir, &shape(), &storages, &mut || Ok(()))
    });
    let read = (record.open, record.reason_code.as_str(), record.fallback);
    assert_eq!(read, (Opened::Cold, "Installed", true));
    let driver = |mark: &Mark| matches!(mark, Mark::Driver { .. });
    let warm = marks.iter().position(driver);
    let cold = marks.iter().rposition(driver);
    let (warm, cold) = warm.zip(cold).unwrap_or_else(|| panic!("{marks:?}"));
    assert!(warm < cold, "{marks:?}");
    assert_eq!(unlinks(&marks[..warm]), 0, "{marks:?}");
    assert_eq!(unlinks(&marks[warm..cold]), 2, "{marks:?}");
    assert!(first_retired(&marks) <= cold, "{marks:?}");
    assert_eq!(state::read_bounded(&device, &name, 0).unwrap(), None);
    assert_eq!(state::read(dir, state::OWNER).unwrap(), None);
    stop(&mut rig, tenure.unwrap()).unwrap();

    let mut more = stopped_clean_in(&mut rig, dir);
    more.captured.entries += 1;
    authorized_owned(&rig, &scratch.anchored(), more.line(), shape().bytes);
    let storages = Storages::default();
    let refused = vec![(RecordStep::Unlink, Scripted::Errno(libc::EACCES))];
    let ((record, tenure), marks) = marked(&mut rig, dir, refused, |rig| {
        open(rig, dir, &shape(), &storages, &mut || Ok(()))
    });
    assert!(tenure.is_none() && !rig.attached(), "{record:?}");
    let read = (
        record.open,
        record.reason_code.as_str(),
        record.reason.as_deref(),
    );
    assert_eq!(
        read,
        (Opened::Refused, "owner-file", Some("PermissionDenied"))
    );
    let attaches = marks.iter().filter(|mark| driver(mark)).count();
    assert_eq!(attaches, 1, "the warm attach alone: {marks:?}");
    assert_eq!(state::read(&device, &name).unwrap().as_deref(), Some(""));
    assert_eq!(state::read(dir, state::OWNER).unwrap(), Some(more.line()));
}

const DRAW_WORKER: &str = concat!(
    "storage::device::spdk::hardware_tests::cell::owner_tests::",
    "a_clean_stop_in_a_worker_process_reports_the_nonce_it_draws",
);
const DRAWN: &str = "drawn nonce ";

#[test]
fn a_clean_stop_in_a_worker_process_reports_the_nonce_it_draws() {
    use crate::exact_child::{entered, is_child, report};
    if !is_child(DRAW_WORKER) {
        return;
    }
    let _quiet = super::binding::spawn_quiet();
    report(&entered(DRAW_WORKER));
    let scratch = Scratch::new();
    let arena = shape().arena(TestPlatform::heap(4096));
    let mut rig = Sim::new(&arena, shape().bytes);
    let file = stopped_clean_in(&mut rig, scratch.path());
    report(&format!("{DRAWN}{:032x}", file.nonce));
}

#[test]
fn clean_stops_of_two_processes_draw_nonces_that_differ_and_are_not_zero() {
    use crate::exact_child::{Outcome, credited};
    assert_eq!(super::tools::children_awaited(), Ok(()));
    let drawn = ["first", "second"].map(|name| {
        let child = crate::exact_child::ExactChild::spawn(DRAW_WORKER, &[]).unwrap();
        let limit = std::time::Instant::now() + std::time::Duration::from_secs(60);
        let (ended, told) = child.finish_observed(limit);
        assert!(credited(DRAW_WORKER, &ended), "{name}: {ended:?}: {told:?}");
        let Outcome::Completed { reports } = ended else {
            unreachable!("a credited outcome is a completed run");
        };
        let mut nonces = reports.iter().filter_map(|line| line.strip_prefix(DRAWN));
        let (nonce, more) = (nonces.next(), nonces.next());
        let nonce = nonce.filter(|_| more.is_none());
        let nonce = nonce.unwrap_or_else(|| panic!("{name}: one nonce line: {reports:?}"));
        let digits = nonce.bytes().all(|digit| digit.is_ascii_hexdigit());
        assert!(nonce.len() == 32 && digits, "{name}: {nonce}");
        u128::from_str_radix(nonce, 16).unwrap_or_else(|error| panic!("{name}: {nonce}: {error}"))
    });
    assert!(drawn.iter().all(|&nonce| nonce != 0), "{drawn:x?}");
    assert_ne!(drawn[0], drawn[1]);
}

#[test]
fn a_failed_revocation_refuses_the_open_the_operation_and_the_stop() {
    let scratch = Scratch::new();
    let dir = scratch.path();
    let arena = shape().arena(TestPlatform::heap(4096));
    let mut rig = Sim::new(&arena, shape().bytes);
    stopped_clean_in(&mut rig, dir);
    let (device, name) = (rig.device_path.clone(), owner::entry(rig.serial()));
    state::remove(dir, state::OWNER).unwrap();
    let whole = rig.media.borrow().to_vec();
    let storages = Storages::default();
    let (record, tenure) = failing_unlinks(1, || {
        open(&mut rig, dir, &shape(), &storages, &mut || Ok(()))
    });
    assert!(tenure.is_none() && !rig.attached());
    let read = (
        record.open,
        record.reason_code.as_str(),
        record.reason.as_deref(),
    );
    assert_eq!(
        read,
        (Opened::Refused, "owner-file", Some("PermissionDenied"))
    );
    assert!(rig.media.borrow()[..] == whole[..]);
    assert_eq!(state::read(&device, &name).unwrap().as_deref(), Some(""));

    let storages = (Storages::default(), Storages::default());
    let mut tenure = standing_warm(&mut rig, dir, (&storages.0, &storages.1));
    let line = state::read(dir, state::OWNER).unwrap();
    let requests = [request(Op::Fill, KEYS + 1), request(Op::Invalidate, 4)];
    let outcomes = failing_unlinks(2, || drive(&mut rig, dir, &mut tenure, &requests));
    assert_eq!(outcomes, [Outcome::Error, Outcome::Error]);
    assert!(!tenure.marks().retired());
    assert_eq!(state::read(dir, state::OWNER).unwrap(), line);
    assert_eq!(state::read(&device, &name).unwrap().as_deref(), Some(""));
    let stops = rig.stops;
    let cut = failing_unlinks(1, || clean_stop(&mut rig, tenure)).unwrap_err();
    assert_eq!(cut.what, "owner-file PermissionDenied");
    assert_eq!((rig.stops, rig.attached()), (stops + 1, false));
    let cut = failing_unlinks(1, || zero(&mut rig, dir, &shape())).unwrap_err();
    assert_eq!(cut.what, "owner-file PermissionDenied");
    assert_eq!(state::read(dir, state::OWNER).unwrap(), line);
}

pub(super) fn own_uid() -> u32 {
    use std::os::unix::fs::MetadataExt;
    std::fs::metadata("/proc/self").unwrap().uid()
}

#[test]
fn an_owner_file_whose_device_directory_stands_absent_opens_cold_as_unauthorized() {
    let scratch = Scratch::new();
    let dir = scratch.path();
    let arena = shape().arena(TestPlatform::heap(4096));
    let mut rig = Sim::new(&arena, shape().bytes);
    let file = stopped_clean_in(&mut rig, dir);
    std::fs::remove_dir_all(&rig.device_path).unwrap();
    assert_eq!(state::read(dir, state::OWNER).unwrap(), Some(file.line()));
    let stops = rig.stops;
    let storages = Storages::default();
    let (record, tenure) = opened(&mut rig, dir, &storages);
    let read = (record.open, record.reason_code.as_str(), record.fallback);
    assert_eq!(read, (Opened::Cold, "Unauthorized", true));
    assert!(record.owner_file);
    assert_eq!(
        (rig.stops, rig.attached()),
        (stops, true),
        "one attach, cold"
    );
    assert_eq!(state::read(dir, state::OWNER).unwrap(), None);
    assert!(std::fs::symlink_metadata(&rig.device_path).is_err());
    stop(&mut rig, tenure).unwrap();
}

/// `open` and `zero` report `state-directory` when either directory resolves at or inside the other through a linked ancestor or the state path holds a dangling link. Both preserve the session count, the driver stops and the medium, and leave the rig detached. A sibling state directory opens cold. Under the bound admission, a final device-directory link that loops refuses the open and the zeroing with `device-directory` and the reason `view FilesystemLoop`.
#[test]
fn an_open_and_a_zeroing_refuse_a_state_directory_that_overlaps_the_device_directory_through_a_link()
 {
    let scratch = super::commands_tests::private_scratch();
    let real = scratch.path().join("real");
    private(&real);
    let link = scratch.path().join("link");
    std::os::unix::fs::symlink(&real, &link).unwrap();
    let dangling = scratch.path().join("dangling");
    std::os::unix::fs::symlink(scratch.path().join("missing"), &dangling).unwrap();
    private(&real.join("device"));
    private(&real.join("device").join("state"));
    private(&real.join("state"));
    let rows = [
        (real.join("device"), link.join("device")),
        (real.join("device"), link.join("device").join("state")),
        (link.join("state").join("device"), real.join("state")),
        (real.join("device"), link.clone()),
        (real.join("device"), dangling.join("state")),
        (real.join("unmade"), link.join("unmade")),
        (real.join("unmade"), link.join("unmade").join("state")),
        (link.join("unmade"), real.join("unmade").join("state")),
    ];
    let arena = shape().arena(TestPlatform::heap(4096));
    let mut rig = Sim::new(&arena, shape().bytes);
    for (device, dir) in &rows {
        rig.device_path = device.clone();
        let (whole, sessions, stops) = (rig.media.borrow().to_vec(), rig.sessions(), rig.stops);
        let storages = Storages::default();
        let (record, tenure) = open(&mut rig, dir, &shape(), &storages, &mut || Ok(()));
        assert!(tenure.is_none(), "{dir:?}");
        assert_eq!(record.reason_code, "state-directory", "{dir:?}");
        assert_eq!((rig.sessions(), rig.attached()), (sessions, false));
        let cut = zero(&mut rig, dir, &shape()).unwrap_err();
        assert_eq!(cut.what, "state-directory", "{dir:?}");
        assert_eq!(
            (rig.sessions(), rig.stops, rig.attached()),
            (sessions, stops, false)
        );
        assert!(rig.media.borrow()[..] == whole[..], "{dir:?}");
    }
    let names = |dir: &std::path::Path| -> Vec<_> {
        let listed = std::fs::read_dir(dir).unwrap();
        let mut names: Vec<_> = listed.map(|entry| entry.unwrap().file_name()).collect();
        names.sort();
        names
    };
    assert_eq!(names(&real.join("device")), ["state"]);
    assert_eq!(names(&real.join("state")), Vec::<std::ffi::OsString>::new());
    assert!(std::fs::symlink_metadata(real.join("unmade")).is_err());
    let other = scratch.path().join("other");
    private(&other);
    rig.device_path = real.join("device");
    let storages = Storages::default();
    let (record, tenure) = opened(&mut rig, &other, &storages);
    assert_eq!((record.open, record.fallback), (Opened::Cold, false));
    stop(&mut rig, tenure).unwrap();

    let looping = scratch.path().join("looping");
    std::os::unix::fs::symlink(&looping, &looping).unwrap();
    rig.device_path = looping.clone();
    rig.admission = Some(mirrored_admission());
    let storages = Storages::default();
    let (record, tenure) = open(&mut rig, &other, &shape(), &storages, &mut || Ok(()));
    assert!(tenure.is_none());
    let read = (record.reason_code.as_str(), record.reason.as_deref());
    assert_eq!(read, ("device-directory", Some("view FilesystemLoop")));
    let cut = zero(&mut rig, &other, &shape()).unwrap_err();
    assert_eq!(cut.what, "device-directory view FilesystemLoop");
    assert!(std::fs::symlink_metadata(&looping).unwrap().is_symlink());
}

/// For admission checks, the reader uses the calling thread's mount namespace and the caller's root as stand-ins for PID 1's mount namespace and root.
fn mirrored_admission() -> super::sim::Admission {
    Box::new(|dir: &std::path::Path| {
        let mirrored = |path: &std::path::Path| {
            let caller = match path.strip_prefix("/proc/1") {
                Ok(rest) if rest == std::path::Path::new("ns/mnt") => {
                    std::path::PathBuf::from("/proc/thread-self/ns/mnt")
                }
                Ok(rest) => match rest.strip_prefix("root") {
                    Ok(rooted) => std::path::Path::new("/").join(rooted),
                    Err(_) => path.to_owned(),
                },
                Err(_) => path.to_owned(),
            };
            super::device::viewed(&caller)
        };
        super::device::admitted_device_dir(dir, own_uid(), &mirrored).map(|(_, held)| held)
    })
}

/// If the device directory's parent grants group or other write access, clean stop, open, and zeroing report `device-directory parent <path>` with the parent's path. Clean stop shuts its volume; open and zeroing leave the session count unchanged and the driver detached. All three preserve the owner file, scope line, authorization, and medium, so restoring the parent's mode permits a warm open.
#[test]
fn a_writable_parent_of_the_device_directory_refuses_the_stop_the_open_and_the_zeroing_and_changes_nothing()
 {
    use std::os::unix::fs::PermissionsExt;
    let scratch = super::commands_tests::private_scratch();
    let (dir, parent) = (scratch.path().join("state"), scratch.path().join("parent"));
    private(&dir);
    private(&parent);
    let arena = shape().arena(TestPlatform::heap(4096));
    let mut rig = Sim::new(&arena, shape().bytes);
    rig.device_path = parent.join("device");
    rig.admission = Some(mirrored_admission());
    let file = stopped_clean_in(&mut rig, &dir);
    let (device, name) = (rig.device_path.clone(), owner::entry(rig.serial()));
    let stood = |rig: &Sim<'_>| {
        let (owner, scope, media) = kept(rig, &dir);
        ((owner, scope, state::read(&device, &name).unwrap()), media)
    };
    let standing = stood(&rig);
    let (owner, scope, authorization) = &standing.0;
    assert_eq!(owner, &Some(file.line()));
    assert!(scope.is_some() && authorization.is_some());
    let mode = |bits| std::fs::set_permissions(&parent, PermissionsExt::from_mode(bits)).unwrap();
    let refused = format!("device-directory parent {}", parent.display());
    for bits in [0o702, 0o720] {
        let storages = Storages::default();
        let (warm, tenure) = opened(&mut rig, &dir, &storages);
        assert_eq!(
            (warm.open, warm.fallback),
            (Opened::Warm, false),
            "{bits:o}"
        );
        mode(bits);
        let stops = rig.stops;
        let stopped = clean_stop(&mut rig, tenure);
        assert_eq!(stopped.err(), Some(Cut::new(refused.as_str())), "{bits:o}");
        assert_eq!((rig.stops, rig.attached()), (stops + 1, false), "{bits:o}");

        let (sessions, stops) = (rig.sessions(), rig.stops);
        let storages = Storages::default();
        let (record, tenure) = open(&mut rig, &dir, &shape(), &storages, &mut || Ok(()));
        assert!(tenure.is_none(), "{bits:o}");
        let reason = record.reason.as_deref().unwrap_or_default();
        let read = format!("{} {reason}", record.reason_code);
        assert_eq!((record.open, read), (Opened::Refused, refused.clone()));
        let zeroed = zero(&mut rig, &dir, &shape());
        assert_eq!(zeroed, Err(Cut::new(refused.as_str())), "{bits:o}");
        let drawn = (rig.sessions(), rig.stops, rig.attached());
        assert_eq!(drawn, (sessions, stops, false), "{bits:o}");
        let after = stood(&rig);
        assert_eq!(after.0, standing.0, "{bits:o}");
        assert!(after.1 == standing.1, "{bits:o}: the medium stands");
        mode(0o700);
    }
    let storages = Storages::default();
    let (warm, mut tenure) = opened(&mut rig, &dir, &storages);
    assert_eq!((warm.open, warm.fallback), (Opened::Warm, false));
    let hits = drive(&mut rig, &dir, &mut tenure, &all(Op::Get));
    assert_eq!(hits, [Outcome::Hit; KEYS as usize]);
    stop(&mut rig, tenure).unwrap();
}

#[test]
fn a_state_directory_that_shares_an_identity_or_a_staging_name_with_the_device_directory_overlaps()
{
    use owner::Overlap::{Apart, DeviceUnread, Overlapping, StateUnread};
    use std::path::PathBuf;
    let scratch = Scratch::new();
    let root = std::fs::canonicalize(scratch.path()).unwrap();
    let at = |below: &str| root.join(below);
    let (state, device) = (at("a/b/state"), at("c/d/device"));
    let reading = |named: Vec<(PathBuf, (u64, u64))>, failing: Option<PathBuf>| {
        move |path: &std::path::Path| {
            if failing.as_deref() == Some(path) {
                return Err(std::io::ErrorKind::PermissionDenied.into());
            }
            let found = named.iter().find(|(name, _)| name == path);
            found
                .map(|(_, read)| *read)
                .ok_or(std::io::ErrorKind::NotFound.into())
        }
    };
    let denied = std::io::ErrorKind::PermissionDenied;
    let alias = vec![(at("a/b"), (9, 9)), (at("c/d"), (9, 9))];
    let unrelated = vec![(at("a/b"), (5, 6)), (at("c/d"), (9, 9))];
    let stands = |dir: (u64, u64), other: PathBuf, read: (u64, u64)| {
        vec![(state.clone(), dir), (other, read)]
    };
    let rows = [
        (
            state.clone(),
            stands((1, 2), device.clone(), (3, 4)),
            None,
            Apart,
        ),
        (
            state.clone(),
            stands((1, 2), device.clone(), (1, 2)),
            None,
            Overlapping,
        ),
        (
            state.clone(),
            vec![(at("a"), (1, 2)), (device.clone(), (1, 2))],
            None,
            Overlapping,
        ),
        (
            state.clone(),
            stands((1, 2), at("c"), (1, 2)),
            None,
            Overlapping,
        ),
        (
            state.clone(),
            vec![(state.clone(), (1, 2))],
            Some(at("c")),
            DeviceUnread(denied),
        ),
        (
            state.clone(),
            vec![(device.clone(), (3, 4))],
            Some(at("a")),
            StateUnread(denied),
        ),
        (at("a/b/device"), alias.clone(), None, Overlapping),
        (at("a/b/device/state"), alias.clone(), None, Overlapping),
        (
            at("a/b/.device.staging.7"),
            alias.clone(),
            None,
            Overlapping,
        ),
        (
            at("a/b/.device.staging.7/state"),
            alias.clone(),
            None,
            Overlapping,
        ),
        (at("a/b/devices/state"), alias, None, Apart),
        (at("a/b/device/state"), unrelated, None, Apart),
    ];
    for (row, (dir, named, failing, overlap)) in rows.into_iter().enumerate() {
        let read = reading(named, failing);
        assert_eq!(
            owner::overlap_by(&dir, &device, &read),
            overlap,
            "row {row}"
        );
    }
    let deep = at("c/x/device");
    let twice = || reading(vec![(at("a"), (9, 9)), (at("c"), (9, 9))], None);
    let absent = [
        ("a/x", Overlapping),
        ("a/x/device", Overlapping),
        ("a/x/device/state", Overlapping),
        ("a/x/.device.staging.7/state", Overlapping),
        ("a/y", Apart),
        ("a/x/devices", Apart),
        ("a/.x.staging.7", Apart),
    ];
    for (below, overlap) in absent {
        assert_eq!(
            owner::overlap_by(&at(below), &deep, &twice()),
            overlap,
            "{below}"
        );
    }
    let apart = reading(vec![(at("a"), (5, 6)), (at("c"), (9, 9))], None);
    assert_eq!(owner::overlap_by(&at("a/x"), &deep, &apart), Apart);

    for name in ["y/real", "z/real"] {
        std::fs::create_dir_all(at(name)).unwrap();
    }
    let (state_link, device_link) = (at("state-link"), at("device-link"));
    std::os::unix::fs::symlink(at("y/real"), &state_link).unwrap();
    std::os::unix::fs::symlink(at("z/real"), &device_link).unwrap();
    let (linked, held) = (state_link.join("state"), device_link.join("device"));
    for (above, overlap) in [((3, 4), Overlapping), ((5, 6), Apart)] {
        let read = reading(vec![(at("y"), above), (device.clone(), (3, 4))], None);
        assert_eq!(
            owner::overlap_by(&linked, &device, &read),
            overlap,
            "{above:?}"
        );
        let read = reading(vec![(at("z"), above), (state.clone(), (3, 4))], None);
        assert_eq!(
            owner::overlap_by(&state, &held, &read),
            overlap,
            "{above:?}"
        );
    }

    let (parent, other) = (at("z/real"), at("y/real"));
    let unmade = parent.join("device");
    for below in ["device", "device/state", ".device.staging.7/state"] {
        let aliased = device_link.join(below);
        assert_eq!(owner::overlap(&aliased, &unmade), Overlapping, "{below}");
        assert_eq!(
            owner::overlap(&other.join(below), &unmade),
            Apart,
            "{below}"
        );
    }
    assert_eq!(owner::overlap(&device_link.join("devices"), &unmade), Apart);
    let leading = parent.join(".device.staging.7");
    std::os::unix::fs::symlink(&other, &leading).unwrap();
    assert_eq!(owner::overlap(&leading.join("state"), &unmade), Overlapping);
    assert_eq!(owner::overlap(&other.join("state"), &unmade), Apart);
    std::fs::create_dir(&unmade).unwrap();
    let named = at("device-name");
    std::os::unix::fs::symlink(&unmade, &named).unwrap();
    let read = |path: &std::path::Path| owner::dir_identity(path).unwrap();
    assert_eq!(read(&named), read(&unmade), "one directory under two names");
    assert_ne!(read(&named), read(&parent));
    assert_eq!(owner::overlap(&named.join("state"), &unmade), Overlapping);

    let arena = shape().arena(TestPlatform::heap(4096));
    let mut rig = Sim::new(&arena, shape().bytes);
    let device = rig.device_path.clone();
    let staged = state::staging(&device, 7).unwrap();
    private(&staged);
    let lock = state::lock_path(&device).unwrap();
    for dir in [staged.clone(), staged.join("state"), lock] {
        let storages = Storages::default();
        let (record, tenure) = open(&mut rig, &dir, &shape(), &storages, &mut || Ok(()));
        assert!(tenure.is_none(), "{dir:?}");
        assert_eq!(record.reason_code, "state-directory", "{dir:?}");
        let cut = zero(&mut rig, &dir, &shape()).unwrap_err();
        assert_eq!(cut.what, "state-directory", "{dir:?}");
    }
}

/// When the device leaf's identity read fails, `overlap_by` gives `Overlapping` and `StateUnread` precedence over `DeviceUnread`.
#[test]
fn an_unread_device_leaf_yields_to_each_overlap_shown_without_it_and_to_an_unread_state_path() {
    use owner::Overlap::{DeviceUnread, Overlapping, StateUnread};
    use std::path::{Path, PathBuf};
    let scratch = Scratch::new();
    let root = std::fs::canonicalize(scratch.path()).unwrap();
    let at = |below: &str| root.join(below);
    let (state, device) = (at("a/b/state"), at("c/d/device"));
    let denied = std::io::ErrorKind::PermissionDenied;
    let reading = |named: Vec<(PathBuf, (u64, u64))>, failing: Vec<PathBuf>| {
        move |path: &Path| {
            if failing.iter().any(|failed| failed == path) {
                return Err(denied.into());
            }
            let found = named.iter().find(|(name, _)| name == path);
            found
                .map(|(_, read)| *read)
                .ok_or(std::io::ErrorKind::NotFound.into())
        }
    };
    let alias = vec![(at("a/b"), (9, 9)), (at("c/d"), (9, 9))];
    let leaf = vec![device.clone()];
    let rows = [
        (
            state.clone(),
            vec![(state.clone(), (1, 2))],
            leaf.clone(),
            DeviceUnread(denied),
        ),
        (
            state.clone(),
            vec![(state.clone(), (1, 2)), (at("c"), (1, 2))],
            leaf.clone(),
            Overlapping,
        ),
        (
            at("a/b/device/state"),
            alias.clone(),
            leaf.clone(),
            Overlapping,
        ),
        (
            at("a/b/.device.staging.7/state"),
            alias.clone(),
            leaf.clone(),
            Overlapping,
        ),
        (
            at("a/b/devices/state"),
            alias,
            leaf.clone(),
            DeviceUnread(denied),
        ),
        (
            state.clone(),
            Vec::new(),
            vec![device.clone(), at("a")],
            StateUnread(denied),
        ),
        (
            state.clone(),
            vec![(state.clone(), (1, 2))],
            vec![at("c")],
            DeviceUnread(denied),
        ),
    ];
    for (row, (dir, named, failing, overlap)) in rows.into_iter().enumerate() {
        let read = reading(named, failing);
        assert_eq!(
            owner::overlap_by(&dir, &device, &read),
            overlap,
            "row {row}"
        );
    }
    let unasked = |path: &Path| -> std::io::Result<(u64, u64)> {
        panic!("an unexpected identity read of {path:?}")
    };
    let spelled = at("c/d/.device.staging.7/state");
    assert_eq!(owner::overlap_by(&spelled, &device, &unasked), Overlapping);

    for name in ["y/real", "z/real"] {
        std::fs::create_dir_all(at(name)).unwrap();
    }
    let (parent, other) = (at("z/real"), at("y/real"));
    let looped = parent.join("device");
    std::os::unix::fs::symlink(&looped, &looped).unwrap();
    let looping = std::fs::metadata(&looped).unwrap_err().kind();
    assert_eq!(format!("{looping:?}"), "FilesystemLoop");
    let leading = parent.join(".device.staging.7");
    std::os::unix::fs::symlink(&other, &leading).unwrap();
    let linked = leading.join("state");
    assert_eq!(owner::overlap(&linked, &looped), Overlapping);
    let device_link = at("device-link");
    std::os::unix::fs::symlink(&parent, &device_link).unwrap();
    let aliased = device_link.join(".device.staging.7/state");
    assert_eq!(owner::overlap(&aliased, &looped), Overlapping);
    let apart = other.join("state");
    assert_eq!(owner::overlap(&apart, &looped), DeviceUnread(looping));

    let turning = at("turning");
    std::os::unix::fs::symlink(&turning, &turning).unwrap();
    let beyond = turning.join("device");
    assert_eq!(owner::overlap(&apart, &beyond), DeviceUnread(looping));
    let beside = turning.join(".device.staging.7/state");
    assert_eq!(owner::overlap(&beside, &beyond), Overlapping);
}

pub(super) fn staged_mode(path: &std::path::Path) -> Option<u32> {
    use std::os::unix::fs::MetadataExt;
    std::fs::symlink_metadata(path)
        .ok()
        .map(|meta| meta.mode() & 0o7777)
}

#[test]
fn a_first_creation_cut_ahead_of_its_installation_leaves_no_device_directory_and_the_next_tenure_creates_it()
 {
    use std::os::unix::fs::PermissionsExt;
    let _quiet = super::binding::spawn_quiet();
    let scratch = Scratch::new();
    let dir = scratch.path().join("state");
    private(&dir);
    let parent = scratch.path().join("parent");
    private(&parent);
    std::fs::set_permissions(&parent, PermissionsExt::from_mode(0o2700)).unwrap();
    assert_eq!(staged_mode(&parent), Some(0o2700), "a set-group-ID parent");
    let arena = shape().arena(TestPlatform::heap(4096));
    let mut rig = Sim::new(&arena, shape().bytes);
    rig.device_path = parent.join("device");
    let (device, name) = (rig.device_path.clone(), owner::entry(rig.serial()));
    let staging = state::staging(&device, std::process::id()).unwrap();
    let installs = std::cell::Cell::new(0);
    let lock = || state::lock_file(&device, own_uid()).unwrap();
    let failed = |staged: &std::path::Path, live: &std::path::Path| {
        installs.set(installs.get() + 1);
        assert_eq!(
            (staged_mode(staged), staged_mode(live)),
            (Some(0o700), None)
        );
        let held = lock().try_lock();
        assert!(matches!(held, Err(std::fs::TryLockError::WouldBlock)));
        Err(std::io::Error::from_raw_os_error(libc::EIO))
    };
    let mut unpaused = || panic!("an uncontended lock needs no pause");
    let cut = state::made_private_by(&device, &failed, &mut unpaused).unwrap_err();
    assert_eq!((cut.raw_os_error(), installs.get()), (Some(libc::EIO), 1));
    assert_eq!((staged_mode(&device), staged_mode(&staging)), (None, None));
    lock().try_lock().unwrap();

    std::fs::create_dir(&staging).unwrap();
    std::fs::set_permissions(&staging, PermissionsExt::from_mode(0o2700)).unwrap();
    let ended = |pid: u32| state::staging(&device, pid).unwrap();
    let (planted, full) = (ended(i32::MAX as u32), ended(2147483646));
    let (empty, live) = (ended(2147483645), ended(1));
    std::fs::write(&planted, b"a file\n").unwrap();
    private(&full);
    std::fs::write(full.join("entry"), b"kept\n").unwrap();
    private(&empty);
    private(&live);
    let others = [&planted, &full, &empty, &live];
    let modes: Vec<_> = others.iter().map(|other| staged_mode(other)).collect();
    let file = stopped_clean_in(&mut rig, &dir);
    assert_eq!(
        (staged_mode(&device), staged_mode(&staging)),
        (Some(0o700), None)
    );
    lock().try_lock().unwrap();
    let after: Vec<_> = others.iter().map(|other| staged_mode(other)).collect();
    assert_eq!(
        after, modes,
        "each entry at another process's staging name stays"
    );
    assert_eq!(std::fs::read(full.join("entry")).unwrap(), b"kept\n");
    let digest = super::tools::sha256_of(file.line().as_bytes());
    let authorization = state::read(&device, &name).unwrap();
    assert!(authorization.is_some_and(|line| line.contains(&digest)));
    let storages = Storages::default();
    let (warm, tenure) = opened(&mut rig, &dir, &storages);
    assert_eq!(warm.open, Opened::Warm);
    stop(&mut rig, tenure).unwrap();

    for row in ["InvalidData", "WouldBlock"] {
        std::fs::remove_dir_all(&device).unwrap();
        let holder = lock();
        if row == "WouldBlock" {
            holder.try_lock().unwrap();
        } else {
            std::fs::write(&staging, b"a file\n").unwrap();
        }
        let storages = Storages::default();
        let (_, mut tenure) = opened(&mut rig, &dir, &storages);
        drive(&mut rig, &dir, &mut tenure, &all(Op::Fill));
        let cut = clean_stop(&mut rig, tenure).unwrap_err();
        assert_eq!(cut.what, format!("owner-authorization {row}"));
        assert_eq!(staged_mode(&device), None, "{row}");
        assert_eq!(state::read(&dir, state::OWNER).unwrap(), None, "{row}");
        drop(holder);
        if row == "InvalidData" {
            assert_eq!(std::fs::read(&staging).unwrap(), b"a file\n");
            std::fs::remove_file(&staging).unwrap();
        }
        stopped_clean_in(&mut rig, &dir);
        let storages = Storages::default();
        let (warm, tenure) = opened(&mut rig, &dir, &storages);
        assert_eq!(warm.open, Opened::Warm, "{row}");
        stop(&mut rig, tenure).unwrap();
    }
}

/// After a `checkpoint-unit` or `capture` cut of a clean stop, the device authorization and `state::OWNER` both read as `None` before the next open.
#[test]
fn a_clean_stop_cut_in_its_unit_loop_or_at_its_capture_check_leaves_no_authorization() {
    use super::ops::{TRIES, budget, key_bytes};
    for row in ["checkpoint-unit None", "capture "] {
        let scratch = Scratch::new();
        let dir = scratch.path();
        let arena = shape().arena(TestPlatform::heap(4096));
        let mut rig = Sim::new(&arena, shape().bytes);
        let capture = row == "capture ";
        let (device, name) = (rig.device_path.clone(), owner::entry(rig.serial()));
        if !capture {
            stopped_clean_in(&mut rig, dir);
            assert!(state::read(&device, &name).unwrap().is_some(), "{row}");
        }
        let storages = Storages::default();
        let (opening, mut tenure) = opened(&mut rig, dir, &storages);
        let open = if capture { Opened::Cold } else { Opened::Warm };
        assert_eq!(opening.open, open, "{row}");
        let stopped = if capture {
            let small = |key| Request {
                class: 0,
                ..request(Op::Fill, key)
            };
            let fills: Vec<Request> = (0..shape().keys).map(small).collect();
            drive(&mut rig, dir, &mut tenure, &fills);
            let storage = tenure.volume().storage();
            let mut calls = 0;
            let mut gate = || {
                calls += 1;
                if calls == 3 {
                    let removed = storage.invalidate(&key_bytes(0), TRIES, &mut budget());
                    assert!(removed.is_ok(), "{removed:?}");
                }
                Ok(())
            };
            owner::clean_stop(&mut rig, tenure, &mut gate)
        } else {
            let control = rig.control().unwrap();
            control.set_halted(true);
            control.set_quiesce(QuiesceMode::Reset);
            clean_stop(&mut rig, tenure)
        };
        let cut = stopped.unwrap_err();
        assert!(cut.what.starts_with(row), "{cut:?}");
        let limit = state::AUTHORIZATION_LIMIT;
        assert_eq!(state::read_bounded(&device, &name, limit).unwrap(), None);
        assert_eq!(state::read(dir, state::OWNER).unwrap(), None, "{row}");
    }
}

#[allow(
    dead_code,
    reason = "the cases of `reach.rs` alone call it, and the start form compiles that file empty"
)]
#[must_use = "the spawn guard ends where this value drops"]
fn quiet() -> super::binding::Quiet {
    super::binding::spawn_quiet()
}

mod device_dir;
mod program_lock;
mod reach;

/// The 16 KiB `write_join` case fits four checkpoint units per buffer, leaving one unit for the final write.
#[test]
fn a_clean_stop_writes_ceil_units_over_the_run_and_the_warm_open_installs_the_same_entries() {
    super::binding::head_form! {
        /// The key count yields one count unit and four data units.
        fn stopped_in_runs(join: u32) -> (Vec<u32>, u32, u64) {
            use crate::storage::device::sim::Captured;
            let keys = 3 * crate::failover::records::UNIT_ENTRIES + 7;
            let text = format!(
                r#"{{"read_ops":2,"read_commands":4,"read_ahead":0,"buffer_bytes":16384,"table_depth":8,"metadata_commands":1,"write_join":{join}}}"#
            );
            let record = super::shape::Record::parse(text.as_bytes()).unwrap();
            let shape = Shape {
                keys: keys + 1,
                record: Some(record),
                ..shape()
            };
            let scratch = Scratch::new();
            let dir = scratch.path();
            let arena = shape.arena(TestPlatform::heap(4096));
            let mut rig = Sim::new(&arena, shape.bytes);
            zero(&mut rig, dir, &shape).unwrap();
            let storages = Storages::default();
            let (first, tenure) = open(&mut rig, dir, &shape, &storages, &mut || Ok(()));
            assert_eq!(first.open, Opened::Cold, "{first:?}");
            let mut tenure = tenure.unwrap();
            let fills: Vec<Request> = (0..keys).map(|key| request(Op::Fill, key)).collect();
            let acked = drive_with(&mut rig, dir, &mut tenure, (SEED, &shape.classes), &fills);
            assert!(
                acked.iter().all(|&outcome| outcome == Outcome::Acked),
                "{acked:?}"
            );
            let run = tenure.volume().checkpoint_run();
            let control = rig.control().unwrap().clone();
            control.clear_capture();
            let file = clean_stop(&mut rig, tenure).unwrap();
            let prefix = shape.layout().unwrap().units * crate::storage::IO_UNIT as u64;
            let capture = control.capture();
            assert!(!capture.overflow);
            let writes: Vec<u32> = (capture.events.iter())
                .filter_map(|event| match event {
                    Captured::Submitted {
                        operation: Operation::Write,
                        device,
                        ..
                    } if device.start() < prefix => Some(device.byte_len()),
                    _ => None,
                })
                .collect();
            let units = file.captured.named.units;
            assert_eq!(writes.iter().sum::<u32>(), units * 4096, "{writes:?}");
            assert!(writes.iter().all(|&len| len <= run * 4096), "{writes:?}");
            let storages = Storages::default();
            let (second, tenure) = open(&mut rig, dir, &shape, &storages, &mut || Ok(()));
            assert_eq!(second.open, Opened::Warm, "{second:?}");
            let mut tenure = tenure.unwrap();
            let installed = tenure.volume().recovery_report().warm.installed;
            let gets: Vec<Request> = (0..keys).map(|key| request(Op::Get, key)).collect();
            let hits = drive_with(&mut rig, dir, &mut tenure, (SEED, &shape.classes), &gets);
            assert!(
                hits.iter().all(|&outcome| outcome == Outcome::Hit),
                "{hits:?}"
            );
            stop(&mut rig, tenure).unwrap();
            (writes, units, installed)
        }
        let (single, units, installed) = stopped_in_runs(0);
        assert_eq!(units, 5, "premise: a count unit and four data units");
        assert_eq!(single, [4096; 5]);
        let (runs, joined_units, joined_installed) = stopped_in_runs(16384);
        assert_eq!(runs, [16384, 4096]);
        assert_eq!((joined_units, joined_installed), (units, installed));
    }
}

#[test]
fn a_clean_stop_cut_inside_a_joined_run_leaves_no_owner_file_and_the_next_open_is_cold() {
    super::binding::head_form! {
        use crate::storage::device::sim::{Captured, Fault};
        let keys = 3 * crate::failover::records::UNIT_ENTRIES + 7;
        let text = r#"{"read_ops":2,"read_commands":4,"read_ahead":0,"buffer_bytes":16384,"table_depth":8,"metadata_commands":1,"write_join":16384}"#;
        let record = super::shape::Record::parse(text.as_bytes()).unwrap();
        let shape = Shape {
            keys: keys + 1,
            record: Some(record),
            ..shape()
        };
        let prefix = shape.layout().unwrap().units * crate::storage::IO_UNIT as u64;
        let runs = move |control: &SimControl| -> Vec<(CommandToken, u64)> {
            let joined = |event: &Captured| match event {
                Captured::Submitted {
                    token,
                    operation: Operation::Write,
                    device,
                    ..
                } if device.start() < prefix && device.byte_len() == 16384 => {
                    Some((*token, device.start()))
                }
                _ => None,
            };
            control.capture().events.iter().filter_map(joined).collect()
        };
        let fills: Vec<Request> = (0..keys).map(|key| request(Op::Fill, key)).collect();
        let gets: Vec<Request> = (0..keys).map(|key| request(Op::Get, key)).collect();
        for torn in [false, true] {
            let scratch = Scratch::new();
            let dir = scratch.path();
            let arena = shape.arena(TestPlatform::heap(4096));
            let mut rig = Tight::<{ 1 << 20 }>::over(Sim::new(&arena, shape.bytes));
            zero(&mut rig, dir, &shape).unwrap();
            let storages = Storages::default();
            let (first, tenure) = open(&mut rig, dir, &shape, &storages, &mut || Ok(()));
            assert_eq!(first.open, Opened::Cold, "{first:?}");
            let mut tenure = tenure.unwrap();
            let acked = drive_with(&mut rig.sim, dir, &mut tenure, (SEED, &shape.classes), &fills);
            assert!(
                acked.iter().all(|&outcome| outcome == Outcome::Acked),
                "{acked:?}"
            );
            assert_eq!(tenure.volume().checkpoint_run(), 4, "premise: a run of four units");
            let control = rig.sim.control().unwrap().clone();
            control.clear_capture();
            let before = control.device(0, prefix as usize);
            let faulted = std::rc::Rc::new(std::cell::Cell::new(false));
            let pending = std::rc::Rc::new(std::cell::RefCell::new(None));
            if torn {
                let (seen, wrote) = (faulted.clone(), pending.clone());
                rig.ahead = Some(Box::new(move |control: &SimControl| {
                    if let (Some(&(token, _)), false) = (runs(control).first(), seen.get()) {
                        *wrote.borrow_mut() = control.submitted(token);
                        let short = Fault::Short { units: 2 };
                        seen.set(control.try_fault(token, short).is_ok());
                    }
                }));
            } else {
                control.set_halted(true);
                control.set_quiesce(QuiesceMode::Reset);
            }
            let cut = clean_stop(&mut rig, tenure).unwrap_err();
            rig.ahead = None;
            assert_eq!(faulted.get(), torn, "premise: the short write's fault took the pending run");
            let submitted = runs(&control);
            assert_eq!(submitted.len(), 1, "premise: the stop's first joined run is submitted");
            let start = submitted[0].1 as usize;
            let after = control.device(0, prefix as usize);
            let wrote: Option<Vec<u8>> = pending.borrow_mut().take();
            assert_eq!(
                wrote.as_ref().map(Vec::len),
                torn.then_some(16384),
                "torn {torn}: premise: the hook copied the pending run's four units"
            );
            let short = Captured::Delivered {
                token: submitted[0].0,
                status: crate::storage::device::DeviceStatus::Kernel(8192),
            };
            assert_eq!(
                control.capture().events.contains(&short),
                torn,
                "torn {torn}: the device delivers the run's command as a transfer of two units"
            );
            for unit in 0..4 {
                let in_run = unit * 4096..(unit + 1) * 4096;
                let on_device = start + in_run.start..start + in_run.end;
                let kept = &before[on_device.clone()];
                let expected = match &wrote {
                    Some(wrote) if unit < 2 => {
                        assert!(
                            wrote[in_run.clone()] != *kept,
                            "premise: unit {unit} of the pending run differs from the device's bytes"
                        );
                        &wrote[in_run]
                    }
                    _ => kept,
                };
                assert!(
                    after[on_device] == *expected,
                    "torn {torn}: unit {unit} holds the pending run's bytes where the short write moved it, and \
                     the bytes it held before the stop otherwise"
                );
            }
            let failed = cut.what.starts_with("checkpoint-unit Some(Failed {")
                && cut.what.ends_with("unit: 0, count: 4 })");
            assert_eq!(
                (failed, cut.what == "checkpoint-unit None", cut.unproven),
                (torn, !torn, false),
                "{cut:?}"
            );
            assert_eq!(state::read(dir, state::OWNER).unwrap(), None, "a cut run publishes no owner file");
            assert_eq!(state::read(dir, state::SCOPE).unwrap(), None);
            control.set_halted(false);
            let storages = Storages::default();
            let (second, tenure) = open(&mut rig, dir, &shape, &storages, &mut || Ok(()));
            assert_eq!(second.open, Opened::Cold, "{second:?}");
            let mut tenure = tenure.unwrap();
            let acked = drive_with(&mut rig.sim, dir, &mut tenure, (SEED, &shape.classes), &fills);
            assert!(
                acked.iter().all(|&outcome| outcome == Outcome::Acked),
                "torn {torn}: {acked:?}"
            );
            clean_stop(&mut rig, tenure).unwrap();
            let storages = Storages::default();
            let (third, tenure) = open(&mut rig, dir, &shape, &storages, &mut || Ok(()));
            assert_eq!(third.open, Opened::Warm, "torn {torn}: {third:?}");
            let mut tenure = tenure.unwrap();
            let hits = drive_with(&mut rig.sim, dir, &mut tenure, (SEED, &shape.classes), &gets);
            assert!(
                hits.iter().all(|&outcome| outcome == Outcome::Hit),
                "torn {torn}: {hits:?}"
            );
            stop(&mut rig, tenure).unwrap();
        }
    }
}

fn turned<'a>(ops: &mut Local<'_, '_, 'a, Sim<'a>>) -> (Outcome, Vec<bool>) {
    let (mut ended, mut found) = (Vec::new(), Vec::new());
    while ended.is_empty() && found.len() < 65536 {
        ops.poll();
        found.push(ops.found());
        ops.settle(&mut ended);
    }
    assert_eq!((ended.len(), ops.in_flight()), (1, 0), "{ended:?}");
    (ended[0].1, found)
}

#[test]
fn a_poll_finds_work_in_the_turns_that_hand_the_seam_a_read_event() {
    let scratch = Scratch::new();
    let arena = shape().arena(TestPlatform::heap(4096));
    let mut rig = Sim::new(&arena, shape().bytes);
    let storages = Storages::default();
    let (_, mut tenure) = opened(&mut rig, scratch.path(), &storages);
    let classes = shape().classes;
    let mut ops = Local::new(&mut rig, &mut tenure, SEED, &classes).unwrap();

    ops.poll();
    assert!(!ops.found(), "an empty volume hands over no event");
    assert_eq!(ops.start(0, request(Op::Fill, 0)), None);
    let (acked, found) = turned(&mut ops);
    assert_eq!(acked, Outcome::Acked);
    assert!(found.iter().all(|found| !found), "a fill reads nothing");
    assert_eq!(ops.start(1, request(Op::Get, 0)), None);
    let (hit, found) = turned(&mut ops);
    assert_eq!(hit, Outcome::Hit);
    assert_eq!(found.last(), Some(&true), "the read's end is an event");
    ops.poll();
    assert!(!ops.found(), "the settle took the events");
    drop(ops);
    stop(&mut rig, tenure).unwrap();
}

struct Refusing<'c, O> {
    ops: O,
    control: &'c SimControl,
    refusals: u32,
}

impl<O: Ops> Ops for Refusing<'_, O> {
    fn prepare(&mut self, request: Request) {
        self.ops.prepare(request);
    }

    fn start(&mut self, id: u64, request: Request) -> Option<Outcome> {
        self.ops.start(id, request)
    }

    fn poll(&mut self) {
        self.ops.poll();
        if let Some(left) = self.refusals.checked_sub(1) {
            self.refusals = left;
            self.control.refuse_next(crate::storage::SubmitRefusal {
                reason: crate::storage::RefusalReason::QueueFull,
                code: None,
            });
        }
    }

    fn found(&self) -> bool {
        self.ops.found()
    }

    fn work(&self) -> Work {
        self.ops.work()
    }

    fn settle(&mut self, ended: &mut Vec<(u64, Outcome)>) {
        self.ops.settle(ended);
    }
}

#[test]
fn a_turn_of_the_load_that_only_retries_a_refused_submit_is_idle() {
    use super::timed::{Bounds, Ends, Mode, Row, Turns, counted};
    let filled = |refusals: u32| -> (Turns, u64) {
        let scratch = Scratch::new();
        let arena = shape().arena(TestPlatform::heap(4096));
        let mut rig = Sim::new(&arena, shape().bytes);
        let storages = Storages::default();
        let (_, mut tenure) = opened(&mut rig, scratch.path(), &storages);
        let control = rig.control().unwrap().clone();
        let classes = shape().classes;
        let mut ops = Refusing {
            ops: Local::new(&mut rig, &mut tenure, SEED, &classes).unwrap(),
            control: &control,
            refusals,
        };
        let row = Row {
            offset_us: None,
            request: request(Op::Fill, 0),
        };
        let bounds = Bounds {
            concurrency: std::num::NonZeroUsize::MIN,
            cut_us: 1 << 30,
            cut: "limit",
            phase: "load",
            filling: true,
            ends: Ends::AtPoll,
        };
        let mut now = 0;
        let ran = counted(
            &mut ops,
            &mut || {
                now += 1;
                Some(now)
            },
            (&[row], &classes),
            Mode::Closed,
            bounds,
            &mut |_| Ok(()),
        );
        let refused = ops.ops.report().writes_refused;
        drop(ops);
        stop(&mut rig, tenure).unwrap();
        (ran.expect("the fill ends").1, refused)
    };
    let (once, refused) = filled(1);
    assert_eq!((refused, once.fills), (1, 1));
    let (often, refused) = filled(5);
    assert_eq!(refused, 5);
    let retried = Turns {
        idle: once.idle + 4,
        ..once
    };
    assert_eq!(often, retried, "the first refusal's turn took the bytes");
}

fn refused_turn<'a>(ops: &mut Local<'_, '_, 'a, Sim<'a>>, control: &SimControl) -> (Work, Work) {
    let (ahead, mut ended) = (ops.work(), Vec::new());
    ops.poll();
    assert!(!ops.found());
    control.refuse_next(crate::storage::SubmitRefusal {
        reason: crate::storage::RefusalReason::QueueFull,
        code: None,
    });
    ops.settle(&mut ended);
    assert!(ended.is_empty(), "{ended:?}");
    (ahead, ops.work())
}

fn read_alike<'a>(ops: &Local<'_, '_, 'a, Sim<'a>>) -> Work {
    let (work, report) = (ops.work(), ops.report());
    let read = Work {
        writes_submitted: report.writes_submitted,
        writes_done: report.writes_done,
        writes_failed: report.writes_failed,
        metadata_submitted: report.metadata_submitted,
        metadata_done: report.metadata_done,
        metadata_failed: report.metadata_failed,
        taken: work.taken,
    };
    assert_eq!(work, read);
    work
}

#[test]
fn a_refused_first_submit_leaves_the_bytes_its_fill_took_in_that_turn_and_a_retry_takes_none() {
    let scratch = Scratch::new();
    let arena = shape().arena(TestPlatform::heap(4096));
    let mut rig = Sim::new(&arena, shape().bytes);
    let storages = Storages::default();
    let (_, mut tenure) = opened(&mut rig, scratch.path(), &storages);
    let control = rig.control().unwrap().clone();
    let classes = shape().classes;
    let mut ops = Local::new(&mut rig, &mut tenure, SEED, &classes).unwrap();
    assert_eq!(ops.start(0, request(Op::Fill, 0)), None);
    let (ahead, first) = refused_turn(&mut ops, &control);
    let taken = classes[0].staged() as u64;
    assert_eq!((ahead.taken, first), (0, Work { taken, ..ahead }));
    assert_eq!(refused_turn(&mut ops, &control), (first, first));
    assert_eq!(ops.report().writes_refused, 2);
    drop(ops);
    let _ = stop(&mut rig, tenure);
}

#[test]
fn a_hit_of_right_bytes_at_another_version_than_its_get_s_is_mismatched_where_the_version_is_held()
{
    let scratch = Scratch::new();
    let arena = shape().arena(TestPlatform::heap(4096));
    let mut rig = Sim::new(&arena, shape().bytes);
    let storages = Storages::default();
    let (_, mut tenure) = opened(&mut rig, scratch.path(), &storages);
    let classes = shape().classes;
    let mut ops = Local::new(&mut rig, &mut tenure, SEED, &classes).unwrap();
    let at = |op: Op, version: u64| Request {
        version,
        ..request(op, 0)
    };
    assert_eq!(ops.start(0, at(Op::Fill, 2)), None);
    assert_eq!(drained(&mut ops, || {}), [(0, Outcome::Acked)]);
    for (id, holds, version, outcome) in [
        (1, false, 1, Outcome::Hit),
        (2, true, 1, Outcome::Mismatched),
        (3, true, 2, Outcome::Hit),
        (4, true, 3, Outcome::Mismatched),
    ] {
        ops.holds_version = holds;
        assert_eq!(ops.start(id, at(Op::Get, version)), None);
        assert_eq!(drained(&mut ops, || {}), [(id, outcome)]);
    }
    drop(ops);
    stop(&mut rig, tenure).unwrap();
}

#[test]
fn the_seam_s_work_follows_the_volume_s_counters_through_failed_writes_and_counts_the_bytes_taken()
{
    use crate::storage::device::sim::{Fault, Stage};
    let scratch = Scratch::new();
    let arena = shape().arena(TestPlatform::heap(4096));
    let mut rig = Sim::new(&arena, shape().bytes);
    let storages = Storages::default();
    let (_, mut tenure) = opened(&mut rig, scratch.path(), &storages);
    let control = rig.control().unwrap().clone();
    let classes = shape().classes;
    let mut ops = Local::new(&mut rig, &mut tenure, SEED, &classes).unwrap();
    let begun = ops.work();
    assert_eq!((begun.taken, begun.writes_submitted), (0, 0));
    assert!(
        begun.metadata_submitted > 0 && begun.metadata_done > 0,
        "the open's own commands"
    );
    for (id, key) in [(0, 0), (1, 1)] {
        assert_eq!(ops.start(id, request(Op::Fill, key)), None);
    }
    let mut ended = Vec::new();
    for _ in 0..65536 {
        ops.step(&mut ended);
        read_alike(&ops);
        if ops.in_flight() == 0 {
            break;
        }
    }
    assert_eq!(ended, [(0, Outcome::Acked), (1, Outcome::Acked)]);
    let staged: usize = classes.iter().map(Class::staged).sum();
    let work = ops.work();
    assert_eq!(work.taken, staged as u64);
    assert!(work.writes_submitted > 0 && work.writes_done == work.writes_submitted);
    assert_eq!((work.writes_failed, work.metadata_failed), (0, 0));
    for (id, key) in [(2, 2), (3, 3)] {
        assert_eq!(ops.start(id, request(Op::Fill, key)), None);
    }
    let failed = (0..65536).any(|_| {
        for token in control.ready(Stage::Execute) {
            control.fault(token, Fault::Status(DeviceStatus::Kernel(-5)));
        }
        ops.step(&mut ended);
        read_alike(&ops).writes_failed > 0
    });
    let work = ops.work();
    assert!(
        failed && work.writes_failed > work.metadata_failed,
        "{work:?}"
    );
    drop(ops);
    let _ = stop(&mut rig, tenure);
}

#[test]
fn a_clean_stop_that_charges_past_2_pow_28_under_131072_byte_buffers_opens_warm_for_nvme_and_hdd_alone()
 {
    let _memory = super::binding::holding_mib(1_620);
    use super::owner::ENGINE_BUDGET;
    use super::shape::{Arena, Dry, REFUSED, charged, dry_checked};
    let head = include_str!("binding.rs") != include_str!("binding_start.rs");
    let nvme = super::binding::attach_budget("nvme");
    assert_eq!(nvme, if head { 1 << 30 } else { ENGINE_BUDGET });
    assert_eq!(super::binding::attach_budget("hdd"), nvme);
    let others = ["ebs", "io2"].map(super::binding::attach_budget);
    assert_eq!(others, [ENGINE_BUDGET; 2]);
    if !head {
        return;
    }
    let record = br#"{"read_ops":8,"read_commands":16,"read_ahead":1,"buffer_bytes":131072,"table_depth":24,"metadata_commands":1}"#;
    let keyed = |keys: u64| Shape {
        bytes: 8 << 30,
        keys,
        classes: vec![Class {
            metadata: 48,
            body: 2048,
        }],
        concurrency: 8,
        record: Some(super::shape::Record::parse(record).unwrap()),
        cpus: None,
    };
    let past =
        |shape: &Shape| charged(shape, Arena::Cell).is_ok_and(|charge| charge > ENGINE_BUDGET);
    let shape = (13..=24)
        .map(|steps| keyed(steps * 50_000))
        .find(past)
        .expect("a population whose clean stop charges past 2^28");
    let charge = charged(&shape, Arena::Cell).unwrap();
    assert!(
        charge < (1 << 30) - (1_usize << 30).div_ceil(100),
        "premise: {charge} lies between the two budgets"
    );
    let over = dry_checked(&shape, ENGINE_BUDGET, Arena::Cell).unwrap_err();
    assert!(
        over.starts_with(&format!("{REFUSED}: Envelope: ")),
        "{over}"
    );
    assert_eq!(dry_checked(&shape, nvme, Arena::Cell), Ok(()));

    let arena = shape.cell_arena(TestPlatform::heap(4096));
    let scratch = Scratch::new();
    let dir = scratch.path();
    let mut rig = Sim::shaped(&arena, &shape);
    rig.budget = nvme;
    let opening = |rig: &mut Sim<'_>| {
        let storages = Storages::default();
        let (record, tenure) = open(rig, dir, &shape, &storages, &mut || Ok(()));
        let hit = tenure.map(|mut tenure| {
            let last = Request {
                op: Op::Get,
                key: shape.keys - 1,
                version: 1,
                class: 0,
            };
            let run = (SEED, &shape.classes[..]);
            let read = drive_with(rig, dir, &mut tenure, run, &[last]);
            stop(rig, tenure).unwrap();
            read
        });
        (record.open, record.reason_code, record.fallback, hit)
    };
    let storages = Storages::default();
    let (record, tenure) = open(&mut rig, dir, &shape, &storages, &mut || Ok(()));
    assert_eq!(record.open, Opened::Cold, "{record:?}");
    let mut tenure = tenure.unwrap();
    let fill = |key| Request {
        op: Op::Fill,
        key,
        version: 1,
        class: 0,
    };
    let fills: Vec<Request> = (0..shape.keys).map(fill).collect();
    let run = (SEED, &shape.classes[..]);
    let prefix = usize::try_from(shape.prefix().unwrap()).unwrap();
    for part in fills.chunks(100_000) {
        let mut without_payload = vec![0; rig.media.borrow().len()];
        without_payload[..prefix].copy_from_slice(&rig.media.borrow()[..prefix]);
        *rig.media.borrow_mut() = without_payload;
        let acked = drive_with(&mut rig, dir, &mut tenure, run, part);
        assert!(acked.iter().all(|&outcome| outcome == Outcome::Acked));
    }
    let file = clean_stop(&mut rig, tenure).unwrap();
    let captured = (file.captured.named.units, file.captured.entries as u64);
    let units = super::shape::stop_units(&shape).unwrap();
    assert_eq!(captured, (units, shape.keys));
    let limits = super::device::limits().unwrap();
    let dry = Dry::new(shape.bytes, &shape.values(), limits).unwrap();
    let layout = shape.admitted().unwrap();
    let enveloped = |rig: &Sim<'_>| owner::enveloped(rig, &dry, (&shape, layout), &file);
    assert_eq!(enveloped(&rig), Ok(Some(charge)), "the stop's own charge");
    let lines = || [state::OWNER, state::SCOPE].map(|name| state::read(dir, name).unwrap());
    let standing = lines();
    assert!(standing.iter().all(Option::is_some), "{standing:?}");

    rig.budget = ENGINE_BUDGET;
    let cut = Err(Cut::new("warm-envelope Envelope"));
    assert_eq!(enveloped(&rig), cut, "the stop under every other kind");

    rig.budget = nvme;
    let hit = Some(vec![Outcome::Hit]);
    let warm = (Opened::Warm, "Open".to_owned(), false, hit);
    assert_eq!(opening(&mut rig), warm, "the open under 2^30");
    assert_eq!(lines(), standing, "the warm open keeps both lines");

    rig.budget = ENGINE_BUDGET;
    let missed = Some(vec![Outcome::Miss]);
    let cold = (Opened::Cold, "Unloadable".to_owned(), true, missed);
    assert_eq!(opening(&mut rig), cold, "the open under 2^28");
    let [owner, scope] = lines();
    assert_eq!(
        (owner, &scope),
        (None, &standing[1]),
        "the cold fallback retires the owner file and keeps the scope"
    );
}

fn object(pool: &Pool, key: u64, version: u64, len: usize) -> Vec<u8> {
    let slice = pool.slice(key, version, len).expect("a slice of the pool");
    let mut bytes = Vec::with_capacity(len);
    while bytes.len() < len {
        let piece = slice.piece(pool, bytes.len());
        assert!(!piece.is_empty(), "a piece at {} of {len}", bytes.len());
        bytes.extend_from_slice(piece);
    }
    assert_eq!(slice.piece(pool, len), [0u8; 0]);
    bytes
}

#[test]
fn an_object_of_the_pool_matches_its_own_bytes_in_pieces_of_any_size_and_one_byte_more_does_not() {
    let longest = 200_256;
    let pool = Pool::drawn(SEED, longest, super::ops::BLOCKS * 1024).unwrap();
    assert_eq!(pool.slice(0, 1, longest + 1), None);
    for len in [1, 63, 64, 65, 127, 128, 129, 4160, longest] {
        let own = object(&pool, 7, 1, len);
        let slice = pool.slice(7, 1, len).unwrap();
        assert_eq!((own.len(), slice.len()), (len, len));
        for piece in [1, 7, 64, 4096, len] {
            for whole in [false, true] {
                let mut at = 0;
                for chunk in own.chunks(piece) {
                    assert!(slice.matches(&pool, at, chunk, whole), "{len} {piece} {at}");
                    at += chunk.len();
                }
                assert!(!slice.matches(&pool, at, &[0], whole), "a byte past {len}");
            }
        }
        let mut longer = own.clone();
        longer.push(own[0]);
        assert!(!slice.matches(&pool, 0, &longer, false), "{len} and a byte");
        let other = object(
            &Pool::drawn(SEED ^ 1, longest, super::ops::BLOCKS * 1024).unwrap(),
            7,
            1,
            len,
        );
        assert!(
            !slice.matches(&pool, 0, &other, false),
            "another seed at {len}"
        );
    }
}

#[test]
fn the_edges_compare_reads_the_first_and_last_64_bytes_and_the_whole_compare_every_byte() {
    let len = 200_256;
    let pool = Pool::drawn(SEED, len, super::ops::BLOCKS * 1024).unwrap();
    let slice = pool.slice(7, 1, len).unwrap();
    let own = object(&pool, 7, 1, len);
    let flipped = |at: usize| {
        let mut bytes = own.clone();
        bytes[at] ^= 1;
        bytes
    };
    for at in [0, 63, len - 64, len - 1] {
        let bytes = flipped(at);
        assert!(!slice.matches(&pool, 0, &bytes, false), "an edge byte {at}");
        assert!(!slice.matches(&pool, 0, &bytes, true), "byte {at}");
        let chunks: Vec<_> = bytes.chunks(16_384).collect();
        let pieces = chunks.iter().enumerate();
        let matched: Vec<bool> = pieces
            .map(|(k, chunk)| slice.matches(&pool, k * 16_384, chunk, false))
            .collect();
        let wrong = at / 16_384;
        let expected: Vec<bool> = (0..chunks.len()).map(|k| k != wrong).collect();
        assert_eq!(matched, expected, "the chunk that holds byte {at}");
    }
    for (at, piece) in own
        .chunks(8_192)
        .enumerate()
        .map(|(k, piece)| (k * 8_192, piece))
    {
        for whole in [false, true] {
            let (_, read) = slice.compared(&pool, at, piece, whole);
            assert_eq!(
                slice.reads(at, piece.len(), whole),
                read > 0,
                "{at} {whole}"
            );
        }
    }
    assert!(!slice.reads(0, 0, true) && !slice.reads(len - 1, 2, true));
    for at in [64, len / 2, len - 65] {
        let bytes = flipped(at);
        assert!(slice.matches(&pool, 0, &bytes, false), "an inner byte {at}");
        assert!(!slice.matches(&pool, 0, &bytes, true), "byte {at}");
        assert_eq!(slice.compared(&pool, 0, &bytes, false), (true, 128));
        assert_eq!(slice.compared(&pool, 0, &bytes, true), (false, len));
    }
    let short = pool.slice(7, 1, 100).unwrap();
    let bytes = object(&pool, 7, 1, 100);
    assert_eq!(short.compared(&pool, 0, &bytes, false), (true, 100));
}

#[test]
fn keys_in_a_row_take_starts_a_record_apart_and_pass_every_start_of_the_run_once() {
    use super::ops::{BLOCKS, STEP};
    let (longest, run) = (200_256, BLOCKS * 1024);
    let pool = Pool::drawn(SEED, longest, run).unwrap();
    assert_eq!((pool.run_bytes(), run / STEP), (run as u64, 1024));
    let (_, rests) = pool.held();
    let start = |key: u64, len: usize| {
        let slice = pool.slice(key, 1, len).unwrap();
        slice.piece(&pool, 64).as_ptr() as usize - rests.as_ptr() as usize
    };
    for len in [128, 8192, longest] {
        let starts: Vec<usize> = (0..1024).map(|key| start(key, len)).collect();
        let taken: std::collections::HashSet<usize> = starts.iter().copied().collect();
        assert_eq!(taken.len(), 1024, "every start once: {len}");
        assert!(starts.iter().all(|at| at.is_multiple_of(STEP) && *at < run));
        assert!(
            starts
                .windows(2)
                .all(|pair| pair[0].abs_diff(pair[1]) >= longest)
        );
        assert_eq!(
            start(1024, len),
            starts[0],
            "the run's starts are taken again"
        );
    }
    assert_eq!(
        Pool::bytes(longest, run),
        Some(BLOCKS * 64 + run + longest - 64)
    );
    assert_eq!(Pool::bytes(usize::MAX, run), None);
    let narrow = Pool::drawn(SEED, 3 * BLOCKS * 64, BLOCKS * 64).unwrap();
    assert_eq!(narrow.run_bytes(), (BLOCKS * 64) as u64);
    let one = narrow.slice(1, 1, 128).unwrap();
    assert_ne!(
        narrow.slice(2, 1, 128),
        Some(one),
        "a record longer than the run"
    );
}

#[test]
fn two_objects_of_the_pool_that_differ_in_key_or_in_version_differ_in_an_edge_the_compare_reads() {
    let len = 4160;
    let pool = Pool::drawn(SEED, 200_256, super::ops::BLOCKS * 1024).unwrap();
    let mut pairs = std::collections::HashSet::new();
    for key in 0..4096u64 {
        for version in 1..=4u64 {
            let slice = pool.slice(key, version, len).unwrap();
            assert!(pairs.insert(format!("{slice:?}")), "{key} {version}");
        }
    }
    let own = object(&pool, 7, 2, len);
    let slice = pool.slice(7, 2, len).unwrap();
    let others = [
        (8, 2, (true, true)),
        (6, 2, (true, true)),
        (7, 1, (true, true)),
        (7, 3, (true, true)),
        (2053, 2, (false, true)),
        (7 + 2048, 2, (true, false)),
    ];
    for (key, version, differs) in others {
        let other = object(&pool, key, version, len);
        let edges = (
            own[..64] != other[..64],
            own[len - 64..] != other[len - 64..],
        );
        assert_eq!(edges, differs, "the edges of {key} {version}");
        assert!(!slice.matches(&pool, 0, &other, false), "{key} {version}");
        let headed = [&own[..64], &other[64..]].concat();
        assert_eq!(slice.matches(&pool, 0, &headed, false), !differs.1);
        let tailed = [&other[..len - 64], &own[len - 64..]].concat();
        assert_eq!(slice.matches(&pool, 0, &tailed, false), !differs.0);
    }
    assert_eq!(object(&pool, 7, 6, len), own, "a version four above");
    let wholes = (0..64_000u64).filter(|id| pool.whole(*id)).count();
    assert!((800..1200).contains(&wholes), "{wholes} of 64000 whole");
}

fn pooled_run<'t, 'a>(
    ops: &mut Local<'t, '_, 'a, Sim<'a>>,
    id: u64,
    planted: Option<Vec<u8>>,
    request: Request,
) -> Outcome {
    if let Some(body) = planted {
        ops.write_prepared(request, Some(body));
    }
    let mut ended = Vec::new();
    ended.extend(ops.start(id, request).map(|outcome| (id, outcome)));
    for _ in 0..65536 {
        if !ended.is_empty() {
            break;
        }
        ops.poll();
        ops.settle(&mut ended);
    }
    assert_eq!((ended.len(), ops.in_flight()), (1, 0), "{request:?}");
    assert_eq!(ended[0].0, id);
    ended[0].1
}

#[test]
fn under_the_pool_a_planted_byte_another_key_s_body_and_an_older_version_s_body_each_end_mismatched()
 {
    let scratch = Scratch::new();
    let arena = shape().arena(TestPlatform::heap(4096));
    let mut rig = Sim::new(&arena, shape().bytes);
    let storages = Storages::default();
    let (_, mut tenure) = opened(&mut rig, scratch.path(), &storages);
    let classes = shape().classes;
    let [small, large] = [classes[0].staged(), classes[1].staged()];
    let pool = Pool::drawn(SEED, large, super::ops::BLOCKS * 1024).unwrap();
    let whole = (0..).find(|id| pool.whole(*id)).unwrap();
    let edges = (0..).find(|id| !pool.whole(*id)).unwrap();
    let mut ops = Local::new(&mut rig, &mut tenure, SEED, &classes).unwrap();
    ops.pool = Some(&pool);
    let fill = |key: u64| request(Op::Fill, key);
    let get = |key: u64| request(Op::Get, key);

    assert_eq!(pooled_run(&mut ops, 0, None, fill(0)), Outcome::Acked);
    assert_eq!(pooled_run(&mut ops, 0, None, fill(1)), Outcome::Acked);
    for key in [0, 1] {
        assert_eq!(pooled_run(&mut ops, edges, None, get(key)), Outcome::Hit);
        assert_eq!(pooled_run(&mut ops, whole, None, get(key)), Outcome::Hit);
    }

    let mut inner = object(&pool, 3, 1, large);
    inner[large / 2] ^= 1;
    assert_eq!(
        pooled_run(&mut ops, 0, Some(inner), fill(3)),
        Outcome::Acked
    );
    assert_eq!(
        pooled_run(&mut ops, whole, None, get(3)),
        Outcome::Mismatched
    );
    assert_eq!(pooled_run(&mut ops, edges, None, get(3)), Outcome::Hit);

    let mut last = object(&pool, 5, 1, large);
    last[large - 1] ^= 1;
    assert_eq!(pooled_run(&mut ops, 0, Some(last), fill(5)), Outcome::Acked);
    let mut first = object(&pool, 2, 1, small);
    first[0] ^= 1;
    assert_eq!(
        pooled_run(&mut ops, 0, Some(first), fill(2)),
        Outcome::Acked
    );
    let other = object(&pool, 6, 1, small);
    assert_eq!(
        pooled_run(&mut ops, 0, Some(other), fill(4)),
        Outcome::Acked
    );
    let older = object(&pool, 7, 1, large);
    let newer = Request {
        version: 2,
        ..fill(7)
    };
    assert_eq!(pooled_run(&mut ops, 0, Some(older), newer), Outcome::Acked);
    for key in [5, 2, 4, 7] {
        assert_eq!(
            pooled_run(&mut ops, edges, None, get(key)),
            Outcome::Mismatched,
            "key {key} under the edges compare"
        );
    }
    let compared = ops.compared();
    assert!(compared.bytes > 0);
    assert_eq!(
        compared.ns,
        Some(0),
        "a loop outside the saturation takes no reading"
    );
    drop(ops);
    stop(&mut rig, tenure).unwrap();
}

#[test]
fn under_the_pool_a_get_of_another_class_than_its_object_s_ends_mismatched_at_every_number() {
    let scratch = Scratch::new();
    let arena = shape().arena(TestPlatform::heap(4096));
    let mut rig = Sim::new(&arena, shape().bytes);
    let storages = Storages::default();
    let (_, mut tenure) = opened(&mut rig, scratch.path(), &storages);
    let classes = shape().classes;
    let pool = Pool::drawn(SEED, classes[1].staged(), super::ops::BLOCKS * 1024).unwrap();
    let whole = (0..).find(|id| pool.whole(*id)).unwrap();
    let edges = (0..).find(|id| !pool.whole(*id)).unwrap();
    let mut ops = Local::new(&mut rig, &mut tenure, SEED, &classes).unwrap();
    ops.pool = Some(&pool);
    for key in [0, 1] {
        let filled = pooled_run(&mut ops, 0, None, request(Op::Fill, key));
        assert_eq!(filled, Outcome::Acked);
    }
    let longer = Request {
        class: 1,
        ..request(Op::Get, 0)
    };
    let shorter = Request {
        class: 0,
        ..request(Op::Get, 1)
    };
    for id in [edges, whole] {
        assert_eq!(
            pooled_run(&mut ops, id, None, longer),
            Outcome::Mismatched,
            "a length below the asked class's at number {id}"
        );
        assert_eq!(
            pooled_run(&mut ops, id, None, shorter),
            Outcome::Mismatched,
            "a chunk past the asked class's bytes at number {id}"
        );
    }
    drop(ops);
    stop(&mut rig, tenure).unwrap();
}

#[test]
fn a_fill_under_the_pool_hands_the_product_two_pieces_of_the_pool_s_own_memory() {
    let scratch = Scratch::new();
    let arena = shape().arena(TestPlatform::heap(4096));
    let mut rig = Sim::new(&arena, shape().bytes);
    let storages = Storages::default();
    let (_, mut tenure) = opened(&mut rig, scratch.path(), &storages);
    let classes = shape().classes;
    let large = classes[1].staged();
    let pool = Pool::drawn(SEED, large, super::ops::BLOCKS * 1024).unwrap();
    let (heads, rests) = pool.held();
    let within = |piece: &[u8], held: &[u8]| {
        let (from, to) = (held.as_ptr() as usize, held.as_ptr() as usize + held.len());
        let at = piece.as_ptr() as usize;
        from <= at && at + piece.len() <= to
    };
    for (key, version) in [(1, 1), (3, 2), (4095, 1)] {
        let slice = pool.slice(key, version, large).unwrap();
        let (head, rest) = (slice.piece(&pool, 0), slice.piece(&pool, 64));
        assert_eq!((head.len(), rest.len()), (64, large - 64));
        assert!(
            within(head, heads) && within(rest, rests),
            "{key} {version}"
        );
    }
    let mut ops = Local::new(&mut rig, &mut tenure, SEED, &classes).unwrap();
    ops.pool = Some(&pool);
    let fill = request(Op::Fill, 1);
    ops.prepare(fill);
    assert_eq!(ops.prepared(), Some((fill, true, Some(large))));
    assert!(
        ops.prepared_pooled(),
        "the prepared body is a slice of the pool"
    );
    assert_eq!(pooled_run(&mut ops, 0, None, fill), Outcome::Acked);
    let whole = (0..).find(|id| pool.whole(*id)).unwrap();
    let hit = pooled_run(&mut ops, whole, None, request(Op::Get, 1));
    assert_eq!(hit, Outcome::Hit, "every byte is the pool's");
    ops.pool = None;
    ops.prepare(request(Op::Fill, 3));
    assert!(!ops.prepared_pooled(), "a body drawn for its fill");
    drop(ops);
    stop(&mut rig, tenure).unwrap();
}

#[test]
fn one_seed_chooses_the_same_gets_for_the_whole_compare_twice_and_another_seed_others() {
    let (first, again) = (
        Pool::drawn(SEED, 64, super::ops::BLOCKS * 1024).unwrap(),
        Pool::drawn(SEED, 64, super::ops::BLOCKS * 1024).unwrap(),
    );
    let other = Pool::drawn(SEED ^ 1, 64, super::ops::BLOCKS * 1024).unwrap();
    let chosen = |pool: &Pool| -> Vec<u64> { (0..64_000).filter(|id| pool.whole(*id)).collect() };
    assert_eq!(chosen(&first), chosen(&again));
    assert_ne!(chosen(&first), chosen(&other));
    let share = chosen(&first).len();
    assert!((800..1200).contains(&share), "{share} of 64000");
}

super::binding::head_form! {
/// A start that reads the thread's CPUs and leaves its memory policy as it found it reads `MPOL_DEFAULT` behind the call.
#[test]
fn the_cell_s_start_puts_its_thread_under_the_local_memory_policy_and_keeps_its_cpus() {
    use crate::storage::volume::cpus_tests::policy;
    let seen = std::thread::spawn(|| {
        let ahead = (policy(), crate::storage::CpuSet::current().ok());
        let read = super::owner::cpus().map(|_| ());
        (
            ahead,
            read,
            (policy(), crate::storage::CpuSet::current().ok()),
        )
    });
    let ((fresh, allowed), read, (seated, kept)) = seen.join().expect("the case's thread");
    assert_eq!(fresh, Ok(libc::MPOL_DEFAULT), "premise: a fresh thread");
    assert_eq!(read, Ok(()), "premise: the thread may use two CPUs or more");
    assert_eq!(seated, Ok(libc::MPOL_LOCAL));
    assert!(
        allowed.is_some() && kept == allowed,
        "the thread's CPUs stand"
    );
}
}
