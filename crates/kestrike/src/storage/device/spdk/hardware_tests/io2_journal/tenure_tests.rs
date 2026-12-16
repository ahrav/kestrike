//! The journal tenure's open, the opening of its log and its shut, over the cell's simulated rig.

use std::cell::Cell;
use std::collections::VecDeque;
use std::path::{Path, PathBuf};
use std::rc::Rc;

use super::super::cell::binding::OwnerLock;
use super::super::cell::ops::Class;
use super::super::cell::owner::{Cut, Shape, entry};
use super::super::cell::sim::Sim;
use super::super::cell::state;
use super::layout::{Planned, blocks};
use super::tenure::{Logged, logged, open, shut, tenured};
use crate::failover::records::{ShardRecord, VolumeId};
use crate::storage::device::sim::QuiesceMode;
use crate::storage::owner_fixture::TestPlatform;
use crate::storage::store::Client;
use crate::storage::store::sim::{MemLog, Shared};
use crate::storage::store_tests::record;
use crate::storage::{CaptureError, Operation, ServingAuthority, Session};

/// The fill records the cases' plan holds journal blocks for.
pub(super) const RECORDS: u64 = 64;

/// A state directory of the calling case alone, removed at its drop.
pub(super) struct Dir(PathBuf);

impl Dir {
    pub(super) fn new() -> Self {
        let base = std::env::current_dir().unwrap().join(std::env::temp_dir());
        Self(crate::scratch::own_dir(&base, "io2-journal", 0o700))
    }

    pub(super) fn path(&self) -> &Path {
        &self.0
    }
}

impl Drop for Dir {
    fn drop(&mut self) {
        let removed = std::fs::remove_dir_all(&self.0);
        if !std::thread::panicking() {
            removed.unwrap();
        }
    }
}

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

fn admitted() -> Result<(), Cut> {
    Ok(())
}

/// The cold open leaves no log open and seeds no store. Behind the first pass and its Publish the store's record names a checkpoint of the volume's session and one suffix of that session, reserved from the cut over the layout's journal blocks and certified nowhere past its start, the pass is ended in the storage, and the log reads open with no record and no block. The record names the session's active volume, which the case draws as another than the store fixture's, and no spare. The plan's journal blocks are twice the units of the cell's whole prefix, so the reservation fits the plan's layout and not the cell's. A second opening is refused.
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
    let storage = plan.storage().unwrap();
    let (drawn, tenure) = open(&mut rig, None, dir.path(), &plan, &storage, &mut admitted);
    let mut tenure = tenure.unwrap();
    let session = tenure.volume.session();
    assert_eq!(drawn, Some(session));
    assert_eq!((logged(&storage), tenure.record()), (None, None));
    assert!(tenure.parts().is_none(), "no set ahead of the opening");

    tenure.log(&mut rig, plan.bounds, &mut admitted).unwrap();
    assert_eq!(logged(&storage), Some(Logged::default()));
    assert!(tenure.parts().is_some());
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
    let again = tenure.log(&mut rig, plan.bounds, &mut admitted);
    assert_eq!(again, Err(Cut::new("suffix: opened before")));
    assert!(
        tenure.parts().is_some() && logged(&storage) == Some(Logged::default()),
        "a refused second opening leaves the log open and the set at hand"
    );

    shut(&mut rig, tenure.volume).unwrap();
    assert_eq!((rig.attached(), rig.stops), (false, 1));
}

/// A log whose bounds admit no block does not open: the run over the tenure is not called, the tenure is shut and the exit is 1. An opening under those bounds publishes the first checkpoint, reads not open and hands out no set. Under the plan's own bounds the same frame calls the run once over an open log and exits 0.
#[test]
fn a_tenure_whose_log_is_not_open_ends_with_exit_1() {
    let dir = Dir::new();
    let open_plan = plan(RECORDS);
    let mut closed_plan = open_plan.clone();
    closed_plan.bounds.limits.queue_blocks = 0;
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
    assert_eq!(
        (ended.cut, ended.ran, calls),
        (Some(unopened.clone()), None, 0)
    );
    assert!(
        ended.session.is_some(),
        "the tenure opened and drew a session"
    );
    assert_eq!((rig.attached(), rig.stops), (false, 1));

    let mut rig = Sim::new(&arena, closed_plan.shape.bytes);
    let storage = closed_plan.storage().unwrap();
    let (_, tenure) = open(
        &mut rig,
        None,
        dir.path(),
        &closed_plan,
        &storage,
        &mut admitted,
    );
    let mut tenure = tenure.unwrap();
    let refused = tenure.log(&mut rig, closed_plan.bounds, &mut admitted);
    assert_eq!(refused, Err(unopened));
    assert_eq!(logged(&storage), None, "the storage's log reads not open");
    let published = tenure
        .record()
        .is_some_and(|record| record.checkpoint.is_some());
    assert!(published && tenure.parts().is_none());
    shut(&mut rig, tenure.volume).unwrap();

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

/// The open removes an owner file of the state directory and the device's authorization ahead of the driver's attach, so no later open of the device by the cell is warm.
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
    let storage = plan.storage().unwrap();
    let (_, tenure) = open(&mut rig, None, dir.path(), &plan, &storage, &mut admitted);
    assert_eq!(
        standing.get(),
        Some((false, false)),
        "at the driver's attach"
    );
    assert_eq!(state::read(dir.path(), state::OWNER).unwrap(), None);
    assert_eq!(state::read(&device, &authorization).unwrap(), None);
    shut(&mut rig, tenure.unwrap().volume).unwrap();
}

/// A halted device keeps the volume in `Bootstrapping` after the session draw. Close quiescence determines whether the rig can stop the driver or must contain the volume with its driver attached.
#[test]
fn an_open_refused_behind_its_attach_stops_the_driver_or_reads_unproven() {
    let dir = Dir::new();
    let plan = plan(RECORDS);
    let arena = plan.shape.arena(TestPlatform::heap(4096));
    let draining = "Bootstrapping; stop close Draining { outstanding: 1 }";
    for (mode, what, unproven) in [
        (QuiesceMode::Reset, "Bootstrapping", false),
        (QuiesceMode::Unproven, draining, true),
    ] {
        let mut rig = Sim::new(&arena, plan.shape.bytes);
        (rig.halted, rig.quiesce) = (true, Some(mode));
        let ended = tenured(&mut rig, None, dir.path(), &plan, &mut admitted, |_, _| {
            Ok(())
        });
        assert_eq!((ended.exit(), ended.ran), (1, None));
        assert!(ended.session.is_some(), "the open drew a session");
        let what = what.to_owned();
        assert_eq!(ended.cut, Some(Cut { what, unproven }));
        let left = (rig.attached(), rig.contained, rig.stops);
        assert_eq!(left, (unproven, u32::from(unproven), u32::from(!unproven)));
    }
}

/// Under the owner lock of its state directory the open acts in the directory that lock holds. Another private directory takes the state directory's path inside the open's reading of its gate, between the admission and the owner file's retirement: that directory keeps its owner file byte for byte, the owner file retired is the held directory's, and the tenure's directory leads to the held one. A directory the lock does not hold is refused by the cell's words with no session drawn. The case does not run where the cell's binding file stands in its start form, in which every act goes by name.
#[test]
fn a_directory_that_takes_the_path_behind_the_open_s_admission_keeps_its_owner_file() {
    use std::os::unix::fs::MetadataExt;
    if include_str!("../cell/binding.rs") == include_str!("../cell/binding_start.rs") {
        return;
    }
    let (dir, other) = (Dir::new(), Dir::new());
    let plan = plan(RECORDS);
    let arena = plan.shape.arena(TestPlatform::heap(4096));
    let mut rig = Sim::new(&arena, plan.shape.bytes);
    let storage = plan.storage().unwrap();
    state::publish(dir.path(), state::OWNER, b"the held cell's owner line\n").unwrap();
    state::publish(other.path(), state::OWNER, b"another cell's owner line\n").unwrap();
    let lock = OwnerLock::acquire(dir.path()).unwrap();
    let elsewhere = Cut::new("state-directory: the owner lock holds another");
    let (session, opened) = open(
        &mut rig,
        Some(&lock),
        other.path(),
        &plan,
        &storage,
        &mut admitted,
    );
    assert_eq!((session, opened.err()), (None, Some(elsewhere)));

    let moved = PathBuf::from(format!("{}.moved", dir.path().display()));
    let mut swap = || {
        std::fs::rename(dir.path(), &moved).unwrap();
        std::fs::rename(other.path(), dir.path()).unwrap();
        Ok(())
    };
    let (_, tenure) = open(
        &mut rig,
        Some(&lock),
        dir.path(),
        &plan,
        &storage,
        &mut swap,
    );
    let tenure = tenure.unwrap();
    assert!(moved.exists(), "premise: the swap ran");
    let kept = std::fs::read(dir.path().join(state::OWNER)).map_err(|error| error.kind());
    assert_eq!(
        kept.as_deref(),
        Ok(&b"another cell's owner line\n"[..]),
        "the directory at the path"
    );
    assert_eq!(state::read(&moved, state::OWNER).unwrap(), None, "the held");
    let identity = |path: &Path| {
        let meta = std::fs::metadata(path).unwrap();
        (meta.dev(), meta.ino())
    };
    assert_eq!(identity(tenure.dir()), identity(&moved));
    shut(&mut rig, tenure.volume).unwrap();
    std::fs::rename(dir.path(), other.path()).unwrap();
    std::fs::rename(&moved, dir.path()).unwrap();
}

/// A state directory that is no absolute path, though a directory stands at it apart from the device's, a state directory inside the device's directory, a capacity other than the shape's, a storage whose metadata prefix is another plan's, a refusing gate and a store that gives no session each end the open with no session drawn and no driver attached; the first four are refused ahead of any reading of the gate. An open refused behind its draw hands back the session it drew.
#[test]
fn the_open_refuses_ahead_of_the_sessions_draw() {
    let dir = Dir::new();
    let plan = plan(RECORDS);
    let arena = plan.shape.arena(TestPlatform::heap(4096));
    let mut rig = Sim::new(&arena, plan.shape.bytes);
    let sessions = rig.sessions();
    let storage = plan.storage().unwrap();
    let refused = |rig: &mut Sim<'_>, dir: &Path, gate: &mut dyn FnMut() -> Result<(), Cut>| {
        let (session, opened) = open(rig, None, dir, &plan, &storage, gate);
        (session, opened.err().map(|cut| cut.what))
    };
    let relative = Path::new("src");
    assert!(
        relative.is_dir(),
        "premise: a standing directory, apart from the device's"
    );
    let undrawn = |what: &str| (None, Some(what.to_owned()));
    let mut readings = 0;
    let mut counted = || {
        readings += 1;
        Ok(())
    };
    assert_eq!(
        refused(&mut rig, relative, &mut counted),
        undrawn("state-directory")
    );
    let inside = rig.device_path.join("state");
    assert_eq!(
        refused(&mut rig, &inside, &mut counted),
        undrawn("state-directory")
    );

    rig.cap = Some(plan.shape.bytes - 4096);
    let capacity = format!("shape capacity {}", plan.shape.bytes - 4096);
    assert_eq!(
        refused(&mut rig, dir.path(), &mut counted),
        undrawn(&capacity)
    );

    rig.cap = None;
    let wider = Planned::new(&plan.shape, 40).unwrap();
    let (session, opened) = open(&mut rig, None, dir.path(), &wider, &storage, &mut counted);
    let units = format!("shape metadata units {}", { plan.layout.units });
    assert_eq!((session, opened.err().map(|cut| cut.what)), undrawn(&units));
    assert_eq!(readings, 0, "the gate is read behind the four checks");
    let mut gate = || Err(Cut::new("limit"));
    assert_eq!(refused(&mut rig, dir.path(), &mut gate), undrawn("limit"));

    rig.store_refuses = true;
    assert_eq!(
        refused(&mut rig, dir.path(), &mut admitted),
        undrawn("store")
    );
    assert_eq!(
        (rig.sessions(), rig.attached(), rig.stops),
        (sessions, false, 0)
    );

    rig.store_refuses = false;
    let absent = dir.path().join("absent");
    let (session, what) = refused(&mut rig, &absent, &mut admitted);
    assert_eq!(what.as_deref(), Some("owner-file NotFound"));
    assert!(session.is_some() && rig.sessions() == sessions + 1 && !rig.attached());
}

/// A gate that refuses ahead of the log's first pass or at its first unit ends the opening with that cut, with the pass it started ended in the storage, no write accepted by the device behind the open and no set handed out, and a later opening is refused. Through the frame, a gate that refuses the open ends with that cut, exit 1 and no driver stopped; an open refused behind its draw ends with exit 1 and the session it drew; a run that returns a cut ends with it and exit 1 behind the shut; and a shut that fails keeps what the run returned and still exits 1.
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
        let storage = plan.storage().unwrap();
        let (_, tenure) = open(&mut rig, None, dir.path(), &plan, &storage, &mut gate);
        let mut tenure = tenure.unwrap();
        let control = rig.control().expect("the tenure's driver").clone();
        let written = control.accepted(Operation::Write);
        let cut = tenure.log(&mut rig, plan.bounds, &mut gate);
        assert_eq!(cut, Err(Cut::new("limit")));
        let behind = control.accepted(Operation::Write);
        assert_eq!(behind, written, "no unit written behind the refusal");
        let counter = storage.pool().capture_lock().unwrap().counter();
        assert_eq!(counter, u32::from(refusing == 3), "passes started");
        assert_eq!(storage.capture_side_len(counter), Err(CaptureError::Idle));
        assert_eq!(logged(&storage), None);
        assert!(tenure.parts().is_none(), "no set behind a refused opening");
        let again = tenure.log(&mut rig, plan.bounds, &mut gate);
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
    let storage = plan.storage().unwrap();
    let (drawn, _) = open(&mut rig, None, &absent, &plan, &storage, &mut admitted);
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
}
