//! The journal tenure's open, the opening of its log and its shut, over the cell's simulated rig.

use std::cell::Cell;
use std::path::{Path, PathBuf};
use std::rc::Rc;

use super::super::cell::ops::Class;
use super::super::cell::owner::{Cut, Shape};
use super::super::cell::sim::Sim;
use super::super::cell::state;
use super::layout::{Planned, blocks};
use super::tenure::{Logged, open, shut, tenured};
use crate::storage::checkpoint::{SuffixBounds, SuffixLimits};
use crate::storage::owner_fixture::TestPlatform;

/// The fill records the cases' plan holds journal blocks for.
pub(super) const RECORDS: u64 = 64;

/// A state directory of the calling case alone, removed at its drop.
pub(super) struct Dir(PathBuf);

impl Dir {
    pub(super) fn new() -> Self {
        let made = crate::scratch::own_dir(&std::env::temp_dir(), "io2-journal", 0o700);
        Self(made)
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

/// The cold open leaves no log open and seeds no store. Behind the first pass and its Publish the store's record names a checkpoint of the volume's session and one suffix of that session, reserved from the cut over the layout's journal blocks and certified nowhere past its start, and the log reads open with no record and no block.
#[test]
fn the_log_reads_open_behind_the_first_publish() {
    let dir = Dir::new();
    let plan = plan(RECORDS);
    let arena = plan.shape.arena(TestPlatform::heap(4096));
    let mut rig = Sim::new(&arena, plan.shape.bytes);
    let storage = plan.storage().unwrap();
    let mut tenure = open(&mut rig, dir.path(), &plan, &storage, &mut admitted).unwrap();
    assert_eq!((tenure.logged(), tenure.record()), (None, None));
    assert_eq!(tenure.layout(), plan.layout);

    tenure.log(&mut rig, plan.bounds, &mut admitted).unwrap();
    assert_eq!(tenure.logged(), Some(Logged::default()));
    let session = tenure.volume().session();
    let record = *tenure.record().expect("the opening seeded the store");
    let named = record
        .checkpoint
        .expect("the record names the first checkpoint");
    assert_eq!((named.session, record.attempts > 0), (session, true));
    let chain = record.ancestry.as_slice();
    assert_eq!(chain.len(), 1, "{chain:?}");
    let reserved = (chain[0].session, chain[0].start, chain[0].certified);
    assert_eq!(reserved, (session, record.cut, record.cut));
    assert_eq!(chain[0].end, record.cut + plan.journal());

    shut(&mut rig, tenure.volume).unwrap();
    assert_eq!((rig.attached(), rig.stops), (false, 1));
}

/// A log whose bounds admit no block does not open: the store records the checkpoint and the suffix, the run over the tenure is not called, the tenure is shut and the exit is 1. Under the plan's own bounds the same frame calls the run once over an open log and exits 0.
#[test]
fn a_tenure_whose_log_is_not_open_ends_with_exit_1() {
    let dir = Dir::new();
    let open_plan = plan(RECORDS);
    let unqueued = SuffixLimits {
        queue_blocks: 0,
        ..open_plan.bounds.limits
    };
    let closed_plan = Planned {
        bounds: SuffixBounds {
            limits: unqueued,
            ..open_plan.bounds
        },
        ..open_plan.clone()
    };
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
        "the tenure opened and took a session"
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
            Ok(tenure.logged())
        },
    );
    assert_eq!((ended.exit(), calls), (0, 1));
    assert_eq!(
        (ended.cut, ended.ran),
        (None, Some(Some(Logged::default())))
    );
    assert_eq!((rig.attached(), rig.stops), (false, 1));
}

/// The open removes an owner file of the state directory ahead of the driver's attach, so a device this tenure formats is opened cold by the next open of the cell.
#[test]
fn the_open_retires_the_owner_file_ahead_of_its_attach() {
    let dir = Dir::new();
    let plan = plan(RECORDS);
    let arena = plan.shape.arena(TestPlatform::heap(4096));
    let mut rig = Sim::new(&arena, plan.shape.bytes);
    state::publish(dir.path(), state::OWNER, b"an owner line\n").unwrap();
    let standing = Rc::new(Cell::new(None));
    let (seen, state_dir) = (Rc::clone(&standing), dir.path().to_owned());
    rig.watch = Some(Box::new(move |control| {
        if control.is_some() && seen.get().is_none() {
            seen.set(Some(
                state::read(&state_dir, state::OWNER).unwrap().is_some(),
            ));
        }
    }));
    let storage = plan.storage().unwrap();
    let tenure = open(&mut rig, dir.path(), &plan, &storage, &mut admitted).unwrap();
    assert_eq!(standing.get(), Some(false), "at the driver's attach");
    assert_eq!(state::read(dir.path(), state::OWNER).unwrap(), None);
    shut(&mut rig, tenure.volume).unwrap();
}

/// A state directory that is no absolute path, a capacity other than the shape's and a refusing gate each end the open with no session drawn and no driver attached.
#[test]
fn the_open_refuses_ahead_of_the_sessions_draw() {
    let dir = Dir::new();
    let plan = plan(RECORDS);
    let arena = plan.shape.arena(TestPlatform::heap(4096));
    let mut rig = Sim::new(&arena, plan.shape.bytes);
    let sessions = rig.sessions();
    let storage = plan.storage().unwrap();
    let relative = Path::new("io2-journal-state-of-a-relative-path");
    let refused = open(&mut rig, relative, &plan, &storage, &mut admitted).err();
    assert_eq!(refused, Some(Cut::new("state-directory")));

    rig.cap = Some(plan.shape.bytes - 4096);
    let refused = open(&mut rig, dir.path(), &plan, &storage, &mut admitted).err();
    let capacity = format!("shape capacity {}", plan.shape.bytes - 4096);
    assert_eq!(refused, Some(Cut::new(capacity)));

    rig.cap = None;
    let mut gate = || Err(Cut::new("limit"));
    let refused = open(&mut rig, dir.path(), &plan, &storage, &mut gate).err();
    assert_eq!(refused, Some(Cut::new("limit")));
    assert_eq!(
        (rig.sessions(), rig.attached(), rig.stops),
        (sessions, false, 0)
    );
    assert!(!relative.exists());
}

/// A gate that refuses inside the log's opening, and a run that returns a cut, each end the frame with that cut and exit 1, behind the tenure's shut.
#[test]
fn a_cut_inside_the_frame_shuts_the_tenure_and_ends_with_exit_1() {
    let dir = Dir::new();
    let plan = plan(RECORDS);
    let arena = plan.shape.arena(TestPlatform::heap(4096));

    let mut rig = Sim::new(&arena, plan.shape.bytes);
    let mut readings = 0;
    let mut gate = || {
        readings += 1;
        match readings {
            1 => Ok(()),
            _ => Err(Cut::new("limit")),
        }
    };
    let ended = tenured(&mut rig, dir.path(), &plan, &mut gate, |_, _| Ok(()));
    assert_eq!((ended.exit(), ended.cut), (1, Some(Cut::new("limit"))));
    assert_eq!((ended.ran, readings), (None, 2));
    assert_eq!((rig.attached(), rig.stops), (false, 1));

    let mut rig = Sim::new(&arena, plan.shape.bytes);
    let ended = tenured(&mut rig, dir.path(), &plan, &mut admitted, |_, _| {
        Err::<(), _>(Cut::new("load: fill of key 3 refused"))
    });
    let load = Cut::new("load: fill of key 3 refused");
    assert_eq!((ended.exit(), ended.cut, ended.ran), (1, Some(load), None));
    assert_eq!((rig.attached(), rig.stops), (false, 1));

    // A shut that fails behind a run that returned keeps what the run returned and still exits 1.
    let mut rig = Sim::new(&arena, plan.shape.bytes);
    rig.stop_refuses = true;
    let ended = tenured(&mut rig, dir.path(), &plan, &mut admitted, |_, _| Ok(7));
    assert_eq!((ended.exit(), ended.ran), (1, Some(7)));
    assert_eq!(ended.cut, Some(Cut::new("stop-driver")));
}
