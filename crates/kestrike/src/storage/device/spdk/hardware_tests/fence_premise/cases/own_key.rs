//! The own key's form on the bound volume: one incarnation under the recorded pair, which the case's start
//! takes through `recorded_pair`, under its owner lock and ahead of its environment's start, from a local record
//! that the state directory's signed assignment owns, and which holds
//! the reservation
//! behind the production attach case, keeps stamped writes in flight and sends the Preempt-and-Abort of its own
//! key over the attach that carries them. No controller disable stands ahead of a fence: the case's one proven
//! stop follows its last trial.

use std::time::Instant;

use super::super::super::{AbortOnUnwind, Unready, arena_on, locked, started, stop_released};
use super::super::own_key::fencing;
use super::super::pace::Wall;
use super::super::stamp::Form;
use super::{
    STOP, depth, finish, open, recorded_pair, say_refused, start_alone, start_behind, writing,
};
use crate::bind::Host;
use crate::storage::ReservationLimits;
use crate::storage::owner_fixture::TestPlatform;

pub(in super::super) fn own_key() {
    let (lock, recorded, env) = start_alone(|| {
        let (lock, mappings) = locked();
        let host = Host::system();
        let behind = start_behind(|| recorded_pair(&lock, &host), || started(&mappings));
        let (recorded, env) = behind.unwrap_or_else(|refusal| panic!("{refusal}"));
        (lock, recorded, env)
    });
    let own = recorded.pair();
    let limits = ReservationLimits::new(2, 2, 1_000_000, 1_000_000).unwrap();
    let pace = Wall(Instant::now());
    let names = (Form::OwnKey, "own-key");
    let mut side = open(names, (own, limits), &pace, &[("own", own)]);
    let arena = arena_on(TestPlatform::linux(), 16, depth());
    let written = writing((&lock, &env, &arena), (own, limits));
    let (registration, table, writes) = written.unwrap_or_else(|unready| {
        // No trial on a failed bring-up: the record ends behind its header, and `RESULT` counts nothing.
        side.end();
        unready.end("the own key's bring-up failed")
    });
    // Declared after the driver, so an unwind aborts before a returned buffer is acquired again or the registration ends.
    let guard = AbortOnUnwind;
    // The bring-up proved a table of the writer's depth over the driver; each trial takes one of its own.
    let Ok(disk) = table.release_idle() else {
        panic!("a table that issued no command holds no pending or abandoned record");
    };
    // SAFETY: `guard` aborts the process on an unwind; the driver comes from a table that issued no command, so it holds none; and what the trials hand back ends through the proven stop below.
    let held = unsafe { fencing(&mut side, disk, &arena, writes) };
    let clean = side.end();
    let refused = side.record.refused().map(str::to_owned);
    let stopped = stop_released(held, registration, STOP);
    let watchdog = stopped
        .unwrap_or_else(|teardown| Unready::retained(teardown).end("the own key's stop failed"));
    say_refused(refused);
    finish(env, watchdog, guard, clean);
}
