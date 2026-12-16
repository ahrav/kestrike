//! The journal tenure's open, the opening of its log and its shut, over the cell's simulated rig.

use std::cell::Cell;
use std::path::{Path, PathBuf};
use std::rc::Rc;

use super::super::cell::ops::Class;
use super::super::cell::owner::{Cut, Shape, entry};
use super::super::cell::sim::Sim;
use super::super::cell::state;
use super::layout::{Planned, blocks};
use super::tenure::{Logged, logged, open, shut, tenured};
use crate::storage::CaptureError;
use crate::storage::owner_fixture::TestPlatform;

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

/// The cold open leaves no log open and seeds no store. Behind the first pass and its Publish the store's record names a checkpoint of the volume's session and one suffix of that session, reserved from the cut over the layout's journal blocks and certified nowhere past its start, the pass is ended in the storage, and the log reads open with no record and no block. The plan's journal blocks are twice the units of the cell's whole prefix, so the reservation fits the plan's layout and not the cell's. A second opening is refused.
#[test]
fn the_log_reads_open_behind_the_first_publish() {
    let dir = Dir::new();
    let plan = Planned::new(&shape(), 2 * shape().layout().unwrap().units).unwrap();
    let arena = plan.shape.arena(TestPlatform::heap(4096));
    let mut rig = Sim::new(&arena, plan.shape.bytes);
    let storage = plan.storage().unwrap();
    let (drawn, tenure) = open(&mut rig, dir.path(), &plan, &storage, &mut admitted);
    let mut tenure = tenure.unwrap();
    let session = tenure.volume.session();
    assert_eq!(drawn, Some(session));
    assert_eq!((logged(&storage), tenure.record()), (None, None));

    tenure.log(&mut rig, plan.bounds, &mut admitted).unwrap();
    assert_eq!(logged(&storage), Some(Logged::default()));
    let record = *tenure.record().expect("the opening seeded the store");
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

    shut(&mut rig, tenure.volume).unwrap();
    assert_eq!((rig.attached(), rig.stops), (false, 1));
}

/// A log whose bounds admit no block does not open: the run over the tenure is not called, the tenure is shut and the exit is 1. Under the plan's own bounds the same frame calls the run once over an open log and exits 0.
#[test]
fn a_tenure_whose_log_is_not_open_ends_with_exit_1() {
    let dir = Dir::new();
    let open_plan = plan(RECORDS);
    let mut closed_plan = open_plan.clone();
    closed_plan.bounds.limits.queue_blocks = 0;
    let arena = open_plan.shape.arena(TestPlatform::heap(4096));

    let mut rig = Sim::new(&arena, closed_plan.shape.bytes);
    let mut calls = 0;
    let ended = tenured(&mut rig, dir.path(), &closed_plan, &mut admitted, |_, _| {
        calls += 1;
        Ok(())
    });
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
    let (_, tenure) = open(&mut rig, dir.path(), &plan, &storage, &mut admitted);
    assert_eq!(
        standing.get(),
        Some((false, false)),
        "at the driver's attach"
    );
    assert_eq!(state::read(dir.path(), state::OWNER).unwrap(), None);
    assert_eq!(state::read(&device, &authorization).unwrap(), None);
    shut(&mut rig, tenure.unwrap().volume).unwrap();
}

/// A state directory that is no absolute path, a capacity other than the shape's, a storage whose metadata prefix is another plan's, a refusing gate and a store that gives no session each end the open with no session drawn and no driver attached. An open refused behind its draw hands back the session it drew.
#[test]
fn the_open_refuses_ahead_of_the_sessions_draw() {
    let dir = Dir::new();
    let plan = plan(RECORDS);
    let arena = plan.shape.arena(TestPlatform::heap(4096));
    let mut rig = Sim::new(&arena, plan.shape.bytes);
    let sessions = rig.sessions();
    let storage = plan.storage().unwrap();
    let refused = |rig: &mut Sim<'_>, dir: &Path, gate: &mut dyn FnMut() -> Result<(), Cut>| {
        let (session, opened) = open(rig, dir, &plan, &storage, gate);
        (session, opened.err().map(|cut| cut.what))
    };
    let relative = Path::new("io2-journal-state-of-a-relative-path");
    let undrawn = |what: &str| (None, Some(what.to_owned()));
    assert_eq!(
        refused(&mut rig, relative, &mut admitted),
        undrawn("state-directory")
    );

    rig.cap = Some(plan.shape.bytes - 4096);
    let capacity = format!("shape capacity {}", plan.shape.bytes - 4096);
    assert_eq!(
        refused(&mut rig, dir.path(), &mut admitted),
        undrawn(&capacity)
    );

    rig.cap = None;
    let wider = Planned::new(&plan.shape, 40).unwrap();
    let (session, opened) = open(&mut rig, dir.path(), &wider, &storage, &mut admitted);
    let units = format!("shape metadata units {}", { plan.layout.units });
    assert_eq!((session, opened.err().map(|cut| cut.what)), undrawn(&units));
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
    assert!(!relative.exists());

    rig.store_refuses = false;
    let absent = dir.path().join("absent");
    let (session, what) = refused(&mut rig, &absent, &mut admitted);
    assert_eq!(what.as_deref(), Some("owner-file NotFound"));
    assert!(session.is_some() && rig.sessions() == sessions + 1 && !rig.attached());
}

/// A gate that refuses ahead of the log's first pass or at its first unit ends the opening with that cut, with the pass it started ended in the storage, and a later opening is refused. Through the frame, a gate that refuses the open ends with that cut, exit 1 and no driver stopped; an open refused behind its draw ends with exit 1 and the session it drew; a run that returns a cut ends with it and exit 1 behind the shut; and a shut that fails keeps what the run returned and still exits 1.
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
        let (_, tenure) = open(&mut rig, dir.path(), &plan, &storage, &mut gate);
        let mut tenure = tenure.unwrap();
        let cut = tenure.log(&mut rig, plan.bounds, &mut gate);
        assert_eq!(cut, Err(Cut::new("limit")));
        let counter = storage.pool().capture_lock().unwrap().counter();
        assert_eq!(counter, u32::from(refusing == 3), "passes started");
        assert_eq!(storage.capture_side_len(counter), Err(CaptureError::Idle));
        assert_eq!(logged(&storage), None);
        let again = tenure.log(&mut rig, plan.bounds, &mut gate);
        let before = Err(Cut::new("suffix: opened before"));
        assert_eq!((again, readings), (before, refusing));
        shut(&mut rig, tenure.volume).unwrap();
    }

    let mut rig = Sim::new(&arena, plan.shape.bytes);
    let mut gate = || Err(Cut::new("limit"));
    let ended = tenured(&mut rig, dir.path(), &plan, &mut gate, |_, _| Ok(()));
    assert_eq!((ended.exit(), ended.cut), (1, Some(Cut::new("limit"))));
    assert_eq!((ended.ran, ended.session, rig.stops), (None, None, 0));

    let mut rig = Sim::new(&arena, plan.shape.bytes);
    let absent = dir.path().join("absent");
    let storage = plan.storage().unwrap();
    let (drawn, _) = open(&mut rig, &absent, &plan, &storage, &mut admitted);
    let mut rig = Sim::new(&arena, plan.shape.bytes);
    let ended = tenured(&mut rig, &absent, &plan, &mut admitted, |_, _| Ok(()));
    assert!(drawn.is_some() && ended.session == drawn);
    assert_eq!((ended.exit(), ended.ran), (1, None));

    let mut rig = Sim::new(&arena, plan.shape.bytes);
    let ended = tenured(&mut rig, dir.path(), &plan, &mut admitted, |_, _| {
        Err::<(), _>(Cut::new("load: fill of key 3 refused"))
    });
    let load = Cut::new("load: fill of key 3 refused");
    assert_eq!((ended.exit(), ended.cut, ended.ran), (1, Some(load), None));
    assert_eq!((rig.attached(), rig.stops), (false, 1));

    let mut rig = Sim::new(&arena, plan.shape.bytes);
    rig.stop_refuses = true;
    let ended = tenured(&mut rig, dir.path(), &plan, &mut admitted, |_, _| Ok(7));
    assert_eq!((ended.exit(), ended.ran), (1, Some(7)));
    assert_eq!(ended.cut, Some(Cut::new("stop-driver")));
}
