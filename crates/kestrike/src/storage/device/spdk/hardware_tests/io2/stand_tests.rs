//! The stand over a bound volume with no device behind it: the directory it admits, and its refusal behind an unproven stop.

use std::collections::VecDeque;

use super::super::cell::binding::OwnerLock;
use super::super::cell::device::held_dir;
use super::super::cell::owner::Cut;
use super::super::cell::phases::{Plan, gated};
use super::super::cell::tape::Tape;
use super::stand::Volume;
use super::tenure::{Stand, captured};
use super::tenure_tests::{Dir, FIRST_US, TAPE, plan};
use crate::native::Environment;
use crate::storage::BufferArena;
use crate::storage::owner_fixture::TestPlatform;

/// A stand of `plan` over `lock`, a detached environment and a heap arena, with no driver started; `unstopped` is the state an earlier stretch left.
fn volume<'a, 'l>(
    lock: &'l mut OwnerLock,
    (env, arena): (&'a Environment, &'a BufferArena<TestPlatform>),
    plan: &Plan,
    unstopped: bool,
) -> Volume<'a, 'l> {
    Volume {
        lock,
        env,
        arena,
        serial: String::new(),
        run: plan.run.clone(),
        cycle: 1,
        bytes: plan.shape.bytes,
        depth: plan.shape.values().table_depth,
        unstopped,
        io: None,
        started: Vec::new(),
        drawn: VecDeque::new(),
    }
}

/// The stand admits the directory its owner lock holds, as `held_dir` returns it, and refuses every other by the cell's words; a capture tenure given another directory is cut there, ahead of its zeroing.
#[test]
fn the_stand_admits_the_directory_its_owner_lock_holds_and_no_other() {
    let (plan, dir, other) = (plan(), Dir::new(), Dir::new());
    let tape = Tape::parse(TAPE).unwrap();
    let mut lock = OwnerLock::acquire(dir.path()).unwrap();
    let held = lock.0.state_dir().to_owned();
    let arena = plan.shape.arena(TestPlatform::heap(4096));
    let env = Environment::detached();
    let mut volume = volume(&mut lock, (&env, &arena), &plan, false);
    assert_eq!(volume.admits(dir.path()), Ok(held.clone()));
    assert_eq!(held_dir(volume.lock, dir.path()), Ok(held));
    let elsewhere = Cut::new("state-directory: the owner lock holds another");
    assert_eq!(volume.admits(other.path()), Err(elsewhere.clone()));
    let capture = captured(&mut volume, other.path(), &plan, &tape, || Some(FIRST_US));
    assert_eq!(capture.cut, Some(elsewhere));
    assert!(capture.open.is_none() && volume.started.is_empty());
}

/// A stand that an unproven driver stop left refuses its draw and every stretch of the capture tenure, and hands the cell's bench the same state, so the five phases start no driver over the arena either; the state stands behind both.
#[test]
fn a_stand_behind_an_unproven_stop_starts_no_driver_in_either_arm() {
    let (plan, dir, tape) = (plan(), Dir::new(), Tape::parse(TAPE).unwrap());
    let mut lock = OwnerLock::acquire(dir.path()).unwrap();
    let arena = plan.shape.arena(TestPlatform::heap(4096));
    let env = Environment::detached();
    let mut volume = volume(&mut lock, (&env, &arena), &plan, true);
    let unproven = Cut::unproven("a driver's stop is unproven");
    assert_eq!(volume.draw(), Err(unproven.clone()));
    let capture = captured(&mut volume, dir.path(), &plan, &tape, || Some(FIRST_US));
    assert_eq!(capture.cut.as_ref(), Some(&unproven));
    assert!(capture.open.is_none() && !capture.stands());
    let none =
        volume.benched(|bench| gated(bench, dir.path(), &plan, &tape, || Some(FIRST_US), None));
    assert_eq!(none.cut.as_ref(), Some(&unproven));
    assert!(none.opens.is_empty() && volume.unstopped);
    assert!(volume.started.is_empty() && volume.drawn.is_empty());
}
