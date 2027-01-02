//! The stand of the kind's measured run over the bound volume, and the one tenure of the device's environment that both arms run in. The capture tenure's stretches run over rigs of the stand, the five phases over the cell's own bench of the same lock, environment and arena, and the cell's custody of the stop mark stands around the two.
//!
//! The capture tenure and the tenure's setup act in the directory the owner lock holds. The stand states its owner lock, and the capture tenure takes the held form of that lock's directory ([`held_form`]): a path through the lock's own descriptor, closed by `.`. The tenure's setup takes the same form. The cell's steps that take a directory (the store's recovery, the stop mark's custody, the capture tenure's zeroing and open) resolve every name through that path, so each acts in the locked directory, whatever takes that directory's name behind the admission. The admission refuses a name that already leads to another directory. The lock outlives every such step: the stand borrows it through both stretches, and the tenure's end settles the stop mark ahead of the lock's drop or under the custody that keeps it.

use std::collections::VecDeque;
use std::path::{Path, PathBuf};

use serde_json::Value;

use super::super::AbortOnUnwind;
use super::super::cell::binding::OwnerLock;
use super::super::cell::commands::pinned;
use super::super::cell::device::{
    Bound, Queued, Sessions, Spdk, arena, drawn, finish, no_iommu_allowed, reported, unbound,
};
use super::super::cell::measure::{
    Advance, Stopped, Tenures, Untenured, advanced, clock_us, closed, custody_begun, inside,
    stopped,
};
use super::super::cell::owner::{Cut, Refused, recover_store, state_admitted};
use super::super::cell::phases::{Bench, Runner, Stretch as Phase};
use super::cell_form;
use super::tenure::{Arm, Stand, Stretch, held_form, held_path, identity, numbers_of};
use crate::native::{DmaReport, Environment};
use crate::storage::BufferArena;
use crate::storage::owner_fixture::TestPlatform;

/// The stand of a measured run over the bound volume, which holds the tenure's owner lock exclusively. Each stretch of the capture tenure runs over a fresh rig whose drivers borrow the lock shared, and the draw between the two borrows it exclusively. The five phases run over the cell's own bench, built over the same lock, environment and arena. The stand owns its rig's construction and its stop state: [`rigged`](Self::rigged) builds each rig, by `cell_form::rig`, and keeps what it left, and `unstopped` is set once a rig or the bench left a registration or an unproven driver stop behind. The state is only ever set: the stand then refuses every further rig and draw, and the cell's bench does the same. Every member is the module's own, so no caller outside it builds a rig from the stand's members past the stop state, replaces the stand's lock, or writes the three members that carry the rule, `unstopped`, `started` and `drawn`: such a caller reads the stop state through [`unstopped`](Self::unstopped) and runs over a rig through `rigged`. Inside its own run a closure holds its rig whole, and the stand reads the rig's stop state and registration where the closure returns: what a closure clears in its own rig ahead of that is not seen. Inside its own run a closure holds the bench whole as well: one that clears the bench's stop state can draw and run stretches until it returns, and a stop state that the stand held ahead of the run stays set whatever the closure wrote. The rig a closure is handed holds the stand's environment and arena as references of the stand's own lifetime, which the closure can hand on: a rig that a caller builds from those behind the closure's return stands outside the stop state's rule.
pub(crate) struct Volume<'a, 'l> {
    pub(super) lock: &'l mut OwnerLock,
    pub(super) env: &'a Environment,
    pub(super) arena: &'a BufferArena<TestPlatform>,
    pub(super) serial: String,
    pub(super) run: String,
    pub(super) cycle: u64,
    pub(super) bytes: u64,
    pub(super) depth: u16,
    pub(super) unstopped: bool,
    pub(super) io: Option<Value>,
    pub(super) started: Vec<DmaReport>,
    pub(super) drawn: VecDeque<Result<Queued, Refused>>,
}

/// What the forms `cell_form::rig` and `cell_form::bench` both take of the stand: values of its members, and the reports of the drivers it started, which the stand takes back from the rig or the bench. [`Volume::taken`] alone makes one, since `_made` is this file's own member: no other file builds a rig or a bench by the form, past the stop state that [`Volume::rigged`] reads or without the hand-back of [`Volume::rigged`] and [`Volume::benched`].
pub(super) struct Taken<'a> {
    pub(super) env: &'a Environment,
    pub(super) arena: &'a BufferArena<TestPlatform>,
    pub(super) serial: String,
    pub(super) run: String,
    pub(super) cycle: u64,
    pub(super) bytes: u64,
    pub(super) depth: u16,
    pub(super) started: Vec<DmaReport>,
    _made: (),
}

impl<'a> Volume<'a, '_> {
    fn stopped(&self) -> Result<(), Cut> {
        match self.unstopped {
            true => Err(Cut::unproven("a driver's stop is unproven")),
            false => Ok(()),
        }
    }

    /// Moves the driver reports out of the stand and copies the rest: the caller puts back the reports that the rig or the bench leaves.
    fn taken(&mut self) -> Taken<'a> {
        Taken {
            env: self.env,
            arena: self.arena,
            serial: self.serial.clone(),
            run: self.run.clone(),
            cycle: self.cycle,
            bytes: self.bytes,
            depth: self.depth,
            started: std::mem::take(&mut self.started),
            _made: (),
        }
    }

    /// Whether a rig or the bench of this stand left a registration or an unproven driver stop behind. Once it reads true it reads true to the stand's end.
    pub(crate) fn unstopped(&self) -> bool {
        self.unstopped
    }

    /// Runs `run` over a fresh rig of this volume, whose drivers borrow the stand's owner lock shared, and keeps what the rig left: the sessions drawn and not taken, the reports of the drivers it started, its io figures and its stop state. A stand that an unproven stop left builds no rig and does not call `run`: it refuses with that cut, so no driver starts and no device is handed back over this volume again. The stop state is set where the rig ends with a registration or an unproven stop, and no rig clears it, whatever `run` wrote into the rig it was handed.
    pub(crate) fn rigged<T>(&mut self, run: impl FnOnce(&mut Spdk<'a, '_>) -> T) -> Result<T, Cut> {
        self.stopped()?;
        let taken = self.taken();
        let mut rig = cell_form::rig(&*self.lock, taken, std::mem::take(&mut self.drawn));
        // A panic that leaves `run` skips every line behind it, so the state is set here and its real value stated behind the return.
        self.unstopped = true;
        let ran = run(&mut rig);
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
        Ok(ran)
    }

    /// Runs `run` over the cell's bench of this volume, handed over as a [`Held`] bench of the lock's directory, and keeps what the bench left of its drivers.
    pub(super) fn benched<T>(&mut self, run: impl FnOnce(&mut Held<Bound<'a, '_>>) -> T) -> T {
        let dir = held_path(self.lock);
        let held = identity(self.lock);
        let taken = self.taken();
        let sessions = Sessions::new(self.lock);
        // As over a rig, the state is set ahead of `run`; the bench gets the one that stood.
        let stood = std::mem::replace(&mut self.unstopped, true);
        let bench = cell_form::bench(sessions, taken, (stood, self.io.take()));
        let mut bench = Held { bench, dir, held };
        let ran = run(&mut bench);
        let Bound {
            unstopped,
            io,
            started,
            ..
        } = bench.bench;
        // The bench starts from the stand's stop state and can only set it; the stand keeps a state that is set whatever the bench's caller wrote.
        self.unstopped = stood || unstopped;
        (self.io, self.started) = (io, started);
        ran
    }
}

/// A bench of the five phases with the held form of its owner lock's directory as the directory it admits. The five phases zero, open and write their owner file in the directory their bench admits, and the cell's bench admits the state directory's name; over this bench each of those steps takes `dir`, the path through the lock's descriptor, and acts in the directory the lock holds, whatever the name leads to by then. The inner bench still admits the name by its own check, and runs every stretch and draw. `held` holds the device and inode numbers of the lock's directory, read through the lock when the bench was made: the bench admits a name only where the entry at it, read with no link followed, is that directory, as the capture arm's held form does, so the five phases start in no run whose state name leads elsewhere at their admission.
pub(super) struct Held<B> {
    pub(super) bench: B,
    pub(super) dir: PathBuf,
    pub(super) held: Option<(u64, u64)>,
}

impl<B> Held<B> {
    /// [`Bench::admits`] of this bench, with `named` run between the inner bench's admission of the name `dir` and the read of that name against the lock: a case changes there what stands at the name. The inner bench reads the owner and the mode of the entry at the name, and the name is then read again against the lock's directory, so the two reads can be of two directories. The owner and the mode are therefore read once more through the held path, behind the read of the name: the directory judged private is the one the lock holds, as in the capture arm's held form.
    pub(super) fn admits_with<'a>(&self, dir: &Path, named: impl FnOnce()) -> Result<PathBuf, Cut>
    where
        B: Bench<'a>,
    {
        use std::os::unix::fs::MetadataExt;
        self.bench.admits(dir)?;
        named();
        let named = std::fs::symlink_metadata(dir)
            .map_err(|error| Cut::new(format!("the state directory: {:?}", error.kind())))?;
        if self.held != Some((named.dev(), named.ino())) {
            return Err(Cut::new(ELSEWHERE_NAMED));
        }
        state_admitted(&self.dir, &self.dir)?;
        Ok(self.dir.clone())
    }
}

impl<'a, B: Bench<'a>> Bench<'a> for Held<B> {
    fn admits(&self, dir: &Path) -> Result<PathBuf, Cut> {
        self.admits_with(dir, || ())
    }

    fn over<C: FnMut() -> Option<u64>>(
        &mut self,
        run: &mut Runner<'_, C>,
        stretch: Phase,
    ) -> Result<(), Cut> {
        self.bench.over(run, stretch)
    }

    fn draw(&mut self, opens: usize) -> Result<(), Cut> {
        self.bench.draw(opens)
    }
}

impl<'a> Stand<'a> for Volume<'a, '_> {
    fn lock(&self) -> Option<&OwnerLock> {
        Some(&*self.lock)
    }

    fn over<C: FnMut() -> Option<u64>>(
        &mut self,
        arm: &mut Arm<'_, C>,
        stretch: Stretch,
    ) -> Result<(), Cut> {
        self.rigged(|rig| arm.stretch(rig, stretch))?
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

/// The refusal of a tenure in another directory than the one the run was admitted in, whether the tenure reads that directory at the state path ahead of its bind or from its owner lock behind it.
pub(super) const ELSEWHERE: &str =
    "the tenure's owner lock holds another directory than the one the run was admitted in";

/// The refusal of a tenure that is lent no descriptor of the directory its run was admitted in, or one that gives no numbers of a directory: the directory was not read, and nothing is bound for it.
pub(super) const UNREAD: &str =
    "the directory the run was admitted in was not read: no tenure is bound for it";

/// The refusal of a held bench whose state directory's name leads to another directory than the one its owner lock holds, in the cell's words for that.
pub(super) const ELSEWHERE_NAMED: &str =
    "the state directory's path names another directory than the locked one";

/// The refusal of a tenure whose values state another admitted directory than the one the tenure is asked for.
pub(super) const TWO_ADMITTED: &str =
    "the tenure's values state another admitted directory than the one it is asked for";

/// The directory at the state path `state`, opened with no link followed at its last name, where its device and inode numbers are `admitted`, or else the tenure's refusal: [`ELSEWHERE`] for another directory, and the error's kind where no directory opens there or the opened one's numbers are not read. The open makes, changes and locks no entry.
fn opened_at(state: &Path, admitted: (u64, u64)) -> Result<std::fs::File, String> {
    use std::os::unix::fs::{MetadataExt, OpenOptionsExt};
    let unread = |error: std::io::Error| format!("the state directory: {:?}", error.kind());
    let flags = libc::O_PATH | libc::O_DIRECTORY | libc::O_NOFOLLOW;
    let mut options = std::fs::OpenOptions::new();
    let opened = options.read(true).custom_flags(flags).open(state);
    let opened = opened.map_err(unread)?;
    let meta = opened.metadata().map_err(unread)?;
    match (meta.dev(), meta.ino()) == admitted {
        true => Ok(opened),
        false => Err(ELSEWHERE.to_owned()),
    }
}

/// `tenured` runs `run` over the volume's stand in one tenure of the device's environment, with the cell's custody of the stop mark around it: the owner lock and the environment from the kind's steps, the cell's custody check ahead of the run, which lodges the stop mark early only where a run with no IOMMU is allowed, and the mark settled behind the run, where one is lodged late for an unproven stop in either mode. The tenure runs only in the directory the run was admitted in, which `admitted` lends an open descriptor of: the call reads that directory's device and inode numbers from the descriptor ([`numbers_of`]) and holds the tenure to them. A run that lends no descriptor, or one whose descriptor gives no numbers of a directory, is refused with [`UNREAD`] ahead of the bind, so the kind's steps take no lock and make no entry for it. The kind's steps are handed no name. Ahead of the bind the call opens the directory at the state path ([`opened_at`]): another directory than the admitted one is refused with [`ELSEWHERE`], a path at which no directory opens, or one whose numbers are not read, is refused by the error's kind, and in each case the kind's steps are asked for nothing. The steps then take the tenure's lock at the path of that descriptor ([`pinned`]), so the lock and each state entry that the cell's binder makes, changes or removes behind it fall in the admitted directory, whatever takes the state path behind the comparison. The device, and the lock of its controller's address that the binder takes, stand outside every state directory. A lock that holds another directory all the same is refused with [`ELSEWHERE`] directly behind the bind, ahead of the stop mark, the store's recovery and the zeroing. Behind that comparison of numbers [`held_form`] compares two names, and its refusal `state-directory: the owner lock holds another` states that they differ: it also meets a lock of the admitted directory itself, where that directory stood at another name as the lock was taken and is back at the state path by then. A lock that the tenure hands back or moves into `custody` therefore holds the admitted directory. The borrow holds the descriptor open from the read of the numbers through the three comparisons, with the cell's values, with the directory at the state path and with the tenure's lock: the directory stands for that long, so the numbers compared are its own and pass to no other directory in between, and a lock that holds a directory of those numbers holds that directory. Behind the last comparison the tenure's lock holds the directory by its own descriptor, and nothing rests on the borrow. The cell's values `of` can state the admitted directory as well, in the form of the cell that holds a member for it: values that state other numbers than the ones read from the descriptor are refused with [`TWO_ADMITTED`] ahead of the bind, so the directory the cell's steps are told of and the one the tenure is held to are one. The stop mark's custody and the store's recovery take the held form of the lock's directory, which leads to that directory while the lock lives: `closed` settles the mark ahead of its drop of the lock it is handed, and a lock that `driven` moved into `custody` outlives this call.
pub(crate) fn tenured<T>(
    of: &Tenures<'_>,
    io: &mut Option<Value>,
    custody: &mut Option<OwnerLock>,
    admitted: Option<&std::fs::File>,
    run: impl FnOnce(&mut Volume<'_, '_>) -> T,
    last: impl FnOnce(&T) -> Option<u64>,
) -> Result<(T, Stopped), Untenured> {
    if !inside(clock_us(), of.limit_us) {
        let late = "the limit passed ahead of the first tenure".to_owned();
        return Err(Untenured::refused(late));
    }
    let Some(numbers) = admitted.and_then(numbers_of) else {
        return Err(Untenured::refused(UNREAD.to_owned()));
    };
    if !cell_form::agreed(of, numbers) {
        return Err(Untenured::refused(TWO_ADMITTED.to_owned()));
    }
    let named = opened_at(of.state, numbers).map_err(Untenured::refused)?;
    let (lock, env) = of
        .binder
        .bound(&pinned(&named), of.binding, of.boot, of.shape.cpus)?;
    drop(named);
    if identity(&lock) != Some(numbers) {
        return Err(Untenured::refused(ELSEWHERE.to_owned()).behind(unbound(env)));
    }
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
    // A panic inside `run` unwinds to `guard`, which aborts. `unwound` stands directly behind the guard and so drops ahead of it: where the cell's scope writes its queue as it drops in an unwind, the lines queued on this thread, a caller's among them, are written ahead of the abort.
    let guard = AbortOnUnwind;
    let unwound = super::super::cell::said::Deferred::begin();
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
    drop(unwound);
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
