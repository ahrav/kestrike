//! The stand over a bound volume with no device behind it: the directory it admits, the directory its steps act in when another takes its path, and its refusal behind an unproven stop.

use std::cell::Cell;
use std::collections::VecDeque;
use std::path::{Path, PathBuf};

use super::super::cell::binding::{
    self, Check, Host, Manifest, OwnerLock, Record, Recorded, Resolved, Unbound,
};
use super::super::cell::measure::{Left, Reads, Steps, Stopped, Untenured, closed, custody_begun};
use super::super::cell::owner::{
    CellRig, Cpus, Cut, KEPT, Opened, Refused, keep_store, recover_store,
};
use super::super::cell::phases::{Bench, Plan, Runner, Stretch as Phase, five_phases, gated};
use super::super::cell::sim::Sim;
use super::super::cell::tape::Tape;
use super::cell_form::{agreed, tenures};
use super::stand::{ELSEWHERE, ELSEWHERE_NAMED, Held, TWO_ADMITTED, UNREAD, Volume, tenured};
use super::tenure::{Stand, admitted, captured, held_form, held_path, identity, numbers_of};
use super::tenure_tests::{
    Dir, Entry, FIRST_US, Restored, STEP_US, Swap, TAPE, block_commented, doubled, entries,
    form_functions, function_text, furnished, names, plan, swapped, zeroed,
};
use crate::native::{DmaMode, DmaReport, Environment, IovaMode};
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

/// The stand states its owner lock, so the tenure admits the directory that lock holds in the held form: a path through the lock's descriptor, closed by `.`, that leads to that directory. Every other directory is refused by the cell's words; a capture tenure given another directory is cut there, ahead of its zeroing.
#[test]
fn the_stand_admits_the_directory_its_owner_lock_holds_and_no_other() {
    use std::os::unix::fs::MetadataExt;
    let (plan, dir, other) = (plan(), Dir::new(), Dir::new());
    let tape = Tape::parse(TAPE).unwrap();
    let mut lock = OwnerLock::acquire(dir.path()).unwrap();
    let arena = plan.shape.arena(TestPlatform::heap(4096));
    let env = Environment::detached();
    let mut volume = volume(&mut lock, (&env, &arena), &plan, false);
    let stated = volume.lock().map(std::ptr::from_ref);
    assert_eq!(stated, Some(std::ptr::from_ref::<OwnerLock>(volume.lock)));
    let held = admitted(&volume, dir.path()).unwrap();
    assert_eq!(Ok(&held), held_form(volume.lock, dir.path()).as_ref());
    let descriptor = binding::held_state(volume.lock);
    let spelled = format!("{}/.", descriptor.display());
    assert_eq!(held.to_str(), Some(spelled.as_str()));
    let identity = |path: &Path| {
        let meta = std::fs::symlink_metadata(path).unwrap();
        (meta.is_dir(), meta.dev(), meta.ino())
    };
    assert_eq!(identity(&held), identity(dir.path()));
    let elsewhere = Cut::new("state-directory: the owner lock holds another");
    assert_eq!(admitted(&volume, other.path()), Err(elsewhere.clone()));
    let capture = captured(&mut volume, other.path(), &plan, &tape, || Some(FIRST_US));
    assert_eq!(capture.cut, Some(elsewhere));
    assert!(capture.open.is_none() && volume.started.is_empty());
}

/// The capture tenure over the lock the stand states acts in the directory that lock holds. Another private directory that takes the state directory's path behind the admission keeps every entry and byte, whether it takes the path ahead of the zeroing's admission of the store, ahead of its retirement of the owner file, ahead of its driver and its removal of the store, or at the end of the draw, ahead of the open. The held directory is the one zeroed.
#[test]
fn a_directory_that_takes_the_path_behind_the_stand_s_admission_keeps_its_entries() {
    let another = "the state directory's path names another directory than the locked one";
    let zeroings = [1, 2, 3].map(Swap::Reading);
    for at in zeroings.into_iter().chain([Swap::Drawn]) {
        let (plan, dir) = (plan(), Dir::new());
        furnished(dir.path(), "the locked cell");
        let mut lock = OwnerLock::acquire(dir.path()).unwrap();
        let arena = plan.shape.arena(TestPlatform::heap(4096));
        let env = Environment::detached();
        let volume = volume(&mut lock, (&env, &arena), &plan, false);
        let found = swapped(&dir, volume.lock().unwrap(), at, false);
        let (before, behind) = &found.other;
        assert_eq!(behind, before, "{at:?}: the directory at the path");
        let (before, behind) = &found.held;
        assert_eq!(behind, &zeroed(before), "{at:?}: the held directory");
        let (cut, opened) = match at {
            Swap::Drawn => (None, true),
            Swap::Reading(_) | Swap::Ahead => (Some(Cut::new(another)), false),
        };
        assert_eq!(found.ran.cut, cut, "{at:?}");
        let open = found.ran.open.as_ref();
        assert_eq!(open.is_some(), opened, "{at:?}");
        assert!(open.is_none_or(|open| !open.owner_file), "{at:?}");
    }
}

/// The owner lock of the state directory `state`, asked again for up to ten seconds while it reads as held by another. A child process that another case of this test process starts holds a copy of each of the process's descriptors until its `exec`, the descriptor of an owner lock this case released among them, and the lock reads as held until then.
fn acquired(state: &Path) -> std::io::Result<OwnerLock> {
    let asked = std::time::Instant::now();
    loop {
        match OwnerLock::acquire(state) {
            Err(error)
                if error.kind() == std::io::ErrorKind::WouldBlock
                    && asked.elapsed() < std::time::Duration::from_secs(10) =>
            {
                std::thread::sleep(std::time::Duration::from_millis(1));
            }
            taken => return taken,
        }
    }
}

/// The steps of a kind whose `bound` takes an owner lock by the acquisition that the cell's bind makes, with an environment that no finish ends; a tenure asks its steps for nothing else. Each bind calls the member once, ahead of the acquisition, with the state path it is handed, and takes the lock at the path the member gives: a case counts its binds there, moves a directory there, or has the lock taken in another directory than the one the bind is handed.
struct Locking<'c>(&'c dyn Fn(&Path) -> PathBuf);

/// The member of a [`Locking`] that takes the lock at the path its bind is handed, as the cell's bind does.
fn handed(state: &Path) -> PathBuf {
    state.to_owned()
}

impl Reads for Locking<'_> {
    fn host(&self) -> &Host {
        unreachable!("a tenure reads no host")
    }

    fn held(&self, _: &OwnerLock, _: (&str, &str)) -> Result<Option<(Recorded, bool)>, String> {
        unreachable!("a tenure reads no record")
    }

    fn resolved(&self, _: &str) -> Result<Resolved, String> {
        unreachable!("a tenure resolves no serial")
    }
}

impl Steps for Locking<'_> {
    fn attached(&self, _: &str) -> Result<(), String> {
        unreachable!("a tenure attaches no kind")
    }

    fn state_dir(&self) -> &Path {
        unreachable!("a tenure is handed its state directory")
    }

    fn bind(&self, _: &str, _: &Manifest, _: bool) -> Result<Option<Recorded>, Unbound> {
        unreachable!("a tenure binds nothing")
    }

    fn bound(
        &self,
        state: &Path,
        _: &Recorded,
        _: &str,
        _: Option<Cpus>,
    ) -> Result<(OwnerLock, crate::native::Environment), Untenured> {
        let lock = acquired(&(self.0)(state));
        let lock = lock.map_err(|error| Untenured::refused(format!("lock {:?}", error.kind())))?;
        let env = Environment::detached();
        env.registered();
        Ok((lock, env))
    }

    fn release(&self, _: &str, _: Option<&Recorded>, _: Left<'_>) -> Result<Recorded, String> {
        unreachable!("a tenure releases nothing")
    }
}

/// The tenure runs only in the directory the run was admitted in, and the numbers it holds its lock to are the ones it reads from the descriptor it is lent. The descriptor is opened at the state directory's name while that name leads to the admitted directory. Then the name is moved to another directory: the admitted one is parked, and another private directory, which holds a kept store of its own, stands at its name. A read by the name at the call would give that directory's numbers and agree with the directory the tenure then opens there; the numbers read from the descriptor are the parked directory's, and the tenure is refused ahead of its bind: no stop mark is lodged, no store recovered, `run` is not called, no lock goes into custody, and the directory at the name keeps every entry and byte. A run that lends no descriptor is refused by its own words.
///
/// What keeps the admitted directory alive from the read of its numbers through the comparisons is the borrow in `tenured`'s signature, which the compiler holds every caller to, and no check: no case can show it, since no case can end a lent descriptor inside the call or make the file system hand an inode out again.
#[test]
fn the_tenure_is_refused_where_its_state_path_names_another_directory_than_the_admitted_one() {
    const BOOT: &str = "01234567-89ab-cdef-0123-456789abcdef";
    let (plan, dir, other, park) = (plan(), Dir::new(), Dir::new(), Dir::new());
    let lent = std::fs::File::open(dir.path()).unwrap();
    let admitted = numbers_of(&lent);
    furnished(other.path(), "another cell");
    assert_eq!(keep_store(other.path()), Ok(()));
    drop(OwnerLock::acquire(other.path()).unwrap());
    let moved = park.path().join("held");
    let pair = Restored::of(dir.path(), other.path(), &moved);
    pair.swap();
    let named = numbers_of(&std::fs::File::open(dir.path()).unwrap());
    let before = entries(dir.path());
    let (binding, _) = Record::sample().standing(Check::Current).unwrap();
    let steps = Locking(&handed);
    let (mut io, mut custody, mut ran) = (None, None, 0);
    let mut refused = |lent: Option<&std::fs::File>| {
        let scope = (plan.run.as_str(), 1);
        let held = (dir.path(), admitted);
        let of = tenures(held, &binding, &plan.shape, scope, u64::MAX, BOOT, &steps);
        let ended = tenured(&of, &mut io, &mut custody, lent, |_| ran += 1, |_| None);
        ended.err().map(|refused| refused.why().to_owned())
    };
    let (elsewhere, unread) = (refused(Some(&lent)), refused(None));
    let at_path = entries(dir.path());
    drop(pair);
    assert!(
        admitted.is_some() && named.is_some() && admitted != named,
        "premise: the descriptor's numbers and the ones a read by the name gives are two"
    );
    assert_eq!(admitted, numbers_of(&lent), "the descriptor's own numbers");
    assert_eq!(elsewhere.as_deref(), Some(ELSEWHERE));
    assert_eq!(unread.as_deref(), Some(UNREAD));
    assert!(ran == 0 && custody.is_none() && io.is_none());
    assert_eq!(at_path, before, "the directory at the name");
}

/// What a tenure asked for at the state path `state` is refused with, where it is lent `lent`, a descriptor of the admitted directory, and the cell's values state that directory's numbers. Its bind takes the lock at the path that `bind` gives ([`Locking`]). The tenure called no `run`, left no lock in custody and stated no figure of a device.
fn refused(state: &Path, lent: &std::fs::File, bind: &dyn Fn(&Path) -> PathBuf) -> Option<String> {
    const BOOT: &str = "01234567-89ab-cdef-0123-456789abcdef";
    let (plan, steps) = (plan(), Locking(bind));
    let (binding, _) = Record::sample().standing(Check::Current).unwrap();
    let (mut io, mut custody, mut ran) = (None, None, 0);
    let scope = (plan.run.as_str(), 1);
    let held = (state, numbers_of(lent));
    let of = tenures(held, &binding, &plan.shape, scope, u64::MAX, BOOT, &steps);
    let lent = Some(lent);
    let ended = tenured(&of, &mut io, &mut custody, lent, |_| ran += 1, |_| None);
    assert!(ran == 0 && custody.is_none() && io.is_none());
    ended.err().map(|refused| refused.why().to_owned())
}

/// The tenure holds its lock to the directory behind the descriptor it is lent, with no name moved. The state directory's name leads to one directory throughout. Lent a descriptor of another directory, the tenure is refused ahead of its bind, by its own words. Lent a descriptor of the directory at the name, over a bind whose lock holds another directory than the one it is handed, it is refused by the same words behind that bind: the comparison with the lock's own directory stands beside the one ahead of the bind. Over a bind that takes its lock where it is handed the state, the tenure passes both comparisons and goes on to its next step, the held form of the lock's directory: the case ends the tenure there with no device, by a directory that lost its private mode, which that step refuses in the cell's words. No tenure of the three calls `run` or leaves a lock in custody, and both directories keep every entry and byte.
#[test]
fn the_tenure_holds_its_lock_to_the_directory_behind_the_descriptor_it_is_lent() {
    use std::os::unix::fs::PermissionsExt;
    let (dir, other) = (Dir::new(), Dir::new());
    for (dir, word) in [(&dir, "the locked cell"), (&other, "another cell")] {
        furnished(dir.path(), word);
        drop(OwnerLock::acquire(dir.path()).unwrap());
    }
    let open = |dir: &Dir| std::fs::File::open(dir.path()).unwrap();
    let (own, another) = (open(&dir), open(&other));
    let mode = |mode: u32| {
        std::fs::set_permissions(dir.path(), PermissionsExt::from_mode(mode)).unwrap();
    };
    mode(0o755);
    let before = (entries(dir.path()), entries(other.path()));
    let unbound = |_: &Path| unreachable!("a tenure in another directory asks for no lock");
    let ahead = refused(dir.path(), &another, &unbound);
    let binds = Cell::new(0);
    let strayed = |_: &Path| {
        binds.set(binds.get() + 1);
        other.path().to_owned()
    };
    let behind = refused(dir.path(), &own, &strayed);
    let held = refused(dir.path(), &own, &handed);
    let after = (entries(dir.path()), entries(other.path()));
    mode(0o700);
    let numbers = (numbers_of(&own), numbers_of(&another));
    assert!(
        numbers.0.is_some() && numbers.1.is_some() && numbers.0 != numbers.1,
        "premise: two directories, each read from its descriptor"
    );
    assert_eq!(ahead.as_deref(), Some(ELSEWHERE));
    assert_eq!(binds.get(), 1, "premise: the bind took its lock");
    assert_eq!(behind.as_deref(), Some(ELSEWHERE));
    let unprivate = "the state directory is no private directory";
    assert_eq!(held.as_deref(), Some(unprivate));
    assert_eq!(after, before, "every entry of both directories");
}

/// The name of the owner lock's file in a state directory, and of a staging record that the lock's acquisition sweeps.
const LOCK: &str = "bind.lock";
const STAGED: &str = "mappings.tmp";

/// The file of the case's own in a directory that takes the state path, with its mode: a staging record with no lock file beside it, and a lock file whose mode an acquisition would tighten.
const PLANTS: [(&str, u32); 2] = [(STAGED, 0o600), (LOCK, 0o644)];

/// An empty file of the case's own at `path`, with `mode`, made by no lock's acquisition.
fn planted(path: &Path, mode: u32) {
    use std::os::unix::fs::PermissionsExt;
    std::fs::write(path, "").unwrap();
    std::fs::set_permissions(path, PermissionsExt::from_mode(mode)).unwrap();
}

/// What a tenure left where another directory took its state path: its refusal, the count of its binds, the names that the admitted directory gained, and each entry of the other directory that came, went or changed by inode, mode or bytes.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Outcome {
    refused: Option<String>,
    binds: u32,
    gained: Vec<String>,
    changed: Vec<PathBuf>,
}

/// Runs a tenure of an admitted directory whose state path another directory takes: ahead of the tenure, or with `within` inside its bind, behind the tenure's comparison and ahead of the lock. The other directory holds what a cell's holds between two runs and the file `name` with `mode`, and the admitted one holds no lock file.
fn taken(within: bool, (name, mode): (&str, u32)) -> Outcome {
    let (dir, other, park) = (Dir::new(), Dir::new(), Dir::new());
    furnished(dir.path(), "the admitted cell");
    furnished(other.path(), "another cell");
    planted(&other.path().join(name), mode);
    let lent = std::fs::File::open(dir.path()).unwrap();
    let (stood, held) = (entries(other.path()), names(dir.path()));
    assert!(!held.iter().any(|name| name == LOCK), "premise: no lock");
    let moved = park.path().join("held");
    let pair = Restored::of(dir.path(), other.path(), &moved);
    if !within {
        pair.swap();
    }
    let binds = Cell::new(0);
    let bind = |state: &Path| {
        binds.set(binds.get() + 1);
        if within {
            pair.swap();
        }
        state.to_owned()
    };
    let refused = refused(dir.path(), &lent, &bind);
    let (at_path, mut gained) = (entries(dir.path()), names(&moved));
    drop(pair);
    gained.retain(|name| !held.contains(name));
    let only = |of: &[Entry], beside: &[Entry]| -> Vec<PathBuf> {
        let changed = of.iter().filter(|entry| !beside.contains(entry));
        changed.map(|entry| entry.0.clone()).collect()
    };
    let mut changed = [only(&at_path, &stood), only(&stood, &at_path)].concat();
    changed.sort();
    changed.dedup();
    Outcome {
        refused,
        binds: binds.get(),
        gained,
        changed,
    }
}

/// A directory that took the state path between the admission and the tenure stands as it stood: one with a staging record and no lock file gains no lock file and keeps the record, and one with a lock file of mode 0644 keeps that mode. The tenure reads at the state path another directory than the admitted one and is refused ahead of its bind. The control holds the premise in a directory of its own: an acquisition of the owner lock makes the lock file, and over this tree's cell it sweeps the staging record and tightens the mode to 0600, which the start commit's cell does not. A tenure that took its lock by the state path's name and compared behind it would refuse in the same words, with those changes made in the other directory.
#[test]
fn a_directory_that_took_the_state_path_ahead_of_the_tenure_gains_no_lock_file_and_keeps_its_staging_record()
 {
    use std::os::unix::fs::MetadataExt;
    let start_form = include_str!("cell_form.rs") == include_str!("cell_form.start.rs");
    let control = Dir::new();
    let (lock, staged) = (control.path().join(LOCK), control.path().join(STAGED));
    planted(&staged, 0o600);
    drop(acquired(control.path()).unwrap());
    assert!(lock.exists(), "premise: made");
    assert_eq!(staged.exists(), start_form, "premise: swept");
    planted(&lock, 0o644);
    drop(acquired(control.path()).unwrap());
    let mode = std::fs::metadata(&lock).unwrap().mode() & 0o7777;
    let tightened = if start_form { 0o644 } else { 0o600 };
    assert_eq!(mode, tightened, "premise: the lock file's mode");
    let untouched = Outcome {
        refused: Some(ELSEWHERE.to_owned()),
        binds: 0,
        gained: Vec::new(),
        changed: Vec::new(),
    };
    let left = PLANTS.map(|plant| taken(false, plant));
    assert_eq!(left, [untouched.clone(), untouched]);
}

/// A directory that takes the state path behind the tenure's comparison and ahead of its lock stands as it stood as well: the bind takes the lock through the tenure's descriptor of the admitted directory, which gains the lock file, and the tenure is refused behind the bind, since the state path names the locked directory no more. A tenure that compared ahead of its bind and then handed it the state path's name would take the lock in the other directory.
#[test]
fn a_directory_that_takes_the_state_path_behind_the_tenure_s_comparison_gains_no_lock_file_and_keeps_its_staging_record()
 {
    let untouched = Outcome {
        refused: Some("state-directory: the owner lock holds another".to_owned()),
        binds: 1,
        gained: vec![LOCK.to_owned()],
        changed: Vec::new(),
    };
    let left = PLANTS.map(|plant| taken(true, plant));
    assert_eq!(left, [untouched.clone(), untouched]);
}

/// A state path at which no directory opens refuses the tenure by the error's kind ahead of its bind: a name with no entry, and a link, which is not followed though it leads to the admitted directory itself.
#[test]
fn a_state_path_that_opens_as_no_directory_is_refused_by_the_error_s_kind_ahead_of_the_bind() {
    let (dir, beside) = (Dir::new(), Dir::new());
    let lent = std::fs::File::open(dir.path()).unwrap();
    let (absent, link) = (beside.path().join("absent"), beside.path().join("link"));
    std::os::unix::fs::symlink(dir.path(), &link).unwrap();
    let unbound = |_: &Path| unreachable!("a tenure with no directory asks for no lock");
    for (state, kind) in [(absent, "NotFound"), (link, "NotADirectory")] {
        let expected = Some(format!("the state directory: {kind}"));
        assert_eq!(refused(&state, &lent, &unbound), expected);
    }
    assert!(entries(dir.path()).is_empty(), "the admitted directory");
}

/// The steps of a kind that a tenure asks for nothing: each of them ends the case.
struct Unasked;

impl Reads for Unasked {
    fn host(&self) -> &Host {
        unreachable!("a tenure reads no host")
    }

    fn held(&self, _: &OwnerLock, _: (&str, &str)) -> Result<Option<(Recorded, bool)>, String> {
        unreachable!("a tenure reads no record")
    }

    fn resolved(&self, _: &str) -> Result<Resolved, String> {
        unreachable!("a tenure resolves no serial")
    }
}

impl Steps for Unasked {
    fn attached(&self, _: &str) -> Result<(), String> {
        unreachable!("a tenure attaches no kind")
    }

    fn state_dir(&self) -> &Path {
        unreachable!("a tenure is handed its state directory")
    }

    fn bind(&self, _: &str, _: &Manifest, _: bool) -> Result<Option<Recorded>, Unbound> {
        unreachable!("a tenure binds nothing")
    }

    fn bound(
        &self,
        _: &Path,
        _: &Recorded,
        _: &str,
        _: Option<Cpus>,
    ) -> Result<(OwnerLock, crate::native::Environment), Untenured> {
        unreachable!("a tenure with no admitted directory asks for no lock")
    }

    fn release(&self, _: &str, _: Option<&Recorded>, _: Left<'_>) -> Result<Recorded, String> {
        unreachable!("a tenure releases nothing")
    }
}

/// A tenure whose admitted directory was not read is refused ahead of its bind, by its own words: one that is lent no descriptor, and one that is lent a descriptor of no directory, a file of the kept store here. The cell's values of such a tenure hold no numbers of that directory, zeros over a cell that has a member for them: the kind's steps are asked for nothing, so no owner lock is taken and no entry of a bind is made, no stop mark is lodged, no store is recovered, `run` is not called, no lock goes into custody, and the directory keeps every entry and byte.
#[test]
fn a_tenure_whose_admitted_directory_was_not_read_is_refused_ahead_of_every_step() {
    const BOOT: &str = "01234567-89ab-cdef-0123-456789abcdef";
    let (plan, dir) = (plan(), Dir::new());
    furnished(dir.path(), "the admitted cell");
    assert_eq!(keep_store(dir.path()), Ok(()));
    let before = entries(dir.path());
    let (binding, _) = Record::sample().standing(Check::Current).unwrap();
    let scope = (plan.run.as_str(), 1);
    let unread = (dir.path(), None);
    let of = tenures(
        unread,
        &binding,
        &plan.shape,
        scope,
        u64::MAX,
        BOOT,
        &Unasked,
    );
    let file = std::fs::File::open(dir.path().join(KEPT).join("watermark")).unwrap();
    assert_eq!(numbers_of(&file), None, "a file's descriptor gives none");
    let (mut io, mut custody, mut ran) = (None, None, 0);
    for lent in [None, Some(&file)] {
        let ended = tenured(&of, &mut io, &mut custody, lent, |_| ran += 1, |_| None);
        let refused = ended.err().map(|refused| refused.why().to_owned());
        assert_eq!(refused.as_deref(), Some(UNREAD), "{lent:?}");
    }
    assert!(ran == 0 && custody.is_none() && io.is_none());
    assert_eq!(entries(dir.path()), before, "the admitted directory");
    assert!(dir.path().join(KEPT).exists(), "the kept store stays aside");
    let read = numbers_of(&std::fs::File::open(dir.path()).unwrap());
    assert!(
        read.is_some(),
        "premise: the directory's numbers can be read"
    );
}

/// The tenure is held to one admitted directory. The cell's values of a tenure can state the admitted directory beside the descriptor the tenure is lent, and the two could differ: values built for one directory, and a tenure asked for at another directory's path with a descriptor of that directory, which the lock taken by the path would match. Where the cell's values hold the numbers, such a tenure is refused ahead of its bind, by its own words: the kind's steps are asked for no lock, `run` is not called, no lock goes into custody, and both directories keep every entry and byte. The form for a cell whose values hold no numbers agrees with every numbers, and there the tenure is held to the numbers it reads from the descriptor alone. That form is told by its bytes, which are the start form's where the module is laid over the start commit's tree, and by nothing the compiled form lacks: a form for this tree's cell that lost the comparison of the numbers fails the case here, at the values that are not told apart, and does not pass as the other form. Over either cell the values state the run, the cycle, the limit and the boot id that they are asked with, each a value of the case's own: the comparison of the two forms' text passes a change that both make.
#[test]
fn a_tenure_whose_values_state_another_admitted_directory_is_refused_ahead_of_its_bind() {
    const BOOT: &str = "01234567-89ab-cdef-0123-456789abcdef";
    let (plan, dir, other) = (plan(), Dir::new(), Dir::new());
    furnished(dir.path(), "the cell the values state");
    furnished(other.path(), "the cell the tenure is asked for");
    assert_eq!(keep_store(other.path()), Ok(()));
    let open = |dir: &Dir| std::fs::File::open(dir.path()).unwrap();
    let lent = open(&other);
    let (stated, asked) = (numbers_of(&open(&dir)), numbers_of(&lent));
    let before = (entries(dir.path()), entries(other.path()));
    let (binding, _) = Record::sample().standing(Check::Current).unwrap();
    let scope = (plan.run.as_str(), 7);
    let held = (other.path(), stated);
    let limit_us = 1 << 62;
    let steps = Locking(&handed);
    let of = tenures(held, &binding, &plan.shape, scope, limit_us, BOOT, &steps);
    let copied = (of.scope, of.limit_us, of.boot);
    assert_eq!(copied, (scope, limit_us, BOOT), "as asked with");
    let told_apart = asked.is_some_and(|asked| !agreed(&of, asked));
    let start_form = include_str!("cell_form.rs") == include_str!("cell_form.start.rs");
    assert!(stated.is_some() && asked.is_some() && stated != asked);
    if start_form {
        assert!(!told_apart, "the form whose values hold no numbers");
        assert!(stated.is_some_and(|stated| agreed(&of, stated)));
        return;
    }
    assert!(told_apart, "the form whose values hold the numbers");
    let (mut io, mut custody, mut ran) = (None, None, 0);
    let ended = tenured(
        &of,
        &mut io,
        &mut custody,
        Some(&lent),
        |_| ran += 1,
        |_| None,
    );
    let refused = ended.err().map(|refused| refused.why().to_owned());
    assert_eq!(refused.as_deref(), Some(TWO_ADMITTED));
    assert!(ran == 0 && custody.is_none() && io.is_none());
    let after = (entries(dir.path()), entries(other.path()));
    assert_eq!(after, before, "every entry of both directories");
    assert!(
        other.path().join(KEPT).exists(),
        "the kept store stays aside"
    );
}

/// `cell_form.rs` and `cell_form.start.rs` must expose identical sequences of unconditional function signatures, each `pub(super)` but for `device`, which is `pub(crate)` in both. Each parsed top-level function contributes one entry, preserving duplicates.
#[test]
fn the_two_forms_of_the_cell_s_calls_hold_the_same_functions_with_the_same_signatures() {
    let forms = [
        include_str!("cell_form.rs"),
        include_str!("cell_form.start.rs"),
    ];
    let [head, start] =
        forms.map(|form| form_functions(form).unwrap_or_else(|why| panic!("{why}")));
    assert!(!head.is_empty(), "premise: the file holds a function");
    assert_eq!(head, start);
    let [compiled, start] = forms;
    let commented = form_functions(&block_commented(start, "guarded")).unwrap();
    let doubled = form_functions(&doubled(start, "guarded")).unwrap();
    let named =
        |found: &[(String, String)]| found.iter().filter(|(name, _)| name == "guarded").count();
    assert_eq!(
        (named(&head), named(&commented), named(&doubled)),
        (1, 0, 2)
    );
    assert_ne!(form_functions(compiled).unwrap(), commented);
    let plain = "pub(super) fn guarded(count: u32) -> u32 {\n    count\n}\n";
    let noted = concat!(
        "pub(super) fn guarded(\n    // the units of one run\n",
        "    count: u32, /* at most the run */\n) -> u32 {\n    count\n}\n"
    );
    let [plain, noted] = [plain, noted].map(|form| form_functions(form).unwrap());
    assert_eq!(noted, plain, "comments inside a signature");
    let wider = "pub(super) fn guarded(count: u64) -> u32 {\n    count as u32\n}\n";
    assert_ne!(form_functions(wider).unwrap(), plain, "another type");
    for (single, bare) in [
        (
            "pub(super) fn guarded(count: (u32,)) -> u32 {\n    count.0\n}\n",
            "pub(super) fn guarded(count: (u32)) -> u32 {\n    count\n}\n",
        ),
        (
            "pub(super) fn guarded(count: u32) -> (u32,) {\n    (count,)\n}\n",
            "pub(super) fn guarded(count: u32) -> (u32) {\n    count\n}\n",
        ),
    ] {
        let [single, bare] = [single, bare].map(|form| form_functions(form).unwrap());
        assert_ne!(single, bare, "a one-element tuple and its element's type");
    }
    for (form, refused) in [
        (
            "#[cfg(test)]\npub(super) fn guarded() {}\n",
            "the form selects by an attribute `cfg`",
        ),
        (
            "pub(super) fn guarded() -> bool {\n    cfg!(test)\n}\n",
            "the form selects by a macro `cfg!`",
        ),
        (
            "fn guarded() {}\n",
            "guarded: a function other than `pub(super)`",
        ),
        (
            "pub(crate) fn guarded() {}\n",
            "guarded: a function other than `pub(super)`",
        ),
        (
            "pub(super) fn device() {}\n",
            "device: a function other than `pub(crate)`",
        ),
        ("pub(super) fn guarded( {}\n", "the form does not parse"),
        (
            "pub(super) fn guarded() -> bool {\n    core::cfg!(test)\n}\n",
            "the form selects by a macro `cfg!`",
        ),
        (
            "pub(super) fn guarded() {\n    assert!(matches!(cfg!(test), true));\n}\n",
            "the form selects by a macro `cfg!`",
        ),
        (
            "macro_rules! chosen {\n    () => {\n        #[cfg(test)]\n        fn kept() {}\n    };\n}\npub(super) fn guarded() {}\n",
            "the form selects by an attribute `cfg`",
        ),
        (
            "pub(super) fn guarded() {\n    chosen! { #![cfg_attr(test, allow(unused))] }\n}\n",
            "the form selects by an attribute `cfg`",
        ),
    ] {
        let why = form_functions(form).expect_err(form);
        assert!(why.starts_with(refused), "{form}: {why}");
    }
}

/// Both forms hold the one macro of the file, the forward of `located` that the kind's `Reads` impl expands once, as its last item. The form for the start commit's cell, whose `Reads` holds no such method, expands it to no item; the form this build compiles forwards to the binder's `located`, or is the start commit's form where the module is laid over that tree. A form that lost the macro would stop its own tree's build alone, and a build of this tree compiles one of the two.
#[test]
fn both_forms_of_the_cell_s_calls_hold_the_forward_that_the_kind_s_reads_impl_expands() {
    let (compiled, start) = (
        include_str!("cell_form.rs"),
        include_str!("cell_form.start.rs"),
    );
    for form in [compiled, start] {
        assert_eq!(form.matches("macro_rules! ").count(), 1);
        let defined = form.matches("\nmacro_rules! forward_located {\n").count();
        let exported = form
            .matches("\n}\npub(super) use forward_located;\n")
            .count();
        assert_eq!((defined, exported), (1, 1));
    }
    let empty = "\nmacro_rules! forward_located {\n    () => {};\n}\n";
    assert!(
        start.contains(empty),
        "the start commit's form expands to no item"
    );
    let forward = "super::super::cell::measure::Reads::located(&self.0, serial)";
    assert!(compiled.contains(forward) || compiled == start);
    let kind = include_str!("admission.rs");
    let reads = &kind[kind.find("\nimpl Reads for Io2 {\n").expect("the impl")..];
    let reads = &reads[..reads.find("\n}\n").unwrap()];
    assert!(reads.ends_with("\n\n    super::cell_form::forward_located!();"));
    assert_eq!(kind.matches("forward_located!").count(), 1);
}

/// The start commit's form names, under `AdmittedDevice`, the type that cell's rig answers `device_dir` with: a borrowed path, where this tree's cell answers a pair. A rig of the module's cases has the name in its signature, so a form that lost the type, or named another, stops its own tree's build. No build of this tree compiles the start form, so the case reads its one type item.
#[test]
fn the_start_form_names_the_type_that_its_cell_s_rig_answers_for_its_device_directory() {
    use syn::spanned::Spanned;
    let start = include_str!("cell_form.start.rs");
    let form = syn::parse_file(start).expect("the form parses");
    let types: Vec<&str> = (form.items.iter())
        .filter_map(|item| match item {
            syn::Item::Type(named) => Some((named.vis.span(), named.semi_token.span())),
            _ => None,
        })
        .map(|(first, last)| &start[first.byte_range().start..last.byte_range().end])
        .collect();
    assert_eq!(types, ["pub(super) type AdmittedDevice<'d> = &'d Path;"]);
}

/// The five functions of the forms that build a value of the cell are the same text in both, but for the members that the start commit's cell lacks, each with the one value this tree's form states, and for the line by which the start form drops the numbers that its `tenures` has no member for. No build of this tree compiles the start form, so a member changed in one form alone would give the baseline another tenure, rig, bench, plan or record than this tree's. Where the module is laid over the start commit both texts are the start form, which names none of those members. The case reads text: it shows no build of the start form. It finds each function by parse and by its whole name, with or without an attribute ahead of it, so an old copy in a comment and a longer name are passed over, which a text of the case's own shows.
#[test]
fn both_forms_build_the_cell_s_values_alike_but_for_the_members_the_start_commit_s_cell_lacks() {
    let hidden = "/*\npub(super) fn plan() {\n    0\n}\n*/\npub(super) fn planned() {\n    1\n}\npub(super) fn plan() {\n    2\n}\n";
    let signed = |source: &'static str, name: &str| -> &'static str {
        let text = function_text(source, name).split_once("pub(super) fn ");
        text.expect(name).1
    };
    assert_eq!(
        signed(hidden, "plan"),
        "plan() {\n    2\n}",
        "the live function of the whole name"
    );
    let (compiled, start) = (
        include_str!("cell_form.rs"),
        include_str!("cell_form.start.rs"),
    );
    let attached = concat!(
        "        tick: super::super::TICK,\n",
        "        bounded: false,\n",
        "        budget: ENGINE_BUDGET,\n",
    );
    let lacking = usize::from(compiled != start);
    for (name, lacked) in [
        (
            "tenures",
            "        admitted: admitted.unwrap_or_default(),\n",
        ),
        ("rig", attached),
        ("bench", attached),
        ("plan", "        fills: None,\n        full: false,\n"),
        ("refused_open", "        clock: Clock::Scripted,\n"),
    ] {
        let [built, stated] = [compiled, start].map(|form| signed(form, name));
        let found = [built, stated].map(|text| text.matches(lacked).count());
        assert_eq!(found, [lacking, 0], "{name}");
        let dropped = "    let _ = admitted;\n";
        let shared = |text: &str| text.replace(lacked, "").replace(dropped, "");
        assert_eq!(shared(built), shared(stated), "{name}");
    }
}

/// A rig that the stand builds by the form attaches with the start commit's constants for the tick and the engine budget, over either cell. The case asks the rig's `planner` and attaches nothing. This tree's attach takes the two from `planner`, so a form that states another value fails here. The start commit's attach names the constants itself, as its `planner` does, so over that cell the case holds the constants alone. This tree's bench names them by the same text in the same file, which the case on the forms' shared text holds.
#[test]
fn a_rig_of_the_stand_plans_with_the_start_commit_s_tick_and_engine_budget() {
    let (plan, dir) = (plan(), Dir::new());
    let mut lock = OwnerLock::acquire(dir.path()).unwrap();
    let arena = plan.shape.arena(TestPlatform::heap(4096));
    let env = Environment::detached();
    let mut volume = volume(&mut lock, (&env, &arena), &plan, false);
    let planner = volume.rigged(|rig| rig.planner()).unwrap();
    let tick = planner.tick;
    let tick = (tick.submit_burst, tick.terminal_burst, tick.validate_bytes);
    assert_eq!((tick, planner.budget), ((8, 8, 1 << 20), 1 << 28));
}

/// The start commit's form of `device` makes the one comparison of the admitted serial that the baseline's executor has, since that commit's cell takes no serial. No build of this tree compiles that form, so the case holds its whole body by its text: the cell's probe, the comparison with the serial that the probe answers, and the refusal in the words that the cases of the two entries expect over either cell. The text shows neither that the form compiles over the start commit nor how it runs there.
#[test]
fn the_start_form_refuses_a_volume_whose_probed_serial_is_not_the_admitted_one() {
    let device = function_text(include_str!("cell_form.start.rs"), "device");
    let signed = ") -> Result<Device, String> {\n";
    let (_, body) = device.split_once(signed).expect("the body");
    let held = r#"    let device = measure::device(&inputs.base(), kind, lock)?;
    match admitted.is_none_or(|serial| serial == device.serial) {
        true => Ok(device),
        false => Err(format!(
            "the volume's serial reads {:?}, and KESTRIKE_CELL_ADMITTED_SERIAL names another",
            device.serial
        )),
    }
}"#;
    assert_eq!(body, held);
}

/// The start commit's form of the scratch rule takes its trusted user from `libc::geteuid()`, the calling thread's effective user, which the form this build compiles hands the crate's rule, and reads no status file of the process: that file states the users of the thread group's leader, which can be other than the calling thread's, and its text can hold bytes outside UTF-8. No build of this tree compiles that form, so the case holds it by its text: the body of its `scratch_checked` binds `owner` once, to that call, and no code line of the file names `/proc/self/status`. A comment may name the path, so the lines that are comments are left out.
#[test]
fn the_start_form_s_scratch_rule_takes_its_owner_from_the_calling_thread_s_effective_user() {
    let start = include_str!("cell_form.start.rs");
    let opened = "\npub(super) fn scratch_checked(";
    let body = &start[start.find(opened).expect("the rule")..];
    let body = &body[..body.find("\n}\n").expect("the rule's end")];
    let owned = "\n    let owner = unsafe { libc::geteuid() };\n";
    assert_eq!(body.matches(owned).count(), 1, "{body}");
    assert_eq!(body.matches(" owner = ").count(), 1, "{body}");
    let code = |line: &&str| !line.trim_start().starts_with("//");
    let status = |line: &&str| line.contains("/proc/self/status");
    let named: Vec<&str> = start.lines().filter(code).filter(status).collect();
    assert!(named.is_empty(), "a code line names the file: {named:?}");
}

/// The start commit's form of the serial's read starts its two records, of `statx` and of `fstatfs`, zeroed, so `assume_init` reads no byte that was never written where a call returns 0 and wrote nothing: such a record names no mount id and no file system, and the read gives no serial. No build of this tree compiles that form, so its text is held: each record is made by `MaybeUninit::zeroed()`, and no code line of the read makes one by `uninit()`.
#[test]
fn the_start_form_s_serial_read_starts_its_two_records_zeroed() {
    let start = include_str!("cell_form.start.rs");
    let opened = "\npub(super) fn serial_shown(";
    let body = &start[start.find(opened).expect("the read")..];
    let code = |line: &&str| !line.trim_start().starts_with("//");
    let lines: Vec<&str> = body.lines().filter(code).collect();
    let made = |form: &str| lines.iter().filter(|line| line.contains(form)).count();
    assert_eq!(made("MaybeUninit::<libc::statx>::zeroed()"), 1);
    assert_eq!(made("MaybeUninit::<libc::statfs>::zeroed()"), 1);
    assert_eq!(made("uninit()"), 0, "no record starts unwritten");
    assert_eq!(made(".assume_init()"), 2, "the two records alone");
}

/// An in-place rewrite preserves the record's inode. After moving the entry aside, `removed_as_read` checks its identity and rereads its contents from offset 0. An `Ok(true)` reread authorizes `Files::discard`.
#[test]
fn the_start_form_s_removal_rereads_the_moved_entry_ahead_of_its_unlink() {
    let code = |line: &&str| !line.trim_start().starts_with("//");
    let start = include_str!("cell_form.start.rs");
    let opened = "\npub(super) fn removed_as_read(";
    let body = &start[start.find(opened).expect("the removal")..];
    let body = &body[..body.find("\n}\n").expect("the removal's end")];
    let body = body.lines().filter(code).collect::<Vec<_>>().join("\n");
    let held = [
        "    match state::aside(&target, &taken) {",
        "    let again = state::installed(&taken, &file).and_then(|()| accepted());",
        "    if matches!(again, Ok(true)) {\n        return Files::discard(&taken).map(|()| true);\n    }",
        "    state::aside(&taken, &target).map_err(|error| {",
    ];
    let at: Vec<Option<usize>> = held.iter().map(|line| body.find(line)).collect();
    assert!(at.iter().all(Option::is_some), "{at:?}: {body}");
    assert!(at.is_sorted(), "{at:?}: {body}");
    for (word, times) in [
        ("Files::discard(", 1),
        ("accepted()", 2),
        ("remove_read(", 0),
    ] {
        assert_eq!(body.matches(word).count(), times, "{word}: {body}");
    }
    let reread = "\n        whole.rewind()?;\n";
    assert_eq!(body.matches(reread).count(), 1, "each read starts at 0");
    let driver: Vec<&str> = include_str!("measure.rs").lines().filter(code).collect();
    let calls = |form: &str| driver.iter().filter(|line| line.contains(form)).count();
    let called = (calls(" removed_as_read("), calls("remove_read("));
    assert_eq!(called, (1, 0), "the driver removes by the form's function");
}

/// The start commit's form of the scratch rule holds the text of the kernel's overflow user as the crate's rule holds it for the form this build compiles: one user ID in digits, followed by one newline. Its code takes the text's one final newline off and no other byte, takes what stands ahead of that newline where it is digits alone, and trims nothing, so a text with a space, a tab or a sign, with no newline or with two, is refused with the overflow user's file. No build of this tree compiles that form, so the case holds it by its text, the code lines of the body of its `scratch_checked` alone: no such line calls a `trim`, the text is read once and handed as it was read to the one chain that parses it, and that chain is the four lines below. A comment may name a trim, so the lines that are comments are left out.
#[test]
fn the_start_form_s_scratch_rule_trims_nothing_of_the_overflow_user_s_text() {
    let start = include_str!("cell_form.start.rs");
    let opened = "\npub(super) fn scratch_checked(";
    let body = &start[start.find(opened).expect("the rule")..];
    let body = &body[..body.find("\n}\n").expect("the rule's end")];
    let code = |line: &&str| !line.trim_start().starts_with("//");
    let lines: Vec<&str> = body.lines().filter(code).collect();
    let trims = |line: &&&str| line.contains("trim");
    let trimmed: Vec<&&str> = lines.iter().filter(trims).collect();
    assert!(trimmed.is_empty(), "a code line trims: {trimmed:?}");
    let code = lines.join("\n");
    let held = [
        "\n    let unmapped = std::fs::read_to_string(overflow).ok();",
        "    let parsed = (unmapped.as_deref())",
        "        .and_then(|text| text.strip_suffix('\\n'))",
        "        .filter(|digits| !digits.is_empty() && digits.bytes().all(|byte| byte.is_ascii_digit()))",
        "        .and_then(|digits| digits.parse::<u32>().ok());",
        "    match parsed {\n",
    ]
    .join("\n");
    assert_eq!(code.matches(&held).count(), 1, "{code}");
    // The text and what is parsed of it are each bound once and read once, one newline is stripped and nothing else, and one parse is made.
    for (word, times) in [("unmapped", 2), ("parsed", 2), ("strip_", 1), (".parse", 1)] {
        assert_eq!(code.matches(word).count(), times, "{word}: {code}");
    }
}

/// The steps of the tenure's setup and end that take a directory act in the one the stand's owner lock holds, given the directory the stand admits. Behind a swap the store's recovery puts the held directory's kept store back at its name, the stop mark is lodged there, taken off there behind a clean end and left there behind an unproven one, and the directory at the path, which holds a kept store of its own, keeps every entry and byte.
#[test]
fn the_setup_s_recovery_and_stop_mark_act_in_the_held_directory_when_another_takes_its_path() {
    const BOOT: &str = "01234567-89ab-cdef-0123-456789abcdef";
    let (plan, dir, other, park) = (plan(), Dir::new(), Dir::new(), Dir::new());
    for (dir, word) in [(&dir, "the locked cell"), (&other, "another cell")] {
        furnished(dir.path(), word);
        assert_eq!(keep_store(dir.path()), Ok(()));
    }
    let mut lock = OwnerLock::acquire(dir.path()).unwrap();
    let arena = plan.shape.arena(TestPlatform::heap(4096));
    let env = Environment::detached();
    let volume = volume(&mut lock, (&env, &arena), &plan, false);
    let held = admitted(&volume, dir.path()).unwrap();
    let moved = park.path().join("held");
    let pair = Restored::of(dir.path(), other.path(), &moved);
    pair.swap();
    let before = entries(dir.path());
    let count = |dir: &Path| std::fs::read_dir(dir).unwrap().count();
    let kept = count(&moved);

    let recovered = recover_store(&held);
    let store = moved.join(crate::soak::STORE_DIR);
    let put_back = std::fs::read_to_string(store.join("watermark"));
    let aside = moved.join(KEPT).exists();
    let settled = count(&moved);
    let begun = custody_begun(&held, BOOT, true).map_err(|refused| refused.why().to_owned());
    let marked = count(&moved);
    let clean = closed(&held, BOOT, true, (None, Ok(((), Stopped::Clean))));
    let unmarked = count(&moved);
    let unproven = Stopped::Unproven("a driver's stop is unproven".to_owned());
    let left = closed(&held, BOOT, true, (None, Ok(((), unproven))));
    let left_marked = count(&moved);
    let at_path = entries(dir.path());
    drop(pair);

    assert_eq!(recovered, Ok(()));
    assert_eq!(put_back.ok().as_deref(), Some("the locked cell\n"));
    assert!(!aside, "the kept store left its kept name");
    assert_eq!(settled + 1, kept, "the keep marker went with the recovery");
    assert_eq!(begun, Ok(()));
    assert_eq!(
        marked,
        settled + 1,
        "the stop mark is lodged in the held directory"
    );
    assert!(matches!(clean, Ok(((), Stopped::Clean))));
    assert_eq!(unmarked, settled, "a clean end takes the stop mark off");
    assert!(matches!(left, Ok(((), Stopped::Unproven(_)))));
    assert_eq!(
        left_marked,
        settled + 1,
        "an unproven end leaves the stop mark"
    );
    assert_eq!(at_path, before, "the directory at the path");
}

/// The stand refuses a name that leads to another directory than the one its owner lock holds, though the name's text is the one the lock resolved: behind a rename of the locked directory, with another private directory put at its name, the stand admits nothing and a capture tenure is cut there, ahead of its zeroing, with no entry made in the other directory.
#[test]
fn the_stand_refuses_its_directory_s_name_once_it_leads_to_another_directory() {
    let (plan, dir) = (plan(), Dir::new());
    let tape = Tape::parse(TAPE).unwrap();
    let mut lock = OwnerLock::acquire(dir.path()).unwrap();
    let arena = plan.shape.arena(TestPlatform::heap(4096));
    let env = Environment::detached();
    let mut volume = volume(&mut lock, (&env, &arena), &plan, false);
    // The held directory is parked at a name of a directory this case made, which no other entry can hold, with another private directory put at its name. The pair's drop takes both moves back, on an unwind as on a return.
    let (park, other) = (Dir::new(), Dir::new());
    let moved = park.path().join("held");
    let pair = Restored::of(dir.path(), other.path(), &moved);
    pair.swap();
    let refused = admitted(&volume, dir.path());
    let capture = match &refused {
        Err(_) => Some(captured(&mut volume, dir.path(), &plan, &tape, || {
            Some(FIRST_US)
        })),
        Ok(_) => None,
    };
    let entries = std::fs::read_dir(dir.path()).unwrap().count();
    drop(pair);
    let another =
        Cut::new("the state directory's path names another directory than the locked one");
    assert_eq!(refused, Err(another.clone()));
    let capture = capture.unwrap();
    assert_eq!(capture.cut, Some(another));
    assert!(capture.open.is_none() && volume.started.is_empty());
    assert_eq!(entries, 0, "nothing is made in the other directory");
}

/// A simulated bench that runs `behind` once, at the end of its first draw.
struct Swapping<'a, 'l> {
    sim: Sim<'a>,
    behind: Option<&'l dyn Fn()>,
}

impl<'a> Bench<'a> for Swapping<'a, '_> {
    fn over<C: FnMut() -> Option<u64>>(
        &mut self,
        run: &mut Runner<'_, C>,
        stretch: Phase,
    ) -> Result<(), Cut> {
        Bench::over(&mut self.sim, run, stretch)
    }

    fn draw(&mut self, opens: usize) -> Result<(), Cut> {
        Bench::draw(&mut self.sim, opens)?;
        if let Some(behind) = self.behind.take() {
            behind();
        }
        Ok(())
    }
}

/// The bench of the five phases over a bound volume admits the state directory's name only where it leads to the directory the volume's owner lock holds. With that directory parked and another private directory at its name ahead of the admission, the bench refuses the name by the cell's words for it, where it took the cell's admission of the name before; with the directory back at its name the bench admits it and gives the held path.
#[test]
fn the_held_bench_admits_no_name_that_leads_to_another_directory_than_the_locked_one() {
    let (plan, dir, other, park) = (plan(), Dir::new(), Dir::new(), Dir::new());
    let mut lock = OwnerLock::acquire(dir.path()).unwrap();
    let held = held_path(&lock);
    let arena = plan.shape.arena(TestPlatform::heap(4096));
    let env = Environment::detached();
    let mut volume = volume(&mut lock, (&env, &arena), &plan, false);
    let moved = park.path().join("held");
    let swapped = {
        let pair = Restored::of(dir.path(), other.path(), &moved);
        pair.swap();
        volume.benched(|bench| bench.admits(dir.path()))
    };
    assert_eq!(swapped, Err(Cut::new(ELSEWHERE_NAMED)));
    let back = volume.benched(|bench| bench.admits(dir.path()));
    assert_eq!(back, Ok(held));
}

/// The held bench judges the owner and the mode of the directory its lock holds, and of no other. The locked directory lost its private mode behind the lock's acquisition and is parked, with a private directory at its name. The inner bench's admission of the name reads that private directory; then a pair of renames, between that admission and the read of the name against the lock, puts the locked directory back at the name, so the name's identity is the lock's. The bench reads the owner and the mode through the held path and refuses the directory by the cell's words. With the locked directory private, the same pair of renames leaves the bench admitting the held path.
#[test]
fn the_held_bench_judges_the_directory_its_lock_holds_behind_a_pair_of_renames() {
    use std::os::unix::fs::PermissionsExt;
    let plan = plan();
    let admitted = |mode: u32| {
        let (dir, other, park) = (Dir::new(), Dir::new(), Dir::new());
        let mut lock = OwnerLock::acquire(dir.path()).unwrap();
        let held = held_path(&lock);
        let arena = plan.shape.arena(TestPlatform::heap(4096));
        let env = Environment::detached();
        let mut volume = volume(&mut lock, (&env, &arena), &plan, false);
        let mode = PermissionsExt::from_mode(mode);
        std::fs::set_permissions(dir.path(), mode).unwrap();
        let moved = park.path().join("held");
        let pair = Restored::of(dir.path(), other.path(), &moved);
        pair.swap();
        let admitted = volume.benched(|bench| bench.admits_with(dir.path(), || drop(pair)));
        let private = PermissionsExt::from_mode(0o700);
        std::fs::set_permissions(dir.path(), private).unwrap();
        admitted.map(|path| path == held)
    };
    let unprivate = Cut::new("the state directory is no private directory");
    assert_eq!(admitted(0o755), Err(unprivate));
    assert_eq!(admitted(0o700), Ok(true));
}

/// The five phases over a held bench act in the directory the bench's owner lock holds. With the state directory parked and another private directory, furnished as a cell's, at its name from the end of the first draw on, the opens, the owner file's retirements and its writes at the clean stops go to the held directory: the five phases run uncut, their first open is cold with no owner file, and the directory at the name keeps every entry and byte. Over the same bench with no held form, which admits the name, the first open reads that directory's owner file and retires it.
#[test]
fn the_five_phases_over_a_held_bench_act_in_the_held_directory_when_another_takes_its_name() {
    let (plan, tape) = (plan(), Tape::parse(TAPE).unwrap());
    let phases = |held: bool| {
        let (dir, other, park) = (Dir::new(), Dir::new(), Dir::new());
        furnished(dir.path(), "the locked cell");
        furnished(other.path(), "another cell");
        let lock = OwnerLock::acquire(dir.path()).unwrap();
        let before = entries(other.path());
        let moved = park.path().join("held");
        let pair = Restored::of(dir.path(), other.path(), &moved);
        let swap = || pair.swap();
        let arena = plan.shape.arena(TestPlatform::heap(4096));
        let bench = Swapping {
            sim: Sim::shaped(&arena, &plan.shape),
            behind: Some(&swap),
        };
        let mut now = FIRST_US;
        let clock = || {
            now += STEP_US;
            Some(now)
        };
        let ran = match held {
            true => {
                let mut bench = Held {
                    bench,
                    dir: held_path(&lock),
                    held: identity(&lock),
                };
                five_phases(&mut bench, dir.path(), &plan, &tape, clock)
            }
            false => {
                let mut bench = bench;
                five_phases(&mut bench, dir.path(), &plan, &tape, clock)
            }
        };
        assert!(moved.exists(), "premise: the swap ran");
        let unchanged = entries(dir.path()) == before;
        drop(pair);
        let first = ran.opens.first().map(|open| (open.open, open.owner_file));
        (ran.cut, first, unchanged)
    };
    let (cut, first, unchanged) = phases(true);
    assert_eq!(cut, None);
    assert_eq!(first, Some((Opened::Cold, false)));
    assert!(unchanged, "the directory at the name");
    let (_, first, unchanged) = phases(false);
    assert_eq!(first.map(|(_, owner_file)| owner_file), Some(true));
    assert!(!unchanged, "a bench that admits the name acts at the name");
}

/// The five phases over a held bench are cut ahead of every step where the state directory's name leads to another directory at their start. With the locked directory parked and another private directory, furnished as a cell's, at its name before the first step, the run is cut by the cell's words for the name: it makes no open, the bench starts no session and draws nothing, and the locked directory and the one at the name keep every entry and byte, each its owner file among them.
#[test]
fn the_five_phases_over_a_held_bench_are_cut_ahead_of_every_step_where_its_name_leads_elsewhere() {
    let (plan, tape) = (plan(), Tape::parse(TAPE).unwrap());
    let (dir, other, park) = (Dir::new(), Dir::new(), Dir::new());
    furnished(dir.path(), "the locked cell");
    furnished(other.path(), "another cell");
    let lock = OwnerLock::acquire(dir.path()).unwrap();
    let before = (entries(dir.path()), entries(other.path()));
    let moved = park.path().join("held");
    let pair = Restored::of(dir.path(), other.path(), &moved);
    pair.swap();
    let arena = plan.shape.arena(TestPlatform::heap(4096));
    let drawn = std::cell::Cell::new(0u32);
    let count = || drawn.set(drawn.get() + 1);
    let sim = Sim::shaped(&arena, &plan.shape);
    let unstarted = sim.sessions();
    let mut bench = Held {
        bench: Swapping {
            sim,
            behind: Some(&count),
        },
        dir: held_path(&lock),
        held: identity(&lock),
    };
    let mut now = FIRST_US;
    let clock = || {
        now += STEP_US;
        Some(now)
    };
    let ran = five_phases(&mut bench, dir.path(), &plan, &tape, clock);
    let after = (entries(&moved), entries(dir.path()));
    let sim = &bench.bench.sim;
    let started = (sim.sessions() - unstarted, sim.attached());
    drop(pair);
    assert_eq!(ran.cut, Some(Cut::new(ELSEWHERE_NAMED)));
    assert!(ran.opens.is_empty(), "no open");
    assert_eq!(started, (0, false), "no session of the bench");
    assert_eq!(drawn.get(), 0, "no draw");
    assert_eq!(after, before, "every entry of both directories");
    assert!(
        before.0.len() >= 2 && before.1.len() >= 2,
        "premise: furnished"
    );
}

/// The stand owns its rig's construction and its stop state, and the state is only ever set. A closure over a rig that ends clean leaves the stand free and the rig's figures in it. A closure whose rig ends with an unproven driver stop sets the state. Behind it a closure that would run a second hand-back over a fresh rig, and clear that rig's flag, is refused by the stand with no rig built and the closure not run, and a bench whose caller clears the bench's flag leaves the stand's state set: it reads unproven behind each.
#[test]
fn a_second_rig_behind_an_unproven_stop_is_refused_and_the_stop_state_stays_set() {
    let (plan, dir) = (plan(), Dir::new());
    let mut lock = OwnerLock::acquire(dir.path()).unwrap();
    let arena = plan.shape.arena(TestPlatform::heap(4096));
    let env = Environment::detached();
    let mut volume = volume(&mut lock, (&env, &arena), &plan, false);
    let figures = serde_json::json!({"reads": 7});
    let clean = volume.rigged(|rig| {
        rig.io = Some(figures.clone());
        rig.serial.len()
    });
    assert_eq!(clean, Ok(0), "the closure ran over a rig of the stand");
    assert!(!volume.unstopped() && volume.io == Some(figures));

    let first = volume.rigged(|rig| rig.unstopped = true);
    assert_eq!(first, Ok(()));
    assert!(volume.unstopped(), "an unproven stop sets the state");

    let unproven = Cut::unproven("a driver's stop is unproven");
    let mut handed = 0;
    let second = volume.rigged(|rig| {
        rig.unstopped = false;
        handed += 1;
    });
    assert_eq!(second, Err(unproven.clone()));
    assert_eq!(handed, 0, "the second hand-back is not run");
    assert!(volume.unstopped(), "the state behind the refused rig");

    let cleared = volume.benched(|held| {
        let stood = held.bench.unstopped;
        held.bench.unstopped = false;
        stood
    });
    assert!(cleared, "the bench starts from the stand's state");
    assert!(volume.unstopped(), "a bench that cleared its flag");
    assert_eq!(volume.draw(), Err(unproven));
}

/// A rig that ends with a registration of the arena still standing sets the stop state though its own flag reads stopped: no stop took that registration back, so its driver may still reach the arena. The stand then refuses its next rig and its next draw. The registration is one over a fake port, and the stand drops it with the rig, so its hold on the case's arena stays to the case's end.
#[test]
fn a_rig_that_ends_with_a_registration_standing_sets_the_stop_state() {
    let (plan, dir) = (plan(), Dir::new());
    let mut lock = OwnerLock::acquire(dir.path()).unwrap();
    let arena = plan.shape.arena(TestPlatform::heap(4096));
    let env = Environment::detached();
    let mut volume = volume(&mut lock, (&env, &arena), &plan, false);
    let flagged = volume.rigged(|rig| {
        let registration = crate::native::registration_tests::registered(&env, &arena);
        rig.registration = Some(registration);
        rig.unstopped
    });
    assert_eq!(flagged, Ok(false), "premise: the rig's own flag is clear");
    assert!(volume.unstopped(), "a registration left standing");
    let unproven = Cut::unproven("a driver's stop is unproven");
    assert_eq!(volume.rigged(|_| ()), Err(unproven.clone()));
    assert_eq!(volume.draw(), Err(unproven));
}

/// No member of the stand is open beyond the module, by its source: a caller outside it can build no rig of its own past the stop state, replace no lock and write no member, which no case can show by running.
#[test]
fn no_member_of_the_stand_is_open_beyond_the_module() {
    let source = include_str!("stand.rs");
    let opened = "pub(crate) struct Volume<'a, 'l> {\n";
    let body = source.split(opened).nth(1).expect("the stand");
    let body = body.split("\n}\n").next().unwrap();
    assert_eq!(body.lines().count(), 12, "{body}");
    let own = |member: &str| member.starts_with("    pub(super) ");
    assert!(body.lines().all(own), "{body}");
}

/// `Taken`, the values that both forms build a rig and a bench of, is made in the stand's own file alone: one member is private to that file, and so is the one function that returns a `Taken`. Another file of the module that held one could build a rig ahead of the stand's refusal behind an unproven stop, or a bench that starts from another stop state than the stand's. The member is written twice in that file, at its declaration and at its one construction, and the maker is called twice: a second maker with another return type would write the member or call the maker once more. The case reads the source, since such a file is one that this build does not hold.
#[test]
fn the_stand_s_file_alone_can_make_the_values_that_a_rig_is_built_of() {
    let source = include_str!("stand.rs");
    let stated = |line: &str| source.matches(line).count();
    assert_eq!(stated("\n    _made: (),\n}\n"), 1, "the private member");
    let maker = "\n    fn taken(&mut self) -> Taken<'a> {\n";
    assert_eq!(stated(maker), 1, "the private maker");
    assert_eq!(stated("-> Taken<"), 1, "no second maker");
    assert_eq!(
        stated("_made: ()"),
        2,
        "the member and its one construction"
    );
    assert_eq!(stated(".taken()"), 2, "the maker's two callers");
}

/// The frame that runs the stand holds one abort guard, with a deferral scope of the cell's lines directly behind it that is dropped between the stand and the guard, so a panic inside the run reaches the scope's drop ahead of the guard's abort: where the cell's scope writes its queue as it drops in an unwind, the queue is drained, the lines a caller's scope queued among them, ahead of the abort. The case holds the frame by the stand's source, since the frame runs behind a tenure's bind and its arena, where no case of the module reaches it.
#[test]
fn the_frame_that_runs_the_stand_holds_a_deferral_scope_directly_behind_its_abort_guard() {
    let source = include_str!("stand.rs");
    assert_eq!(source.matches(" = AbortOnUnwind;").count(), 1, "one frame");
    let body = &source[source.find("\nfn driven<T>(").expect("the frame")..];
    let body = &body[..body.find("\n}\n").unwrap()];
    let guarded = concat!(
        "\n    let guard = AbortOnUnwind;\n",
        "    let unwound = super::super::cell::said::Deferred::begin();\n",
    );
    assert_eq!(body.matches(guarded).count(), 1, "{body}");
    assert_eq!(body.matches("Deferred::begin()").count(), 1, "{body}");
    let ends = "\n    drop(volume);\n    drop(unwound);\n    drop(guard);\n";
    assert_eq!(body.matches(ends).count(), 1, "{body}");
    let run = body
        .find("\n    let ran = run(&mut volume);\n")
        .expect("the run");
    assert!(body.find(guarded).unwrap() < run && run < body.find(ends).unwrap());
}

/// A panic that leaves a closure over a rig or over the bench, and is caught above the stand, leaves the stop state set, whatever the rig or the bench had read by then: the stand refuses its next rig and its next draw, and a tenure that ends on it keeps its custody. The closures here panic with nothing started, so the state is set for the panic alone. The frame that runs a real stand ends the process at such a panic, so no run of the module gets here.
#[test]
fn a_panic_out_of_a_rig_or_the_bench_leaves_the_stand_refused() {
    use std::panic::{AssertUnwindSafe, catch_unwind};
    for over_bench in [false, true] {
        let (plan, dir) = (plan(), Dir::new());
        let mut lock = OwnerLock::acquire(dir.path()).unwrap();
        let arena = plan.shape.arena(TestPlatform::heap(4096));
        let env = Environment::detached();
        let mut volume = volume(&mut lock, (&env, &arena), &plan, false);
        let ran = catch_unwind(AssertUnwindSafe(|| match over_bench {
            true => volume.benched(|_| panic!("made over the bench")),
            false => volume.rigged(|_| panic!("made over a rig")),
        }));
        let ran: Result<Result<(), Cut>, _> = ran;
        assert!(ran.is_err(), "premise: the panic leaves the stand");
        assert!(volume.unstopped(), "over the bench: {over_bench}");
        let unproven = Cut::unproven("a driver's stop is unproven");
        assert_eq!(volume.rigged(|_| ()), Err(unproven.clone()));
        assert_eq!(volume.draw(), Err(unproven));
    }
}

/// What the cell's bench leaves of its drivers stands in the stand behind it: a bench that left an unproven stop and its I/O figures hands both back, and the stand then refuses its next draw.
#[test]
fn the_stand_keeps_what_the_bench_left_of_its_drivers() {
    let (plan, dir) = (plan(), Dir::new());
    let mut lock = OwnerLock::acquire(dir.path()).unwrap();
    let arena = plan.shape.arena(TestPlatform::heap(4096));
    let env = Environment::detached();
    let mut volume = volume(&mut lock, (&env, &arena), &plan, false);
    let figures = serde_json::json!({"reads": 7});
    let seen = volume.benched(|held| {
        let bench = &mut held.bench;
        let seen = (bench.unstopped, bench.io.clone());
        (bench.unstopped, bench.io) = (true, Some(figures.clone()));
        seen
    });
    assert_eq!(
        seen,
        (false, None),
        "the bench starts from the stand's state"
    );
    assert!(volume.unstopped);
    assert_eq!(volume.io, Some(figures));
    let unproven = Cut::unproven("a driver's stop is unproven");
    assert_eq!(volume.draw(), Err(unproven));
}

/// The sessions a draw left in the stand reach its rigs in their order, one rig's untaken session the next rig, and a rig behind the last finds none. The reports of the drivers the stand started reach each rig and the bench, and what either adds stands in the stand behind it. The stand's I/O figures stand behind a rig and a bench that write none, and reach the bench; the figures that a rig or a bench writes take their place. The serial, the run, the cycle, the bytes and the depth of a rig and of the bench are the stand's. A stand that an unproven stop left refuses the rig ahead of every take: no closure runs, and its sessions, reports and figures stay where they were.
#[test]
fn the_stand_s_sessions_and_reports_pass_through_its_rigs_and_its_bench() {
    let (plan, dir) = (plan(), Dir::new());
    let mut lock = OwnerLock::acquire(dir.path()).unwrap();
    let arena = plan.shape.arena(TestPlatform::heap(4096));
    let env = Environment::detached();
    let mut volume = volume(&mut lock, (&env, &arena), &plan, false);
    let report = |extent: usize| DmaReport {
        iova_mode: IovaMode::Va,
        guest_iommu: true,
        vfio_no_iommu: None,
        mode: DmaMode::Iommu,
        extent,
        page_size: 4096,
        mappings: 1,
        verified_pages: 0,
        physical_pages: 0,
        translated_bytes: 0,
    };
    let drawn = ["first", "second"].map(|code| Err(Refused::new(code)));
    (volume.drawn, volume.started) = (VecDeque::from(drawn), vec![report(1)]);
    let figured = |reads: u64| Some(serde_json::json!({"reads": reads}));
    let figures = figured(7);
    (volume.serial, volume.cycle, volume.depth) = ("vol-stand".to_owned(), 7, 64);
    let unstated = plan.shape.values().table_depth;
    assert_ne!(unstated, 64, "premise: a depth of the stand's own");
    volume.io.clone_from(&figures);
    let of_stand = ("vol-stand", plan.run.as_str(), 7, plan.shape.bytes, 64);
    for (code, extent) in [("first", 1), ("second", 2), ("store", 3)] {
        let stood: Vec<_> = (1..=extent).map(report).collect();
        let (taken, held) = volume
            .rigged(|rig| {
                let (serial, run) = (rig.serial.as_str(), rig.run.as_str());
                let copied = (serial, run, rig.cycle, rig.bytes, rig.depth);
                assert_eq!(copied, of_stand, "{code}");
                let held = rig.started.clone();
                rig.started.push(report(extent + 1));
                (rig.authority().err(), held)
            })
            .unwrap();
        assert_eq!((taken, held), (Some(Refused::new(code)), stood));
        assert_eq!(volume.io, figures, "{code}: the rig wrote none");
    }
    let held = volume.benched(|held| {
        let bench = &mut held.bench;
        let (serial, run) = (bench.serial.as_str(), bench.run.as_str());
        let copied = (serial, run, bench.cycle, bench.bytes, bench.depth);
        assert_eq!((copied, &bench.io), (of_stand, &figures));
        bench.started.push(report(5));
        bench.started.clone()
    });
    let all: Vec<_> = (1..=5).map(report).collect();
    assert_eq!((&held, &volume.started), (&all, &all));
    assert_eq!(volume.io, figures, "the bench wrote none");
    let (of_rig, of_bench) = (figured(11), figured(13));
    volume.rigged(|rig| rig.io.clone_from(&of_rig)).unwrap();
    assert_eq!(volume.io, of_rig, "the rig's figures over the stand's");
    let handed = volume.benched(|held| std::mem::replace(&mut held.bench.io, of_bench.clone()));
    assert_eq!(handed, of_rig);
    assert_eq!(volume.io, of_bench, "the bench's figures over the stand's");
    volume.unstopped = true;
    volume.drawn.push_back(Err(Refused::new("kept")));
    let mut ran = false;
    let refused = volume.rigged(|_| ran = true);
    let unproven = Cut::unproven("a driver's stop is unproven");
    assert_eq!((refused, ran), (Err(unproven), false), "no closure runs");
    let queued: Vec<_> = volume.drawn.drain(..).map(Result::err).collect();
    assert_eq!(queued, [Some(Refused::new("kept"))]);
    assert_eq!(volume.started, all, "the reports stay");
    assert_eq!(volume.io, of_bench, "the figures stay");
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
