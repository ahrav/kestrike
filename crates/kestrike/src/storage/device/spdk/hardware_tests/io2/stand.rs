//! The stand of the kind's measured run over the bound volume, and the one tenure of the device's environment that both arms run in. The capture tenure's stretches run over rigs of the stand, the five phases over the cell's own bench of the same lock, environment and arena, and the cell's custody of the stop mark stands around the two.
//!
//! The capture tenure and the tenure's setup act in the directory the owner lock holds. The stand admits the held form of that directory ([`held_form`]): a path through the lock's own descriptor, closed by `.`. The cell's steps that take a directory (the store's recovery, the stop mark's custody, the capture tenure's zeroing and open) resolve every name through that path, so each acts in the locked directory, whatever takes that directory's name behind the admission. The admission refuses a name that already leads to another directory. The lock outlives every such step: the stand borrows it through both stretches, and the tenure's end settles the stop mark ahead of the lock's drop or under the custody that keeps it.

use std::collections::VecDeque;
use std::path::{Path, PathBuf};

use serde_json::Value;

use super::super::AbortOnUnwind;
use super::super::cell::binding::{Host, OwnerLock};
use super::super::cell::device::{
    Bound, Queued, Sessions, Spdk, arena, drawn, finish, no_iommu_allowed, reported, unbound,
};
use super::super::cell::measure::{
    Advance, Stopped, Tenures, Untenured, advanced, clock_us, closed, custody_begun, inside,
    stopped,
};
use super::super::cell::owner::{Cut, Refused, recover_store};
use super::tenure::{Arm, Stand, Stretch, held_form};
use crate::native::{DmaReport, Environment};
use crate::storage::BufferArena;
use crate::storage::owner_fixture::TestPlatform;

/// The stand of a measured run over the bound volume, which holds the tenure's owner lock exclusively. Each stretch of the capture tenure runs over a fresh rig whose drivers borrow the lock shared, and the draw between the two borrows it exclusively. The five phases run over the cell's own bench, built over the same lock, environment and arena. `unstopped` is set once a stretch left a registration or an unproven driver stop behind; the stand then refuses every further stretch and draw, and the cell's bench does the same.
pub(crate) struct Volume<'a, 'l> {
    pub(crate) lock: &'l mut OwnerLock,
    pub(crate) env: &'a Environment,
    pub(crate) arena: &'a BufferArena<TestPlatform>,
    pub(crate) serial: String,
    pub(crate) run: String,
    pub(crate) cycle: u64,
    pub(crate) bytes: u64,
    pub(crate) depth: u16,
    pub(crate) unstopped: bool,
    pub(crate) io: Option<Value>,
    pub(crate) started: Vec<DmaReport>,
    pub(crate) drawn: VecDeque<Result<Queued, Refused>>,
}

impl<'a> Volume<'a, '_> {
    fn stopped(&self) -> Result<(), Cut> {
        match self.unstopped {
            true => Err(Cut::unproven("a driver's stop is unproven")),
            false => Ok(()),
        }
    }

    /// Runs `run` over the cell's bench of this volume, and keeps what the bench left of its drivers.
    pub(super) fn benched<T>(&mut self, run: impl FnOnce(&mut Bound<'a, '_>) -> T) -> T {
        let mut bench = Bound {
            sessions: Sessions::new(self.lock),
            env: self.env,
            arena: self.arena,
            serial: self.serial.clone(),
            run: self.run.clone(),
            cycle: self.cycle,
            bytes: self.bytes,
            depth: self.depth,
            unstopped: self.unstopped,
            io: self.io.take(),
            started: std::mem::take(&mut self.started),
        };
        let ran = run(&mut bench);
        let Bound {
            unstopped,
            io,
            started,
            ..
        } = bench;
        (self.unstopped, self.io, self.started) = (unstopped, io, started);
        ran
    }
}

impl<'a> Stand<'a> for Volume<'a, '_> {
    fn admits(&self, dir: &Path) -> Result<PathBuf, Cut> {
        held_form(self.lock, dir)
    }

    fn over<C: FnMut() -> Option<u64>>(
        &mut self,
        arm: &mut Arm<'_, C>,
        stretch: Stretch,
    ) -> Result<(), Cut> {
        self.stopped()?;
        let mut rig = Spdk {
            lock: &*self.lock,
            host: Host::system(),
            env: self.env,
            arena: self.arena,
            registration: None,
            authorities: std::mem::take(&mut self.drawn),
            pair: crate::storage::gate_fixture::own(),
            records: None,
            failed: None,
            closed: 0,
            serial: self.serial.clone(),
            run: self.run.clone(),
            cycle: self.cycle,
            bytes: self.bytes,
            depth: self.depth,
            unstopped: false,
            io: None,
            started: std::mem::take(&mut self.started),
            limits: None,
        };
        let ended = arm.stretch(&mut rig, stretch);
        let Spdk {
            registration,
            authorities,
            unstopped,
            io,
            started,
            ..
        } = rig;
        self.unstopped = unstopped || registration.is_some();
        self.io = io.or(self.io.take());
        (self.drawn, self.started) = (authorities, started);
        ended
    }

    fn draw(&mut self) -> Result<(), Cut> {
        self.stopped()?;
        self.drawn.clear();
        let mut sessions = Sessions::new(self.lock);
        sessions.draw(1)?;
        self.drawn = std::mem::take(&mut sessions.drawn);
        Ok(())
    }
}

/// `tenured` runs `run` over the volume's stand in one tenure of the device's environment, with the cell's custody of the stop mark around it: the owner lock and the environment from the kind's steps, the stop mark begun ahead of the run and settled behind it. The stop mark's custody and the store's recovery take the held form of the lock's directory, which leads to that directory while the lock lives: `closed` settles the mark ahead of its drop of the lock it is handed, and a lock that `driven` moved into `custody` outlives this call.
pub(crate) fn tenured<T>(
    of: &Tenures<'_>,
    io: &mut Option<Value>,
    custody: &mut Option<OwnerLock>,
    run: impl FnOnce(&mut Volume<'_, '_>) -> T,
    last: impl FnOnce(&T) -> Option<u64>,
) -> Result<(T, Stopped), Untenured> {
    if !inside(clock_us(), of.limit_us) {
        let late = "the limit passed ahead of the first tenure".to_owned();
        return Err(Untenured::refused(late));
    }
    let (lock, env) = of
        .binder
        .bound(of.state, of.binding, of.boot, of.shape.cpus)?;
    let held = match held_form(&lock, of.state) {
        Ok(held) => held,
        Err(cut) => return Err(Untenured::refused(cut.what).behind(unbound(env))),
    };
    let of = &Tenures {
        state: &held,
        ..*of
    };
    let early = no_iommu_allowed();
    if let Err(why) = custody_begun(of.state, of.boot, early) {
        return Err(why.behind(unbound(env)));
    }
    let driven = driven(of, io, (lock, env), custody, run, last);
    closed(of.state, of.boot, early, driven)
}

/// `driven` runs `run` over the stand of the bound volume. A store that an earlier process left aside is put back first, each draw stands behind a zeroing, and behind the run the store is advanced past the last session an open took. It returns the tenure's owner lock, or moves it into `custody` where a driver's stop is unproven.
fn driven<T>(
    of: &Tenures<'_>,
    io: &mut Option<Value>,
    (mut lock, env): (OwnerLock, Environment),
    custody: &mut Option<OwnerLock>,
    run: impl FnOnce(&mut Volume<'_, '_>) -> T,
    last: impl FnOnce(&T) -> Option<u64>,
) -> (Option<OwnerLock>, Result<(T, Stopped), Untenured>) {
    let unset = |why: String, env| Err(Untenured::refused(why).behind(unbound(env)));
    // `of.state` is the held form of the tenure's lock, so the recovery resolves every name in the directory the lock holds; the stand admits the same form.
    if let Err(cut) = recover_store(of.state) {
        return (Some(lock), unset(cut.what, env));
    }
    let arena = match arena(of.shape, TestPlatform::linux()) {
        Ok(arena) => arena,
        Err(refused) => return (Some(lock), unset(refused.code, env)),
    };
    let guard = AbortOnUnwind;
    let mut volume = Volume {
        lock: &mut lock,
        env: &env,
        arena: &arena,
        serial: of.binding.serial().to_owned(),
        run: of.scope.0.to_owned(),
        cycle: of.scope.1,
        bytes: of.shape.bytes,
        depth: of.shape.values().table_depth,
        unstopped: false,
        io: None,
        started: Vec::new(),
        drawn: VecDeque::new(),
    };
    let ran = run(&mut volume);
    reported(&mut volume.started);
    *io = volume.io.take();
    let idle = !volume.unstopped;
    drop(volume);
    drop(guard);
    if !idle {
        // A driver whose stop is unproven may still reach the arena, so the environment stays unfinished and the arena mapped until the process ends.
        std::mem::forget((env, arena));
        *custody = Some(lock);
        let unproven = "a driver's stop is unproven".to_owned();
        return (None, Ok((ran, Stopped::Unproven(unproven))));
    }
    let last = last(&ran);
    let advance = last.map_or(Advance::Passed, |last| {
        let tries = usize::try_from(last).map_or(usize::MAX, |last| last.saturating_add(2));
        let timely = || inside(clock_us(), of.limit_us);
        advanced(|| drawn(&mut lock), timely, last, tries)
    });
    let stopped = stopped(finish(env, arena), advance);
    (Some(lock), Ok((ran, stopped)))
}
