//! The journal tenure's open, the opening of its log and its shut, over the cell's simulated rig.

use std::cell::Cell;
use std::collections::VecDeque;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::atomic::Ordering;

use super::super::cell::binding::{OwnerLock, Records};
use super::super::cell::ops::{Class, Op, Ops, Outcome, Request};
use super::super::cell::owner::{CellRig, Cut, Refused, Shape, entry};
use super::super::cell::shape::{Planner, Record as Stated};
use super::super::cell::sim::Sim;
use super::super::cell::state;
use super::super::io2::tenure::held_path;
// A state directory of the calling case alone: the io2 cases' fixture, which holds the directory's root by a descriptor, removes what the case left through that descriptor, and removes the root's name only where that name still holds the root.
pub(super) use super::super::io2::tenure_tests::Dir;
use super::super::io2::tenure_tests::{block_commented, doubled, form_functions, signature_tokens};
use super::layout::{Planned, blocks};
use super::ops::Journaled;
use super::ops_tests::{Ends, drain_under, ready_reads};
use super::tenure::{
    Holder, Journal, Logged, Tenure, first_pass, journal, logged, open, shut, tenured,
};
use crate::failover::records::{ShardRecord, VolumeId};
use crate::storage::device::sim::Fault;
use crate::storage::owner_fixture::TestPlatform;
use crate::storage::store::Client;
use crate::storage::store::sim::{MemLog, Shared};
use crate::storage::store_tests::record;
use crate::storage::warm_cycle::{Captured as Checkpointed, Patience, Rig, RigVolume};
use crate::storage::{
    BufferArena, CaptureError, IO_UNIT, MetadataOutcome, ReadEvent, Readiness, ServingAuthority,
    Session, Storage,
};

/// The fill records the cases' plan holds journal blocks for.
pub(super) const RECORDS: u64 = 64;

/// A shape of two classes, the second above a buffer's length, with room for twenty-four keys.
pub(super) fn shape() -> Shape {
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

/// The plan of [`shape`] with journal blocks for `records` fill records.
pub(super) fn plan(records: u64) -> Planned {
    let shape = shape();
    let blocks = blocks(&shape, records).unwrap();
    Planned::new(&shape, blocks).unwrap()
}

/// The cases' set-up of a log that does not open: [`plan`]'s plan with bounds that admit no block. A tenure takes its bounds from the plan it opened under and from no argument of the open or of the log's opening, so a case reaches an unopened suffix by a plan of its own making alone.
pub(super) fn unqueued(records: u64) -> Planned {
    let mut plan = plan(records);
    plan.bounds.limits.queue_blocks = 0;
    plan
}

fn admitted() -> Result<(), Cut> {
    Ok(())
}

/// A rig over a simulated rig that a case steers, with a patience of `POLLS` polls, or the simulated rig's where `POLLS` is 0. `failed` is the read failure a case plants, which its step `latch_at` sets; a planted failure leaves the volume as it stood, where the cell's rigs close the volume in the step that latches one, so it is a control of the cases' checks. With none planted the rig reports the simulated rig's own. While `held` its steps take no step of the simulated rig, neither its device's tick nor its volume's poll, so a volume under it submits nothing, and its step `free_at` ends that. `seen` is the log as its last step over a live volume left it. While `swaps`, its steps hand the next chunk they are given on behind the chunk that follows it, once: `late` keeps that chunk until the following one arrives. `pass` counts the chunks that its steps hand on in their places ahead of that one, 0 where none is set. `chunks` counts the chunks the simulated rig's steps gave it, for a case that holds the count beside its operations. Its step `close_at` closes the volume behind the simulated rig's step, with no failure latched. `once` is a read failure that it reports at one reading and at none behind it, ahead of `failed`: the cell's rigs keep a failure they latched, so it is a control of the checks that read one. `each` is the case's own act at the start of each step, which is handed that step's number. `turn` is the case's own change of the events that a step of the simulated rig gave it, each handed to it once ahead of the step's other changes, so that a case can state another range or another response on a chunk whose bytes stay as they were.
pub(super) struct Latching<'r, 'a, const POLLS: usize> {
    pub(super) sim: &'r mut Sim<'a>,
    pub(super) steps: usize,
    pub(super) latch_at: usize,
    pub(super) held: bool,
    pub(super) free_at: usize,
    pub(super) failed: Option<String>,
    pub(super) once: Cell<Option<String>>,
    pub(super) each: Option<&'r mut dyn FnMut(usize)>,
    pub(super) turn: Option<&'r mut dyn for<'e> FnMut(&mut ReadEvent<'e>)>,
    pub(super) seen: Option<Logged>,
    pub(super) swaps: bool,
    pub(super) pass: usize,
    pub(super) chunks: Rc<Cell<usize>>,
    pub(super) close_at: usize,
    late: Option<ReadEvent<'a>>,
}

impl<'r, 'a, const POLLS: usize> Latching<'r, 'a, POLLS> {
    /// The rig over `sim` with no step taken, no failure latched and its device stepped.
    pub(super) fn over(sim: &'r mut Sim<'a>) -> Self {
        Self {
            sim,
            steps: 0,
            latch_at: 0,
            held: false,
            free_at: 0,
            failed: None,
            once: Cell::new(None),
            each: None,
            turn: None,
            seen: None,
            swaps: false,
            pass: 0,
            chunks: Rc::default(),
            close_at: 0,
            late: None,
        }
    }

    /// Hands the chunk that `late` keeps on behind the first chunk of `given`, the events of `out` from `from` on, which are those of one step, or keeps the first chunk of `given` where it keeps none. While `pass` counts a chunk, the first chunks of `given` stay in their places and are counted off it.
    fn swapped(&mut self, out: &mut Vec<ReadEvent<'a>>, mut from: usize) {
        let chunk = |event: &ReadEvent<'a>| matches!(event, ReadEvent::Chunk { .. });
        while self.pass > 0 {
            let Some(passed) = out[from..].iter().position(chunk) else {
                return;
            };
            (from, self.pass) = (from + passed + 1, self.pass - 1);
        }
        if self.late.is_none()
            && let Some(first) = out[from..].iter().position(chunk)
        {
            self.late = Some(out.remove(from + first));
        }
        if let Some(next) = out[from..].iter().position(chunk)
            && let Some(late) = self.late.take()
        {
            out.insert(from + next + 1, late);
            self.swaps = false;
        }
    }
}

impl<'a, const POLLS: usize> Rig<'a> for Latching<'_, 'a, POLLS> {
    type Disk = <Sim<'a> as Rig<'a>>::Disk;

    const PATIENCE: Patience = match POLLS {
        0 => <Sim<'a> as Rig<'a>>::PATIENCE,
        polls => Patience::Polls(polls),
    };

    fn attach<'s>(
        &mut self,
        storage: &'s Storage<TestPlatform>,
        authority: ServingAuthority,
    ) -> RigVolume<'s, 'a, Self::Disk> {
        self.sim.attach(storage, authority)
    }

    fn step(&mut self, volume: &mut RigVolume<'_, 'a, Self::Disk>, out: &mut Vec<ReadEvent<'a>>) {
        self.steps += 1;
        if let Some(each) = &mut self.each {
            each(self.steps);
        }
        if self.steps == self.latch_at {
            self.failed = Some("latched".to_owned());
        }
        self.held &= self.steps != self.free_at;
        let before = out.len();
        if !self.held {
            self.sim.step(volume, out);
            let chunk = |event: &&ReadEvent<'a>| matches!(event, ReadEvent::Chunk { .. });
            let given = out[before..].iter().filter(chunk).count();
            self.chunks.set(self.chunks.get() + given);
        }
        if let Some(turn) = &mut self.turn {
            for event in &mut out[before..] {
                turn(event);
            }
        }
        if self.swaps {
            self.swapped(out, before);
        }
        if self.steps == self.close_at {
            let _ = volume.close();
        }
        if volume.readiness() == Readiness::Live {
            self.seen = logged(volume.storage());
        }
    }

    fn read_failure(&self) -> Option<String> {
        let own = || self.sim.read_failure();
        let latched = || self.failed.clone();
        self.once.take().or_else(latched).or_else(own)
    }

    fn fault(&mut self, volume: RigVolume<'_, 'a, Self::Disk>, captured: Checkpointed) {
        self.sim.fault(volume, captured);
    }

    fn close(&mut self, volume: RigVolume<'_, 'a, Self::Disk>) {
        self.sim.close(volume);
    }
}

impl<'a, const POLLS: usize> CellRig<'a> for Latching<'_, 'a, POLLS> {
    fn arena(&self) -> &'a BufferArena<TestPlatform> {
        self.sim.arena()
    }

    fn serial(&self) -> &str {
        self.sim.serial()
    }

    fn cap(&self) -> u64 {
        self.sim.cap()
    }

    fn scope(&self) -> (&str, u64) {
        self.sim.scope()
    }

    fn planner(&self) -> Planner {
        self.sim.planner()
    }

    fn authority(&mut self) -> Result<ServingAuthority, Refused> {
        self.sim.authority()
    }

    fn records(&mut self) -> Option<&mut Records> {
        self.sim.records()
    }

    fn try_attach<'s>(
        &mut self,
        storage: &'s Storage<TestPlatform>,
        authority: ServingAuthority,
    ) -> Result<RigVolume<'s, 'a, Self::Disk>, Refused> {
        self.sim.try_attach(storage, authority)
    }

    fn driver(&mut self) -> Result<Self::Disk, Refused> {
        self.sim.driver()
    }

    fn device_dir(&self) -> Result<super::tenure_form::AdmittedDevice<'_>, Refused> {
        self.sim.device_dir()
    }

    fn service(&mut self) {
        self.sim.service();
    }

    fn stop_driver(&mut self, disk: Self::Disk) -> Result<(), Cut> {
        self.sim.stop_driver(disk)
    }

    fn contain<T>(&mut self, held: T) {
        self.sim.contain(held);
    }
}

/// A run value whose drop unwinds.
struct Unwinds;

impl Drop for Unwinds {
    fn drop(&mut self) {
        if !std::thread::panicking() {
            panic!("the run value's drop");
        }
    }
}

/// Fills key 0 of the small class through the module's operations and returns the fill's end under its id, or nothing where 65,536 steps ended none.
fn filled<'a, R: CellRig<'a>>(
    rig: &mut R,
    tenure: &mut Tenure<'_, 'a, R::Disk>,
) -> Vec<(u64, Outcome)> {
    let mut ops = Journaled::new(rig, tenure, 6).unwrap();
    let request = Request {
        op: Op::Fill,
        key: 0,
        version: 1,
        class: 0,
    };
    let mut ended: Vec<(u64, Outcome)> = Vec::new();
    ended.extend(ops.start(0, request).map(|outcome| (0, outcome)));
    for _ in 0..65536 {
        if !ended.is_empty() {
            break;
        }
        ops.step(&mut ended);
    }
    ended
}

/// Fills key 0 of the small class through the module's operations, holds the fill to `Acked` and seals its record's block, with no poll behind the seal: the log reads one record, one block sealed and none written, and the block's write is not yet staged.
pub(super) fn sealed<'a, R: CellRig<'a>>(rig: &mut R, tenure: &mut Tenure<'_, 'a, R::Disk>) {
    let storage = tenure.volume.storage();
    assert_eq!(filled(rig, tenure), [(0, Outcome::Acked)]);
    storage.with_suffix(|log| log.seal_cut()).unwrap();
    let unwritten = Logged {
        records: 1,
        sealed: 1,
        written: 0,
    };
    assert_eq!(logged(storage), Some(unwritten));
}

/// The cold open leaves no log open and seeds no store. Behind the first pass and its Publish the store's record names a checkpoint of the volume's session and one suffix of that session, reserved from the cut over the layout's journal blocks and certified nowhere past its start, the pass is ended in the storage, and the log reads open with no record and no block. The record names the session's active volume, which the case draws as another than the store fixture's, and no spare. The plan asks for twice the units of the cell's whole prefix in journal blocks, and the reservation spans the journal of the rounded layout, [`Planned::journal`] blocks, so it fits the plan's layout and not the cell's. A second opening is refused.
#[test]
fn the_log_reads_open_behind_the_first_publish() {
    let dir = Dir::new();
    let plan = Planned::new(&shape(), 2 * shape().layout().unwrap().units).unwrap();
    let arena = plan.shape.arena(TestPlatform::heap(4096));
    let mut rig = Sim::new(&arena, plan.shape.bytes);
    let active = VolumeId::new("vol-0c").unwrap();
    let elsewhere = ShardRecord { active, ..record() };
    assert!(elsewhere.active != record().active && record().spare.is_some());
    let mut client = Client::open(Shared::new(), MemLog::default()).unwrap();
    let read = client.create_shard(elsewhere).unwrap();
    let drawn = Session::activate(client.bump(&read).unwrap()).unwrap();
    rig.drawn = Some(VecDeque::from([Ok(ServingAuthority::fixture_under(drawn))]));
    let holder = Holder::default();
    let (drawn, tenure) = open(&mut rig, None, dir.path(), &plan, &holder, &mut admitted);
    let mut tenure = tenure.unwrap();
    let storage = tenure.volume.storage();
    let session = tenure.volume.session();
    assert_eq!(drawn, Some(session));
    assert_eq!((logged(storage), tenure.record()), (None, None));

    tenure.log(&mut rig, &mut admitted).unwrap();
    assert_eq!(logged(storage), Some(Logged::default()));
    let record = *tenure.record().expect("the opening seeded the store");
    assert_eq!((record.active, record.spare), (active, None));
    assert_eq!(tenure.volume.tenure().active(), active);
    let named = record
        .checkpoint
        .expect("the record names the first checkpoint");
    assert_eq!(
        (named.session, named.capture, record.attempts > 0),
        (session, 1, true)
    );
    assert_eq!(storage.capture_side_len(1), Err(CaptureError::Idle));
    let chain = record.ancestry.as_slice();
    assert_eq!(chain.len(), 1, "{chain:?}");
    let reserved = (chain[0].session, chain[0].start, chain[0].certified);
    assert_eq!(reserved, (session, record.cut, record.cut));
    assert_eq!(chain[0].end, record.cut + plan.journal());
    let again = tenure.log(&mut rig, &mut admitted);
    assert_eq!(again, Err(Cut::new("suffix: opened before")));

    shut(&mut rig, tenure.volume).unwrap();
    assert_eq!((rig.attached(), rig.stops), (false, 1));
}

/// A plan whose bounds admit no block opens no log: the run over the tenure is not called, the tenure is shut and the exit is 1. The frame takes no bounds beside the plan, and the case reaches the unopened suffix by the cases' set-up [`unqueued`]. Under the plan's own bounds the same frame calls the run once over an open log and exits 0.
#[test]
fn a_tenure_whose_log_is_not_open_ends_with_exit_1() {
    let dir = Dir::new();
    let (open_plan, closed_plan) = (plan(RECORDS), unqueued(RECORDS));
    assert_eq!(closed_plan.layout, open_plan.layout, "premise: one layout");
    let arena = open_plan.shape.arena(TestPlatform::heap(4096));

    let mut rig = Sim::new(&arena, closed_plan.shape.bytes);
    let mut calls = 0;
    let ended = tenured(
        &mut rig,
        None,
        dir.path(),
        &closed_plan,
        &mut admitted,
        |_, _| {
            calls += 1;
            Ok(())
        },
    );
    assert_eq!(ended.exit(), 1);
    let unopened = Cut::new("suffix: the log reads not open");
    assert_eq!((ended.cut, ended.ran, calls), (Some(unopened), None, 0));
    assert!(
        ended.session.is_some(),
        "the tenure opened and drew a session"
    );
    assert_eq!((rig.attached(), rig.stops), (false, 1));

    let mut rig = Sim::new(&arena, open_plan.shape.bytes);
    let ended = tenured(
        &mut rig,
        None,
        dir.path(),
        &open_plan,
        &mut admitted,
        |_, tenure| {
            calls += 1;
            Ok(logged(tenure.volume.storage()))
        },
    );
    assert_eq!((ended.exit(), calls), (0, 1));
    assert_eq!(
        (ended.cut, ended.ran),
        (None, Some(Some(Logged::default())))
    );
    assert_eq!((rig.attached(), rig.stops), (false, 1));
}

/// A private directory of a case: made with mode 0700 in a state directory of the cases' fixture, opened as a directory with no following of a link, and held by that descriptor. The case makes its own entries in it and lists each by its name as it makes it. The removal takes the listed entries, the last made first, each by its own name through the held descriptor and by the call that removes an empty directory alone, and then the directory by its name; it removes no entry the case did not list and descends into none. A case that ends in order makes the removal itself and holds its result; a drop that finds it not made, which is an unwind out of the case, makes it and writes a failure to the error stream, since an unwind takes no second panic. An entry that the file system keeps is left to the fixture the directory stands in, whose drop removes what stands in its root; a process that ends ahead of the drop leaves what it made.
struct Private {
    path: PathBuf,
    held: std::fs::File,
    made: Vec<std::ffi::OsString>,
    removed: bool,
}

impl Private {
    fn under(parent: &Path) -> Self {
        use std::os::unix::fs::{DirBuilderExt, OpenOptionsExt};
        let path = parent.join("private");
        let made = std::fs::DirBuilder::new().mode(0o700).create(&path);
        made.expect("the case's private directory");
        let flags = libc::O_DIRECTORY | libc::O_NOFOLLOW;
        let mut options = std::fs::OpenOptions::new();
        let held = options.read(true).custom_flags(flags).open(&path);
        Self {
            held: held.expect("the private directory, opened"),
            path,
            made: Vec::new(),
            removed: false,
        }
    }

    /// The path of the entry `name` of the held directory, through the descriptor.
    fn entry(&self, name: &std::ffi::OsStr) -> PathBuf {
        use std::os::fd::AsRawFd;
        let held = format!("/proc/self/fd/{}", self.held.as_raw_fd());
        Path::new(&held).join(name)
    }

    /// Removes the listed entries and then the directory, and returns the first failure among them behind every removal's try.
    fn removal(&mut self) -> std::io::Result<()> {
        self.removed = true;
        let made = std::mem::take(&mut self.made);
        let entries = made.iter().rev().map(|name| self.entry(name));
        let removals: Vec<_> = entries.map(std::fs::remove_dir).collect();
        let own = std::fs::remove_dir(&self.path);
        removals.into_iter().chain([own]).collect()
    }
}

impl Drop for Private {
    fn drop(&mut self) {
        if !self.removed
            && let Err(error) = self.removal()
        {
            let path = self.path.display();
            eprintln!("the case's private directory {path} keeps an entry: {error}");
        }
    }
}

/// The cases' state directory is removed through the descriptor its fixture holds on its root, and the root's name only where that name still holds the root, by its device and inode. The case holds a private directory of its own, in a state directory of the fixture, and makes a second fixture rooted in it: that fixture's root, the name the case parks it at and the stand-in at the root's name are children of the private directory, and nothing of the case stands in the cases' base but the first fixture's root. The case parks the second fixture's root at another name, by a rename that replaces no entry, and puts an empty directory at the root's name. The fixture's drop empties the root it holds, which the case reads through a descriptor of its own on that root, leaves the stand-in standing as the directory it was, by its numbers, and ends with an error for the name it left, which the case reads as the drop's unwind. A drop that removed the root's name with no comparison would remove the empty stand-in and end in order. The case reads those facts, removes its own entries and its private directory as [`Private`] states, and holds the facts and that removal's result behind it. The io2 module's own case holds the same refusal for the fixture itself, with a stand-in that holds a file.
#[test]
fn the_cases_directory_leaves_what_took_its_roots_name() {
    use std::os::fd::AsRawFd;
    use std::os::unix::fs::{DirBuilderExt, MetadataExt, OpenOptionsExt};
    let own = Dir::new();
    let mut private = Private::under(own.path());
    let taken = Dir::rooted(&private.path);
    let taken = taken.unwrap_or_else(|entry| panic!("refused at {}", entry.display()));
    let root = taken
        .path()
        .parent()
        .expect("the fixture's root")
        .to_owned();
    let name = root.file_name().expect("the root's name").to_owned();
    let flags = libc::O_DIRECTORY | libc::O_NOFOLLOW;
    let mut options = std::fs::OpenOptions::new();
    let held = options.read(true).custom_flags(flags).open(&root);
    let held = held.expect("the fixture's root, opened by the case");
    std::fs::write(taken.path().join("left"), b"the case's own\n").unwrap();
    let parked = std::ffi::OsString::from("parked");
    state::aside(&root, &private.path.join(&parked)).unwrap();
    private.made.push(parked);
    std::fs::DirBuilder::new()
        .mode(0o700)
        .create(&root)
        .unwrap();
    private.made.push(name);
    let numbers = |path: &Path| {
        let read = std::fs::symlink_metadata(path).map_err(|error| error.kind())?;
        Ok::<_, std::io::ErrorKind>((read.dev(), read.ino(), read.is_dir()))
    };
    let stand_in = numbers(&root);
    assert!(matches!(stand_in, Ok((.., true))), "premise: {stand_in:?}");
    let dropped = std::panic::catch_unwind(std::panic::AssertUnwindSafe(move || drop(taken)));
    let unwound = dropped.is_err();
    let stands = numbers(&root);
    let through = format!("/proc/self/fd/{}", held.as_raw_fd());
    let emptied = std::fs::read_dir(through).map(|mut entries| entries.next().is_none());
    let emptied = emptied.map_err(|error| error.kind());
    drop(held);
    let removed = private.removal().map_err(|error| error.kind());
    assert!(unwound, "the drop names the root's name it left");
    assert_eq!(stands, stand_in, "the stand-in, by its numbers");
    assert_eq!(emptied, Ok(true), "the held root, through its descriptor");
    assert_eq!(removed, Ok(()), "the case's own removals");
}

/// The open removes an owner file of the state directory and the device's authorization ahead of the driver's attach: at the attach neither stands, so an open of the device by the cell that finds what this open left is not warm.
#[test]
fn the_open_retires_the_owner_file_ahead_of_its_attach() {
    let dir = Dir::new();
    let plan = plan(RECORDS);
    let arena = plan.shape.arena(TestPlatform::heap(4096));
    let mut rig = Sim::new(&arena, plan.shape.bytes);
    let (device, authorization) = (rig.device_path.clone(), entry(&rig.serial));
    state::made_private(&device).unwrap();
    state::publish(&device, &authorization, b"an authorization\n").unwrap();
    state::publish(dir.path(), state::OWNER, b"an owner line\n").unwrap();
    let standing = Rc::new(Cell::new(None));
    let seen = Rc::clone(&standing);
    let (state_dir, held) = (
        dir.path().to_owned(),
        (device.clone(), authorization.clone()),
    );
    rig.watch = Some(Box::new(move |control| {
        if control.is_some() && seen.get().is_none() {
            let stands = |dir: &Path, name: &str| state::read(dir, name).unwrap().is_some();
            let read = (stands(&state_dir, state::OWNER), stands(&held.0, &held.1));
            seen.set(Some(read));
        }
    }));
    let holder = Holder::default();
    let (_, tenure) = open(&mut rig, None, dir.path(), &plan, &holder, &mut admitted);
    assert_eq!(
        standing.get(),
        Some((false, false)),
        "at the driver's attach"
    );
    assert_eq!(state::read(dir.path(), state::OWNER).unwrap(), None);
    assert_eq!(state::read(&device, &authorization).unwrap(), None);
    shut(&mut rig, tenure.unwrap().volume).unwrap();
}

/// Under the owner lock of its state directory the open acts in the directory that lock holds. Another private directory takes the state directory's path inside the open's reading of its gate, between the admission and the owner file's retirement: that directory keeps its owner file byte for byte, the owner file retired is the held directory's, the tenure borrows the lock the case handed, and the tenure's directory is the path through the lock's descriptor, closed by the directory itself, which still leads to the held directory once that directory is renamed again. A directory the lock does not hold is refused by the cell's words with no session drawn, by the open and through the frame, which hands the lock on. The held directory, the other one and the names they move to are children of the fixture's state directory, which stays in place in a root that the fixture holds by a descriptor, under a base its check takes: the fixture's drop removes them through that descriptor, whatever names they stand at when the case ends. The case does not run where the cell's binding file stands in its start form, in which every act goes by name.
#[test]
fn a_directory_that_takes_the_path_behind_the_open_s_admission_keeps_its_owner_file() {
    use std::os::unix::fs::{DirBuilderExt, MetadataExt};
    if include_str!("../cell/binding.rs") == include_str!("../cell/binding_start.rs") {
        return;
    }
    let root = Dir::new();
    let private = |name: &str| {
        let path = root.path().join(name);
        std::fs::DirBuilder::new()
            .mode(0o700)
            .create(&path)
            .unwrap();
        path
    };
    let (held, other) = (private("held"), private("other"));
    let (moved, again) = (root.path().join("moved"), root.path().join("again"));
    let plan = plan(RECORDS);
    let arena = plan.shape.arena(TestPlatform::heap(4096));
    let mut rig = Sim::new(&arena, plan.shape.bytes);
    let holder = Holder::default();
    state::publish(&held, state::OWNER, b"the held cell's owner line\n").unwrap();
    state::publish(&other, state::OWNER, b"another cell's owner line\n").unwrap();
    let lock = OwnerLock::acquire(&held).unwrap();
    let elsewhere = Cut::new("state-directory: the owner lock holds another");
    let (session, opened) = open(&mut rig, Some(&lock), &other, &plan, &holder, &mut admitted);
    assert_eq!((session, opened.err()), (None, Some(elsewhere.clone())));
    let mut calls = 0;
    let ended = tenured(
        &mut rig,
        Some(&lock),
        &other,
        &plan,
        &mut admitted,
        |_, _| {
            calls += 1;
            Ok(())
        },
    );
    assert_eq!((ended.session, ended.cut), (None, Some(elsewhere)));
    assert_eq!((calls, rig.attached(), rig.stops), (0, false, 0));

    let identity = |path: &Path| {
        let meta = std::fs::metadata(path).unwrap();
        (meta.dev(), meta.ino())
    };
    let locked = identity(&held);
    let mut swap = || {
        let vacant = std::fs::symlink_metadata(&moved).is_err();
        assert!(vacant, "premise: nothing stands at the move's target");
        std::fs::rename(&held, &moved).unwrap();
        std::fs::rename(&other, &held).unwrap();
        Ok(())
    };
    let (_, tenure) = open(&mut rig, Some(&lock), &held, &plan, &holder, &mut swap);
    let tenure = tenure.unwrap();
    let kept = tenure.lock().is_some_and(|kept| std::ptr::eq(kept, &lock));
    assert!(kept, "the tenure borrows the lock the case handed");
    assert_eq!(identity(&moved), locked, "premise: the swap ran");
    let kept = std::fs::read(held.join(state::OWNER)).map_err(|error| error.kind());
    assert_eq!(
        kept.as_deref(),
        Ok(&b"another cell's owner line\n"[..]),
        "the directory at the path"
    );
    assert_eq!(state::read(&moved, state::OWNER).unwrap(), None, "the held");
    assert_eq!(tenure.dir(), held_path(&lock), "the pinned form");
    let last = std::fs::symlink_metadata(tenure.dir()).unwrap();
    assert!(last.is_dir(), "the path's last entry is the directory");
    std::fs::rename(&moved, &again).unwrap();
    assert_eq!(identity(tenure.dir()), locked, "behind a second rename");
    shut(&mut rig, tenure.volume).unwrap();
}

/// The directory of a simulated device for a case that changes its mode: a private directory under a parent that the case holds open, with a descriptor on it. The parent is a state directory of the cases' fixture, so it stands under a base that fixture's check takes, apart from the case's own state directory. The device is opened through the parent's descriptor, as a directory and with no following of a link, and its name is held to that descriptor by device and inode. The case changes the directory's mode through the descriptor alone, so the change reaches that directory whatever takes its name. A rig that is handed `path` still goes by that name in its own steps, as do the publication, the revocation and the retirement.
struct Device {
    path: PathBuf,
    _parent: std::fs::File,
    held: std::fs::File,
}

impl Device {
    fn under(parent: &Path) -> Self {
        use std::os::fd::AsRawFd;
        use std::os::unix::fs::{MetadataExt, OpenOptionsExt};
        let directory = |path: &Path| {
            let flags = libc::O_DIRECTORY | libc::O_NOFOLLOW;
            let mut options = std::fs::OpenOptions::new();
            options.read(true).custom_flags(flags).open(path)
        };
        let parent_held = directory(parent).expect("the device's parent");
        let path = parent.join("device");
        state::made_private(&path).unwrap();
        let through = format!("/proc/self/fd/{}/device", parent_held.as_raw_fd());
        let held = directory(Path::new(&through)).expect("the device in its parent");
        let named = std::fs::symlink_metadata(&path).unwrap();
        let own = held.metadata().unwrap();
        let same = (named.dev(), named.ino()) == (own.dev(), own.ino());
        assert!(same, "premise: the device's name holds the held directory");
        Self {
            path,
            _parent: parent_held,
            held,
        }
    }

    /// Sets the held directory's mode to `mode` through its descriptor and returns the permissions it held, for the case to restore through the same descriptor.
    fn remoded(&self, mode: u32) -> std::fs::Permissions {
        use std::os::unix::fs::PermissionsExt;
        let before = self.held.metadata().unwrap().permissions();
        let asked = std::fs::Permissions::from_mode(mode);
        self.held.set_permissions(asked).unwrap();
        before
    }
}

/// A mode change of the cases' simulated device follows no name. A case moves the device's directory to another name in its held parent and puts a link to a file of its own at the device's name. The change through the descriptor reaches the directory, at the name it moved to, and the file behind the link keeps its mode; the restore gives the directory the permissions it held, and the file's mode stands again.
#[test]
fn a_mode_change_of_the_cases_device_follows_no_name() {
    use std::os::unix::fs::PermissionsExt;
    let devices = Dir::new();
    let device = Device::under(devices.path());
    let (moved, file) = (devices.path().join("moved"), devices.path().join("file"));
    std::fs::write(&file, b"a file of the case's own\n").unwrap();
    std::fs::set_permissions(&file, std::fs::Permissions::from_mode(0o600)).unwrap();
    std::fs::rename(&device.path, &moved).unwrap();
    std::os::unix::fs::symlink(&file, &device.path).unwrap();
    let mode = |path: &Path| std::fs::metadata(path).unwrap().permissions().mode() & 0o7777;
    let private = device.remoded(0o755);
    assert_eq!(private.mode() & 0o7777, 0o700, "premise: a private device");
    assert_eq!(mode(&moved), 0o755, "the held directory takes the change");
    assert_eq!(
        mode(&file),
        0o600,
        "the file behind the name keeps its mode"
    );
    device.held.set_permissions(private).unwrap();
    assert_eq!(mode(&moved), 0o700, "the held directory is restored");
    assert_eq!(mode(&file), 0o600, "the file behind the name, again");
}

/// A state directory that is no absolute path, one that is the device's directory or stands inside it, and a capacity below or above the shape's each end the open ahead of its storage, with the holder left empty. A plan whose storage is refused ends the open with the cut `shape` and that refusal, the holder empty, and ends the frame alike. A holder that holds a storage ends the open ahead of the gate, which is not read: the holder of a live tenure, on that tenure's rig and on another, where the live tenure keeps its driver and shuts as a tenure does, that holder behind the shut, and the holder of an open that its gate refused. A refusing gate and a store that gives no session end the open with its storage built. Behind each of these no session is drawn and no driver attached, and the owner file of the state directory and the device's authorization stand as they stood. An open refused behind its draw hands back the session it drew. The authorization is revoked ahead of the owner file's retirement: a revocation that fails, on another writer's file at the authorization's staging name, leaves the owner file and the authorization as they stood, and behind a revocation that succeeded an absent state directory fails the retirement. The case's device stands under a parent the case holds.
#[test]
fn the_open_refuses_ahead_of_the_sessions_draw() {
    let dir = Dir::new();
    let plan = plan(RECORDS);
    let arena = plan.shape.arena(TestPlatform::heap(4096));
    let mut rig = Sim::new(&arena, plan.shape.bytes);
    let sessions = rig.sessions();
    let devices = Dir::new();
    let held_device = Device::under(devices.path());
    rig.device_path = held_device.path.clone();
    let (device, authorization) = (rig.device_path.clone(), entry(&rig.serial));
    state::publish(&device, &authorization, b"an authorization\n").unwrap();
    state::publish(dir.path(), state::OWNER, b"an owner line\n").unwrap();
    // One open of the plan over a holder of its own: the session it drew, its cut, and whether it built its storage.
    let refused = |rig: &mut Sim<'_>, dir: &Path, gate: &mut dyn FnMut() -> Result<(), Cut>| {
        let holder = Holder::default();
        let (session, opened) = open(rig, None, dir, &plan, &holder, gate);
        let cut = opened.err().map(|cut| cut.what);
        (session, cut, holder.filled())
    };
    let undrawn = |what: &str, built: bool| (None, Some(what.to_owned()), built);
    let relative = Path::new("io2-journal-state-of-a-relative-path");
    assert_eq!(
        refused(&mut rig, relative, &mut admitted),
        undrawn("state-directory", false)
    );
    let inside = device.join("state");
    std::fs::create_dir(&inside).unwrap();
    for overlapping in [&device, &inside] {
        assert_eq!(
            refused(&mut rig, overlapping, &mut admitted),
            undrawn("state-directory", false),
            "the device's directory, and a directory inside it"
        );
    }

    let private = held_device.remoded(0o755);
    let user = std::os::unix::fs::MetadataExt::uid(&std::fs::metadata("/proc/self").unwrap());
    let shared = format!("device-directory owner {user} mode 755");
    assert_eq!(
        refused(&mut rig, dir.path(), &mut admitted),
        undrawn(&shared, false)
    );
    held_device.held.set_permissions(private).unwrap();

    for cap in [plan.shape.bytes - 4096, plan.shape.bytes + 4096] {
        rig.cap = Some(cap);
        let capacity = format!("shape capacity {cap}");
        assert_eq!(
            refused(&mut rig, dir.path(), &mut admitted),
            undrawn(&capacity, false)
        );
    }

    rig.cap = None;
    let (mut gated, holder) = (0, Holder::default());
    let mut gate = || {
        gated += 1;
        Ok(())
    };
    // A plan whose storage is refused, for a prefix that leaves the volume no payload.
    let mut unbuilt = plan.clone();
    unbuilt.layout.units = plan.shape.bytes / IO_UNIT as u64;
    let why = unbuilt.storage().err().expect("premise: a refused storage");
    let shaped = format!("shape {why}");
    let (session, opened) = open(&mut rig, None, dir.path(), &unbuilt, &holder, &mut gate);
    let cut = opened.err().map(|cut| cut.what);
    assert_eq!((session, cut), (None, Some(shaped.clone())));
    assert!(!holder.filled(), "the holder stays empty");
    let ended = tenured(&mut rig, None, dir.path(), &unbuilt, &mut gate, |_, _| {
        Ok(())
    });
    let shaped = Some(Cut::new(shaped));
    assert_eq!((ended.session, ended.cut, ended.ran), (None, shaped, None));

    // A holder that holds a storage: the holder of a live tenure of another rig, the same behind that tenure's shut, and the holder of an open that its gate refused.
    let elsewhere = Dir::new();
    let other_arena = plan.shape.arena(TestPlatform::heap(4096));
    let mut other = Sim::new(&other_arena, plan.shape.bytes);
    let drawn = other.sessions() + 1;
    let (_, live) = open(
        &mut other,
        None,
        elsewhere.path(),
        &plan,
        &holder,
        &mut admitted,
    );
    let live = live.unwrap();
    let filled = (None, Some("storage: the holder holds a storage".to_owned()));
    let again = open(
        &mut other,
        None,
        elsewhere.path(),
        &plan,
        &holder,
        &mut gate,
    );
    let again = (again.0, again.1.err().map(|cut| cut.what));
    assert_eq!(again, filled, "over the live tenure, on its rig");
    let again = open(&mut rig, None, dir.path(), &plan, &holder, &mut gate);
    let again = (again.0, again.1.err().map(|cut| cut.what));
    assert_eq!(again, filled, "over the live tenure, on another rig");
    let driver = (other.sessions(), other.attached(), other.stops);
    assert_eq!(driver, (drawn, true, 0), "the live tenure keeps its driver");
    shut(&mut other, live.volume).unwrap();
    assert_eq!((other.attached(), other.stops), (false, 1));
    let again = open(&mut rig, None, dir.path(), &plan, &holder, &mut gate);
    let again = (again.0, again.1.err().map(|cut| cut.what));
    assert_eq!(again, filled, "behind the shut");
    let limited = Holder::default();
    let mut limit = || Err(Cut::new("limit"));
    let (session, opened) = open(&mut rig, None, dir.path(), &plan, &limited, &mut limit);
    let cut = opened.err().map(|cut| cut.what);
    assert_eq!((session, cut.as_deref()), (None, Some("limit")));
    assert!(limited.filled(), "the refused open built it");
    let again = open(&mut rig, None, dir.path(), &plan, &limited, &mut gate);
    let again = (again.0, again.1.err().map(|cut| cut.what));
    assert_eq!(again, filled, "the holder of a refused open");
    // A plan whose storage is refused, over a filled holder: the holder is read ahead of the build, whose refusal would be the cut.
    let again = open(&mut rig, None, dir.path(), &unbuilt, &limited, &mut gate);
    let again = (again.0, again.1.err().map(|cut| cut.what));
    assert_eq!(again, filled, "ahead of the build");
    assert_eq!(gated, 0, "a filled holder is refused ahead of the gate");

    let mut limit = || Err(Cut::new("limit"));
    assert_eq!(
        refused(&mut rig, dir.path(), &mut limit),
        undrawn("limit", true)
    );
    rig.store_refuses = true;
    assert_eq!(
        refused(&mut rig, dir.path(), &mut admitted),
        undrawn("store", true)
    );
    assert_eq!(
        (rig.sessions(), rig.attached(), rig.stops),
        (sessions, false, 0)
    );
    let owner = state::read(dir.path(), state::OWNER).unwrap();
    let authorized = state::read(&device, &authorization).unwrap();
    assert_eq!(owner.as_deref(), Some("an owner line\n"));
    assert_eq!(authorized.as_deref(), Some("an authorization\n"));

    rig.store_refuses = false;
    let staging = device.join(format!("{authorization}.tmp"));
    std::fs::write(&staging, b"another writer's file").unwrap();
    let (session, what, _) = refused(&mut rig, dir.path(), &mut admitted);
    std::fs::remove_file(&staging).unwrap();
    assert_eq!(what.as_deref(), Some("owner-file AlreadyExists"));
    assert!(session.is_some() && rig.sessions() == sessions + 1 && !rig.attached());
    let owner = state::read(dir.path(), state::OWNER).unwrap();
    let authorized = state::read(&device, &authorization).unwrap();
    assert_eq!(owner.as_deref(), Some("an owner line\n"), "the owner file");
    assert_eq!(authorized.as_deref(), Some("an authorization\n"));

    let absent = dir.path().join("absent");
    let (session, what, _) = refused(&mut rig, &absent, &mut admitted);
    assert_eq!(what.as_deref(), Some("owner-file NotFound"));
    assert!(session.is_some() && rig.sessions() == sessions + 2 && !rig.attached());
    assert_eq!(state::read(&device, &authorization).unwrap(), None);
}

/// A gate and a draw of a session that hold the open's holder read whether it is filled and nothing more: the holder hands out no storage, so a gate that closes the storage, withdraws it or has a volume attach it no longer compiles, and neither does a draw that does. The rig draws its sessions from a closure of the case's own, which counts its calls, since the simulated rig counts no session that such a closure draws. A gate that reads the holder filled and refuses ends the open with the draw not called. Over a second holder the gate admits, the draw is called once and reads the holder filled, and the open is refused behind it, at the revocation, by another writer's file at the authorization's staging name. Behind both refusals the owner file and the authorization hold their bytes, no driver is attached and none was stopped.
#[test]
fn a_gate_and_a_draw_that_hold_the_holder_read_its_occupancy_alone() {
    use super::super::cell::binding::{Reach, Tenancy};
    use super::super::cell::sim::SingleReach;
    let dir = Dir::new();
    let plan = plan(RECORDS);
    let arena = plan.shape.arena(TestPlatform::heap(4096));
    let (gated, drawing) = (Holder::default(), Holder::default());
    let devices = Dir::new();
    let held_device = Device::under(devices.path());
    let mut client = Client::open(Shared::new(), MemLog::default()).unwrap();
    let read = client.create_shard(record()).unwrap();
    let drawn = Session::activate(client.bump(&read).unwrap()).unwrap();
    let (number, mut session) = (drawn.get(), Some(drawn));
    let (draws, seen) = (Cell::new(0), Cell::new(None));
    let mut rig = Sim::new(&arena, plan.shape.bytes);
    rig.device_path = held_device.path.clone();
    rig.reach = Some(SingleReach {
        draw: Box::new(|| {
            draws.set(draws.get() + 1);
            seen.set(Some((gated.filled(), drawing.filled())));
            let session = session.take().expect("premise: one draw");
            Tenancy {
                authority: ServingAuthority::fixture_under(session),
                records: None,
            }
        }),
        pair: crate::storage::gate_fixture::own(),
        reach: Reach::Instance,
        records: None,
        failed: None,
        closed: 0,
        turn: None,
    });
    let (device, authorization) = (rig.device_path.clone(), entry(&rig.serial));
    state::publish(&device, &authorization, b"an authorization\n").unwrap();
    state::publish(dir.path(), state::OWNER, b"an owner line\n").unwrap();
    // What stands behind an open: the two records' bytes, the driver, and the draw's calls.
    let standing = |rig: &Sim<'_>| {
        let owner = state::read(dir.path(), state::OWNER).unwrap();
        let authorized = state::read(&device, &authorization).unwrap();
        (owner, authorized, rig.attached(), rig.stops, draws.get())
    };
    let records = |draws| {
        let owner = Some("an owner line\n".to_owned());
        let authorized = Some("an authorization\n".to_owned());
        (owner, authorized, false, 0, draws)
    };

    let mut read_filled = None;
    let mut gate = || {
        read_filled = Some(gated.filled());
        Err(Cut::new("limit"))
    };
    let (session, opened) = open(&mut rig, None, dir.path(), &plan, &gated, &mut gate);
    let cut = opened.err().map(|cut| cut.what);
    assert_eq!((session, cut.as_deref()), (None, Some("limit")));
    assert_eq!(read_filled, Some(true), "the gate reads the holder filled");
    assert_eq!(standing(&rig), records(0), "behind the gate's refusal");

    let staging = device.join(format!("{authorization}.tmp"));
    std::fs::write(&staging, b"another writer's file").unwrap();
    let (session, opened) = open(&mut rig, None, dir.path(), &plan, &drawing, &mut admitted);
    std::fs::remove_file(&staging).unwrap();
    let cut = opened.err().map(|cut| cut.what);
    assert_eq!(cut.as_deref(), Some("owner-file AlreadyExists"));
    assert_eq!(session, Some(number), "the session the draw gave");
    assert_eq!(seen.get(), Some((true, true)), "the draw reads both filled");
    assert_eq!(
        standing(&rig),
        records(1),
        "behind the revocation's refusal"
    );
}

/// The name `storage` on a holder as the cases answer it: whether the holder is filled. The method takes the holder by exclusive borrow, the last receiver a call tries, so a method of the holder's own under that name is taken ahead of this one, whatever receiver it takes.
trait Occupancy {
    fn storage(&mut self) -> bool;
}

impl Occupancy for Holder {
    fn storage(&mut self) -> bool {
        self.filled()
    }
}

/// The holder has no accessor named `storage`, which is the form that keeps a gate and a draw from the storage between its build and the attach. The call takes the cases' own method of that name and reads a `bool`; where a method `storage` of the holder's own answers the storage, the call takes that method and this file does not build. The case holds that one name, and an accessor under another name passes it.
#[test]
fn the_holder_has_no_accessor_named_storage() {
    let filled: bool = Holder::default().storage();
    assert!(!filled);
}

/// A plan opens over no storage but its own. A second plan differs from the cases' plan in its read-ahead alone, by a record that states the cases' own values with a read-ahead of one command, and a third in its concurrency alone: each has the bytes, the keys, the layout and the payload of the cases' plan, and a storage that reads otherwise, the second in its read-ahead with its read commands equal, the third in its root descriptor or its read limits. The call that crossed two such plans, an open of one over the storage built from the other, no longer compiles: the open takes no storage, and builds its own from its plan into the holder it is handed. Over an empty holder the tenure's volume is attached over a storage that reads as its own plan's. Over the holder that the other plan's live tenure filled, the open is refused ahead of its gate with no session drawn and no driver attached, and that tenure's storage reads as it did.
#[test]
fn a_plan_opens_over_no_storage_but_its_own() {
    let values = shape().values();
    let stated = format!(
        r#"{{"read_ops":{},"read_commands":{},"read_ahead":1,"buffer_bytes":{},"table_depth":{},"metadata_commands":{}}}"#,
        values.read_ops,
        values.read_commands,
        values.buffer_bytes,
        values.table_depth,
        values.metadata_commands
    );
    assert_eq!(
        values.read_ahead, 0,
        "premise: the cases' plan reads none ahead"
    );
    let ahead = Shape {
        record: Some(Stated::parse(stated.as_bytes()).unwrap()),
        ..shape()
    };
    let wider = Shape {
        concurrency: shape().concurrency + 2,
        ..shape()
    };
    let own = plan(RECORDS);
    let figures = |plan: &Planned| {
        let payload = plan.shape.payload(&plan.layout);
        (plan.shape.bytes, plan.shape.keys, plan.layout, payload)
    };
    // What tells a storage of one plan from another's: its root descriptor, which states its lease limit and its object rights, and its read limits.
    let read = |storage: &Storage<TestPlatform>| {
        let root = storage.root_descriptor().expect("a live storage");
        (root, storage.read_commands, storage.read_ahead)
    };
    let owns = read(&own.storage().unwrap());
    for (shape, differs) in [(ahead, "the read-ahead"), (wider, "the concurrency")] {
        let other = Planned::new(&shape, blocks(&shape, RECORDS).unwrap()).unwrap();
        assert_eq!(figures(&other), figures(&own), "premise: {differs} alone");
        let others = read(&other.storage().unwrap());
        assert!(
            others != owns,
            "premise: {differs} tells the storages apart"
        );
        // The read-ahead the two opened storages must read, where the plans differ in it alone.
        let ahead = (differs == "the read-ahead").then_some((0, 1));
        if ahead.is_some() {
            assert_eq!(others.1, owns.1, "premise: equal read commands");
            assert_eq!((owns.2, others.2), (0, 1), "premise: the read-ahead");
        }

        let (dir, arena) = (Dir::new(), own.shape.arena(TestPlatform::heap(4096)));
        let mut rig = Sim::new(&arena, own.shape.bytes);
        let holder = Holder::default();
        let (_, live) = open(&mut rig, None, dir.path(), &own, &holder, &mut admitted);
        let live = live.unwrap();
        let held = live.volume.storage();
        assert!(holder.filled(), "the open filled the holder");
        assert!(read(held) == owns, "the storage of the tenure's own plan");

        let (elsewhere, arena) = (Dir::new(), shape.arena(TestPlatform::heap(4096)));
        let mut crossing = Sim::shaped(&arena, &shape);
        let sessions = crossing.sessions();
        let mut gated = 0;
        let mut gate = || {
            gated += 1;
            Ok(())
        };
        let path = elsewhere.path();
        let (session, crossed) = open(&mut crossing, None, path, &other, &holder, &mut gate);
        let cut = crossed.err().map(|cut| cut.what);
        let filled = Some("storage: the holder holds a storage");
        assert_eq!((session, cut.as_deref(), gated), (None, filled, 0));
        let driver = (crossing.sessions(), crossing.attached(), crossing.stops);
        assert_eq!(driver, (sessions, false, 0), "{differs}");
        assert!(read(held) == owns, "the live tenure keeps its storage");

        let fresh = Holder::default();
        let (_, opened) = open(&mut crossing, None, path, &other, &fresh, &mut admitted);
        let opened = opened.unwrap();
        let built = opened.volume.storage();
        assert!(fresh.filled(), "{differs}");
        assert!(read(built) == others, "the storage of {differs}'s plan");
        if let Some(read_ahead) = ahead {
            assert_eq!((held.read_ahead, built.read_ahead), read_ahead);
        }
        shut(&mut crossing, opened.volume).unwrap();
        shut(&mut rig, live.volume).unwrap();
    }
}

/// An open refused behind its attach shuts the volume it attached. A rig with a patience of 64 polls steps no device through the open's wait, so the wait ends with the volume still reading its roots: the open ends with the cell's word for that, hands back the session it drew, and has shut the volume, whose driver is stopped once. The wait is the opening's own, of 18 times the rig's patience, as the opening's 180 seconds are of the 10 seconds of the volume's rig: it takes 1,152 steps. Where the rig latches a read failure on the last poll the wait allows, the open ends with that failure in the place of the cell's word, behind the same shut.
#[test]
fn an_open_refused_behind_its_attach_shuts_the_volume_it_attached() {
    const POLLS: usize = 64;
    const OPENING: usize = 18 * POLLS;
    let plan = plan(RECORDS);
    let arena = plan.shape.arena(TestPlatform::heap(4096));
    for (latch_at, cut) in [(0, "Bootstrapping"), (OPENING, "latched")] {
        let dir = Dir::new();
        let mut sim = Sim::new(&arena, plan.shape.bytes);
        let mut rig = Latching::<POLLS>::over(&mut sim);
        (rig.held, rig.latch_at) = (true, latch_at);
        let holder = Holder::default();
        let (session, opened) = open(&mut rig, None, dir.path(), &plan, &holder, &mut admitted);
        assert_eq!(opened.err(), Some(Cut::new(cut)));
        assert!(session.is_some() && rig.steps == OPENING, "{}", rig.steps);
        assert_eq!((sim.attached(), sim.stops), (false, 1), "{cut}");
    }
}

/// An opening that goes on past the rig's own patience ends open, under the opening's bound. A rig with a patience of 64 polls steps no device through its first 96 steps, past the 64 turns that each other wait of a tenure is given on it, and steps its device from there on. The tenure opens and reads live, and it states what its opening took: more than those 96 turns and fewer than the opening's 1,152. A wait under the rig's own patience ends such an opening at its 64th turn with the cell's word for a volume that still reads its roots.
#[test]
fn an_opening_that_goes_on_past_the_rig_s_patience_ends_open() {
    const POLLS: usize = 64;
    const HELD: usize = 96;
    let plan = plan(RECORDS);
    let arena = plan.shape.arena(TestPlatform::heap(4096));
    let dir = Dir::new();
    let mut sim = Sim::new(&arena, plan.shape.bytes);
    let mut rig = Latching::<POLLS>::over(&mut sim);
    (rig.held, rig.free_at) = (true, HELD);
    let holder = Holder::default();
    let (_, opened) = open(&mut rig, None, dir.path(), &plan, &holder, &mut admitted);
    let tenure = opened.expect("the opening ends open");
    assert_eq!(tenure.volume.readiness(), Readiness::Live);
    let took = tenure.opening().polls as usize;
    assert!(HELD < took && took < 18 * POLLS, "{took} turns");
    assert!(rig.steps > HELD, "{} steps", rig.steps);
    shut(&mut rig, tenure.volume).unwrap();
    assert_eq!((sim.attached(), sim.stops), (false, 1));
}

/// A gate that refuses ahead of the log's first pass or at its first unit ends the opening with that cut, with the pass it started ended in the storage, and a later opening is refused. Through the frame, a gate that refuses the open ends with that cut, exit 1 and no driver stopped; an open refused behind its draw ends with exit 1 and the session it drew; a run that returns a cut ends with it and exit 1 behind the shut; and a shut that fails keeps what the run returned and still exits 1. A run that returns `Ok` over a volume it closed, whose metadata still reads open and whose log holds a sealed block that no poll staged, ends with the readiness as its cut, exit 1 and no run value, with no step taken behind the run: the frame does not wait its patience out for a block that a closed volume does not write. A read failure the rig latched inside such a run is the cut ahead of the readiness.
#[test]
fn a_cut_inside_the_frame_shuts_the_tenure_and_ends_with_exit_1() {
    let dir = Dir::new();
    let plan = plan(RECORDS);
    let arena = plan.shape.arena(TestPlatform::heap(4096));

    for refusing in [2, 3] {
        let mut rig = Sim::new(&arena, plan.shape.bytes);
        let mut readings = 0;
        let mut gate = || {
            readings += 1;
            match readings == refusing {
                true => Err(Cut::new("limit")),
                false => Ok(()),
            }
        };
        let holder = Holder::default();
        let (_, tenure) = open(&mut rig, None, dir.path(), &plan, &holder, &mut gate);
        let mut tenure = tenure.unwrap();
        let storage = tenure.volume.storage();
        let cut = tenure.log(&mut rig, &mut gate);
        assert_eq!(cut, Err(Cut::new("limit")));
        let counter = storage.pool().capture_lock().unwrap().counter();
        assert_eq!(counter, u32::from(refusing == 3), "passes started");
        assert_eq!(storage.capture_side_len(counter), Err(CaptureError::Idle));
        assert_eq!(logged(storage), None);
        let again = tenure.log(&mut rig, &mut gate);
        let before = Err(Cut::new("suffix: opened before"));
        assert_eq!((again, readings), (before, refusing));
        shut(&mut rig, tenure.volume).unwrap();
    }

    let mut rig = Sim::new(&arena, plan.shape.bytes);
    let mut gate = || Err(Cut::new("limit"));
    let ended = tenured(&mut rig, None, dir.path(), &plan, &mut gate, |_, _| Ok(()));
    assert_eq!((ended.exit(), ended.cut), (1, Some(Cut::new("limit"))));
    assert_eq!((ended.ran, ended.session, rig.stops), (None, None, 0));

    let mut rig = Sim::new(&arena, plan.shape.bytes);
    let absent = dir.path().join("absent");
    let holder = Holder::default();
    let (drawn, _) = open(&mut rig, None, &absent, &plan, &holder, &mut admitted);
    let mut rig = Sim::new(&arena, plan.shape.bytes);
    let ended = tenured(&mut rig, None, &absent, &plan, &mut admitted, |_, _| Ok(()));
    assert!(drawn.is_some() && ended.session == drawn);
    assert_eq!((ended.exit(), ended.ran), (1, None));

    let mut rig = Sim::new(&arena, plan.shape.bytes);
    let ended = tenured(&mut rig, None, dir.path(), &plan, &mut admitted, |_, _| {
        Err::<(), _>(Cut::new("load: fill of key 3 refused"))
    });
    let load = Cut::new("load: fill of key 3 refused");
    assert_eq!((ended.exit(), ended.cut, ended.ran), (1, Some(load), None));
    assert_eq!((rig.attached(), rig.stops), (false, 1));

    let mut rig = Sim::new(&arena, plan.shape.bytes);
    rig.stop_refuses = true;
    let ended = tenured(&mut rig, None, dir.path(), &plan, &mut admitted, |_, _| {
        Ok(7)
    });
    assert_eq!((ended.exit(), ended.ran), (1, Some(7)));
    assert_eq!(ended.cut, Some(Cut::new("stop-driver")));

    for latches in [false, true] {
        let mut sim = Sim::new(&arena, plan.shape.bytes);
        let mut rig = Latching::<0>::over(&mut sim);
        let mut returned = 0;
        let ended = tenured(
            &mut rig,
            None,
            dir.path(),
            &plan,
            &mut admitted,
            |rig, tenure| {
                sealed(rig, tenure);
                let _ = tenure.volume.close();
                let open = tenure.volume.metadata_outcome() == MetadataOutcome::Open;
                assert!(open, "premise: the metadata reads open behind the close");
                rig.failed = latches.then(|| "made".to_owned());
                returned = rig.steps;
                Ok(7)
            },
        );
        let cut = match latches {
            true => "read-step made",
            false => "volume readiness Closed",
        };
        assert_eq!((ended.exit(), ended.ran), (1, None), "{latches}");
        assert_eq!(ended.cut, Some(Cut::new(cut)));
        assert_eq!(rig.steps, returned, "steps behind the run");
        assert_eq!((sim.attached(), sim.stops), (false, 1));
    }
}

/// A read failure that the rig latches inside a run that returned `Ok` cuts the frame also where nothing else does: the volume stands live and unlost behind the run, with its metadata and its log open, and the frame ends with the failure as its cut, exit 1 and no run value, behind the shut.
#[test]
fn a_read_failure_latched_over_a_whole_volume_cuts_the_run_that_returned() {
    let dir = Dir::new();
    let plan = plan(RECORDS);
    let arena = plan.shape.arena(TestPlatform::heap(4096));
    let mut sim = Sim::new(&arena, plan.shape.bytes);
    let mut rig = Latching::<0>::over(&mut sim);
    let ended = tenured(
        &mut rig,
        None,
        dir.path(),
        &plan,
        &mut admitted,
        |rig, tenure| {
            rig.failed = Some("made".to_owned());
            let volume = &tenure.volume;
            let whole = !volume.is_lost()
                && volume.readiness() == Readiness::Live
                && volume.metadata_outcome() == MetadataOutcome::Open
                && journal(volume.storage()) == Some(Journal::Open);
            assert!(whole, "premise: a whole volume behind the run");
            Ok(7)
        },
    );
    assert_eq!((ended.exit(), ended.ran), (1, None));
    assert_eq!(ended.cut, Some(Cut::new("read-step made")));
    assert_eq!((sim.attached(), sim.stops), (false, 1));
}

/// A run value the frame does not hand back is dropped behind the shut: its drop unwinds out of the frame, which so hands back no value, and the tenure is shut and its driver stopped.
#[test]
fn a_run_value_whose_drop_unwinds_leaves_the_tenure_shut() {
    let dir = Dir::new();
    let plan = plan(RECORDS);
    let arena = plan.shape.arena(TestPlatform::heap(4096));
    let mut rig = Sim::new(&arena, plan.shape.bytes);
    let unwound = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        tenured(
            &mut rig,
            None,
            dir.path(),
            &plan,
            &mut admitted,
            |_, tenure| {
                let _ = tenure.volume.close();
                Ok(Unwinds)
            },
        )
    }));
    let payload = match unwound {
        Err(payload) => payload,
        Ok(ended) => panic!("the frame handed a value back, with {:?}", ended.cut),
    };
    assert_eq!(
        payload.downcast_ref::<&str>(),
        Some(&"the run value's drop")
    );
    assert_eq!((rig.attached(), rig.stops), (false, 1));
}

/// A run the frame does not call is dropped behind the shut. The log's opening is refused, under a plan whose bounds admit no block, and the run holds a value whose drop unwinds: the run's body does not run, the unwind leaves the frame, and the tenure is shut and its driver stopped.
#[test]
fn a_run_that_is_not_called_is_dropped_behind_the_shut() {
    let dir = Dir::new();
    let closed_plan = unqueued(RECORDS);
    let arena = closed_plan.shape.arena(TestPlatform::heap(4096));
    let mut rig = Sim::new(&arena, closed_plan.shape.bytes);
    let (calls, held) = (Cell::new(0), Unwinds);
    let called = &calls;
    let unwound = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        tenured(
            &mut rig,
            None,
            dir.path(),
            &closed_plan,
            &mut admitted,
            move |_, _| {
                let _held = &held;
                called.set(called.get() + 1);
                Ok(())
            },
        )
    }));
    let payload = match unwound {
        Err(payload) => payload,
        Ok(ended) => panic!("the frame returned, with {:?}", ended.cut),
    };
    assert_eq!(
        payload.downcast_ref::<&str>(),
        Some(&"the run value's drop")
    );
    assert_eq!(calls.get(), 0, "the run's body");
    assert_eq!((rig.attached(), rig.stops), (false, 1));
}

/// A read failure that the rig latches on the last poll of a unit command's wait, with no result of the unit, ends the log's opening with that failure and not as an unfinished command.
#[test]
fn a_read_failure_latched_on_a_unit_commands_last_poll_ends_the_opening_with_it() {
    let dir = Dir::new();
    let plan = plan(RECORDS);
    let arena = plan.shape.arena(TestPlatform::heap(4096));
    let mut rig = Sim::new(&arena, plan.shape.bytes);
    let holder = Holder::default();
    let (_, tenure) = open(&mut rig, None, dir.path(), &plan, &holder, &mut admitted);
    let mut tenure = tenure.unwrap();
    let Patience::Polls(last) = <Sim<'_> as Rig<'_>>::PATIENCE else {
        panic!("premise: the simulated rig waits by polls");
    };
    let mut latching = Latching::<0>::over(&mut rig);
    (latching.latch_at, latching.held) = (last, true);
    let cut = tenure.log(&mut latching, &mut admitted);
    let latched = Cut::new("checkpoint-unit 0: write read-step latched");
    assert_eq!((cut, latching.steps), (Err(latched), last));
    shut(&mut rig, tenure.volume).unwrap();
}

/// When the gate asks the journal writer to inspect the log, the opening stages its first unit write and returns `Ok` with the log open in the baseline poll count.
#[test]
fn a_unit_command_of_the_opening_goes_out_beside_a_journal_writer_asked_to_look() {
    let plan = plan(RECORDS);
    let arena = plan.shape.arena(TestPlatform::heap(4096));
    // When `busy` is true on the gate's second reading, the gate asks the journal writer to inspect the log.
    let opening = |busy: bool| {
        let dir = Dir::new();
        let mut sim = Sim::new(&arena, plan.shape.bytes);
        let holder = Holder::default();
        let (_, tenure) = open(&mut sim, None, dir.path(), &plan, &holder, &mut admitted);
        let mut tenure = tenure.unwrap();
        let storage = tenure.volume.storage();
        let mut readings = 0;
        let mut gate = || {
            readings += 1;
            if busy && readings == 2 {
                storage.pool().suffix_due.store(0, Ordering::Relaxed);
            }
            Ok(())
        };
        let mut rig = Latching::<0>::over(&mut sim);
        let opened = tenure.log(&mut rig, &mut gate);
        let polls = rig.steps;
        assert_eq!(logged(storage), Some(Logged::default()));
        shut(&mut sim, tenure.volume).unwrap();
        (opened, readings, polls)
    };
    let (opened, readings, polls) = opening(false);
    assert_eq!((opened, readings >= 2), (Ok(()), true), "{readings}");
    let (opened, again, waited) = opening(true);
    assert_eq!((opened, again), (Ok(()), readings));
    assert_eq!(waited, polls, "{waited} polls for {polls}");
}

/// A read failure that the rig latches on the poll that delivers the end of the last read-back of the log's first checkpoint ends the opening with that failure, ahead of the Publish: the record the tenure keeps names no checkpoint and no suffix. A first opening, with no failure, counts the polls up to that end, which is its last poll; a second, over a rig and a tenure of its own, latches the failure on that poll.
#[test]
fn a_read_failure_latched_beside_the_last_read_backs_end_ends_the_opening_unpublished() {
    let plan = plan(RECORDS);
    let arena = plan.shape.arena(TestPlatform::heap(4096));
    // One opening of the log over a rig that latches a read failure on its poll `latch_at`: what the opening returned, the polls it took and the record the tenure keeps.
    let opening = |latch_at: usize| {
        let dir = Dir::new();
        let mut rig = Sim::new(&arena, plan.shape.bytes);
        let holder = Holder::default();
        let (_, tenure) = open(&mut rig, None, dir.path(), &plan, &holder, &mut admitted);
        let mut tenure = tenure.unwrap();
        let mut latching = Latching::<0>::over(&mut rig);
        latching.latch_at = latch_at;
        let opened = tenure.log(&mut latching, &mut admitted);
        let (polls, record) = (latching.steps, *tenure.record().unwrap());
        shut(&mut rig, tenure.volume).unwrap();
        (opened, polls, record)
    };
    let (opened, polls, record) = opening(usize::MAX);
    let units = record.checkpoint.expect("the first checkpoint").units;
    assert_eq!((opened, polls > 0, units > 0), (Ok(()), true, true));

    let (cut, latched_at, record) = opening(polls);
    let last = units - 1;
    let latched = Cut::new(format!("checkpoint-unit {last}: read read-step latched"));
    assert_eq!((cut, latched_at), (Err(latched), polls));
    assert_eq!(
        (record.checkpoint, record.ancestry.as_slice()),
        (None, &[][..])
    );
}

/// A unit command of the log's opening reads a volume that admits no unit command again. Over a volume its caller closed ahead of the opening, the first unit's write ends with that word and no poll, where the wait would run its patience out. Over a volume the rig closes on the poll that delivers the end of the last read-back, with no read failure latched, the opening ends with that word ahead of the proof and the Publish: the record the tenure keeps names no checkpoint and no suffix. Through the frame, a volume closed on that poll ends the frame with that cut and exit 1 behind the shut, and the run is not called.
#[test]
fn a_unit_command_ends_over_a_volume_that_admits_none_again() {
    let plan = plan(RECORDS);
    let arena = plan.shape.arena(TestPlatform::heap(4096));
    // One opening of the log, over a volume closed ahead of it where `ahead`, and over a rig that closes the volume on its poll `close_at`: what the opening returned, the polls it took and the record the tenure keeps.
    let opening = |ahead: bool, close_at: usize| {
        let dir = Dir::new();
        let mut rig = Sim::new(&arena, plan.shape.bytes);
        let holder = Holder::default();
        let (_, tenure) = open(&mut rig, None, dir.path(), &plan, &holder, &mut admitted);
        let mut tenure = tenure.unwrap();
        if ahead {
            let _ = tenure.volume.close();
        }
        let mut closing = Latching::<0>::over(&mut rig);
        closing.close_at = close_at;
        let opened = tenure.log(&mut closing, &mut admitted);
        let (polls, record) = (closing.steps, *tenure.record().unwrap());
        shut(&mut rig, tenure.volume).unwrap();
        (opened, polls, record)
    };
    let (opened, polls, record) = opening(false, 0);
    let units = record.checkpoint.expect("the first checkpoint").units;
    assert_eq!((opened, polls > 0, units > 0), (Ok(()), true, true));
    let last = units - 1;
    let read = Cut::new(format!(
        "checkpoint-unit {last}: read the volume admits no unit command"
    ));

    let (cut, taken, record) = opening(true, 0);
    let write = Cut::new("checkpoint-unit 0: write the volume admits no unit command");
    assert_eq!((cut, taken), (Err(write), 0), "closed ahead of the opening");
    assert_eq!(
        (record.checkpoint, record.ancestry.as_slice()),
        (None, &[][..])
    );

    let (cut, taken, record) = opening(false, polls);
    assert_eq!(
        (cut, taken),
        (Err(read.clone()), polls),
        "closed on the last poll"
    );
    assert_eq!(
        (record.checkpoint, record.ancestry.as_slice()),
        (None, &[][..])
    );

    // One frame over a rig that closes the volume on its poll `close_at`: the frame's end, whether its run was called, and the driver.
    let framed = |close_at: usize| {
        let dir = Dir::new();
        let mut sim = Sim::new(&arena, plan.shape.bytes);
        let mut rig = Latching::<0>::over(&mut sim);
        rig.close_at = close_at;
        let called = Cell::new(false);
        let ended = tenured(
            &mut rig,
            None,
            dir.path(),
            &plan,
            &mut admitted,
            |rig, _| {
                called.set(true);
                Ok(rig.steps)
            },
        );
        (ended, called.get(), (sim.attached(), sim.stops))
    };
    let (ended, called, driver) = framed(0);
    let entered = ended.ran.expect("the polls of the open and the opening");
    assert_eq!((ended.exit(), called, driver), (0, true, (false, 1)));
    let (ended, called, driver) = framed(entered);
    assert_eq!((ended.exit(), ended.ran, called), (1, None, false));
    assert_eq!((ended.cut, driver), (Some(read), (false, 1)));
}

/// A read-back that ends with other bytes ends the opening at its unit, ahead of the cut's proof. The device changes the bytes of the first read it is sent, which is the read-back of unit 0, and ends it as a success: the opening's cut names that unit and `read back other bytes`, the pass is ended, the record names no checkpoint and no suffix, and the log never opened. Nothing requires the suffix, so the next fill reads `Acked`, where a walk that left the mismatch to the Publish would be refused behind the proof and every later fill with it.
#[test]
fn a_read_back_of_other_bytes_ends_the_opening_ahead_of_the_proof() {
    let dir = Dir::new();
    let plan = plan(RECORDS);
    let arena = plan.shape.arena(TestPlatform::heap(4096));
    let mut sim = Sim::new(&arena, plan.shape.bytes);
    let holder = Holder::default();
    let (_, tenure) = open(&mut sim, None, dir.path(), &plan, &holder, &mut admitted);
    let mut tenure = tenure.unwrap();
    let storage = tenure.volume.storage();
    let control = sim.control().expect("the tenure's driver").clone();
    // The first read the opening sends the device is the read-back of unit 0.
    let changed = Cell::new(false);
    let mut changes = |_: usize| {
        if !changed.get()
            && let Some(&first) = ready_reads(&control).first()
        {
            control.fault(first, Fault::CorruptSuccess);
            changed.set(true);
        }
    };
    let mut rig = Latching::<0>::over(&mut sim);
    rig.each = Some(&mut changes);
    let cut = tenure.log(&mut rig, &mut admitted);
    drop(rig);
    assert!(changed.get(), "premise: a read-back reached the device");
    let other = Cut::new("checkpoint-unit 0: read back other bytes");
    assert_eq!(cut, Err(other));
    assert_eq!(storage.capture_side_len(1), Err(CaptureError::Idle));
    let record = *tenure.record().unwrap();
    assert_eq!(
        (record.checkpoint, record.ancestry.as_slice()),
        (None, &[][..])
    );
    assert_eq!(journal(storage), Some(Journal::Unopened));
    assert_eq!(filled(&mut sim, &mut tenure), [(0, Outcome::Acked)]);
    shut(&mut sim, tenure.volume).unwrap();
}

/// The frame's check reads the tenure behind the step its patience allowed last. Over one sealed block, whose write is staged on the check's first step and counted on its second, a rig with a patience of one poll ends the check with the journal's cut behind one step, and a rig with a patience of two polls ends it `Ok` behind four, two of the drain and two of the one read behind it, as a rig of three polls does.
#[test]
fn the_drain_reads_the_step_its_patience_allowed_last() {
    let plan = plan(RECORDS);
    let read = |written| {
        Some(Logged {
            records: 1,
            sealed: 1,
            written,
        })
    };
    let unwritten = Cut::new("journal: a sealed block stands unwritten behind the run");
    let (ended, steps, log) = drain_under::<1>(&plan, Ends::Whole);
    assert_eq!((ended, steps, log), (Err(unwritten), 1, read(0)));
    let (ended, steps, log) = drain_under::<2>(&plan, Ends::Whole);
    assert_eq!((ended, steps, log), (Ok(()), 4, read(1)));
    let (ended, steps, log) = drain_under::<3>(&plan, Ends::Whole);
    assert_eq!((ended, steps, log), (Ok(()), 4, read(1)));
}

/// Through the frame, over a rig with a patience of `FRAME` polls: a run returns with one sealed block unstaged and the rig's device held until the last two polls the frame's steps are allowed, so the block's write is counted on the last of them, and the frame ends with exit 0, the run's value and the log reading the block written, two steps behind that last one, which the check's one read of the volume takes. Where the rig latches a read failure on that last poll instead, with the device held, the frame ends with that failure as its cut and not with the journal's.
#[test]
fn the_frame_keeps_a_run_whose_last_block_is_counted_on_its_last_permitted_step() {
    const FRAME: usize = 256;
    let plan = plan(RECORDS);
    let arena = plan.shape.arena(TestPlatform::heap(4096));
    for latches in [false, true] {
        let dir = Dir::new();
        let mut sim = Sim::new(&arena, plan.shape.bytes);
        let mut rig = Latching::<FRAME>::over(&mut sim);
        let ended = tenured(
            &mut rig,
            None,
            dir.path(),
            &plan,
            &mut admitted,
            |rig, tenure| {
                sealed(rig, tenure);
                let last = rig.steps + FRAME;
                rig.held = true;
                match latches {
                    true => (rig.latch_at, rig.free_at) = (last, last + 1),
                    false => rig.free_at = last - 1,
                }
                Ok(last)
            },
        );
        let written = Logged {
            records: 1,
            sealed: 1,
            written: 1,
        };
        match latches {
            true => {
                assert_eq!(ended.cut, Some(Cut::new("read-step latched")));
                assert_eq!((ended.exit(), ended.ran), (1, None));
            }
            false => {
                assert_eq!((ended.exit(), ended.cut), (0, None));
                let read = ended.ran.map(|last| last + 2);
                assert_eq!(
                    read,
                    Some(rig.steps),
                    "the last permitted step and the read"
                );
                assert_eq!(rig.seen, Some(written));
            }
        }
        assert_eq!((sim.attached(), sim.stops), (false, 1));
    }
}

/// On a storage that is no longer live the two readings of the log answer `None`, and the state reads unopened on a live storage that opened no log.
#[test]
fn a_storage_that_is_no_longer_live_reads_no_log() {
    let mut storage = plan(RECORDS).storage().unwrap();
    assert_eq!(journal(&storage), Some(Journal::Unopened));
    crate::storage::test_platform::finalize(&mut storage).unwrap();
    assert!(storage.live_pool().is_none(), "premise: finalized");
    assert_eq!((journal(&storage), logged(&storage)), (None, None));
}

/// The policy of the log's first pass is cut `TornDown` for a storage that is no longer live, where the plan's live storage gives a policy.
#[test]
fn the_first_pass_of_a_storage_that_is_no_longer_live_is_cut() {
    let plan = plan(RECORDS);
    let mut storage = plan.storage().unwrap();
    assert!(first_pass(&storage, plan.layout).is_ok(), "a live storage");
    crate::storage::test_platform::finalize(&mut storage).unwrap();
    assert!(storage.live_pool().is_none(), "premise: finalized");
    let cut = first_pass(&storage, plan.layout).err();
    assert_eq!(cut, Some(Cut::new("TornDown")));
}

/// A reading of the log leaves the word that tells the volume's writer when to look at the log as it found it.
#[test]
fn a_reading_of_the_log_publishes_no_due_time() {
    let dir = Dir::new();
    let plan = plan(RECORDS);
    let arena = plan.shape.arena(TestPlatform::heap(4096));
    let mut rig = Sim::new(&arena, plan.shape.bytes);
    let ended = tenured(
        &mut rig,
        None,
        dir.path(),
        &plan,
        &mut admitted,
        |_, tenure| {
            let storage = tenure.volume.storage();
            let due = &storage.pool().suffix_due;
            let standing = due.load(Ordering::Relaxed);
            for made in [0, 7, u64::MAX] {
                due.store(made, Ordering::Relaxed);
                assert_eq!(logged(storage), Some(Logged::default()));
                assert_eq!(due.load(Ordering::Relaxed), made);
            }
            due.store(standing, Ordering::Relaxed);
            Ok(())
        },
    );
    assert_eq!((ended.exit(), ended.cut), (0, None));
}

/// The functions of a form, each with its signature, and the form's type names.
type Forms = (Vec<(String, String)>, Vec<String>);

/// The functions and the type names that one form of the tenure's calls holds: every top-level function with its signature, by the io2 cases' reading of a form, which refuses a function that is not `pub(super)` and a form that selects by `cfg`, and every type alias with its generic parameters. A form that holds an item of another kind than an import, a function and a type alias is refused, as is a name that stands twice and a type alias that is not `pub(super)`.
fn tenure_forms(source: &str) -> Result<Forms, String> {
    let functions = form_functions(source)?;
    let file =
        syn::parse_file(source).map_err(|error| format!("the form does not parse: {error}"))?;
    let mut types = Vec::new();
    for item in &file.items {
        match item {
            syn::Item::Use(_) | syn::Item::Fn(_) => {}
            syn::Item::Type(alias) => {
                let own = matches!(&alias.vis, syn::Visibility::Restricted(to)
                    if to.in_token.is_none() && to.path.is_ident("super"));
                if !own {
                    return Err(format!("{}: a type other than `pub(super)`", alias.ident));
                }
                let generics = alias.generics.params.iter().map(|param| match param {
                    syn::GenericParam::Lifetime(of) => format!("'{}", of.lifetime.ident),
                    syn::GenericParam::Type(of) => of.ident.to_string(),
                    syn::GenericParam::Const(of) => of.ident.to_string(),
                });
                let generics: Vec<String> = generics.collect();
                types.push(match generics.is_empty() {
                    true => alias.ident.to_string(),
                    false => format!("{}<{}>", alias.ident, generics.join(", ")),
                });
            }
            _ => return Err("the form holds an item that is no import, function or type".into()),
        }
    }
    let names = functions.iter().map(|(name, _)| name.as_str());
    let mut names: Vec<&str> = names.chain(types.iter().map(String::as_str)).collect();
    names.sort_unstable();
    match names.windows(2).find(|pair| pair[0] == pair[1]) {
        Some(pair) => Err(format!("the form holds `{}` twice", pair[0])),
        None => Ok((functions, types)),
    }
}

/// The compiled form of the tenure's calls and its start form, which a lay over the kind's start commit puts in its place, hold the same functions with the same signatures in the same order, and the same two type names: a call of the module that compiles through one names nothing that the other lacks. Each type name stands for another type in each form, which is what the pair is for, so the types' right sides are not compared. Four controls hold the comparison: a start form that lacks a function, one that holds a function twice, one whose function takes another parameter type and one whose type has another name are each refused.
#[test]
fn the_two_forms_of_the_tenure_s_calls_hold_the_same_functions_and_type_names() {
    let agreed = |compiled: &str, start: &str| -> Result<Vec<String>, String> {
        let (compiled, start) = (tenure_forms(compiled)?, tenure_forms(start)?);
        match compiled == start {
            true => Ok((compiled.0.into_iter().map(|(name, _)| name))
                .chain(compiled.1)
                .collect()),
            false => Err(format!("the forms differ:\n{compiled:?}\n{start:?}")),
        }
    };
    let [compiled, start] = [
        include_str!("tenure_form.rs"),
        include_str!("tenure_form.start.rs"),
    ];
    let names = agreed(compiled, start).unwrap_or_else(|why| panic!("{why}"));
    let held = [
        "device_parts",
        "revoked",
        "cold_authority",
        "mismatched",
        "publish_refused",
        "reserve_unasked",
        "limits",
        "membership",
        "suffix_opened",
        "certified",
        "plan",
        "tenures",
        "probed",
        "serial_named",
        "sealed_over",
        "standing",
        "published",
        "retired",
        "judging_inputs",
        "AdmittedDevice<'d>",
        "HeldDevice",
    ];
    assert_eq!(names, held);
    let signature = "fn limits(flush_ns: u64, queue_blocks: usize, oldest_ns: u64, journal: u64) -> SuffixLimits";
    let limits = &tenure_forms(start).unwrap().0[6];
    assert_eq!(Ok(&limits.1), signature_tokens(signature).as_ref());

    let differ = |changed: String| {
        let refused = agreed(compiled, &changed).unwrap_err();
        refused.starts_with("the forms differ:")
    };
    assert!(
        differ(block_commented(start, "certified")),
        "a function less"
    );
    assert_eq!(
        agreed(compiled, &doubled(start, "membership")),
        Err("the form holds `membership` twice".to_owned())
    );
    let narrowed = start.replacen("flush_ns: u64,", "flush_ns: u32,", 1);
    assert!(narrowed != start && differ(narrowed), "a parameter's type");
    let renamed = start.replacen("type HeldDevice =", "type KeptDevice =", 1);
    assert!(renamed != start && differ(renamed), "a type's name");
}
