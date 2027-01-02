//! The capture tenure, which runs ahead of the five phases over the same device: a zeroing, a cold open, a closed-loop load of the tape's load rows, the capture `steady`, the capture `saturation`, the pass's unpaced end and a stop. The capture `steady` plays the tape's steady rows whose key lies below the population, each at its intended time; the capture `saturation` plays the tape's saturation rows in a closed cycle. A capture span holds gets alone: a get that misses cuts the tenure ahead of its fill, so no membership change releases the pass.
//!
//! The tenure writes a samples file of its own: the tape's header, `load`, `restart` and `refill` opened and closed with no row, and the two capture spans as `steady` and `saturation`.

use std::cell::{Cell, RefCell};
use std::num::NonZeroUsize;
use std::path::{Path, PathBuf};

use super::super::cell::binding::{self, OwnerLock};
use super::super::cell::device::held_dir;
use super::super::cell::ops::{Local, Op, Ops, Outcome, STAGED_LIMIT, overstaged};
use super::super::cell::owner::{
    CellRig, Cut, OpenRecord, Opened, Storages, Tenure, open, state_admitted, stop, zero,
};
use super::super::cell::phases::Plan;
use super::super::cell::samples::{Samples, unwritten};
use super::super::cell::state::OWNER;
use super::super::cell::tape::Tape;
use super::super::cell::timed::{Bounds, Ends, Mode, Row, Sample, forward, run};
use super::pass::{Flight, GAP_S, Pass, Turn};
use crate::storage::owner_fixture::TestPlatform;
use crate::storage::warm_cycle::{Captured as Checkpointed, Patience, Rig, RigVolume};
use crate::storage::{ReadEvent, ServingAuthority, Storage};

const SECOND_US: u64 = 1_000_000;

/// The cut of a capture tenure whose directory holds an owner file at its open.
pub(crate) const OWNED: &str = "open: an owner file stands behind the capture tenure's zeroing";

/// The cut of a capture tenure whose open came back live and is not a cold open that read no owner file and fell back from none.
pub(crate) const UNFRESH: &str = "open: not a cold open behind the capture tenure's zeroing";

/// The cut of a capture tenure whose stand's owner lock is not read as holding the directory the tenure admitted. At the admission, over a stand that states a lock whose directory [`held_form`] admitted, the tenure is cut with it where the one open of the held path fails, where the opened descriptor's metadata cannot be read or is of no directory, where the metadata behind the lock's own descriptor path cannot be read, and where the two reads give other numbers than each other. A refusal of [`held_form`] itself is cut with that refusal's words and not with these. Ahead of the zeroing, of the draw and of the serving stretch nothing is opened: the tenure is cut with it where its stand states no owner lock and stated one at the admission, where the metadata behind that lock's descriptor path cannot be read or gives other numbers than the tenure's descriptor, where the tenure's descriptor gives no numbers, and where the stand states a lock and stated none at the admission.
pub(crate) const UNHELD: &str =
    "state-directory: the stand's owner lock does not hold the admitted directory";

/// The share of a capture span, in percent, that the pass must stand in flight for the capture arm's lines. A working value.
pub(crate) const SHARE_PERCENT: u64 = 95;

/// The two stretches of the capture tenure. A session is drawn between them, behind the zeroing.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Stretch {
    Zero,
    Serve,
}

/// What the capture tenure runs over: a rig for each stretch and the draw of the open's sessions between the two.
pub(crate) trait Stand<'a> {
    /// The owner lock of the state directory, where this stand holds one. The tenure then zeroes and opens in [`held_form`] of that lock and does not ask [`admits`](Self::admits), so each step of the zeroing and the open acts in the directory the lock holds, whatever that directory's name leads to by then.
    ///
    /// The stand keeps that one lock alive and in place from the tenure's admission until [`captured`] returns: the held form leads through the lock's descriptor, and a descriptor that is closed gives its number to the next one opened. The tenure holds the stand to that at three places and no finer, ahead of the zeroing, ahead of the draw and ahead of the serving stretch: at the admission it opens a descriptor of its own on the directory the lock holds and keeps it open until it returns, and at each of the three it reads the directory's device and inode numbers from that descriptor and through the lock the stand states then, and takes the next step's path from that lock where the two agree. While the tenure's descriptor stands open the file system hands that directory's inode to no other, so a lock that reads the same numbers holds the admitted directory and no later one; no case can make a file system hand an inode out again, so the cases hold that the descriptor stands open and not what it prevents. A stand that states no lock there, or a lock of another directory, cuts the tenure with [`UNHELD`]. A stand that states no lock at the admission is asked again at the same three places and states none there: the tenure admitted its directory by [`admits`](Self::admits) and holds no lock to it, so a stand that states a lock then is cut with [`UNHELD`] as well. A lock that is replaced inside the zeroing stretch or inside the draw is read at the next of the three places as any lock the stand states there: one of another directory than the admitted one is cut, and one of the admitted directory gives the next step its path. A lock that a stand with none at the admission takes inside the zeroing stretch or inside the draw, and states at the next of the three places, is cut there. What is replaced or taken and put back between two of the places is not seen, and neither is what is replaced or taken inside the serving stretch, behind the last of them.
    fn lock(&self) -> Option<&OwnerLock>;

    /// The directory the tenure zeroes and opens in for the state directory `dir`, over a stand that holds no owner lock: `dir` itself unless the stand says otherwise. The zeroing and the open go by this name and resolve it again at each of their steps, so the stand keeps it leading to one directory through both stretches.
    fn admits(&self, dir: &Path) -> Result<PathBuf, Cut> {
        Ok(dir.to_owned())
    }

    /// Runs `stretch` of `arm` over a rig of this stand through [`Arm::stretch`].
    fn over<C: FnMut() -> Option<u64>>(
        &mut self,
        arm: &mut Arm<'_, C>,
        stretch: Stretch,
    ) -> Result<(), Cut>;

    /// Draws the sessions the tenure's one open can take, directly behind the zeroing.
    fn draw(&mut self) -> Result<(), Cut>;
}

/// The directory of the owner lock `lock` for the state directory `dir`, in the held form: a path through the lock's own descriptor of that directory, closed by `.`.
///
/// `dir` first passes the cell's admission for the lock, and its name must still lead to the directory the lock holds: a name that leads to another is refused with the cell's words and nothing changed. The cell's admission compares two names here and no directory: the one that `dir` resolves to with the one that the lock's acquisition resolved and keeps. Its words `state-directory: the owner lock holds another` therefore state that the two names differ, and not that another holder has the lock. They refuse the lock of the directory at `dir` as well, where that directory stood at another name as the lock was taken and came back to `dir` behind it. The cell's admission reads the owner and the mode of the entry at the name, and the name is then read again against the lock, so the two reads can be of two directories where the name changes between them. The owner and the mode are therefore read once more through the path the lock holds, behind the read of the name against the lock: the directory judged private is the one the lock holds and the path returned leads to, whatever stood at the name when the cell's admission read it. The path returned leads through the descriptor and not through the name. The zeroing and the open resolve the path they are handed again at each of their steps: the zeroing at its admission of the store, its retirement of the owner file and its removal of the store, the open at its read and its retirement of the owner file. Through this path each of those steps acts in the directory the lock holds, whatever takes that directory's name behind this call. Its closing `.` makes the directory itself the path's last component, so the owner's check of the entry at the path reads the directory and not the descriptor's link.
///
/// The path leads to that directory while `lock` lives, on a thread that holds the lock's descriptor at its number: a lock that is released gives that number up, and the path then leads wherever the number's next descriptor does. This function checks nothing of that behind its return. [`captured`] opens a descriptor of its own on the directory at its admission and holds the lock its stand states to that descriptor's numbers at the three places [`Stand::lock`] names. The path rests on the cell's `held_state` being the path of that descriptor, as the binding file's head form, `cell/binding.rs`, gives it. The binding file's start form, `cell/binding_start.rs`, gives the lock's state path, a name; it stands in for `cell/binding.rs` only in the tree the baseline of the kind `ebs` is built in, and this module is built in no tree that takes it. The start commit that this kind's own baseline is built from keeps a cell of its own, whose `cell/binding.rs` gives the descriptor's path as well, so the path is the descriptor's in both trees the module is built in.
pub(crate) fn held_form(lock: &OwnerLock, dir: &Path) -> Result<PathBuf, Cut> {
    held_form_with(lock, dir, || ())
}

/// [`held_form`] with `named` run between the cell's admission of the name `dir` and the read of that name against the lock: a case changes there what stands at the name.
pub(super) fn held_form_with(
    lock: &OwnerLock,
    dir: &Path,
    named: impl FnOnce(),
) -> Result<PathBuf, Cut> {
    let name = held_dir(lock, dir)?;
    named();
    binding::state_held(Some(lock), &name).map_err(Cut::new)?;
    let held = held_path(lock);
    state_admitted(&held, &held)?;
    Ok(held)
}

/// The device and inode numbers of the directory `lock` holds, read through the lock's own descriptor.
pub(crate) fn identity(lock: &OwnerLock) -> Option<(u64, u64)> {
    use std::os::unix::fs::MetadataExt;
    let held = std::fs::metadata(binding::held_state(lock)).ok()?;
    Some((held.dev(), held.ino()))
}

/// The device and inode numbers of the directory behind the open descriptor `dir`, read from that descriptor and by no name: none where the read fails or the descriptor is of no directory. While `dir` stands open its directory's inode passes to no other directory, so for as long as a caller holds or borrows `dir` the numbers name that directory and no other.
pub(super) fn numbers_of(dir: &std::fs::File) -> Option<(u64, u64)> {
    use std::os::unix::fs::MetadataExt;
    let held = dir.metadata().ok()?;
    held.is_dir().then(|| (held.dev(), held.ino()))
}

/// The path of [`held_form`] with no admission of a name: the lock's own descriptor of its directory, closed by `.`. A caller that admits the name by another check of the cell, as a bench of the cell does, takes the directory by this.
pub(crate) fn held_path(lock: &OwnerLock) -> PathBuf {
    binding::held_state(lock).join(".")
}

/// The directory the tenure zeroes and opens in over `stand`, for the state directory `dir`: [`held_form`] of the stand's owner lock where it holds one, so that no stand with a lock goes by the name, and what the stand admits where it holds none.
pub(crate) fn admitted<'a, S: Stand<'a>>(stand: &S, dir: &Path) -> Result<PathBuf, Cut> {
    admitted_pinned(stand, dir).map(|(dir, _)| dir)
}

/// A descriptor of the tenure's own on the directory it admitted through its stand's owner lock, opened by the path that lock holds. The numbers the tenure holds its stand's lock to are read from this descriptor at each check, and while it stands open the directory's inode passes to no other directory, whatever the stand does with its lock.
pub(super) struct Pin(std::fs::File);

impl Pin {
    /// The device and inode numbers of the pinned directory, read from the descriptor ([`numbers_of`]).
    fn numbers(&self) -> Option<(u64, u64)> {
        numbers_of(&self.0)
    }
}

/// [`admitted`] with the tenure's [`Pin`] on the directory the stand's owner lock holds, where it holds one. The directory and the pin are taken from one lock, at one ask of the stand: a stand that stated another lock at a second ask would have its tenure hold itself to a directory that passed no admission. A lock whose directory cannot be opened by the path the lock holds, gives no numbers by that descriptor or by the lock's own, or gives other numbers by the one than by the other, is cut with [`UNHELD`]: the pin is taken only where the two reads gave numbers and the numbers are equal.
fn admitted_pinned<'a, S: Stand<'a>>(stand: &S, dir: &Path) -> Result<(PathBuf, Option<Pin>), Cut> {
    admitted_pinned_by(stand, dir, |pin, lock| (pin.numbers(), identity(lock)))
}

/// [`admitted_pinned`] with `read` in the place of its two reads of the directory's numbers, the one from the pin's descriptor and the one through the lock's own: a case hands reads that fail. Each is read once. The pin is taken only where both gave numbers and the two are equal: a read that gave none is cut with [`UNHELD`], the admission's words for a directory it could not read, whatever the other gave, so two reads that both failed are no agreement.
pub(super) fn admitted_pinned_by<'a, S: Stand<'a>>(
    stand: &S,
    dir: &Path,
    read: impl FnOnce(&Pin, &OwnerLock) -> (Option<(u64, u64)>, Option<(u64, u64)>),
) -> Result<(PathBuf, Option<Pin>), Cut> {
    match stand.lock() {
        Some(lock) => {
            let dir = held_form(lock, dir)?;
            let pin = std::fs::File::open(&dir).ok().map(Pin);
            let agreed =
                |pin: &Pin| matches!(read(pin, lock), (Some(pinned), Some(held)) if pinned == held);
            Ok((
                dir,
                Some(pin.filter(agreed).ok_or_else(|| Cut::new(UNHELD))?),
            ))
        }
        None => Ok((stand.admits(dir)?, None)),
    }
}

/// The count of the rows a span sampled. `completed` counts every row: each get, whatever answered it, and each fill. Of the rows that are a get, `hits` counts those answered with a hit, `refused` those the cache refused and `failed` those whose outcome the cell's form lists as a failed get (`cell_form::failed_gets`): a get that ended in an error and, over this tree's cell, a get that ended mismatched: one whose read handed off other bytes, which the start commit's cell ends as an error, and one whose read completed with the right bytes at another version than the get asked for, which the start commit's cell ends as a hit. Of the rows that are a fill, `fills_refused` counts those the cache refused and `fills_failed` those that ended in an error: the two are counts of fills and of no get. A get that missed, and the fill it queued where that fill was acknowledged, are rows of `completed` alone, so `hits` and no other member is the count of the hits a judge measures. A fill that the cache refused or that ended in an error is a row of `completed` as well and counts under `fills_refused` or `fills_failed`.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(crate) struct Counted {
    pub(crate) completed: u64,
    pub(crate) hits: u64,
    pub(crate) refused: u64,
    pub(crate) failed: u64,
    pub(crate) fills_refused: u64,
    pub(crate) fills_failed: u64,
}

impl Counted {
    /// Counts one sampled row: an operation `op` that ended with `outcome`.
    pub(crate) fn row(&mut self, op: Op, outcome: Outcome) {
        self.completed += 1;
        match (op, outcome) {
            (Op::Get, Outcome::Hit) => self.hits += 1,
            (Op::Get, Outcome::Refused) => self.refused += 1,
            (Op::Get, failed) if super::cell_form::failed_gets().contains(&failed) => {
                self.failed += 1;
            }
            (Op::Fill, Outcome::Refused) => self.fills_refused += 1,
            (Op::Fill, Outcome::Error) => self.fills_failed += 1,
            _ => {}
        }
    }
}

/// One capture span as the tenure closed it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Spanned {
    pub(crate) phase: &'static str,
    /// The span's microseconds on the tenure's clock: from the span's opening reading, which stands ahead of the pass's open of the span, to the end the timed loop returned.
    pub(crate) length_us: u64,
    pub(crate) flight: Flight,
    /// The rows the span sampled, counted where the timed loop hands each one over. A capture span is cut at its first get that misses, so the rows of a span that closed are gets alone.
    pub(crate) rows: Counted,
    /// The serving thread's processor microseconds between two reads of that thread's processor clock that bracket the span's timed loop: the first directly behind the pass's open of the span, and the second directly behind the loop's return, ahead of the pass's close of the span. Neither read is a reading of the tenure's clock: the first lies behind the reading `length_us` runs from, and the second behind the end it runs to. `None` where the processor clock could not be read at both.
    pub(crate) cpu_us: Option<u64>,
}

impl Spanned {
    /// Whether the pass stood in flight for [`SHARE_PERCENT`] of the span or more and released for none of it. A span of no length holds no share: it is not held.
    pub(crate) fn held(&self) -> bool {
        let share = u128::from(self.flight.in_flight_us) * 100;
        self.length_us > 0
            && self.flight.released_us == 0
            && share >= u128::from(self.length_us) * u128::from(SHARE_PERCENT)
    }
}

/// What the capture tenure left: its samples file, its open, its spans and its pass.
pub(crate) struct Captured {
    pub(crate) samples: Samples,
    pub(crate) open: Option<OpenRecord>,
    pub(crate) spans: Vec<Spanned>,
    pub(crate) units: u32,
    pub(crate) pace_us: u64,
    /// The microseconds of the poll that encoded the cut, between two readings of the tenure's clock: the last one ahead of that poll and the first one behind it, which a capture span's loop takes directly behind the device's poll, ahead of its settle and its next starts.
    pub(crate) encode_us: Option<u64>,
    /// The pass ran to its end with its cut proven intact.
    pub(crate) intact: bool,
    /// The step that ended the tenure early, or what ended the pass early.
    pub(crate) cut: Option<Cut>,
    /// `ended` records the pass's own early-end cause independently of `cut`. Proof completion or an owner cut alone leaves `ended` as `None`.
    pub(crate) ended: Option<Cut>,
    /// The capture span that stands open: its phase from behind the samples' opening line of it, its counts from the timed loop's return, and `None` again behind the samples' closing line of it. At the tenure's end it is so the span that a cut ended, or whose closing line the samples refused. `spans` records completed spans.
    pub(crate) cut_span: Option<CutSpan>,
}

/// A capture span that did not close, as [`Captured::cut_span`] keeps it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct CutSpan {
    pub(crate) phase: &'static str,
    /// The rows the span sampled up to the timed loop's return: none for a span that was cut ahead of that loop.
    pub(crate) rows: Counted,
    /// The span's hits that the cell delivered from the draining state, read behind the timed loop's return, whatever ended the loop: a count above 0 cuts a span that ran to its end, and a span that another cause cut states the count as well. The count is the cell's: it holds each such hit that the cell delivered up to the loop's return, the unsampled rest of a cut batch among them. It is at most `rows.hits` for a span that ran to its end, and a span that was cut inside a batch of ended gets can state more such hits than the hits it sampled.
    pub(crate) drained_hits: u64,
}

impl Captured {
    /// Whether the capture arm's lines stand: the tenure ran uncut to its stop, its samples file is whole, the pass ran intact to its end, and it held both capture spans.
    pub(crate) fn stands(&self) -> bool {
        self.cut.is_none()
            && self.intact
            && self.samples.whole()
            && self.spans.len() == 2
            && self.spans.iter().all(Spanned::held)
    }
}

/// The calling thread's processor time in microseconds, or `None` where its clock cannot be read. The timed loop polls its rig on the thread that calls it, so read on that thread this is the serving thread's.
pub(crate) fn thread_cpu_us() -> Option<u64> {
    let mut spent = libc::timespec {
        tv_sec: 0,
        tv_nsec: 0,
    };
    // SAFETY: `clock_gettime` writes one `timespec` through the pointer, which names a live local of that type, and keeps no pointer.
    let read = unsafe { libc::clock_gettime(libc::CLOCK_THREAD_CPUTIME_ID, &raw mut spent) };
    let (seconds, nanos) = (
        u64::try_from(spent.tv_sec).ok()?,
        u64::try_from(spent.tv_nsec).ok()?,
    );
    (read == 0).then(|| {
        seconds
            .saturating_mul(SECOND_US)
            .saturating_add(nanos / 1_000)
    })
}

/// The rig of the tenure while its pass runs, in a capture span and at the pass's unpaced end: each step makes one step of the pass over the volume, at the tenure clock's last reading, and then runs the stand's rig. The pass's step stands ahead of the rig's, so the loop's reading behind a step follows the device's poll with no work of the pass between the two, and the reading behind the step that encodes the cut closes that poll's interval: `behind_us` keeps the clock's first reading behind a step, and the next step hands it to the pass ahead of its own transition.
pub(super) struct Paced<'p, 's, R> {
    pub(super) rig: &'p mut R,
    pub(super) pass: &'p RefCell<Pass<'s>>,
    pub(super) read_us: &'p Cell<u64>,
    pub(super) behind_us: &'p Cell<Option<u64>>,
}

impl<'a, R: Rig<'a>> Rig<'a> for Paced<'_, '_, R> {
    type Disk = R::Disk;

    const PATIENCE: Patience = R::PATIENCE;

    fn attach<'v>(
        &mut self,
        storage: &'v Storage<TestPlatform>,
        authority: ServingAuthority,
    ) -> RigVolume<'v, 'a, Self::Disk> {
        self.rig.attach(storage, authority)
    }

    fn step(&mut self, volume: &mut RigVolume<'_, 'a, Self::Disk>, out: &mut Vec<ReadEvent<'a>>) {
        let mut pass = self.pass.borrow_mut();
        if let Some(behind_us) = self.behind_us.take() {
            pass.polled(behind_us);
        }
        pass.step(volume, self.read_us.get());
        drop(pass);
        self.rig.step(volume, out);
    }

    fn read_failure(&self) -> Option<String> {
        self.rig.read_failure()
    }

    fn fault(&mut self, volume: RigVolume<'_, 'a, Self::Disk>, captured: Checkpointed) {
        self.rig.fault(volume, captured);
    }

    fn close(&mut self, volume: RigVolume<'_, 'a, Self::Disk>) {
        self.rig.close(volume);
    }
}

/// What the capture tenure holds across its stretches: the clock, whose every reading `read_us` keeps for the pass's next step and whose first reading behind a step of the paced rig `behind_us` keeps for the step after it, and what the tenure leaves. `left.ended` holds what ended the pass early, and `left.cut` is set at the tenure's end.
pub(crate) struct Arm<'r, C: FnMut() -> Option<u64>> {
    dir: PathBuf,
    plan: &'r Plan,
    tape: &'r Tape,
    slots: NonZeroUsize,
    clock: C,
    read_us: &'r Cell<u64>,
    behind_us: &'r Cell<Option<u64>>,
    left: Captured,
}

/// What a span's timed loop left, from `ran`, the loop's result, `sampled`, the rows it sampled, and `drained`, the read of the span's hits that the cell delivered from the draining state: the span as the tenure's open span states it ([`CutSpan`]), and the span's end with its rows, or its cut. `drained` is read once, whatever `ran` holds, so a span that another cause cut states the count as a span whose loop ran to its end does. The count is the cell's, of the hits it delivered up to the loop's return: a loop that one row of a batch cut left that batch's later rows unsampled, so the count can stand above the hits of `sampled`, and it is at most those hits where the loop ran to its end. A count above 0 cuts a span whose loop ran to its end, and a loop that returned a cut keeps that cut, the first cause.
pub(super) fn looped(
    phase: &'static str,
    ran: Result<u64, Cut>,
    sampled: Counted,
    drained: impl FnOnce() -> u64,
) -> (CutSpan, Result<(u64, Counted), Cut>) {
    let drained_hits = drained();
    let open = CutSpan {
        phase,
        rows: sampled,
        drained_hits,
    };
    let ended = ran.and_then(|end_us| match drained_hits {
        0 => Ok((end_us, sampled)),
        hits => Err(Cut::new(format!(
            "{phase}: {hits} of its hits reported from the draining state"
        ))),
    });
    (open, ended)
}

/// One reading of `clock` inside the run's limit.
pub(crate) fn reading(clock: &mut impl FnMut() -> Option<u64>, limit_us: u64) -> Result<u64, Cut> {
    match clock() {
        None => Err(Cut::new("clock")),
        Some(at) if at >= limit_us => Err(Cut::new("limit")),
        Some(at) => Ok(at),
    }
}

/// The reading `seconds` behind `from`, or the cut `a span past the clock` where the sum passes the clock's range.
pub(crate) fn after(from: u64, seconds: u64) -> Result<u64, Cut> {
    (seconds.checked_mul(SECOND_US))
        .and_then(|span| from.checked_add(span))
        .ok_or_else(|| Cut::new("a span past the clock"))
}

impl<C: FnMut() -> Option<u64>> Arm<'_, C> {
    fn now(&mut self) -> Result<u64, Cut> {
        reading(&mut self.clock, self.plan.limit_us)
    }

    /// Runs `stretch` over `rig`. A stand calls it from [`Stand::over`].
    pub(crate) fn stretch<'a, R: CellRig<'a>>(
        &mut self,
        rig: &mut R,
        stretch: Stretch,
    ) -> Result<(), Cut> {
        match stretch {
            Stretch::Zero => self.zeroed(rig),
            Stretch::Serve => self.served(rig),
        }
    }

    fn zeroed<'a, R: CellRig<'a>>(&mut self, rig: &mut R) -> Result<(), Cut> {
        self.now()?;
        let (limit_us, clock) = (self.plan.limit_us, &mut self.clock);
        let mut admit = || reading(clock, limit_us).map(|_| ());
        zero(rig, &self.dir, &self.plan.shape, &mut admit)
    }

    /// Opens the tenure, runs its spans and stops it. A cut inside the spans stops the tenure too.
    fn served<'a, R: CellRig<'a>>(&mut self, rig: &mut R) -> Result<(), Cut> {
        self.now()?;
        let storages = Storages::default();
        let mut tenure = self.opened(rig, &storages)?;
        let ended = self.loaded(rig, &mut tenure);
        let ended = ended.and_then(|()| self.passed(rig, &mut tenure));
        let stopped = stop(rig, tenure);
        match ended {
            Ok(()) => stopped,
            Err(cut) => Err(cut.behind(stopped)),
        }
    }

    /// Opens the tenure cold. The capture pass names no checkpoint slot, so its tenure is one behind a zeroing with no owner file: an entry at the owner file's name in the tenure's directory refuses the open at its admission, ahead of the open's session, its attach and its retirement of that entry, and the entry stays as it stood. The open reads the owner file ahead of that admission, so an entry that was read and is gone at the admission passes it: a tenure that comes back live from an open that is not cold, that read an owner file or that fell back from one is stopped here and cut with [`UNFRESH`], with its record kept.
    fn opened<'s, 'a, R: CellRig<'a>>(
        &mut self,
        rig: &mut R,
        storages: &'s Storages,
    ) -> Result<Tenure<'s, 'a, R::Disk>, Cut> {
        let (limit_us, clock) = (self.plan.limit_us, &mut self.clock);
        let owner = self.dir.join(OWNER);
        let mut admit = || {
            reading(clock, limit_us)?;
            match std::fs::symlink_metadata(&owner) {
                Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(()),
                Ok(_) => Err(Cut::new(OWNED)),
                Err(error) => Err(Cut::new(format!("{OWNED}: {:?}", error.kind()))),
            }
        };
        let (record, tenure) = open(rig, &self.dir, &self.plan.shape, storages, &mut admit);
        let refused = match &record.reason {
            Some(reason) => format!("open refused {} {reason}", record.reason_code),
            None => format!("open {} {}", record.open.word(), record.reason_code),
        };
        let (cut, unproven) = (record.cut.clone(), record.unproven);
        let stopped = (record.stop.as_deref()).map_or(Ok(()), |stop| Err(Cut::new(stop)));
        let fresh = record.open == Opened::Cold && !record.owner_file && !record.fallback;
        self.left.open = Some(record);
        match tenure {
            Some(tenure) if !fresh => Err(Cut::new(UNFRESH).behind(stop(rig, tenure))),
            Some(tenure) => Ok(tenure),
            None => {
                let mut cut = cut.unwrap_or_else(|| Cut::new(refused));
                cut.unproven |= unproven;
                Err(cut.behind(stopped))
            }
        }
    }

    /// Opens the capture span `phase` in the samples at `begin_us` and keeps it as the tenure's open span ([`Captured::cut_span`]), with no row counted: each exit between this call and the samples' closing line of the span leaves the span there.
    fn begun(&mut self, phase: &'static str, begin_us: u64) -> Result<(), Cut> {
        self.left.samples.begin(phase, begin_us, None)?;
        self.left.cut_span = Some(CutSpan {
            phase,
            rows: Counted::default(),
            drained_hits: 0,
        });
        Ok(())
    }

    /// Runs `rows` through the timed loop over `rig` and returns the span's end with the count of the rows it sampled. The load's fills are not sampled, and its first fill that is not acknowledged cuts it. A capture span samples its gets, and a get that misses cuts it ahead of the fill the loop would queue. A cut span writes the rows it staged ahead of its cut.
    ///
    /// Behind the loop's return, `timed` states in the open capture span ([`Captured::cut_span`]) the rows the span sampled and the count of its hits that reported from the draining state, whatever the loop returned ([`looped`]): a span that another cause cut states that count as a span that ran to its end does. The count is read from the cell and holds each such hit that the cell delivered up to the loop's return, the unsampled rest of a batch that a cut ended among them: it is at most the span's sampled hits where the loop ran to its end. A span whose reader the storage refuses runs no loop and keeps the open span's count of no row.
    fn timed<'a, G: Rig<'a>>(
        &mut self,
        rig: &mut G,
        tenure: &mut Tenure<'_, 'a, G::Disk>,
        (rows, mode): (&[Row], Mode),
        phase: &'static str,
    ) -> Result<(u64, Counted), Cut> {
        let (plan, seed) = (self.plan, self.tape.header().seed);
        let classes = &plan.shape.classes;
        let load = phase == "load";
        let Some(mut ops) = Local::new(rig, tenure, seed, classes) else {
            return Err(Cut::new("reader"));
        };
        super::cell_form::held_to_version(&mut ops);
        let bounds = Bounds {
            concurrency: self.slots,
            cut_us: plan.limit_us,
            cut: "limit",
            phase,
            filling: load,
            ends: Ends::AtPoll,
        };
        let (samples, mut sampled) = (&mut self.left.samples, Counted::default());
        let mut take = |sample: Sample| match (load, sample.op, sample.outcome) {
            (true, ..) => Ok(()),
            (false, Op::Get, Outcome::Miss) => Err(Cut::new(format!(
                "{phase}: the get of key {} missed, and a capture span sends no fill",
                sample.key
            ))),
            (false, op, outcome) => {
                sampled.row(op, outcome);
                samples.take(sample)
            }
        };
        let rows = (rows, classes.as_slice());
        let ran = run(&mut ops, &mut self.clock, rows, mode, bounds, &mut take);
        let (open, ended) = looped(phase, ran, sampled, || ops.drained().hit);
        if !load {
            self.left.cut_span = Some(open);
        }
        ended.map_err(|cut| unwritten(cut, self.left.samples.rows()))
    }

    fn loaded<'a, R: CellRig<'a>>(
        &mut self,
        rig: &mut R,
        tenure: &mut Tenure<'_, 'a, R::Disk>,
    ) -> Result<(), Cut> {
        let begin_us = self.now()?;
        self.left.samples.begin("load", begin_us, None)?;
        let end_us = self
            .timed(rig, tenure, (self.tape.load(), Mode::Closed), "load")?
            .0;
        self.left.samples.end(end_us)
    }

    /// Runs the two capture spans and the pass's end, and keeps what the pass left whether or not a span was cut. A cut can end a span's loop at the clock's first reading behind the pass's last step, with no later step to hand that reading to the pass, so it is handed over here: where that step encoded the cut, the encode's time is stated from the two readings that were taken. A cut inside the spans, the one at the clock's reading behind the pass's start among them, leaves a pass that started short of its end: the tenure's own steps end that pass ahead of the cut's handing on ([`cut_off`](Self::cut_off)), so the tenure's stop finds no pass in flight but in the three cases that function's doc names. Where no step can be taken over the tenure, where the rig's patience ends the steps short of the pass's end, and where the pass's end finds the capture mutex busy, the pass is left to the stop, started.
    fn passed<'s, 'a, R: CellRig<'a>>(
        &mut self,
        rig: &mut R,
        tenure: &mut Tenure<'s, 'a, R::Disk>,
    ) -> Result<(), Cut> {
        let plan = self.plan;
        let layout = plan.shape.admitted().map_err(Cut::new)?;
        let pass = RefCell::new(Pass::new(tenure.volume(), layout, outlast_us(plan)?)?);
        let ended = self.spans(rig, tenure, &pass);
        if ended.is_err() {
            self.cut_off(rig, tenure, &pass);
        }
        let mut pass = pass.into_inner();
        if let Some(behind_us) = self.behind_us.take() {
            pass.polled(behind_us);
        }
        let left = &mut self.left;
        (left.units, left.pace_us, left.intact) = (pass.units(), pass.pace_us(), pass.intact());
        left.encode_us = pass.encode_us();
        left.ended = pass.ended_early().cloned();
        ended
    }

    /// Ends the pass behind a cut inside the spans, through the pass's own end: the pass is cut ([`Pass::cut_off`]) and the owner's loop is stepped over the paced rig until the pass has ended. No step reads the tenure's clock: the paced rig hands the pass the clock's last reading. A pass with no unit command in the device ends at the first step where the capture mutex is free, and one with a command outstanding waits that command out first. The steps are bounded by the rig's patience, the cell's own bound of a wait on its device, and by nothing of the run's clock: a pass that has not ended inside it is left to the tenure's stop, started, as a pass that no step could end. Such a pass still waits on a unit command's result, or a step took that result with no step left inside the bound for the pass's end. A pass that never started, or that ended, takes no step.
    ///
    /// The pass is left to the stop, started, in two more cases. Where the cell's `Local` cannot be made over the tenure, as where the storage refuses its reader's registration, no step is taken: the pass stands cut, at its end's turn or at its outstanding unit command. And the loop leaves a pass un-ended ahead of that bound where a step leaves the pass at its end's turn where it stood at that turn ahead of the step. The pass's end then found the capture mutex busy. The tenure's storage stands in the frame of [`served`](Self::served), on the thread that runs this loop, and is lent to no other thread: neither the module nor the cell's loop starts a thread over it, and each call of the storage takes the mutex by one try and frees it before it returns. A mutex that such a step finds busy is therefore held by nothing a later step frees, and every later step would find it busy as well, so the loop takes that one step and no second, and the pass is left to the tenure's stop, started.
    fn cut_off<'s, 'a, R: CellRig<'a>>(
        &mut self,
        rig: &mut R,
        tenure: &mut Tenure<'s, 'a, R::Disk>,
        pass: &RefCell<Pass<'s>>,
    ) {
        if !pass.borrow_mut().cut_off() {
            return;
        }
        let (plan, read_us, behind_us) = (self.plan, self.read_us, self.behind_us);
        let mut paced = Paced {
            rig,
            pass,
            read_us,
            behind_us,
        };
        let seed = self.tape.header().seed;
        let Some(mut ops) = Local::new(&mut paced, tenure, seed, &plan.shape.classes) else {
            return;
        };
        let (began, mut steps, mut ended) = (std::time::Instant::now(), 0, Vec::new());
        let mut turn = pass.borrow().turn();
        while !pass.borrow().ended() && R::PATIENCE.allows(steps, began.elapsed()) {
            ops.step(&mut ended);
            ended.clear();
            steps += 1;
            // A step that leaves the pass at its end's turn, where it stood ahead of that step, found the capture mutex busy, and no later step of this thread frees it.
            let stood = std::mem::replace(&mut turn, pass.borrow().turn());
            if (stood, turn) == (Turn::Finish, Turn::Finish) {
                break;
            }
        }
    }

    fn spans<'s, 'a, R: CellRig<'a>>(
        &mut self,
        rig: &mut R,
        tenure: &mut Tenure<'s, 'a, R::Disk>,
        pass: &RefCell<Pass<'s>>,
    ) -> Result<(), Cut> {
        let (tape, plan) = (self.tape, self.plan);
        let hits = |row: &&Row| row.request.key < plan.population;
        let prefix = steady_rows(plan, tape).ok_or_else(|| Cut::new("tape"))?;
        let mut steady: Vec<Row> = Vec::new();
        steady
            .try_reserve_exact(prefix.iter().filter(hits).count())
            .map_err(|_| Cut::new("capture-steady: no memory for the steady rows"))?;
        steady.extend(prefix.iter().filter(hits).copied());
        let begin_us = self.now()?;
        self.begun("steady", begin_us)?;
        // The pass is in flight from its start, which lies behind the span's opening reading: the pass reads the clock once more, directly behind the storage's start, and the span counts from that reading, with the time up to it credited to no word. A cut at that reading leaves the pass started, and `passed` ends it. The samples hold the steady span as opened by then, so a start that returns a cut leaves the span in `cut_span` with a count of zero rows.
        pass.borrow_mut().start(begin_us, || self.now())?;
        let replay = Mode::Open {
            begin_us,
            until_us: None,
        };
        self.spanned(rig, tenure, pass, (&steady, replay), ("steady", begin_us))?;
        drop(steady);

        let begin_us = self.now()?;
        let until_us = after(begin_us, plan.saturation_s)?;
        self.begun("saturation", begin_us)?;
        let cycle = Mode::Cycle { until_us };
        let rows = (tape.saturation(), cycle);
        let closed_us = self.spanned(rig, tenure, pass, rows, ("saturation", begin_us))?;

        self.finished(rig, tenure, pass, closed_us)?;
        let at = self.now()?;
        for phase in ["restart", "refill"] {
            self.left.samples.begin(phase, at, Some(at))?;
            self.left.samples.end(at)?;
        }
        Ok(())
    }

    /// One capture span: the timed loop over the paced rig, between the pass's open and close of the span. The serving thread's processor clock is read directly behind that open and directly behind the loop's return, so the two reads bracket the timed loop and none stands inside it. Returns the span's end.
    fn spanned<'s, 'a, R: CellRig<'a>>(
        &mut self,
        rig: &mut R,
        tenure: &mut Tenure<'s, 'a, R::Disk>,
        pass: &RefCell<Pass<'s>>,
        rows: (&[Row], Mode),
        (phase, begin_us): (&'static str, u64),
    ) -> Result<u64, Cut> {
        pass.borrow_mut().open(begin_us);
        let cpu_begin = thread_cpu_us();
        let mut paced = Paced {
            rig,
            pass,
            read_us: self.read_us,
            behind_us: self.behind_us,
        };
        let (end_us, sampled) = self.timed(&mut paced, tenure, rows, phase)?;
        let cpu_us = (cpu_begin.zip(thread_cpu_us())).map(|(begin, end)| end.saturating_sub(begin));
        let flight = pass.borrow_mut().close(end_us);
        // The span stays the tenure's open span until the samples hold its closing line.
        self.left.samples.end(end_us)?;
        self.left.cut_span = None;
        self.left.spans.push(Spanned {
            phase,
            length_us: end_us.saturating_sub(begin_us),
            flight,
            rows: sampled,
            cpu_us,
        });
        Ok(end_us)
    }

    /// Runs the pass to its end with no pace, behind the capture `saturation`'s close at `closed_us`: each turn reads the clock inside the run's limit and steps the owner's loop once. The pace leaves about the gap's worth of unit writes behind that close, less what the time between the two spans took, and unpaced they are staged back to back. Where a unit's write and read-back take less than one pace they end inside [`GAP_S`], so a pass that has not ended at the first reading [`GAP_S`] or more behind `closed_us` is cut with its turn, ahead of the run's limit.
    fn finished<'s, 'a, R: CellRig<'a>>(
        &mut self,
        rig: &mut R,
        tenure: &mut Tenure<'s, 'a, R::Disk>,
        pass: &RefCell<Pass<'s>>,
        closed_us: u64,
    ) -> Result<(), Cut> {
        pass.borrow_mut().unpace();
        let until_us = after(closed_us, GAP_S)?;
        let (plan, read_us, behind_us) = (self.plan, self.read_us, self.behind_us);
        let mut paced = Paced {
            rig,
            pass,
            read_us,
            behind_us,
        };
        let seed = self.tape.header().seed;
        let mut ops = Local::new(&mut paced, tenure, seed, &plan.shape.classes)
            .ok_or_else(|| Cut::new("reader"))?;
        let mut ended = Vec::new();
        while !pass.borrow().ended() {
            if self.now()? >= until_us {
                let turn = pass.borrow().turn();
                return Err(Cut::new(format!(
                    "capture-end: the pass stood at {turn:?} {GAP_S} s behind the capture saturation"
                )));
            }
            ops.step(&mut ended);
            if let Some(failure) = ops.failed() {
                return Err(Cut::new(format!("read-step {failure}")));
            }
            ended.clear();
        }
        Ok(())
    }
}

/// The microseconds the pass's units are to outlast: the capture `steady`, the gap and the capture `saturation`. A sum past the clock is a cut.
fn outlast_us(plan: &Plan) -> Result<u64, Cut> {
    let spans = (plan.steady_s.saturating_add(GAP_S)).saturating_add(plan.saturation_s);
    after(0, spans)
}

/// The tape's steady rows: the first rows of its open section that the plan's rate and `steady_s` take, or `None` where the section holds fewer.
fn steady_rows<'t>(plan: &Plan, tape: &'t Tape) -> Option<&'t [Row]> {
    let rows = plan.rate.checked_mul(plan.steady_s)?;
    tape.open().get(..usize::try_from(rows).ok()?)
}

/// Whether `tape` is the tape of `plan`'s workload, by the rule the five phases hold the pair to ahead of their zeroing: the plan's rate; a load of the plan's population, which is not empty; an open section of exactly the plan's rate over the longer of its steady and its restart span; every row of a class the plan holds; every get of the open section below the population, and every saturation get, of the class its key was loaded with; and the open section's gets at or past the population naming the keys behind the population in their order. The capture tenure plays the steady rows below the population and the saturation alone, and holds the whole pair all the same: its tape is the one the five phases play behind it, and a pair this rule refuses is refused here ahead of the capture's zeroing. The rule holds the pair alone: the plan's classes and its spans are held by [`staged`] and [`within_clock`].
fn fits(plan: &Plan, tape: &Tape) -> bool {
    let (load, open, saturation) = (tape.load(), tape.open(), tape.saturation());
    let spans = plan.steady_s.max(plan.restart_span_s);
    let classes = plan.shape.classes.len();
    let classed =
        (load.iter().chain(open).chain(saturation)).all(|row| row.request.class < classes);
    let loaded = |row: &Row| {
        let filled = usize::try_from(row.request.key).ok();
        let filled = filled.and_then(|key| load.get(key));
        filled.is_some_and(|filled| filled.request.class == row.request.class)
    };
    let mut misses = 0u64;
    let keyed = open.iter().all(|row| {
        if row.request.key < plan.population {
            return loaded(row);
        }
        let next = plan.population.checked_add(misses) == Some(row.request.key);
        misses += 1;
        next
    });
    plan.population > 0
        && tape.rate() == plan.rate
        && plan.rate.checked_mul(spans) == Some(open.len() as u64)
        && load.len() as u64 == plan.population
        && classed
        && keyed
        && saturation.iter().all(loaded)
}

/// The two checks of the plan's classes that the five phases make ahead of their zeroing, with their cut words: `slots` concurrent fills of the largest class stay inside the staging limit, and no class has a body of 0 bytes, whether or not a row of the tape is of it. A plan that fails one could not load: its tenure would end at the load, behind a zeroing.
fn staged(plan: &Plan, slots: NonZeroUsize) -> Result<(), Cut> {
    let (classes, slots) = (&plan.shape.classes, slots.get());
    if let Some(largest) = overstaged(slots, classes.iter().map(|class| class.staged())) {
        return Err(Cut::new(format!(
            "staged: {slots} fills of {largest} bytes pass {STAGED_LIMIT}"
        )));
    }
    match classes.iter().position(|class| class.body == 0) {
        Some(class) => Err(Cut::new(format!("class {class}: a body of 0 bytes"))),
        None => Ok(()),
    }
}

/// The check of the plan's spans that the five phases make ahead of their zeroing, with its cut words: the saturation, the restart span and the refill cap each fit the clock in microseconds. The capture tenure runs none of the last two, and holds them all the same: a plan the five phases would refuse there is refused here, ahead of the stand's admission and of a zeroing that would be spent on it.
fn within_clock(plan: &Plan) -> Result<(), Cut> {
    let spans = [
        ("saturation_s", plan.saturation_s),
        ("restart_span_s", plan.restart_span_s),
        ("refill_cap_s", plan.refill_cap_s),
    ];
    let past = |(_, seconds): &(&str, u64)| seconds.checked_mul(SECOND_US).is_none();
    match spans.into_iter().find(past) {
        Some((name, _)) => Err(Cut::new(format!("{name}: a span past the clock"))),
        None => Ok(()),
    }
}

fn ordered<'a, S: Stand<'a>, C: FnMut() -> Option<u64>>(
    stand: &mut S,
    arm: &mut Arm<'_, C>,
) -> Result<(), Cut> {
    staged(arm.plan, arm.slots)?;
    within_clock(arm.plan)?;
    if !fits(arm.plan, arm.tape) {
        return Err(Cut::new("tape"));
    }
    outlast_us(arm.plan)?;
    // The directory the tenure admits and the descriptor it holds its stand's lock to are taken from one lock, at one ask of the stand; the descriptor stands open until this function returns.
    let (dir, pin) = admitted_pinned(stand, &arm.dir)?;
    arm.dir = dir;
    let holding = |stand: &S, arm: &mut Arm<'_, C>| match &pin {
        Some(pin) => still_held(stand, pin).map(|dir| arm.dir = dir),
        // A stand with no lock at the admission was admitted by its own word for the directory: a lock it states later is one the tenure admitted nothing through.
        None if stand.lock().is_some() => Err(Cut::new(UNHELD)),
        None => Ok(()),
    };
    holding(stand, arm)?;
    stand.over(arm, Stretch::Zero)?;
    holding(stand, arm)?;
    stand.draw()?;
    holding(stand, arm)?;
    stand.over(arm, Stretch::Serve)
}

/// The held path of the owner lock `stand` states now, where that lock holds the directory of `pin`, the descriptor the tenure opened at its admission: the numbers read through the lock are those read from the descriptor. A stand that states no lock, or a lock whose directory reads other numbers, is cut with [`UNHELD`]: its lock was released behind the admission, and the path taken there can lead to another directory by now.
fn still_held<'a, S: Stand<'a>>(stand: &S, pin: &Pin) -> Result<PathBuf, Cut> {
    match (stand.lock(), pin.numbers()) {
        (Some(lock), Some(held)) if identity(lock) == Some(held) => Ok(held_path(lock)),
        _ => Err(Cut::new(UNHELD)),
    }
}

/// `captured` runs the capture tenure over `stand` in the state directory `dir`: the zeroing, the draw, then the open, the load, the two capture spans, the pass's end and the stop. `plan` and `tape` are of one workload, by the rule the five phases hold the pair to: a tape with another rate, a load of another count than the plan's population, an open section of another length than the plan's rate over the longer of its steady and its restart span, a row of a class the plan lacks, a get of another class than its key was loaded with, or new keys out of their order cuts the tenure with `tape`. The plan's own checks stand ahead of that rule, in the five phases' order, so a plan at fault is cut with its own words whatever the tape: a plan whose concurrent fills pass the staging limit, or with a class of no body, is cut with the five phases' words for that, and a saturation, a restart span or a refill cap that does not fit the clock by itself with that span's name and `a span past the clock`. Behind that rule, spans whose sum passes the clock cut the tenure with `a span past the clock`. Each of these cuts falls ahead of the stand's admission and the zeroing. `Captured.cut` names the step that ended the tenure early, or what ended the pass early where the tenure itself ran to its stop.
pub(crate) fn captured<'a, S: Stand<'a>>(
    stand: &mut S,
    dir: &Path,
    plan: &Plan,
    tape: &Tape,
    clock: impl FnMut() -> Option<u64>,
) -> Captured {
    let (read_us, behind_us) = (Cell::new(0), Cell::new(None));
    let (mut clock, read, behind) = (forward(clock), &read_us, &behind_us);
    let slots = NonZeroUsize::new(plan.shape.concurrency as usize);
    let mut arm = Arm {
        dir: dir.to_owned(),
        plan,
        tape,
        slots: slots.unwrap_or(NonZeroUsize::MIN),
        clock: move || {
            clock().inspect(|&at| {
                read.set(at);
                behind.set(behind.get().or(Some(at)));
            })
        },
        read_us: read,
        behind_us: behind,
        left: Captured {
            samples: Samples::bounded(plan.samples_limit),
            open: None,
            spans: Vec::new(),
            units: 0,
            pace_us: 0,
            encode_us: None,
            intact: false,
            cut: None,
            ended: None,
            cut_span: None,
        },
    };
    let cut = match slots {
        Some(_) => (arm.left.samples.header(tape.header(), &plan.run))
            .and_then(|()| ordered(stand, &mut arm))
            .err(),
        None => Some(Cut::new("concurrency")),
    };
    let early = arm.left.ended.clone();
    Captured {
        cut: cut.or(early),
        ..arm.left
    }
}
