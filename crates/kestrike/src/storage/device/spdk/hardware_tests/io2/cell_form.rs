//! The module's calls of the cell's items whose form differs between the two trees the module is built in, each as one function that takes what both forms need, but for one method of the cell's `Reads`, which is a macro that the kind's impl expands (`forward_located!`), and for the answer of a rig's `device_dir`, which is a type (`AdmittedDevice`). It holds these functions: `guarded`, the judge's guard, `tenures`, the cell's values of a tenure, `agreed`, whether those values state the admitted directory by the numbers a tenure is asked with, `removed_as_read`, the removal of an entry as the file whose bytes were read, which this tree's cell holds whole and the start commit's cell makes with one read, `serial_shown`, the serial the kernel shows at a sysfs attribute, which this tree's cell reads and the start commit's cell has no item for, `failed_gets`, the outcomes of a get that the module counts with a span's failed gets, of which this tree's cell holds two and the start commit's cell one, `rig`, `bench`, `plan` and `refused_open`, which build the cell's rig and its bench over the stand's volume, a plan of the cell's five phases and the open record of a refused open, each with members in this tree's cell that the start commit's cell lacks, `held_in_flight`, the count of gets that a run of the five phases states, which the start commit's cell states nowhere, and `refused`, `unresolved`, `path_of` and `fitted`, the refusals of an input by its variable, whose words this tree's cell holds and the start form states itself, and beside them the forward of `located`, which is that macro, with the case of that forward and the case of a get that ended mismatched, which this form alone can state. Two more functions call no item of the cell: `scratch_base`, the base of the cases' own directories, and `scratch_checked`, the rule such a base is held to, call this tree's crate, which the two trees differ in as they do in the cell. A third, `membership`, the pool's one try at the capture mutex for a membership change, calls the pool's method of this tree, which the two trees name differently; the module's cases alone call it. This file is the form for this tree's cell and crate, and the module's `mod` line names it. `cell_form.start.rs` holds the same functions with the same signatures, and the macro, for the cell and the crate of the start commit that the baseline's executor is built from, and the recipe of that executor copies it over this file when it lays the module over that tree. No `cfg`, feature, environment variable or line of a manifest selects a form, so both executors are built with one set of compiler flags. Every other file of the module calls these functions and writes none of these calls itself. The file holds nothing of the measure.

use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::sync::MutexGuard;

use super::super::cell::binding::{Host, Recorded};
use super::super::cell::device::{Bound, Sessions, Spdk};
use super::super::cell::inputs::Reader;
use super::super::cell::measure::{self, Steps, Tenures};
use super::super::cell::ops::Outcome;
use super::super::cell::owner::{ENGINE_BUDGET, Opened, Shape};
use super::super::cell::phases::{Plan, Ran};
use super::super::cell::record::Unjudged;
use super::super::cell::rules::{Clock, Composition, Opening};
use super::super::cell::state;
use super::stand::Volume;
use crate::storage::Storage;
use crate::storage::owner_fixture::TestPlatform;

/// The refusal of a judge run whose samples file was not published, in the words the start commit's cell states for it.
const UNPUBLISHED: &str = "the samples file was not published";

/// The cell's guard of a judge run: `judge` runs only where `kept` says the samples file was published, and its lines stand where the reading of `clock` behind it lies inside `limit_us`. This tree's cell takes what was kept as a result that holds the refusal's words, and the start commit's cell takes it as a `bool` and states the words itself: the refusal reads the same over both.
pub(super) fn guarded(
    kept: bool,
    judge: impl FnOnce() -> Result<Vec<String>, String>,
    clock: &mut dyn FnMut() -> Option<u64>,
    limit_us: u64,
) -> Result<Vec<String>, Unjudged> {
    let kept = kept.then_some(()).ok_or_else(|| UNPUBLISHED.to_owned());
    measure::guarded(kept, judge, clock, limit_us)
}

/// The cell's values of a tenure in the state directory `state`. `admitted` holds the device and inode numbers of the directory the run was admitted in, or `None` where they could not be read. This tree's cell has a member for them, which its own tenure holds its lock to, and the start commit's cell has none. Where the numbers were not read the member holds zeros, and no step reads them: `stand::tenured` reads the numbers itself, from the open descriptor of that directory it is lent, and refuses ahead of its bind, ahead of every step that takes these values, a tenure it reads none for and one whose values state other numbers than it read. Over the start commit's cell that hold of `stand::tenured` is the only one. The numbers handed here pin nothing by themselves: the tenure is held to the directory behind the descriptor that `stand::tenured` is lent, which stands open through its comparisons, and these numbers have to agree with the ones read there.
pub(super) fn tenures<'t>(
    (state, admitted): (&'t Path, Option<(u64, u64)>),
    binding: &'t Recorded,
    shape: &'t Shape,
    scope: (&'t str, u64),
    limit_us: u64,
    boot: &'t str,
    binder: &'t dyn Steps,
) -> Tenures<'t> {
    Tenures {
        state,
        admitted: admitted.unwrap_or_default(),
        binding,
        shape,
        scope,
        limit_us,
        boot,
        binder,
    }
}

/// Whether `of`, the cell's values of a tenure, state the admitted directory by the numbers `admitted`. This tree's cell holds the numbers in a member, so values that were built for one directory are told from a tenure that is asked for in another; the start commit's cell holds none, and its form agrees with every numbers.
pub(super) fn agreed(of: &Tenures<'_>, admitted: (u64, u64)) -> bool {
    of.admitted == admitted
}

/// `removed_as_read` opens `dir/name` once and reads up to `limit` bytes. If the entry is missing or `own` rejects the first read, it returns `Ok(false)` before moving an entry. If `own` accepts, `removed_as_read` moves the entry to a process-specific name in `dir`. It unlinks the moved entry only if its device and inode match the open file's and `own` accepts a second read through the same descriptor. On an identity mismatch, second-read rejection, or second-read error, `removed_as_read` attempts to restore the entry to `dir/name`. A successful restore yields `Ok(false)` for a mismatch or rejection and propagates the second-read error otherwise. A failed restore leaves the entry at the process-specific name and propagates the rename error. Here `state::remove_read` performs both reads. In `cell_form.start.rs`, `removed_as_read` performs the second read between the move and unlink because that cell's `remove_read` reads once.
pub(super) fn removed_as_read(
    dir: &Path,
    name: &str,
    limit: usize,
    own: impl Fn(&[u8]) -> bool,
) -> std::io::Result<bool> {
    state::remove_read(dir, name, limit, own)
}

/// The base of the cases' own directories, which this file holds beside the cell's calls since the two trees differ in it as well: the crate's selection for the scratch trees of its tests, which is the temporary directory in its canonical form where [`scratch_checked`] takes it and a checked directory under the home directory where not. The start commit's tree holds no such selection, and its form takes the temporary directory where that form's own `scratch_checked` takes it and ends the case where not.
pub(super) fn scratch_base() -> std::path::PathBuf {
    crate::bind::fixture::temp_base()
}

/// The canonical form of `base` as the crate's `scratch::checked` returns it for the calling thread's effective user, which this form hands that rule. The rule's clauses are the crate's, and its doc states them. Where the rule refuses, the error is the path `checked` returns: the file of the kernel's overflow user, `/proc/sys/kernel/overflowuid`, where the rule refuses that user by its read of that file; `base` as it was handed, where it has no canonical form; and otherwise the first level, from the root of the file system down to the canonical form, that the rule does not admit. The start commit's crate holds no such rule, and its form makes its reads itself: the overflow user's file, and the owner and the mode of each level. That form reads no file system type.
pub(super) fn scratch_checked(base: &Path) -> Result<std::path::PathBuf, std::path::PathBuf> {
    crate::scratch::checked(base, crate::bind::fixture::euid())
}

/// One try at the capture mutex for a membership change, with a poisoned mutex settled.
pub(super) fn membership(
    storage: &Storage<TestPlatform>,
) -> Result<MutexGuard<'_, crate::storage::recovery::Capture>, crate::storage::GateError> {
    storage.pool().capture_membership_guard()
}

/// The outcomes of a get that the module counts with a span's failed gets: an error, and a get that ended `Mismatched`, whose read handed off other bytes than the pattern's or completed under another key, version, split or length. The start commit's cell ends that read as an error and holds no outcome of its own for it, so its form lists the error alone.
pub(super) fn failed_gets() -> &'static [Outcome] {
    &[Outcome::Error, Outcome::Mismatched]
}

/// A fresh rig of the cell over the stand's `volume`, whose drivers borrow the stand's owner lock shared. It does not read the volume's stop state: `Volume::rigged` alone calls it, behind that call's refusal of a stand that an unproven stop left. It takes the volume's sessions drawn and not taken and the reports of the drivers it started, and holds no registration, record, figure or stop state of an earlier rig. The tick and the engine budget are the ones that the start commit's cell attaches every volume with, and the tenancy is the fixture's: this tree's cell states the three in members of its rig, and the start commit's cell holds the first two as constants and knows no other tenancy, so a rig attaches a volume alike over both.
pub(super) fn rig<'a, 'l>(volume: &'l mut Volume<'a, '_>) -> Spdk<'a, 'l> {
    Spdk {
        lock: &*volume.lock,
        host: Host::system(),
        env: volume.env,
        arena: volume.arena,
        registration: None,
        authorities: std::mem::take(&mut volume.drawn),
        pair: crate::storage::gate_fixture::own(),
        records: None,
        failed: None,
        closed: 0,
        serial: volume.serial.clone(),
        run: volume.run.clone(),
        cycle: volume.cycle,
        bytes: volume.bytes,
        depth: volume.depth,
        tick: super::super::TICK,
        bounded: false,
        budget: ENGINE_BUDGET,
        unstopped: false,
        io: None,
        started: std::mem::take(&mut volume.started),
        limits: None,
    }
}

/// The cell's bench of the five phases over the stand's `volume`, which borrows the stand's owner lock exclusively and draws its own sessions. It starts from the volume's stop state and takes its figures and the reports of the drivers it started. The tick, the engine budget and the tenancy are the ones [`rig`] states.
pub(super) fn bench<'a, 'b>(volume: &'b mut Volume<'a, '_>) -> Bound<'a, 'b> {
    Bound {
        sessions: Sessions::new(volume.lock),
        env: volume.env,
        arena: volume.arena,
        serial: volume.serial.clone(),
        run: volume.run.clone(),
        cycle: volume.cycle,
        bytes: volume.bytes,
        depth: volume.depth,
        tick: super::super::TICK,
        bounded: false,
        budget: ENGINE_BUDGET,
        unstopped: volume.unstopped,
        io: volume.io.take(),
        started: std::mem::take(&mut volume.started),
    }
}

/// A plan of the cell's five phases: `population` objects at `rate` gets a second, the seconds of the steady phase, of the saturation, of the restart's span and at most of the refill, and the bounds of the clock and of the samples text. This tree's plan can state another count of fills in flight than the shape's record holds, and states none here; the start commit's plan has no member for one.
pub(super) fn plan(
    shape: Shape,
    run: &str,
    (population, rate): (u64, u64),
    [steady_s, saturation_s, restart_span_s, refill_cap_s]: [u64; 4],
    (limit_us, samples_limit): (u64, u64),
) -> Plan {
    Plan {
        shape,
        run: run.to_owned(),
        population,
        rate,
        steady_s,
        saturation_s,
        restart_span_s,
        refill_cap_s,
        limit_us,
        samples_limit,
        fills: None,
    }
}

/// The open record of the fixture composition for a refused open of `run` in `cycle` with the reason `code`: it names no session, no generation and no owner file. This tree's record names the physical clock's provider, here the scripted one, which a record with no word on it stands for; the start commit's record has no member for it.
pub(super) fn refused_open((run, cycle): (&str, u64), code: &str) -> Opening {
    Opening {
        open: Opened::Refused,
        reason_code: code.to_owned(),
        generation: None,
        session: None,
        owner_file: false,
        run: run.to_owned(),
        cycle,
        format_version: crate::storage::recovery::BLOCK_VERSION,
        composition: Composition::Fixture,
        clock: Clock::Scripted,
    }
}

/// The count of gets that `ran`, a run of the five phases, held in flight, which its record then states. The start commit's cell states the count in neither, and its form answers `None`.
pub(super) fn held_in_flight(ran: &Ran) -> Option<u32> {
    Some(ran.concurrency)
}

/// The refusal of the input variable `KESTRIKE_CELL_{short}` that holds `value`, by the `rule` the value breaks. The value's control characters are escaped, and of a value above 200 bytes the first 200 are shown, less a character they would cut, with the two lengths behind them. The start commit's cell refuses a variable by its name alone, and its form states these words itself: the refusal reads the same over both.
pub(super) fn refused(short: &str, value: &str, rule: &str) -> String {
    Reader::refused(short, value, rule)
}

/// The refusal of the state directory `state`, whose path did not resolve, by the kind of its error, in the words both forms state alike.
pub(super) fn unresolved(state: &Path, kind: std::io::ErrorKind) -> String {
    Reader::misplaced(state, Some(kind))
}

/// The absolute path that the input variable `KESTRIKE_CELL_{short}` of `var` names, or the refusal of a variable that is unset, is no UTF-8 or names no absolute path, in the words both forms state alike.
pub(super) fn path_of(
    var: &dyn Fn(&str) -> Option<OsString>,
    short: &str,
) -> Result<PathBuf, String> {
    Reader(var).path(short)
}

/// Whether a volume of `size` bytes holds a span of `bytes` with one block of 4,096 bytes behind it, or its refusal by the bytes' variable, in the words both forms state alike.
pub(super) fn fitted(bytes: u64, size: u64) -> Result<(), String> {
    measure::fitted(bytes, size)
}

/// What a rig of the cell answers for its device directory: its path beside the directory held there. The start commit's rig answers the path alone. A rig of the module's cases names this type in the signature of its `device_dir` and hands on the answer of the cell's rig under it.
pub(super) type AdmittedDevice<'d> = super::super::cell::owner::AdmittedDevice<'d>;

/// The forward of `Reads::located`, which the kind's `Reads` impl in `admission.rs` expands as its last item; it is a macro since a method joins an impl only as an item of that impl. This tree's `Reads` holds `located`, which the read behind a release asks for the serial's controller. The binder answers it from its host's typed failure, which states a model or a PCI pair that could not be read as unread, and the read then checks the listing and asks again. The trait's default takes the failure from `resolved`'s text, which states neither as unread, and the read would end at that answer. The start commit's `Reads` ends at `resolved`, and its form of this macro expands to no item.
macro_rules! forward_located {
    () => {
        fn located(
            &self,
            serial: &str,
        ) -> Result<super::super::cell::binding::Resolved, super::super::cell::measure::Unlocated> {
            super::super::cell::measure::Reads::located(&self.0, serial)
        }
    };
}
pub(super) use forward_located;

mod failed_tests {
    use super::super::super::cell::ops::{Op, Outcome};
    use super::super::tenure::Counted;

    /// A get that ended `Mismatched` raises a span's `failed` by one and its `completed` by one, as a get that ended in an error does. A hit, a miss and a refused get leave `failed` as it was, and a fill's count is as it was: a failed fill counts under `fills_failed` alone.
    #[test]
    fn a_get_that_ended_mismatched_counts_with_the_failed_gets_of_its_span() {
        let mut rows = Counted::default();
        for outcome in [Outcome::Hit, Outcome::Miss, Outcome::Refused] {
            rows.row(Op::Get, outcome);
        }
        assert_eq!((rows.completed, rows.failed), (3, 0));
        rows.row(Op::Get, Outcome::Mismatched);
        assert_eq!((rows.completed, rows.failed), (4, 1));
        rows.row(Op::Get, Outcome::Error);
        assert_eq!((rows.completed, rows.failed), (5, 2));
        rows.row(Op::Fill, Outcome::Error);
        rows.row(Op::Fill, Outcome::Mismatched);
        let counted = Counted {
            completed: 7,
            hits: 1,
            refused: 1,
            failed: 2,
            fills_refused: 0,
            fills_failed: 1,
        };
        assert_eq!(rows, counted);
    }
}

mod located_tests {
    use super::super::super::cell::binding::{BOOT, Binder, Host, INSTANCE};
    use super::super::super::cell::measure::{MODEL, Reads};
    use super::super::admission::Io2;
    use super::super::tenure_tests::Dir;

    /// The kind's steps answer `located` for a serial whose controller's model cannot be read as the binder does: unread by the model's name and not absent, so the read behind a release checks the listing and asks again, where the answer taken from `resolved`'s text would end it.
    #[test]
    fn the_kind_s_steps_locate_a_controller_of_an_unread_model_as_the_binder_does() {
        const SERIAL: &str = "vol0123456789abcdef0";
        let (root, state) = (Dir::new(), Dir::new());
        let host = Host::rooted(root.path(), INSTANCE, BOOT);
        let function = host.sys().join("bus/pci/devices/0000:00:1f.0");
        let controller = host.sys().join("class/nvme/nvme1");
        std::fs::create_dir_all(&function).unwrap();
        std::fs::create_dir_all(&controller).unwrap();
        std::fs::write(controller.join("serial"), format!("{SERIAL:<20}\n")).unwrap();
        std::os::unix::fs::symlink(&function, controller.join("device")).unwrap();
        let binder = Binder::new(host.clone(), state.path().to_owned());
        let steps = Io2::over(Binder::new(host, state.path().to_owned()));
        let binder_s = Reads::located(&binder, SERIAL).err();
        let unread = binder_s
            .as_ref()
            .and_then(|unlocated| unlocated.unread.as_deref());
        assert_eq!(unread, Some(MODEL), "premise: {binder_s:?}");
        assert!(binder_s.as_ref().is_some_and(|unlocated| !unlocated.absent));
        assert_eq!(Reads::located(&steps, SERIAL).err(), binder_s);
    }
}

/// The serial that the kernel shows at `path`, an attribute below the sysfs root `sys`, as the cell's `shown_identity` reads it: one final line feed and the trailing ASCII spaces are taken off and every other byte stays, a leading space, a tab and a second line feed among them, so a caller compares the text whole with a probed serial. The start form of this file states the same read itself, since the start commit's cell has no such item.
pub(super) fn serial_shown(sys: &Path, path: &Path) -> Option<String> {
    measure::shown_identity(sys, path)
}
