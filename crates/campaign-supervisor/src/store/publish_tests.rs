//! Fault-index sweeps of the durable mutations through the step seam, and
//! the state-directory replacement schedule, on the Cargo target
//! directory's filesystem.

use std::cell::RefCell;
use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::path::{Path, PathBuf};
use std::rc::Rc;

use super::fixture::{Case, Snapshot, name, observed, recovered, replace, scripted, snapshot};
use super::{Creation, Error, Refusal, Store};
use crate::exit::Supervisor;
use crate::step::{Outcome, Step};
use crate::sys;

/// The `record` entry: `None` when absent, `Some(None)` for a directory.
fn record(state: &Snapshot) -> Option<&Option<Vec<u8>>> {
    state.get(Path::new("record"))
}

/// The bytes of the `record` file, when it is one.
fn file(state: &Snapshot) -> Option<&[u8]> {
    record(state)?.as_deref()
}

/// The entries of `state` other than the marker, the staging directory and
/// `record`, and any staged file.
fn stray(state: &Snapshot) -> Vec<&PathBuf> {
    state
        .keys()
        .filter(|path| ![".state", ".staging", "record"].contains(&path.to_str().unwrap_or("")))
        .collect()
}

/// The steps of a publication onto a new name: the pre-check, the stale
/// staged file's unlink, the exclusive create, the write, the file's
/// `fsync`, its `close`, the rename, the directory's `fsync`, and the
/// post-check.
const PUBLISH: &[Step] = &[
    Step::Stat,
    Step::Check,
    Step::Unlink,
    Step::Open,
    Step::Write,
    Step::Sync,
    Step::Close,
    Step::Rename,
    Step::Sync,
    Step::Stat,
    Step::Check,
];

/// A create-once onto an existing name: the no-replace rename fails, and
/// the staged file is unlinked before the directory's `fsync`.
const EXISTING: &[Step] = &[
    Step::Stat,
    Step::Check,
    Step::Unlink,
    Step::Open,
    Step::Write,
    Step::Sync,
    Step::Close,
    Step::Rename,
    Step::Unlink,
    Step::Sync,
    Step::Stat,
    Step::Check,
];

/// One mutation under test: what the state holds before it, the mutation,
/// its fault-free steps, the step whose call changes the record, and the
/// states before and after that change.
struct Sweep {
    prepare: fn(&Store),
    op: fn(&Store) -> Result<(), Error>,
    trace: &'static [Step],
    effect: Step,
    before: fn(&Snapshot) -> bool,
    acknowledged: fn(&Snapshot) -> bool,
}

impl Sweep {
    /// The fault-free run reaches exactly the contract's steps, leaves
    /// nothing staged, and its acknowledged state survives two recoveries.
    /// Then each step index in turn fails with `EIO`, is killed, and is
    /// interrupted. A failure or kill reaches no step after the faulted
    /// one. A failure poisons the store, so the next mutation reaches no
    /// step; a kill ends the run and the store is dropped. Recovery leaves
    /// the before state when the fault came at or before the effect step
    /// and the acknowledged state after it, with no stray or staged entry,
    /// unchanged by a second recovery. An interrupted step is retried once
    /// and the mutation is acknowledged, except at `close`, which fails
    /// like any other error.
    fn run(&self) {
        let effect = self
            .trace
            .iter()
            .position(|&at| at == self.effect)
            .expect("the trace holds the effect step");
        let case = Case::new();
        let store = Store::open(&case.state).expect("the store opens");
        (self.prepare)(&store);
        let (result, reached) = scripted(None, || (self.op)(&store));
        result
            .expect("the run completes")
            .expect("the fault-free mutation succeeds");
        assert_eq!(reached, self.trace);
        let live = snapshot(&case.state);
        assert!((self.acknowledged)(&live), "the fault-free state: {live:?}");
        assert!(stray(&live).is_empty(), "{live:?}");
        drop(store);
        let recovered = recover(&case.state, "fault-free");
        assert!((self.acknowledged)(&recovered), "{recovered:?}");
        for index in 0..self.trace.len() {
            for outcome in [
                Outcome::Errno(libc::EIO),
                Outcome::Kill,
                Outcome::Errno(libc::EINTR),
            ] {
                self.fault(index, outcome, index > effect);
            }
        }
    }

    fn fault(&self, index: usize, outcome: Outcome, after: bool) {
        let case = Case::new();
        let store = Store::open(&case.state).expect("the store opens");
        (self.prepare)(&store);
        let (result, reached) = scripted(Some((index, outcome)), || (self.op)(&store));
        let context = format!("step {index} {outcome:?}");
        assert!(
            reached.len() > index,
            "{context}: the fault was never reached"
        );
        let interrupted = outcome == Outcome::Errno(libc::EINTR);
        let stops = !interrupted || self.trace[index] == Step::Close;
        if stops {
            assert_eq!(reached.len(), index + 1, "{context}: {reached:?}");
        }
        let acknowledged = match result {
            Some(Ok(())) => {
                assert!(!stops, "{context}: an injected error was absorbed");
                assert_eq!(reached.len(), self.trace.len() + 1, "{context}");
                true
            }
            Some(Err(error)) => {
                assert!(stops, "{context}: {error}");
                assert_eq!(error.exit(), Supervisor::Held, "{context}");
                let (later, reached) = scripted(None, || (self.op)(&store));
                assert!(matches!(later, Some(Err(Error::Poisoned))), "{context}");
                assert!(reached.is_empty(), "{context}: {reached:?}");
                after
            }
            None => after,
        };
        drop(store);
        let recovered = recover(&case.state, &context);
        if acknowledged {
            assert!((self.acknowledged)(&recovered), "{context}: {recovered:?}");
        } else {
            assert!((self.before)(&recovered), "{context}: {recovered:?}");
        }
    }
}

/// Recovers the store at `state` twice and requires the result to hold no
/// stray or staged entry.
fn recover(state: &Path, context: &str) -> Snapshot {
    let once = recovered(state, context);
    assert!(stray(&once).is_empty(), "{context}: {once:?}");
    once
}

fn create(store: &Store) -> Result<(), Error> {
    store
        .create_once(store.root(), &name("record"), b"new")
        .map(|_| ())
}

fn create_prior(store: &Store) {
    let created = store.create_once(store.root(), &name("record"), b"prior");
    assert_eq!(
        created.expect("the prior record is created"),
        Creation::Created
    );
}

/// Create-once never replaces an existing record and an acknowledged
/// create reads back exactly its bytes, under a fault at every step.
#[test]
fn create_once_never_replaces_under_a_fault_at_every_step() {
    Sweep {
        prepare: |_| {},
        op: create,
        trace: PUBLISH,
        effect: Step::Rename,
        before: |state| record(state).is_none(),
        acknowledged: |state| file(state) == Some(b"new"),
    }
    .run();
    Sweep {
        prepare: create_prior,
        op: create,
        trace: EXISTING,
        effect: Step::Rename,
        before: |state| file(state) == Some(b"prior"),
        acknowledged: |state| file(state) == Some(b"prior"),
    }
    .run();
}

#[test]
fn declined_publication_cleans_staging_and_poisons_on_every_failed_step() {
    Sweep {
        prepare: |_| {},
        op: |store| {
            let creation = store.create_once_if(store.root(), &name("record"), b"new", || false)?;
            assert_eq!(creation, None);
            Ok(())
        },
        trace: &[
            Step::Stat,
            Step::Check,
            Step::Unlink,
            Step::Open,
            Step::Write,
            Step::Sync,
            Step::Close,
            Step::Unlink,
            Step::Sync,
            Step::Stat,
            Step::Check,
        ],
        effect: Step::Unlink,
        before: |state| record(state).is_none(),
        acknowledged: |state| record(state).is_none(),
    }
    .run();
    let case = Case::new();
    let store = Store::open(&case.state).unwrap();
    create_prior(&store);
    assert_eq!(
        store
            .create_once_if(store.root(), &name("record"), b"new", || true)
            .unwrap(),
        Some(Creation::Existing)
    );
    assert_eq!(file(&snapshot(&case.state)), Some(b"prior".as_slice()));
    assert!(stray(&snapshot(&case.state)).is_empty());
}

/// A replace leaves the prior bytes or the new bytes, never a mix, and an
/// acknowledged replace leaves the new bytes.
#[test]
fn replace_leaves_old_or_new_bytes_under_a_fault_at_every_step() {
    Sweep {
        prepare: create_prior,
        op: |store| store.replace(store.root(), &name("record"), b"new"),
        trace: PUBLISH,
        effect: Step::Rename,
        before: |state| file(state) == Some(b"prior"),
        acknowledged: |state| file(state) == Some(b"new"),
    }
    .run();
}

/// A directory creation and a delete each leave the before or the after
/// state, and their acknowledgment means the after state.
#[test]
fn mkdir_and_delete_leave_before_or_after_under_a_fault_at_every_step() {
    let namespace = &[
        Step::Stat,
        Step::Check,
        Step::Mkdir,
        Step::Sync,
        Step::Stat,
        Step::Check,
    ];
    Sweep {
        prepare: |_| {},
        op: |store| store.mkdir(store.root(), &name("record")).map(|_| ()),
        trace: namespace,
        effect: Step::Mkdir,
        before: |state| record(state).is_none(),
        acknowledged: |state| record(state) == Some(&None),
    }
    .run();
    Sweep {
        prepare: create_prior,
        op: |store| store.delete(store.root(), &name("record")),
        trace: &[
            Step::Stat,
            Step::Check,
            Step::Unlink,
            Step::Sync,
            Step::Stat,
            Step::Check,
        ],
        effect: Step::Unlink,
        before: |state| file(state) == Some(b"prior"),
        acknowledged: |state| record(state).is_none(),
    }
    .run();
}

/// An rmdir of an empty directory leaves the before or the after state
/// under a fault at every step, and its acknowledgment means the after
/// state. An absent target succeeds; a directory that holds an entry fails
/// and stays.
#[test]
fn rmdir_leaves_before_or_after_under_a_fault_at_every_step() {
    Sweep {
        prepare: |store| {
            store.mkdir(store.root(), &name("record")).unwrap();
        },
        op: |store| store.rmdir(store.root(), &name("record")),
        trace: &[
            Step::Stat,
            Step::Check,
            Step::Unlink,
            Step::Sync,
            Step::Stat,
            Step::Check,
        ],
        effect: Step::Unlink,
        before: |state| record(state) == Some(&None),
        acknowledged: |state| record(state).is_none(),
    }
    .run();
    let case = Case::new();
    let store = Store::open(&case.state).unwrap();
    let (absent, trace) = scripted([], || store.rmdir(store.root(), &name("record")));
    absent.unwrap().unwrap();
    assert_eq!(
        trace,
        [
            Step::Stat,
            Step::Check,
            Step::Unlink,
            Step::Sync,
            Step::Stat,
            Step::Check
        ]
    );
    store.mkdir(store.root(), &name("record")).unwrap();
    let directory = store
        .open_dir(store.root(), &name("record"))
        .unwrap()
        .unwrap();
    store
        .create_once(&directory, &name("inner"), b"kept")
        .unwrap();
    let error = store.rmdir(store.root(), &name("record")).unwrap_err();
    assert!(
        matches!(&error, Error::Io(error) if error.raw_os_error() == Some(libc::ENOTEMPTY)),
        "{error}"
    );
    assert_eq!(fs::read(case.state.join("record/inner")).unwrap(), b"kept");
}

/// Unmarking a nested state directory removes its staging directory and
/// then its marker, so a fault at any step leaves both, the marker alone,
/// or neither; a staged entry keeps both and changes nothing.
#[test]
fn unmark_removes_staging_then_marker_under_a_fault_at_every_step() {
    let nested = |case: &Case, store: &Store| {
        store.mkdir(store.root(), &name("nested")).unwrap();
        drop(Store::open(&case.state.join("nested")).unwrap());
        store
            .open_dir(store.root(), &name("nested"))
            .unwrap()
            .unwrap()
    };
    let marks = |case: &Case| {
        (
            case.state.join("nested/.staging").exists(),
            case.state.join("nested/.state").exists(),
        )
    };
    let case = Case::new();
    let store = Store::open(&case.state).unwrap();
    let directory = nested(&case, &store);
    let (unmarked, trace) = scripted(None, || store.unmark(&directory));
    assert!(unmarked.unwrap().unwrap());
    assert_eq!(marks(&case), (false, false));
    let tail = [
        Step::Stat,
        Step::Check,
        Step::Unlink,
        Step::Unlink,
        Step::Sync,
        Step::Stat,
        Step::Check,
    ];
    assert!(trace.ends_with(&tail), "{trace:?}");
    assert_eq!(
        trace
            .iter()
            .filter(|step| matches!(step, Step::Unlink | Step::Sync))
            .copied()
            .collect::<Vec<_>>(),
        [Step::Unlink, Step::Unlink, Step::Sync]
    );
    let guarded = trace.len() - tail.len();
    let (absent, absent_trace) = scripted([], || store.unmark(&directory));
    assert!(absent.unwrap().unwrap());
    assert!(absent_trace.ends_with(&tail), "{absent_trace:?}");
    for index in 0..trace.len() {
        for outcome in [Outcome::Errno(libc::EIO), Outcome::Kill] {
            let case = Case::new();
            let store = Store::open(&case.state).unwrap();
            let directory = nested(&case, &store);
            let (result, reached) = scripted(Some((index, outcome)), || store.unmark(&directory));
            let context = format!("step {index} {outcome:?}");
            assert_eq!(reached, trace[..=index], "{context}");
            match outcome {
                Outcome::Kill => assert!(result.is_none(), "{context}"),
                Outcome::Errno(_) => {
                    assert!(matches!(result, Some(Err(_))), "{context}: {result:?}");
                    let (later, steps) = scripted([], || {
                        store.create_once(store.root(), &name("later"), b"kept")
                    });
                    if index >= guarded {
                        assert!(
                            matches!(later, Some(Err(Error::Poisoned))),
                            "{context}: {later:?}"
                        );
                        assert!(steps.is_empty(), "{context}: {steps:?}");
                    } else {
                        later.unwrap().unwrap();
                    }
                }
                _ => unreachable!(),
            }
            assert!(
                [(true, true), (false, true), (false, false)].contains(&marks(&case)),
                "{context}: {:?}",
                marks(&case)
            );
            drop(store);
            let store = Store::open(&case.state).unwrap();
            let directory = store
                .open_dir(store.root(), &name("nested"))
                .unwrap()
                .unwrap();
            let (rerun, rerun_trace) = scripted([], || store.unmark(&directory));
            assert!(rerun.unwrap().unwrap(), "{context}");
            assert!(rerun_trace.ends_with(&tail), "{context}: {rerun_trace:?}");
            assert_eq!(marks(&case), (false, false), "{context}");
            drop(store);
            for second in rerun_trace
                .iter()
                .enumerate()
                .filter_map(|(i, step)| (*step == Step::Unlink).then_some(i))
            {
                let case = Case::new();
                let store = Store::open(&case.state).unwrap();
                let dir = nested(&case, &store);
                scripted([(index, outcome)], || store.unmark(&dir));
                drop(store);
                let store = Store::open(&case.state).unwrap();
                let dir = store
                    .open_dir(store.root(), &name("nested"))
                    .unwrap()
                    .unwrap();
                let (killed, reached) = scripted([(second, Outcome::Kill)], || store.unmark(&dir));
                assert!(killed.is_none(), "{context}, second kill {second}");
                assert_eq!(reached, rerun_trace[..=second], "{context}");
                assert!(
                    [(true, true), (false, true), (false, false)].contains(&marks(&case)),
                    "{context}"
                );
                drop(store);
                let store = Store::open(&case.state).unwrap();
                let dir = store
                    .open_dir(store.root(), &name("nested"))
                    .unwrap()
                    .unwrap();
                let (rerun, trace) = scripted([], || store.unmark(&dir));
                assert!(rerun.unwrap().unwrap());
                assert!(trace.ends_with(&tail), "{trace:?}");
                assert_eq!(marks(&case), (false, false));
            }
        }
    }
    let case = Case::new();
    let store = Store::open(&case.state).unwrap();
    let directory = nested(&case, &store);
    assert!(store.marks_removable(&directory).unwrap());
    fs::write(case.state.join("nested/.staging/staged"), b"").unwrap();
    assert!(!store.marks_removable(&directory).unwrap());
    assert!(!store.unmark(&directory).unwrap());
    assert_eq!(marks(&case), (true, true));
    fs::remove_file(case.state.join("nested/.staging/staged")).unwrap();
    let (listed, _) = scripted(Some((0, Outcome::Kill)), || {
        store.marks_removable(&directory)
    });
    assert!(listed.is_none());
    let (faulted, trace) = scripted(None, || store.marks_removable(&directory));
    assert!(faulted.unwrap().unwrap());
    let list = trace.iter().position(|step| *step == Step::List).unwrap();
    let (faulted, _) = scripted(Some((list, Outcome::Errno(libc::EIO))), || {
        store.marks_removable(&directory)
    });
    assert!(matches!(faulted, Some(Err(Error::Io(_)))), "{faulted:?}");
    assert!(store.unmark(&directory).unwrap());
    assert!(store.marks_removable(&directory).unwrap());
}

#[test]
fn unmark_keeps_the_marks_beside_another_entry() {
    let case = Case::new();
    let store = Store::open(&case.state).unwrap();
    store.mkdir(store.root(), &name("nested")).unwrap();
    drop(Store::open(&case.state.join("nested")).unwrap());
    let directory = store
        .open_dir(store.root(), &name("nested"))
        .unwrap()
        .unwrap();
    fs::write(case.state.join("nested/entry"), b"kept").unwrap();
    let before = snapshot(&case.state);
    assert!(store.marks_removable(&directory).unwrap());
    assert!(!store.unmark(&directory).unwrap());
    assert_eq!(snapshot(&case.state), before);
    fs::remove_file(case.state.join("nested/entry")).unwrap();
    assert!(store.unmark(&directory).unwrap());
    assert!(!case.state.join("nested/.state").exists());
}

#[test]
fn an_absent_marker_allows_the_marks_only_beside_the_staging_directory() {
    let case = Case::new();
    let store = Store::open(&case.state).unwrap();
    store.mkdir(store.root(), &name("nested")).unwrap();
    drop(Store::open(&case.state.join("nested")).unwrap());
    let directory = store
        .open_dir(store.root(), &name("nested"))
        .unwrap()
        .unwrap();
    fs::write(case.state.join("nested/entry"), b"kept").unwrap();
    fs::remove_file(case.state.join("nested/.state")).unwrap();
    let before = snapshot(&case.state);
    assert!(!store.marks_removable(&directory).unwrap());
    assert!(!store.unmark(&directory).unwrap());
    assert_eq!(snapshot(&case.state), before);
    let (refused, trace) = scripted(None, || store.marks_removable(&directory));
    assert!(!refused.unwrap().unwrap());
    let list = trace.iter().position(|step| *step == Step::List).unwrap();
    let (faulted, _) = scripted(Some((list, Outcome::Errno(libc::EIO))), || {
        store.marks_removable(&directory)
    });
    assert!(matches!(faulted, Some(Err(Error::Io(_)))), "{faulted:?}");
    fs::remove_file(case.state.join("nested/entry")).unwrap();
    assert!(store.marks_removable(&directory).unwrap());
    fs::remove_dir(case.state.join("nested/.staging")).unwrap();
    assert!(store.marks_removable(&directory).unwrap());
    assert!(store.unmark(&directory).unwrap());
    store.rmdir(store.root(), &name("nested")).unwrap();
    assert!(!case.state.join("nested").exists());
}

/// A create-once onto an existing record reports `Existing` with the prior
/// bytes and nothing staged; a second mkdir reports `Existing`; a delete of
/// an absent name succeeds; a replace onto an absent name creates it; and
/// the store stays writable throughout.
#[test]
fn existing_and_absent_targets_leave_the_store_writable() {
    let case = Case::new();
    let store = Store::open(&case.state).expect("the store opens");
    let root = store.root();
    create_prior(&store);
    let again = store.create_once(root, &name("record"), b"new");
    assert_eq!(again.expect("the create runs"), Creation::Existing);
    assert_eq!(
        fs::read(case.state.join("record")).expect("it reads"),
        b"prior"
    );
    assert_eq!(
        fs::read_dir(case.state.join(".staging"))
            .expect("it lists")
            .count(),
        0
    );
    assert_eq!(
        store.mkdir(root, &name("jobs")).expect("mkdir runs"),
        Creation::Created
    );
    assert_eq!(
        store.mkdir(root, &name("jobs")).expect("mkdir runs"),
        Creation::Existing
    );
    store
        .delete(root, &name("absent"))
        .expect("an absent delete succeeds");
    store
        .delete(root, &name("absent"))
        .expect("a second delete succeeds");
    store
        .replace(root, &name("fresh"), b"fresh")
        .expect("the replace creates");
    assert_eq!(
        fs::read(case.state.join("fresh")).expect("it reads"),
        b"fresh"
    );
    store
        .create_once(root, &name("later"), b"later")
        .expect("the store stays writable");
}

/// Publication, reads, listings, the barrier and delete through a
/// subdirectory's handle change only that subdirectory.
#[test]
fn a_subdirectory_handle_confines_every_operation_to_it() {
    let case = Case::new();
    let store = Store::open(&case.state).expect("the store opens");
    store
        .mkdir(store.root(), &name("jobs"))
        .expect("the directory is made");
    let jobs = store
        .open_dir(store.root(), &name("jobs"))
        .expect("the directory opens")
        .expect("it exists");
    store
        .create_once(&jobs, &name("record"), b"once")
        .expect("the create runs");
    store
        .replace(&jobs, &name("other"), b"replaced")
        .expect("the replace runs");
    store.mkdir(&jobs, &name("nested")).expect("the mkdir runs");
    let read = store
        .read(&jobs, &name("record"), 64)
        .expect("the read runs")
        .expect("the record exists");
    assert_eq!(read.bytes(), b"once");
    store.barrier(&read).expect("the barrier runs");
    store
        .delete(&jobs, &name("other"))
        .expect("the delete runs");
    assert_eq!(
        store.list(&jobs, 8).expect("it lists"),
        [name("nested"), name("record")]
    );
    assert_eq!(
        store.list(store.root(), 8).expect("it lists"),
        [name("jobs")]
    );
    let paths: Vec<PathBuf> = snapshot(&case.state).into_keys().collect();
    let expected = [".staging", ".state", "jobs", "jobs/nested", "jobs/record"];
    assert_eq!(paths, expected.map(PathBuf::from));
}

/// A umask that clears an owner bit is refused before the store writes
/// anything. Under a umask that leaves the owner bits, a published record
/// has mode 0600 and created directories have mode 0700.
#[test]
fn a_restrictive_umask_is_refused_and_modes_are_exact() {
    let case = Case::new();
    std::thread::scope(|scope| {
        scope.spawn(|| {
            sys::private_fs(0o477).expect("the thread gets its own umask");
            let refused = Store::open(&case.state);
            assert!(
                matches!(refused, Err(Error::Refused(Refusal::Umask(Some(0o477))))),
                "{refused:?}"
            );
            assert!(snapshot(&case.state).is_empty());
            // Umask 0 narrows nothing, so each mode below is the create's
            // own mode argument.
            sys::private_fs(0).expect("the thread's umask changes");
            let store = Store::open(&case.state).expect("the store opens");
            store
                .create_once(store.root(), &name("record"), b"bytes")
                .expect("it publishes");
            store
                .mkdir(store.root(), &name("jobs"))
                .expect("the directory is made");
        });
    });
    for (entry, mode) in [("record", 0o600), ("jobs", 0o700), (".staging", 0o700)] {
        let status = fs::metadata(case.state.join(entry)).expect("the entry stats");
        assert_eq!(status.permissions().mode() & 0o7777, mode, "{entry}");
    }
}

/// A short write continues with the rest of the bytes, and an interrupted
/// write after a short one is retried; a write that accepts no bytes fails
/// with `WriteZero`; and a failure or kill on the write after a short one
/// fails the create. A failed write poisons the store, and recovery leaves
/// no record and nothing staged.
#[test]
fn a_short_write_completes_and_a_failed_write_poisons() {
    let write = PUBLISH
        .iter()
        .position(|&at| at == Step::Write)
        .expect("a create writes");
    for (at, writes) in [
        (vec![(write, Outcome::Short(1))], 2),
        (
            vec![
                (write, Outcome::Short(1)),
                (write + 1, Outcome::Errno(libc::EINTR)),
            ],
            3,
        ),
    ] {
        let case = Case::new();
        let store = Store::open(&case.state).expect("the store opens");
        let (result, reached) = scripted(at, || create(&store));
        result
            .expect("the run completes")
            .expect("a short write continues");
        assert_eq!(
            reached.iter().filter(|&&at| at == Step::Write).count(),
            writes
        );
        drop(store);
        assert_eq!(file(&recover(&case.state, "short")), Some(&b"new"[..]));
    }
    // The expected error of each failed create, `None` for a kill.
    type Expected = Option<fn(&std::io::Error) -> bool>;
    let failures: [(_, Expected); 3] = [
        (
            vec![(write, Outcome::Short(0))],
            Some(|error: &std::io::Error| error.kind() == std::io::ErrorKind::WriteZero),
        ),
        (
            vec![
                (write, Outcome::Short(1)),
                (write + 1, Outcome::Errno(libc::EIO)),
            ],
            Some(|error: &std::io::Error| error.raw_os_error() == Some(libc::EIO)),
        ),
        (
            vec![(write, Outcome::Short(1)), (write + 1, Outcome::Kill)],
            None,
        ),
    ];
    for (at, expected) in failures {
        let case = Case::new();
        let store = Store::open(&case.state).expect("the store opens");
        let context = format!("{at:?}");
        let last = at.last().map(|&(index, _)| index);
        let (result, reached) = scripted(at, || create(&store));
        assert_eq!(
            Some(reached.len()),
            last.map(|index| index + 1),
            "{context}"
        );
        assert_eq!(reached.last(), Some(&Step::Write), "{context}");
        match (result, expected) {
            (Some(Err(Error::Io(error))), Some(expected)) => {
                assert!(expected(&error), "{context}: {error}");
                let (later, reached) = scripted(None, || create(&store));
                assert!(matches!(later, Some(Err(Error::Poisoned))), "{context}");
                assert!(reached.is_empty(), "{context}");
            }
            (None, None) => {}
            (other, _) => panic!("{context}: {other:?}"),
        }
        drop(store);
        assert!(
            record(&recover(&case.state, &context)).is_none(),
            "{context}"
        );
    }
}

/// A failed `fsync` of a prerequisite's file or directory poisons the
/// store, so no dependent record is published after it.
#[test]
fn a_failed_prerequisite_barrier_poisons_the_store() {
    let case = Case::new();
    let store = Store::open(&case.state).expect("the store opens");
    create_prior(&store);
    let read = store
        .read(store.root(), &name("record"), 64)
        .expect("the read succeeds")
        .expect("the record exists");
    let (_, reached) = scripted(None, || store.barrier(&read).expect("the barrier succeeds"));
    let syncs: Vec<usize> = (0..reached.len())
        .filter(|&index| reached[index] == Step::Sync)
        .collect();
    assert_eq!(syncs.len(), 2, "{reached:?}");
    for index in syncs {
        let case = Case::new();
        let store = Store::open(&case.state).expect("the store opens");
        create_prior(&store);
        let read = store
            .read(store.root(), &name("record"), 64)
            .expect("the read succeeds")
            .expect("the record exists");
        let (failed, _) = scripted(Some((index, Outcome::Errno(libc::EIO))), || {
            store.barrier(&read)
        });
        assert!(matches!(failed, Some(Err(Error::Io(_)))));
        let later = store.create_once(store.root(), &name("dependent"), b"dependent");
        assert!(matches!(later, Err(Error::Poisoned)));
        assert!(!case.state.join("dependent").exists());
    }
}

/// A state directory renamed away between the publish's pre-check and its
/// rename, with a second controller publishing in its replacement, leaves
/// the first controller's write unacknowledged: its bytes land only in the
/// old directory inode, it reports `Replaced` with exit 4, and it writes
/// nothing more. The second controller's record stands.
#[test]
fn a_replaced_state_directory_leaves_the_write_unacknowledged() {
    let case = Case::new();
    let first = Store::open(&case.state).expect("the first controller opens");
    let (state, old) = (case.state.clone(), case.root.join("old"));
    let second = Rc::new(RefCell::new(None));
    let held = Rc::clone(&second);
    let observe = move |at: Step| {
        if at == Step::Rename && held.borrow().is_none() {
            replace(&state, &old);
            let store = Store::open(&state).expect("the second controller opens the replacement");
            let created = store.create_once(store.root(), &name("record"), b"second");
            assert_eq!(
                created.expect("the second controller publishes"),
                Creation::Created
            );
            *held.borrow_mut() = Some(store);
        }
    };
    let result = observed(observe, || {
        first.create_once(first.root(), &name("record"), b"first")
    });
    assert!(matches!(result, Err(Error::Replaced)), "{result:?}");
    assert_eq!(result.unwrap_err().exit(), Supervisor::Held);
    assert_eq!(
        fs::read(case.state.join("record")).expect("the second record stands"),
        b"second"
    );
    assert_eq!(
        fs::read(case.root.join("old/record")).expect("the remnant exists"),
        b"first"
    );
    assert!(matches!(
        first.create_once(first.root(), &name("later"), b"later"),
        Err(Error::Poisoned)
    ));
    assert!(second.borrow().is_some());
}

/// A state directory replaced before a publish starts fails its pre-check,
/// so nothing is written anywhere, staging included, and the store is
/// poisoned.
#[test]
fn a_state_directory_replaced_before_a_publish_writes_nothing() {
    let case = Case::new();
    let store = Store::open(&case.state).expect("the store opens");
    let before = snapshot(&case.state);
    replace(&case.state, &case.root.join("old"));
    assert!(matches!(create(&store), Err(Error::Replaced)));
    assert_eq!(snapshot(&case.root.join("old")), before);
    assert!(snapshot(&case.state).is_empty());
    let (later, reached) = scripted(None, || create(&store));
    assert!(matches!(later, Some(Err(Error::Poisoned))));
    assert!(reached.is_empty(), "{reached:?}");
}

/// A store refuses every directory handle and read another store opened,
/// before it writes anything, so a publication lands only under the lock
/// its store holds and a read never crosses stores.
#[test]
fn a_store_refuses_another_stores_directory_handle() {
    let (first, second) = (Case::new(), Case::new());
    let owner = Store::open(&first.state).expect("the first store opens");
    let other = Store::open(&second.state).expect("the second store opens");
    let foreign = |op: &dyn Fn()| {
        let payload = catch_unwind(AssertUnwindSafe(op)).expect_err("a foreign handle panics");
        let message = payload
            .downcast_ref::<String>()
            .expect("the panic carries its message");
        assert!(
            message.contains("a store uses only its own directory handles"),
            "{message}"
        );
    };
    create_prior(&owner);
    let (before, before_other) = (snapshot(&first.state), snapshot(&second.state));
    let read = owner
        .read(owner.root(), &name("record"), 64)
        .expect("the read succeeds")
        .expect("the record exists");
    foreign(&|| drop(other.create_once(owner.root(), &name("foreign"), b"foreign")));
    foreign(&|| drop(other.barrier(&read)));
    foreign(&|| drop(other.open_dir(owner.root(), &name("record"))));
    foreign(&|| drop(other.read(owner.root(), &name("record"), 64)));
    foreign(&|| drop(other.list(owner.root(), 8)));
    assert_eq!(snapshot(&first.state), before);
    assert_eq!(snapshot(&second.state), before_other);
}

#[test]
fn evidence_barriers_sync_the_file_and_two_directories_and_poison_on_failure() {
    for failed in 0..3 {
        let case = Case::new();
        let store = Store::open(&case.state).expect("store");
        let path = case.state.join("candidate");
        fs::write(&path, b"bundle").expect("worker evidence");
        let (opened, parent) = super::open_evidence(&path).expect("confined evidence");
        let (synced, reached) = scripted(None, || store.sync_evidence(&parent, &opened));
        synced.expect("script").expect("barrier");
        let syncs: Vec<_> = reached
            .iter()
            .enumerate()
            .filter_map(|(at, step)| (*step == Step::Sync).then_some(at))
            .collect();
        assert_eq!(syncs.len(), 3);
        let (synced, _) = scripted(Some((syncs[failed], Outcome::Errno(libc::EIO))), || {
            store.sync_evidence(&parent, &opened)
        });
        assert!(matches!(synced, Some(Err(Error::Io(_)))));
        assert!(matches!(
            store.create_once(store.root(), &name("later"), b"later"),
            Err(Error::Poisoned)
        ));
    }
}

/// `sync_file` syncs the file, then its directory; an `EIO` at either
/// poisons the store, so no later mutation runs.
#[test]
fn a_failed_file_sync_poisons_the_store() {
    for failed in 0..2 {
        let case = Case::new();
        let store = Store::open(&case.state).expect("the store opens");
        fs::write(case.state.join("written"), b"bytes").expect("the file is written");
        let opened = store
            .open_file(store.root(), &name("written"))
            .expect("the open succeeds")
            .expect("the file exists");
        let (synced, reached) = scripted(None, || store.sync_file(store.root(), &opened));
        synced
            .expect("the script kills nothing")
            .expect("the sync succeeds");
        let syncs: Vec<usize> = (0..reached.len())
            .filter(|&at| reached[at] == Step::Sync)
            .collect();
        assert_eq!(syncs.len(), 2, "{reached:?}");
        let (synced, _) = scripted(Some((syncs[failed], Outcome::Errno(libc::EIO))), || {
            store.sync_file(store.root(), &opened)
        });
        assert!(matches!(synced, Some(Err(Error::Io(_)))), "{synced:?}");
        assert!(matches!(
            store.create_once(store.root(), &name("later"), b"later"),
            Err(Error::Poisoned)
        ));
    }
}

/// A store's live marks survive an attempt to unmark its own root, and
/// nested reads reject handles belonging to another state directory.
#[test]
fn nested_store_operations_refuse_the_live_root_or_foreign_handles() {
    let case = Case::new();
    let store = Store::open(&case.state).unwrap();
    let before = snapshot(&case.state);
    let panic = catch_unwind(AssertUnwindSafe(|| store.unmark(store.root()))).unwrap_err();
    let message = panic.downcast_ref::<String>().unwrap();
    assert!(message.contains("a store never unmarks itself"));
    assert_eq!(snapshot(&case.state), before);
    let other = Case::new();
    let foreign = Store::open(&other.state).unwrap();
    assert!(catch_unwind(AssertUnwindSafe(|| store.marks_removable(foreign.root()))).is_err());
    assert!(catch_unwind(AssertUnwindSafe(|| store.list_nested(foreign.root(), 5))).is_err());
    assert_eq!(snapshot(&case.state), before);
}

#[test]
fn evidence_barrier_exempts_every_controller_record_at_the_exact_bound() {
    let case = Case::new();
    let store = Store::open(&case.state).unwrap();
    for record in super::evidence::ATTEMPT_RECORDS {
        store
            .create_once(store.root(), &name(record), b"record")
            .unwrap();
    }
    store.evidence_barrier(store.root(), 2).unwrap();
    store
        .create_once(store.root(), &name("bulk"), b"bulk")
        .unwrap();
    assert!(matches!(
        store.evidence_barrier(store.root(), 2),
        Err(Error::ScanBound)
    ));
}

#[test]
fn target_staging_cleanup_is_guarded_idempotent_and_preserves_other_targets() {
    let prepare = || {
        let case = Case::new();
        let store = Store::open(&case.state).unwrap();
        let staged = case
            .state
            .join(".staging")
            .join(format!("{:016x}.record", store.root().identity().1));
        fs::write(&staged, b"interrupted publication").unwrap();
        fs::write(case.state.join(".staging/other"), b"other target").unwrap();
        (case, store, staged)
    };
    let (case, store, staged) = prepare();
    let (_, trace) = scripted([], || {
        store.clear_staged(store.root(), &name("record")).unwrap()
    });
    assert_eq!(
        trace,
        [
            Step::Stat,
            Step::Check,
            Step::Open,
            Step::Unlink,
            Step::Sync,
            Step::Stat,
            Step::Check
        ]
    );
    assert!(!staged.exists());
    let (_, absent) = scripted([], || {
        store.clear_staged(store.root(), &name("record")).unwrap()
    });
    assert_eq!(
        absent,
        [
            Step::Stat,
            Step::Check,
            Step::Open,
            Step::Sync,
            Step::Stat,
            Step::Check
        ]
    );
    assert_eq!(
        fs::read(case.state.join(".staging/other")).unwrap(),
        b"other target"
    );
    for index in 0..trace.len() {
        for outcome in [Outcome::Errno(libc::EIO), Outcome::Kill] {
            let (case, store, staged) = prepare();
            let (result, reached) = scripted([(index, outcome)], || {
                store.clear_staged(store.root(), &name("record"))
            });
            if outcome == Outcome::Kill {
                assert!(result.is_none(), "step {index}");
            } else {
                assert!(result.unwrap().is_err(), "step {index}");
                assert!(matches!(
                    store.clear_staged(store.root(), &name("record")),
                    Err(Error::Poisoned)
                ));
            }
            assert_eq!(reached, trace[..=index]);
            assert_eq!(staged.exists(), index <= 3);
            assert_eq!(
                fs::read(case.state.join(".staging/other")).unwrap(),
                b"other target"
            );
            drop(store);
            let store = Store::for_collection(&case.state).unwrap();
            let (_, retry) = scripted([], || {
                store.clear_staged(store.root(), &name("record")).unwrap()
            });
            assert!(retry.contains(&Step::Sync));
            assert_eq!(
                retry,
                if index <= 3 {
                    trace.clone()
                } else {
                    absent.clone()
                }
            );
            assert!(!staged.exists(), "step {index}");
        }
    }
}

#[test]
fn a_path_creation_changes_no_directory_renamed_onto_the_path_it_made() {
    use std::os::unix::fs::MetadataExt;
    const DEFAULT_ACL: &std::ffi::CStr = c"system.posix_acl_default";
    let acl: [u8; 28] = [
        2, 0, 0, 0, 1, 0, 7, 0, 255, 255, 255, 255, 4, 0, 5, 0, 255, 255, 255, 255, 32, 0, 0, 0,
        255, 255, 255, 255,
    ];
    let attributes = |path: &Path| {
        let mode = fs::symlink_metadata(path).expect("the directory is read");
        let dir = fs::File::open(path).expect("the directory opens");
        let acl = sys::xattr(&dir, DEFAULT_ACL, None);
        (
            mode.mode() & 0o7777,
            acl.expect("the scratch file system reads a default ACL"),
        )
    };
    let case = Case::new();
    let substitute = case.root.join("substitute");
    fs::create_dir(&substitute).expect("the substitute is made");
    fs::set_permissions(&substitute, fs::Permissions::from_mode(0o2700))
        .expect("the substitute takes the set-group-ID bit");
    let dir = fs::File::open(&substitute).expect("the substitute opens");
    sys::xattr(&dir, DEFAULT_ACL, Some(&acl)).expect("the scratch file system takes a default ACL");
    drop(dir);
    fs::write(substitute.join("kept"), b"kept").expect("the substitute takes an entry");
    let before = attributes(&substitute);
    assert!(
        before.0 == 0o2700 && before.1.is_some(),
        "premise: the substitute has the set-group-ID bit and a default ACL"
    );
    let entries = snapshot(&substitute);
    let output = case.root.join("output");
    let (from, onto) = (substitute, output.clone());
    let mut made = false;
    let result = observed(
        move |step| {
            if made && step == Step::Open {
                fs::rename(&from, &onto).expect("the substitute takes the made path");
            }
            made = step == Step::Mkdir;
        },
        || super::create_dir(&output),
    );
    assert_eq!(
        attributes(&output),
        before,
        "the call changes the mode or default ACL of a directory it did not make"
    );
    assert_eq!(snapshot(&output), entries);
    assert_eq!(
        fs::read(output.join("kept")).expect("the entry reads"),
        b"kept"
    );
    let kind = result.as_ref().map(drop).map_err(std::io::Error::kind);
    assert_eq!(kind, Err(std::io::ErrorKind::InvalidData), "{result:?}");
}

#[test]
fn a_path_creation_refuses_a_directory_that_holds_an_entry_renamed_onto_the_path_it_made() {
    let case = Case::new();
    let substitute = case.root.join("substitute");
    fs::create_dir(&substitute).expect("the substitute is made");
    fs::set_permissions(&substitute, fs::Permissions::from_mode(0o700))
        .expect("the substitute takes the mode of a made directory");
    fs::write(substitute.join("kept"), b"kept").expect("the substitute takes an entry");
    let entries = snapshot(&substitute);
    let output = case.root.join("output");
    let (from, onto) = (substitute, output.clone());
    let mut made = false;
    let result = observed(
        move |step| {
            if made && step == Step::Open {
                fs::rename(&from, &onto).expect("the substitute takes the made path");
            }
            made = step == Step::Mkdir;
        },
        || super::create_dir(&output),
    );
    let refused = result
        .map(drop)
        .expect_err("a directory that holds an entry is admitted");
    assert_eq!(refused.kind(), std::io::ErrorKind::InvalidData, "{refused}");
    assert!(
        refused.to_string().contains("holds an entry"),
        "the refusal names another property: {refused}"
    );
    assert_eq!(snapshot(&output), entries);
}

#[test]
fn a_vacant_entry_is_refused_where_its_parent_holds_the_name_or_the_path_has_none() {
    let case = Case::new();
    let parent = case.root.join("parent");
    fs::create_dir(&parent).expect("the parent is made");
    fs::create_dir(parent.join("directory")).expect("a directory takes a name");
    fs::write(parent.join("file"), b"file").expect("a file takes a name");
    std::os::unix::fs::symlink(parent.join("absent"), parent.join("dangling"))
        .expect("a dangling symlink takes a name");
    for taken in ["directory", "file", "dangling", "directory/"] {
        let refused = super::vacant_entry(&parent.join(taken)).map(drop);
        assert_eq!(
            refused.map_err(|error| error.kind()),
            Err(std::io::ErrorKind::AlreadyExists),
            "{taken}"
        );
    }
    let mounted = super::vacant_entry(Path::new("/proc")).map(drop);
    assert_eq!(
        mounted.map_err(|error| error.kind()),
        Err(std::io::ErrorKind::AlreadyExists),
        "a mount point at the name"
    );
    let nameless = super::vacant_entry(&parent.join("..")).map(drop);
    assert_eq!(
        nameless.map_err(|error| error.kind()),
        Err(std::io::ErrorKind::InvalidInput)
    );
    let vacant = super::vacant_entry(&parent.join("directory/../new")).expect("a vacant name");
    assert_eq!(vacant.path(), super::lexical(&parent).join("new"));
    assert!(!parent.join("new").exists(), "the lookup made an entry");
    drop(
        vacant
            .create_dir()
            .expect("the name is made in the held parent"),
    );
    assert!(parent.join("new").is_dir());
}

#[test]
fn a_held_directory_is_named_by_its_own_name_and_by_no_symlink_to_it() {
    let case = Case::new();
    let root = case.root.canonicalize().expect("the case root resolves");
    let real = root.join("real");
    let held = super::create_dir(&real).expect("the directory is made");
    fs::create_dir(real.join("sub")).expect("a subdirectory is made");
    let link = root.join("link");
    std::os::unix::fs::symlink(&real, &link).expect("a symlink to the held directory");
    for (path, named) in [(&real, true), (&link, false)] {
        for tail in ["", "/", "/.", "//"] {
            let spelled = PathBuf::from(format!("{}{tail}", path.display()));
            assert_eq!(
                held.named_by(&spelled).expect("the status reads"),
                named,
                "{}",
                spelled.display()
            );
        }
    }
    for other in [
        real.join("sub/.."),
        link.join("sub/.."),
        root.join("absent"),
    ] {
        let named = held.named_by(&other).expect("the status reads");
        assert!(!named, "{}", other.display());
    }
}

#[test]
fn a_tree_removal_takes_files_directories_and_links_and_follows_no_link() {
    let case = Case::new();
    let (tree, outside) = (case.root.join("tree"), case.root.join("outside"));
    fs::create_dir_all(tree.join("sub/deeper")).expect("the tree is made");
    fs::create_dir(&outside).expect("a directory outside the tree");
    fs::write(outside.join("kept"), b"kept").expect("a file outside the tree");
    fs::write(tree.join("file"), b"file").expect("a file in the tree");
    fs::write(tree.join("sub/deeper/inner"), b"inner").expect("a file below");
    std::os::unix::fs::symlink(&outside, tree.join("sub/link")).expect("a link out of the tree");
    super::remove_tree(&tree).expect("the tree is removed");
    assert!(!tree.exists());
    assert_eq!(
        fs::read(outside.join("kept")).expect("the file reads"),
        b"kept"
    );
    super::remove_tree(&tree).expect("a missing path counts as removed");
    let link = case.root.join("link");
    std::os::unix::fs::symlink(&outside, &link).expect("a link at the removal's path");
    super::remove_tree(&link).expect("the link is unlinked");
    assert!(fs::symlink_metadata(&link).is_err());
    assert_eq!(
        fs::read(outside.join("kept")).expect("the file reads"),
        b"kept"
    );
}

#[test]
fn a_tree_removal_refuses_a_file_at_its_path_and_leaves_it() {
    use std::os::unix::fs::FileTypeExt;
    let case = Case::new();
    let file = case.root.join("file");
    fs::write(&file, b"kept").expect("a file at the removal's path");
    let refused = super::remove_tree(&file);
    assert_eq!(
        fs::read(&file).ok().as_deref(),
        Some(&b"kept"[..]),
        "the removal took the file at its path"
    );
    assert_eq!(
        refused.map_err(|error| error.raw_os_error()),
        Err(Some(libc::ENOTDIR))
    );
    let root = fs::File::open(&case.root).expect("the case's root opens");
    sys::mkfifo(&root, c"pipe").expect("a FIFO at the removal's path");
    let pipe = case.root.join("pipe");
    let refused = super::remove_tree(&pipe);
    let kept = fs::symlink_metadata(&pipe).map(|status| status.file_type().is_fifo());
    assert_eq!(
        (refused.map_err(|error| error.raw_os_error()), kept.ok()),
        (Err(Some(libc::ENOTDIR)), Some(true)),
        "the removal's result for a FIFO at its path, and whether the FIFO stands"
    );
}

#[test]
fn a_tree_removal_fails_where_its_directory_s_listing_reads_as_absent_and_the_name_stands() {
    use std::os::fd::AsRawFd;
    const ID: &str = "store::publish_tests::\
        a_tree_removal_fails_where_its_directory_s_listing_reads_as_absent_and_the_name_stands";
    let _processes = super::fixture::processes();
    if !super::fixture::enters_alone(ID, std::time::Duration::from_secs(60)) {
        return;
    }
    let case = Case::new();
    let tree = case.root.join("tree");
    fs::create_dir_all(tree.join("sub")).expect("the tree is made");
    fs::write(tree.join("file"), b"file").expect("a file beside the directory");
    let free: Vec<fs::File> = (0..3)
        .map(|_| fs::File::open("/dev/null").expect("premise: a file opens"))
        .collect();
    let third = free[2].as_raw_fd();
    drop(free);
    sys::tests::listing_is_refused_as_absent(third);
    let removal = super::remove_tree(&tree);
    assert_eq!(
        (
            removal.map_err(|error| error.kind()),
            tree.join("file").exists(),
            tree.join("sub").exists(),
        ),
        (Err(std::io::ErrorKind::Other), true, true),
        "the removal's result where the listing of `tree` reads as absent, the file in it, \
         and `sub`"
    );
}

#[test]
fn a_tree_removal_fails_where_the_status_of_a_name_it_opened_reads_as_absent() {
    use std::os::fd::AsRawFd;
    use std::sync::Arc;
    use std::sync::atomic::{AtomicBool, Ordering};
    const ID: &str = "store::publish_tests::\
        a_tree_removal_fails_where_the_status_of_a_name_it_opened_reads_as_absent";
    let _processes = super::fixture::processes();
    if !super::fixture::enters_alone(ID, std::time::Duration::from_secs(60)) {
        return;
    }
    let case = Case::new();
    let (link, tree, unlisted) = (
        case.root.join("link"),
        case.root.join("tree"),
        case.root.join("unlisted"),
    );
    fs::create_dir_all(tree.join("sub")).expect("the tree is made");
    fs::create_dir(&unlisted).expect("a second tree is made");
    std::os::unix::fs::symlink(&tree, &link).expect("a link is made");
    let absent = Arc::new(AtomicBool::new(false));
    let answered = Arc::clone(&absent);
    sys::tests::answered_each(&[libc::SYS_fstat, libc::SYS_newfstatat], move |_| {
        let refused = -i64::from(libc::ENOENT);
        answered.load(Ordering::SeqCst).then_some(refused)
    });
    let removal = |path: &Path| {
        absent.store(true, Ordering::SeqCst);
        let removal = super::remove_tree(path);
        absent.store(false, Ordering::SeqCst);
        removal.map_err(|error| error.raw_os_error())
    };
    let removals = [removal(&link), removal(&tree)];
    let free: Vec<fs::File> = (0..3)
        .map(|_| fs::File::open("/dev/null").expect("premise: a file opens"))
        .collect();
    let third = free[2].as_raw_fd();
    drop(free);
    sys::tests::listing_is_refused_as_absent(third);
    assert_eq!(
        (
            removals,
            removal(&unlisted),
            fs::symlink_metadata(&link).is_ok(),
            tree.join("sub").exists(),
            unlisted.exists(),
        ),
        (
            [Err(Some(libc::ENOENT)), Err(Some(libc::ENOENT))],
            Err(Some(libc::ENOENT)),
            true,
            true,
            true
        ),
        "the removals of a symlink, of a tree and of a directory whose listing reads as \
         absent, where the status of each name the removal opened reads as absent, and \
         whether the link, the nested directory and the unlisted directory stand"
    );
}

pub(crate) fn in_a_mount_namespace(id: &str) -> bool {
    use std::process::{Command, Stdio};
    const MOUNTED: &str = "CAMPAIGN_STORE_MOUNT_CASE";
    let unshared = ["--user", "--map-root-user", "--mount"];
    let arguments: Vec<String> = std::env::args().skip(1).collect();
    let marked = std::env::var(MOUNTED).ok().as_deref() == Some(id);
    if marked && super::fixture::selects_alone(id, &arguments) {
        return true;
    }
    let bounded = |seconds: &str| {
        let mut command = Command::new("timeout");
        command.args(["--kill-after=5s", seconds, "unshare"]);
        command.args(unshared).stdin(Stdio::null());
        command
    };
    let probe = bounded("20s").arg("true").output();
    match namespace_made(&probe) {
        Ok(true) => {}
        Ok(false) => {
            not_run(&format!(
                "`unshare --user --map-root-user --mount` makes no namespace on this host: \
                 {probe:?}"
            ));
            return false;
        }
        Err(broken) => panic!("the namespace probe broke: {broken}: {probe:?}"),
    }
    let exe = std::env::current_exe().expect("the test executable has a path");
    let output = bounded("60s")
        .arg(exe)
        .args(["--exact", id, "--nocapture", "--test-threads=1"])
        .env(MOUNTED, id)
        .output()
        .expect("premise: the test executable starts in the namespace");
    let stdout = String::from_utf8_lossy(&output.stdout);
    assert!(
        output.status.success() && stdout.contains("test result: ok. 1 passed;"),
        "{output:?}"
    );
    let ran = format!("body ran {id}");
    match stdout.contains(&ran) {
        true => println!("{ran}"),
        false => not_run("the case's child printed no line of its body"),
    }
    false
}

fn not_run(reason: &str) {
    assert!(
        std::env::var_os("KESTRIKE_REQUIRE_BODY").is_none(),
        "not run where KESTRIKE_REQUIRE_BODY requires the case's body: {reason}"
    );
    println!("not run: {reason}");
}

#[test]
fn a_held_directory_s_lookup_refuses_a_bind_mount_of_a_sibling_at_the_name() {
    use std::process::Command;
    const ID: &str = "store::publish_tests::\
        a_held_directory_s_lookup_refuses_a_bind_mount_of_a_sibling_at_the_name";
    let _processes = super::fixture::processes();
    if !in_a_mount_namespace(ID) {
        return;
    }
    let case = Case::new();
    let (corpus, old) = (case.root.join("corpus"), case.root.join("corpus.old"));
    for directory in [&corpus, &old] {
        fs::create_dir(directory).expect("a directory of the root");
    }
    fs::write(old.join("kept"), b"kept").expect("a file of the sibling");
    let bound = Command::new("mount")
        .arg("--bind")
        .args([&old, &corpus])
        .status();
    assert!(
        bound.is_ok_and(|status| status.success()),
        "premise: the sibling binds at the name"
    );
    let held = super::HeldDir::open(&case.root).expect("the root opens");
    let found = held.directory(&name("corpus")).map(|found| found.is_some());
    let unmounted = Command::new("umount").arg(&corpus).status();
    assert!(
        unmounted.is_ok_and(|status| status.success()),
        "premise: the bind unmounts"
    );
    assert_eq!(
        found.map_err(|error| error.raw_os_error()),
        Err(Some(libc::EXDEV)),
        "the lookup of a name that a bind mount of `corpus.old` covers"
    );
    println!("body ran {ID}");
}

#[test]
fn a_name_s_status_is_read_across_no_mount_point() {
    use std::process::Command;
    const ID: &str = "store::publish_tests::a_name_s_status_is_read_across_no_mount_point";
    let _processes = super::fixture::processes();
    if !in_a_mount_namespace(ID) {
        return;
    }
    let case = Case::new();
    let (covered, source) = (case.root.join("covered"), case.root.join("source"));
    for file in [&covered, &source] {
        fs::write(file, b"file").expect("a file of the directory");
    }
    let bound = Command::new("mount")
        .arg("--bind")
        .args([&source, &covered])
        .status();
    assert!(
        bound.is_ok_and(|status| status.success()),
        "premise: a file binds at the name"
    );
    let dir = fs::File::open(&case.root).expect("the directory opens");
    let read = (
        sys::identity(&dir, c"covered").map_err(|error| error.raw_os_error()),
        sys::regular(&dir, c"covered").map_err(|error| error.raw_os_error()),
        sys::regular(&dir, c"source").map_err(|error| error.raw_os_error()),
    );
    let present = (
        sys::present(&dir, c"covered").map_err(|error| error.raw_os_error()),
        sys::present(&dir, c"absent").map_err(|error| error.raw_os_error()),
    );
    let unmounted = Command::new("umount").arg(&covered).status();
    assert!(
        unmounted.is_ok_and(|status| status.success()),
        "premise: the bind unmounts"
    );
    assert!(
        matches!(
            read,
            (Err(Some(libc::EXDEV)), Err(Some(libc::EXDEV)), Ok(true))
        ),
        "the identity and the type of a name a bind mount covers, and the type of a file: \
         {read:?}"
    );
    assert_eq!(
        present,
        (Err(Some(libc::EXDEV)), Ok(None)),
        "the optional identity of a name a bind mount covers, and of a vacant name"
    );
    println!("body ran {ID}");
}

#[test]
fn a_tree_removal_opens_no_more_descriptors_than_its_levels_and_its_parent() {
    use std::os::fd::AsRawFd;
    const ID: &str = "store::publish_tests::\
        a_tree_removal_opens_no_more_descriptors_than_its_levels_and_its_parent";
    let _processes = super::fixture::processes();
    if !super::fixture::enters_alone(ID, std::time::Duration::from_secs(60)) {
        return;
    }
    let case = Case::new();
    let tree = case.root.join("tree");
    fs::create_dir_all(tree.join("sub")).expect("the tree is made");
    fs::write(tree.join("sub/file"), b"file").expect("a file of the nested directory");
    let free: Vec<fs::File> = (0..3)
        .map(|_| fs::File::open("/dev/null").expect("premise: a file opens"))
        .collect();
    let third = u64::try_from(free[2].as_raw_fd()).expect("a descriptor number");
    drop(free);
    sys::restrict_descriptor_limit(third + 1).expect("premise: the limit lowers");
    let removal = super::remove_tree(&tree);
    assert_eq!(
        (removal.map_err(|error| error.raw_os_error()), tree.exists()),
        (Ok(()), false),
        "the removal of a tree of two levels with three descriptor numbers free"
    );
}

#[test]
fn a_tree_removal_stops_at_a_mount_and_leaves_what_stands_behind_it() {
    use std::process::Command;
    const ID: &str =
        "store::publish_tests::a_tree_removal_stops_at_a_mount_and_leaves_what_stands_behind_it";
    let _processes = super::fixture::processes();
    if !in_a_mount_namespace(ID) {
        return;
    }
    let case = Case::new();
    let tree = case.root.join("tree");
    let mount = tree.join("sub/mount");
    fs::create_dir_all(&mount).expect("the tree is made");
    fs::write(tree.join("sub/inner"), b"inner").expect("a file beside the mount point");
    let mounted = Command::new("mount")
        .args(["-t", "tmpfs", "none"])
        .arg(&mount)
        .status();
    assert!(
        mounted.is_ok_and(|status| status.success()),
        "premise: a tmpfs mounts in the tree"
    );
    fs::write(mount.join("kept"), b"kept").expect("a file behind the mount");
    let refused = super::remove_tree(&tree);
    let kept = fs::read(mount.join("kept")).ok();
    let unmounted = Command::new("umount").arg(&mount).status();
    assert!(
        unmounted.is_ok_and(|status| status.success()),
        "premise: the tmpfs unmounts"
    );
    assert_eq!(
        refused.map_err(|error| error.raw_os_error()),
        Err(Some(libc::EXDEV))
    );
    assert_eq!(
        kept.as_deref(),
        Some(&b"kept"[..]),
        "the removal crossed the mount"
    );
    super::remove_tree(&tree).expect("the tree is removed once no mount stands in it");
    assert!(!tree.exists());
    println!("body ran {ID}");
}

#[test]
fn a_vacant_name_is_made_in_the_parent_that_was_opened_for_it() {
    use std::os::unix::fs::MetadataExt;
    let case = Case::new();
    let (parent, aside) = (case.root.join("parent"), case.root.join("aside"));
    fs::create_dir(&parent).expect("the parent is made");
    let vacant = super::vacant_entry(&parent.join("new")).expect("a vacant name");
    fs::rename(&parent, &aside).expect("the parent moves aside");
    fs::create_dir(&parent).expect("a plain directory takes the parent's path");
    let made = vacant.create_dir().expect("the name is made");
    let moved = fs::symlink_metadata(aside.join("new")).expect("the moved parent holds the name");
    assert_eq!(made.identity(), (moved.dev(), moved.ino()));
    assert!(
        snapshot(&parent).is_empty(),
        "the creation went to the directory that took the parent's path"
    );
}

fn returned(pipe: &Path, call: impl FnOnce() -> std::io::Result<()> + Send + 'static) -> bool {
    use std::os::unix::fs::OpenOptionsExt;
    let (done, result) = std::sync::mpsc::channel();
    let caller = std::thread::spawn(move || {
        let _ = done.send(call());
    });
    let prompt = result.recv_timeout(std::time::Duration::from_secs(10));
    let writer = fs::OpenOptions::new()
        .write(true)
        .custom_flags(libc::O_NONBLOCK)
        .open(pipe);
    caller.join().expect("the call's thread ends");
    drop(writer);
    prompt
        .is_ok_and(|result| result.is_err_and(|error| error.raw_os_error() == Some(libc::ENOTDIR)))
}

#[test]
fn a_removal_and_a_parent_s_sync_return_enotdir_for_a_fifo_at_the_parent_s_name() {
    let case = Case::new();
    let root = fs::File::open(&case.root).expect("the case's root opens");
    sys::mkfifo(&root, c"pipe").expect("a FIFO at the parent's name");
    let pipe = case.root.join("pipe");
    let inside = pipe.join("tree");
    assert!(
        returned(&pipe, move || super::remove_tree(&inside)),
        "the removal waited on the FIFO at its parent's name or returned another result"
    );
    let inside = pipe.join("entry");
    assert!(
        returned(&pipe, move || super::sync_parent(&inside)),
        "the sync waited on the FIFO at the parent's name or returned another result"
    );
}

#[test]
fn a_tree_removal_reads_no_entry_of_its_path_s_parent() {
    let case = Case::new();
    let parent = case.root.join("parent");
    fs::create_dir_all(parent.join("tree/sub")).expect("the tree is made");
    fs::write(parent.join("tree/file"), b"file").expect("a file in the tree");
    let mode = |mode| fs::set_permissions(&parent, fs::Permissions::from_mode(mode));
    mode(0o300).expect("the parent loses its read permission");
    let removal = super::remove_tree(&parent.join("tree"));
    mode(0o700).expect("the parent's permissions return");
    assert_eq!(
        (
            removal.map_err(|error| error.raw_os_error()),
            parent.join("tree").exists()
        ),
        (Ok(()), false),
        "the removal's result beneath a parent of mode 0300, and whether the tree stands"
    );
}

#[test]
fn a_tree_removal_follows_no_symlink_in_its_parent_s_path() {
    let case = Case::new();
    let (real, link) = (case.root.join("real"), case.root.join("link"));
    std::os::unix::fs::symlink(&real, &link).expect("a link to a directory");
    for tree in ["tree", "below/tree"] {
        fs::create_dir_all(real.join(tree)).expect("the tree is made");
        fs::write(real.join(tree).join("file"), b"file").expect("a file in the tree");
        let removal = super::remove_tree(&link.join(tree));
        assert_eq!(
            (
                removal.map_err(|error| error.raw_os_error()),
                fs::read(real.join(tree).join("file")).ok().as_deref()
            ),
            (Err(Some(libc::ELOOP)), Some(&b"file"[..])),
            "the removal's result through a symlink above {tree}, and the file behind the link"
        );
    }
}

#[test]
fn a_tree_removal_holds_no_list_of_a_directory_s_entries() {
    const ID: &str = "store::publish_tests::a_tree_removal_holds_no_list_of_a_directory_s_entries";
    const ENTRIES: usize = 40_000;
    let _processes = super::fixture::processes();
    if !super::fixture::enters_alone(ID, std::time::Duration::from_secs(120)) {
        return;
    }
    let case = Case::new();
    let tree = case.root.join("tree");
    fs::create_dir(&tree).expect("the tree is made");
    let long = "n".repeat(200);
    for number in 0..ENTRIES {
        fs::File::create(tree.join(format!("{long}{number}"))).expect("an entry is made");
    }
    let before = sys::tests::peak_resident();
    super::remove_tree(&tree).expect("the tree is removed");
    let grown = sys::tests::peak_resident() - before;
    assert!(!tree.exists(), "the tree stands");
    assert!(
        grown < 2048,
        "the peak resident set grew {grown} KiB during the removal of {ENTRIES} entries, whose \
         names hold over 8192 KiB"
    );
}

#[test]
fn a_tree_removal_leaves_a_file_that_takes_its_directory_s_name() {
    const ID: &str =
        "store::publish_tests::a_tree_removal_leaves_a_file_that_takes_its_directory_s_name";
    let _processes = super::fixture::processes();
    if !super::fixture::enters_alone(ID, std::time::Duration::from_secs(60)) {
        return;
    }
    let case = Case::new();
    let (tree, aside) = (case.root.join("tree"), case.root.join("aside"));
    fs::create_dir(&tree).expect("the tree is made");
    let (told, swaps) = std::sync::mpsc::channel();
    let (from, to) = (tree.clone(), aside);
    let mut first = true;
    sys::tests::reported(libc::SYS_statx, move |_| {
        if std::mem::take(&mut first) {
            let swapped = fs::rename(&from, &to).and_then(|()| fs::write(&from, b"kept"));
            let _ = told.send(swapped.is_ok());
        }
    });
    let removal = super::remove_tree(&tree);
    assert_eq!(
        swaps.try_recv().ok(),
        Some(true),
        "premise: a file takes the name at the removal's read of the directory's type"
    );
    assert_eq!(
        (
            removal.map_err(|error| error.raw_os_error()),
            fs::read(&tree).ok().as_deref()
        ),
        (Err(Some(libc::ENOTDIR)), Some(&b"kept"[..])),
        "the removal's result, and the file that took its directory's name"
    );
}

#[test]
fn a_tree_removal_leaves_a_directory_that_takes_its_directory_s_name() {
    const ID: &str =
        "store::publish_tests::a_tree_removal_leaves_a_directory_that_takes_its_directory_s_name";
    let _processes = super::fixture::processes();
    if !super::fixture::enters_alone(ID, std::time::Duration::from_secs(60)) {
        return;
    }
    let case = Case::new();
    let (tree, aside) = (case.root.join("tree"), case.root.join("aside"));
    fs::create_dir(&tree).expect("the tree is made");
    fs::write(tree.join("ours"), b"ours").expect("a file of the tree");
    let (told, swaps) = std::sync::mpsc::channel();
    let (from, to) = (tree.clone(), aside.clone());
    let mut first = true;
    sys::tests::reported(libc::SYS_statx, move |_| {
        if std::mem::take(&mut first) {
            let swapped = fs::rename(&from, &to)
                .and_then(|()| fs::create_dir(&from))
                .and_then(|()| fs::write(from.join("theirs"), b"theirs"));
            let _ = told.send(swapped.is_ok());
        }
    });
    let removal = super::remove_tree(&tree);
    assert_eq!(
        swaps.try_recv().ok(),
        Some(true),
        "premise: a directory takes the name at the removal's read of the directory's type"
    );
    assert_eq!(
        (
            removal.map_err(|error| (error.kind(), error.raw_os_error())),
            fs::read(tree.join("theirs")).ok().as_deref(),
            fs::read(aside.join("ours")).ok().as_deref(),
        ),
        (
            Err((std::io::ErrorKind::Other, None)),
            Some(&b"theirs"[..]),
            Some(&b"ours"[..])
        ),
        "the removal's result, the directory that took the name, and the tree that moved aside"
    );
}

#[test]
fn a_tree_removal_leaves_a_file_that_takes_its_symlink_s_name() {
    const ID: &str =
        "store::publish_tests::a_tree_removal_leaves_a_file_that_takes_its_symlink_s_name";
    let _processes = super::fixture::processes();
    if !super::fixture::enters_alone(ID, std::time::Duration::from_secs(60)) {
        return;
    }
    let case = Case::new();
    let (link, aside) = (case.root.join("link"), case.root.join("aside"));
    std::os::unix::fs::symlink(case.root.join("absent"), &link).expect("a link at the path");
    let (told, swaps) = std::sync::mpsc::channel();
    let (from, to) = (link.clone(), aside);
    let mut first = true;
    sys::tests::reported(libc::SYS_statx, move |_| {
        if std::mem::take(&mut first) {
            let swapped = fs::rename(&from, &to).and_then(|()| fs::write(&from, b"kept"));
            let _ = told.send(swapped.is_ok());
        }
    });
    let removal = super::remove_tree(&link);
    assert_eq!(
        swaps.try_recv().ok(),
        Some(true),
        "premise: a file takes the name at the removal's read of the link's type"
    );
    assert_eq!(
        (
            removal.map_err(|error| (error.kind(), error.raw_os_error())),
            fs::read(&link).ok().as_deref()
        ),
        (Err((std::io::ErrorKind::Other, None)), Some(&b"kept"[..])),
        "the removal's result, and the file that took its symlink's name"
    );
}

#[test]
fn a_tree_removal_leaves_a_directory_that_takes_the_name_of_the_one_it_emptied() {
    const ID: &str = "store::publish_tests::\
        a_tree_removal_leaves_a_directory_that_takes_the_name_of_the_one_it_emptied";
    let _processes = super::fixture::processes();
    if !super::fixture::enters_alone(ID, std::time::Duration::from_secs(60)) {
        return;
    }
    let case = Case::new();
    let (tree, aside) = (case.root.join("tree"), case.root.join("aside"));
    fs::create_dir(&tree).expect("the tree is made");
    fs::write(tree.join("file"), b"file").expect("a file in the tree");
    let (told, swaps) = std::sync::mpsc::channel();
    let (from, to) = (tree.clone(), aside);
    let mut listings = 0;
    sys::tests::reported(libc::SYS_getdents64, move |_| {
        listings += 1;
        if listings == 2 {
            let swapped = fs::rename(&from, &to).and_then(|()| fs::create_dir(&from));
            let _ = told.send(swapped.is_ok());
        }
    });
    let removal = super::remove_tree(&tree);
    assert_eq!(
        swaps.try_recv().ok(),
        Some(true),
        "premise: a directory takes the name at the listing call that ends the tree's listing"
    );
    assert_eq!(
        (removal.is_err(), tree.is_dir()),
        (true, true),
        "whether the removal failed, and the directory that took the emptied one's name"
    );
}

#[test]
fn libtest_arguments_select_a_case_alone_only_in_its_child_s_form() {
    let arguments = |list: &[&str]| list.iter().map(|&word| word.to_owned()).collect::<Vec<_>>();
    let selects = |list: &[&str]| super::fixture::selects_alone("case", &arguments(list));
    assert!(selects(&[
        "--exact",
        "case",
        "--test-threads=1",
        "--nocapture"
    ]));
    assert!(selects(&[
        "case",
        "--exact",
        "--test-threads=1",
        "--include-ignored"
    ]));
    let legs: [(&str, &[&str]); 7] = [
        (
            "a run of every case that matches",
            &["case", "--test-threads=1"],
        ),
        ("cases on several threads", &["--exact", "case"]),
        (
            "two named cases",
            &["--exact", "case", "other", "--test-threads=1"],
        ),
        (
            "the case named twice",
            &["--exact", "case", "case", "--test-threads=1"],
        ),
        (
            "an option whose value is the case's name",
            &["--exact", "--test-threads=1", "--skip", "case"],
        ),
        (
            "an option with a value beside the case",
            &["--exact", "case", "--test-threads=1", "--logfile", "log"],
        ),
        (
            "the options in a value's place",
            &["--skip", "--exact", "--logfile", "--test-threads=1", "case"],
        ),
    ];
    for (leg, list) in legs {
        assert!(!selects(list), "{leg}");
    }
}

#[test]
fn a_marker_inherited_by_a_run_of_other_arguments_mounts_in_no_caller_s_namespace() {
    use std::process::{Command, Stdio};
    const MOUNT: &str =
        "store::publish_tests::a_tree_removal_stops_at_a_mount_and_leaves_what_stands_behind_it";
    let _processes = super::fixture::processes();
    let exe = std::env::current_exe().expect("the test executable has a path");
    let output = Command::new(exe)
        .args([MOUNT, "--test-threads=1", "--nocapture"])
        .env("CAMPAIGN_STORE_MOUNT_CASE", MOUNT)
        .stdin(Stdio::null())
        .output()
        .expect("premise: the test executable starts");
    let (out, err) = (
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr),
    );
    assert!(
        output.status.success()
            && out.contains("test result: ok. 1 passed;")
            && !err.contains("premise: a tmpfs mounts in the tree"),
        "the case's body ran in the process that inherited its marker: {output:?}"
    );
}

fn namespace_made(probe: &std::io::Result<std::process::Output>) -> Result<bool, String> {
    let output = probe
        .as_ref()
        .map_err(|error| format!("it did not start: {error}"))?;
    match output.status.code() {
        Some(0) => Ok(true),
        Some(1) => Ok(false),
        other => Err(format!(
            "it ended with {other:?}, which `unshare` gives for no refusal"
        )),
    }
}

#[test]
fn a_namespace_probe_reads_as_refused_only_at_unshare_s_own_failure() {
    use std::os::unix::process::ExitStatusExt;
    let ended = |code: i32| {
        Ok(std::process::Output {
            status: std::process::ExitStatus::from_raw(code * 256),
            stdout: Vec::new(),
            stderr: Vec::new(),
        })
    };
    assert_eq!(namespace_made(&ended(0)), Ok(true));
    assert_eq!(namespace_made(&ended(1)), Ok(false));
    let killed = Ok(std::process::Output {
        status: std::process::ExitStatus::from_raw(libc::SIGKILL),
        stdout: Vec::new(),
        stderr: Vec::new(),
    });
    let broken = [
        ("the bound's end", ended(124)),
        ("a bound that failed", ended(125)),
        ("a program that cannot run", ended(126)),
        ("a missing program", ended(127)),
        ("the bound's kill", ended(137)),
        ("a signal", killed),
        (
            "a probe that did not start",
            Err(std::io::ErrorKind::NotFound.into()),
        ),
    ];
    for (leg, probe) in broken {
        assert!(namespace_made(&probe).is_err(), "{leg}");
    }
}

#[test]
fn a_held_removal_empties_the_directory_it_read_and_unnames_an_empty_one_alone() {
    let case = Case::new();
    let held = super::HeldDir::open(&case.root).expect("the root opens");
    let (old, aside) = (case.root.join("old"), case.root.join("aside"));
    let make = |path: &Path, file: Option<&str>| {
        fs::create_dir(path).expect("a directory of the root");
        if let Some(file) = file {
            fs::write(path.join(file), file).expect("a file of the directory");
        }
    };
    make(&old, Some("kept"));
    let read = held
        .directory(&name("old"))
        .expect("the lookup runs")
        .expect("the directory stands");
    let unnamed = held.remove_empty(&name("old"), &read);
    assert_eq!(
        (
            unnamed.map_err(|error| error.raw_os_error()),
            old.join("kept").exists()
        ),
        (Err(Some(libc::ENOTEMPTY)), true),
        "the removal of a directory that holds a file, and that file"
    );
    fs::rename(&old, &aside).expect("the directory moves away");
    for file in [Some("theirs"), None] {
        make(&old, file);
        let emptied = held.empty_dir(&name("old"), &read);
        let unnamed = held.remove_empty(&name("old"), &read);
        assert_eq!(
            (
                emptied.map_err(|error| error.kind()),
                unnamed.map_err(|error| error.kind()),
                old.exists(),
                file.is_none_or(|file| old.join(file).exists()),
                aside.join("kept").exists(),
            ),
            (
                Err(std::io::ErrorKind::Other),
                Err(std::io::ErrorKind::Other),
                true,
                true,
                true
            ),
            "{file:?}: the emptying and the removal where another directory holds the name, \
             that directory, its file and the file of the directory that moved away"
        );
        fs::remove_dir_all(&old).expect("the other directory goes");
    }
    fs::rename(&aside, &old).expect("the directory moves back");
    let walked = held
        .empty_dir(&name("old"), &read)
        .expect("the directory is emptied");
    assert!(
        walked && old.exists() && !old.join("kept").exists(),
        "the emptied directory keeps its name"
    );
    held.remove_empty(&name("old"), &read)
        .expect("the empty directory is removed");
    assert!(!old.exists(), "the directory's name");
    let vacant = (
        held.empty_dir(&name("old"), &read)
            .map_err(|error| error.kind()),
        held.remove_empty(&name("old"), &read)
            .map_err(|error| error.kind()),
    );
    assert_eq!(
        vacant,
        (Ok(false), Ok(())),
        "the emptying and the removal of a vacant name: no walk, and no error"
    );
}

#[test]
fn a_held_emptying_reads_its_name_again_only_where_its_listing_ends_as_absent() {
    use std::sync::Arc;
    use std::sync::atomic::{AtomicU8, Ordering};
    const ID: &str = "store::publish_tests::\
        a_held_emptying_reads_its_name_again_only_where_its_listing_ends_as_absent";
    const KERNEL: u8 = 0;
    const REFUSED: u8 = 1;
    const ASIDE: u8 = 2;
    const MOVED: u8 = 3;
    const REMOVED: u8 = 4;
    let _processes = super::fixture::processes();
    if !super::fixture::enters_alone(ID, std::time::Duration::from_secs(60)) {
        return;
    }
    let case = Case::new();
    let held = super::HeldDir::open(&case.root).expect("the root opens");
    let (old, aside) = (case.root.join("old"), case.root.join("aside"));
    fs::create_dir(&old).expect("a directory of the root");
    fs::write(old.join("kept"), b"kept").expect("a file of the directory");
    let read = held
        .directory(&name("old"))
        .expect("the lookup runs")
        .expect("the directory stands");
    let listing = Arc::new(AtomicU8::new(KERNEL));
    let (answer, from, to) = (Arc::clone(&listing), old.clone(), aside.clone());
    let absent = -i64::from(libc::ENOENT);
    sys::tests::answered(libc::SYS_getdents64, move |_| {
        let answer = answer.load(Ordering::SeqCst);
        if answer == ASIDE || answer == MOVED {
            fs::rename(&from, &to).ok();
        } else if answer == REMOVED {
            fs::remove_dir(&from).ok();
        }
        (answer == REFUSED || answer == ASIDE).then_some(absent)
    });
    let emptying = |answer: u8| {
        listing.store(answer, Ordering::SeqCst);
        let walked = held.empty_dir(&name("old"), &read);
        listing.store(KERNEL, Ordering::SeqCst);
        walked.map_err(|error| error.kind())
    };
    assert_eq!(
        (emptying(REFUSED), old.join("kept").exists()),
        (Err(std::io::ErrorKind::Other), true),
        "the emptying whose listing is answered with ENOENT while the name gives the \
         directory, and the directory's file"
    );
    assert_eq!(
        (emptying(ASIDE), old.exists(), aside.join("kept").exists()),
        (Ok(false), false, true),
        "the emptying of a directory that leaves its name between its open and a listing \
         answered with ENOENT, the name, and the file of the directory that moved away"
    );
    fs::rename(&aside, &old).expect("the directory moves back");
    assert_eq!(
        (
            emptying(MOVED),
            old.exists(),
            aside.exists(),
            aside.join("kept").exists()
        ),
        (Ok(true), false, true, false),
        "the emptying of a directory that leaves its name between its open and a listing \
         that reaches its end: a walk, with no later read of the name, the name, the \
         directory that moved away and its file"
    );
    fs::rename(&aside, &old).expect("the emptied directory moves back");
    assert_eq!(
        (emptying(REMOVED), old.exists()),
        (Ok(false), false),
        "the emptying of a directory that is removed between its open and its listing, \
         and the directory's name"
    );
}

#[test]
fn a_held_read_refuses_a_file_whose_length_changes_behind_its_open() {
    let case = Case::new();
    let held = super::HeldDir::open(&case.root).expect("the directory opens");
    let record = case.root.join("record");
    let mut read = Vec::new();
    for changed in ["merged 7\n", "merged 7\noriginal 9\nkept 7\n"] {
        fs::write(&record, b"merged 7\noriginal 9\n").expect("the record is written");
        let written = record.clone();
        let bytes = observed(
            move |step| {
                if step == Step::Read {
                    fs::write(&written, changed).expect("the record changes");
                }
            },
            || held.read(&name("record"), 64),
        );
        read.push(bytes.map_err(|refused| match refused {
            super::Unreadable::Io(error) => Some(error.kind()),
            _ => None,
        }));
    }
    let refused = Err(Some(std::io::ErrorKind::InvalidData));
    assert_eq!(
        read,
        [refused.clone(), refused],
        "the reads of a record cut to its first line, and of one that grew by a line, each \
         behind the read's open"
    );
    let whole = held.read(&name("record"), 64);
    assert_eq!(
        whole.ok().flatten().as_deref(),
        Some(b"merged 7\noriginal 9\nkept 7\n".as_slice()),
        "the read of a record that keeps its length"
    );
}

#[test]
fn a_held_replacement_leaves_the_entry_whose_name_ends_in_tmp() {
    let case = Case::new();
    let held = super::HeldDir::open(&case.root).expect("the directory opens");
    let name = name("record");
    fs::write(case.root.join("record.tmp"), b"theirs").expect("an entry beside the record");
    held.replace(&name, b"first")
        .expect("the record is written");
    held.replace(&name, b"second")
        .expect("the record is replaced");
    let read = |name: &str| fs::read(case.root.join(name)).ok();
    assert_eq!(
        (read("record"), read("record.tmp"), read(".record.tmp")),
        (Some(b"second".to_vec()), Some(b"theirs".to_vec()), None),
        "the record, the entry `record.tmp` beside it, and the staged name"
    );
    fs::write(case.root.join(".record.tmp"), b"cut").expect("a staged file a cut left");
    held.clear_staged(&name)
        .expect("the staged file is removed");
    assert_eq!(
        (read("record.tmp"), read(".record.tmp")),
        (Some(b"theirs".to_vec()), None)
    );
}

#[test]
fn a_held_replacement_fails_where_another_file_takes_the_staged_name_ahead_of_its_rename() {
    use std::os::unix::fs::MetadataExt;
    let case = Case::new();
    let held = super::HeldDir::open(&case.root).expect("the directory opens");
    let name = name("record");
    let staged = case.root.join(".record.tmp");
    let theirs = Rc::new(RefCell::new(None));
    let put = Rc::clone(&theirs);
    let (replaced, reached) = super::fixture::traced(
        move |step| {
            if step == Step::Rename {
                fs::remove_file(&staged).expect("premise: the staged file stands");
                fs::write(&staged, b"hers").expect("another file at the staged name");
                let file = fs::metadata(&staged).expect("the other file's status");
                *put.borrow_mut() = Some((file.dev(), file.ino()));
            }
        },
        || held.replace(&name, b"ours"),
    );
    let refused = replaced.expect_err("a file the call did not write is published as its record");
    let published = fs::metadata(case.root.join("record"))
        .ok()
        .map(|file| (file.dev(), file.ino()));
    assert_eq!(
        (
            refused.kind(),
            refused.to_string(),
            fs::read(case.root.join("record")).ok(),
            published.is_some() && published == *theirs.borrow(),
            case.root.join(".record.tmp").exists(),
            reached
        ),
        (
            std::io::ErrorKind::InvalidData,
            "another file took the staged name ahead of its rename".to_owned(),
            Some(b"hers".to_vec()),
            true,
            false,
            vec![Step::Sync, Step::Rename, Step::Check]
        ),
        "the refusal, the entry the rename published, by its bytes, which are as many as the \
         call's, and by its inode, the staged name, and the steps of the call, which end at \
         the check with no sync of the directory"
    );
}

#[test]
fn a_held_replacement_that_fails_leaves_both_names_as_its_failed_step_found_them() {
    let case = Case::new();
    let held = super::HeldDir::open(&case.root).expect("the directory opens");
    let name = name("record");
    let read = |entry: &str| fs::read(case.root.join(entry)).ok();
    fs::write(case.root.join("record"), b"first").expect("a record that stands");
    fs::create_dir(case.root.join(".record.tmp")).expect("a directory at the staged name");
    let refused = held
        .replace(&name, b"second")
        .expect_err("a directory at the staged name is removed");
    assert_eq!(
        (
            refused.raw_os_error(),
            read("record"),
            case.root.join(".record.tmp").is_dir()
        ),
        (Some(libc::EISDIR), Some(b"first".to_vec()), true),
        "a failed removal of the entry at the staged name: its error, the record as it \
         stood, and the directory at the staged name"
    );
    fs::remove_dir(case.root.join(".record.tmp")).expect("the directory leaves");
    let (whole, reached) = scripted(None, || held.replace(&name, b"second"));
    whole
        .expect("the replacement returns")
        .expect("a replacement");
    let steps = [Step::Sync, Step::Rename, Step::Check, Step::Sync];
    assert_eq!(
        (reached.as_slice(), read("record"), read(".record.tmp")),
        (steps.as_slice(), Some(b"second".to_vec()), None),
        "the steps of a whole replacement, the record and the staged name behind it"
    );
    let rows: [&[u8]; 4] = [b"the first row", b"the second", b"a third", b"fourth"];
    for (at, step) in steps.into_iter().enumerate() {
        fs::write(case.root.join("record"), b"first").expect("a record that stands");
        if at == 0 {
            fs::hard_link(case.root.join("record"), case.root.join(".record.tmp"))
                .expect("a link of the standing record at the staged name");
        }
        let fault = Some((at, Outcome::Errno(libc::EIO)));
        let (failed, reached) = scripted(fault, || held.replace(&name, rows[at]));
        let failed = failed
            .expect("the replacement returns")
            .expect_err("a replacement whose step fails completes");
        let published = at >= 2;
        let (record, staged): (&[u8], Option<&[u8]>) = match published {
            true => (rows[at], None),
            false => (b"first", Some(rows[at])),
        };
        assert_eq!(
            (
                failed.raw_os_error(),
                read("record"),
                read(".record.tmp"),
                reached.as_slice()
            ),
            (
                Some(libc::EIO),
                Some(record.to_vec()),
                staged.map(<[u8]>::to_vec),
                &steps[..=at]
            ),
            "{step:?} at step {at}: the error, the record, the staged name, and the steps the \
             call reached, which end at the failed one; the first row finds a link of the \
             record at the staged name, and each row writes other bytes, fewer than the last"
        );
    }
}

#[test]
fn a_held_directory_s_lookup_reads_an_entry_by_type_and_holds_the_directory_it_found() {
    use std::os::unix::fs::MetadataExt;
    let case = Case::new();
    let held = super::HeldDir::open(&case.root).expect("the directory opens");
    assert!(held.directory(&name("absent")).expect("no entry").is_none());
    fs::write(case.root.join("file"), b"file").expect("a file");
    std::os::unix::fs::symlink(&case.state, case.root.join("link")).expect("a symlink");
    for other in ["file", "link"] {
        let refused = held
            .directory(&name(other))
            .expect_err("another type reads as a directory");
        assert_eq!(
            refused.kind(),
            std::io::ErrorKind::InvalidData,
            "{other}: {refused}"
        );
    }
    fs::create_dir(case.root.join("first")).expect("a directory");
    fs::write(case.root.join("first/kept"), b"kept").expect("a file in it");
    let found = held
        .directory(&name("first"))
        .expect("the lookup")
        .expect("a directory");
    let first = fs::metadata(case.root.join("first")).expect("its status");
    assert_eq!(found.identity(), (first.dev(), first.ino()));
    fs::rename(case.root.join("first"), case.root.join("aside")).expect("it moves aside");
    fs::create_dir(case.root.join("first")).expect("another directory takes the name");
    fs::write(case.root.join("first/theirs"), b"theirs").expect("a file in it");
    let refused = held.remove_dir(&name("first"), &found);
    assert_eq!(
        (
            refused.map_err(|error| error.kind()),
            fs::read(case.root.join("first/theirs")).ok(),
            fs::read(case.root.join("aside/kept")).ok(),
        ),
        (
            Err(std::io::ErrorKind::Other),
            Some(b"theirs".to_vec()),
            Some(b"kept".to_vec())
        ),
        "the removal's result, the directory that took the name, and the directory read"
    );
    held.remove_dir(&name("aside"), &found)
        .expect("the directory read is removed by its name");
    assert!(!case.root.join("aside").exists());
}

fn linked(case: &Case) -> (super::HeldDir, PathBuf) {
    let (dir, outside) = (case.root.join("dir"), case.root.join("outside"));
    for made in [&dir, &outside, &outside.join("tree"), &dir.join("sub")] {
        fs::create_dir(made).expect("a directory of the case");
    }
    fs::write(outside.join("file"), b"theirs\n").expect("a file outside");
    fs::write(outside.join("tree/leaf"), b"leaf").expect("a file of the tree outside");
    fs::write(dir.join("file"), b"ours").expect("a file of the held directory");
    std::os::unix::fs::symlink(&outside, dir.join("link")).expect("a link to the directory");
    std::os::unix::fs::symlink(outside.join("file"), dir.join("list")).expect("a link to the file");
    let held = super::HeldDir::open(&dir).expect("the directory opens");
    (held, outside)
}

#[test]
fn a_held_directory_s_calls_act_on_a_link_at_a_name_and_leave_what_it_names() {
    use std::ffi::OsStr;
    let case = Case::new();
    let (held, outside) = linked(&case);
    let before = snapshot(&outside);
    let code = |error: std::io::Error| error.raw_os_error();
    assert_eq!(
        held.subdirectory(OsStr::new("link"))
            .map(drop)
            .map_err(code),
        Err(Some(libc::ENOTDIR)),
        "the open of a link to a directory as a subdirectory"
    );
    assert_eq!(
        held.regular(OsStr::new("list"))
            .map_err(|error| error.kind()),
        Err(std::io::ErrorKind::InvalidData),
        "the type of a link to a regular file"
    );
    assert!(
        matches!(
            held.opened(OsStr::new("list")),
            Err(super::Unreadable::Symlink)
        ),
        "the open of a link to a regular file"
    );
    assert_eq!(
        (
            held.subdirectory(OsStr::new("file"))
                .map(drop)
                .map_err(code),
            held.unlink(OsStr::new("sub")).map_err(code),
            held.regular(OsStr::new("sub"))
                .map_err(|error| error.kind()),
        ),
        (
            Err(Some(libc::ENOTDIR)),
            Err(Some(libc::EISDIR)),
            Err(std::io::ErrorKind::InvalidData)
        ),
        "a regular file opened as a subdirectory, and a directory unlinked and read as a \
         regular file"
    );
    let list = name("list");
    assert_eq!(
        (
            trim_of(&held, &list).map_err(code),
            append_to(&held, &list, b"ours\n").map_err(code)
        ),
        (Err(Some(libc::ELOOP)), Err(Some(libc::ELOOP))),
        "the trim and the append of a list whose name holds a link"
    );
    let within = held
        .subdirectory(OsStr::new("sub"))
        .expect("the open of a directory")
        .expect("the directory stands");
    assert_eq!(
        held.holds(OsStr::new("link"), &within).ok(),
        Some(false),
        "a link read as the directory `sub`"
    );
    assert_eq!(
        held.make_dir(&name("link"))
            .map(drop)
            .map_err(|error| error.kind()),
        Err(std::io::ErrorKind::AlreadyExists),
        "a directory made at a link's name"
    );
    assert_eq!(snapshot(&outside), before, "the directory the links name");
    held.remove_tree(&name("link"))
        .expect("the tree removal of a link");
    held.unlink(OsStr::new("list"))
        .expect("the unlink of a link");
    let mut left = held.names().expect("the listing");
    left.sort();
    assert_eq!(left, ["file", "sub"], "the names behind both removals");
    assert_eq!(snapshot(&outside), before, "the directory the links named");
}

#[test]
fn a_held_directory_s_calls_take_one_entry_name_of_any_bytes() {
    use std::ffi::{OsStr, OsString};
    use std::os::unix::ffi::{OsStrExt, OsStringExt};
    let case = Case::new();
    let (held, outside) = linked(&case);
    let odd = OsString::from_vec(b"odd-\xff name".to_vec());
    fs::write(case.root.join("dir").join(&odd), b"odd").expect("a file of no UTF-8 name");
    let mut listed = held.names().expect("the listing");
    listed.sort();
    let expected = ["file", "link", "list"].map(OsString::from);
    let expected = expected.into_iter().chain([odd.clone(), "sub".into()]);
    assert_eq!(
        listed,
        expected.collect::<Vec<_>>(),
        "every entry but `.` and `..`"
    );
    assert_eq!(held.regular(&odd).ok(), Some(true), "the odd name's type");
    let opened = held.opened(&odd).expect("the odd name opens");
    assert_eq!(opened.map(|opened| opened.len()), Some(3));
    held.unlink(&odd).expect("the odd name is unlinked");
    assert_eq!(held.regular(&odd).ok(), Some(false), "the name is vacant");
    assert!(held.opened(&odd).expect("a vacant name").is_none());
    held.unlink(&odd).expect("a vacant name counts as removed");
    let absent = held.subdirectory(OsStr::new("absent"));
    assert!(absent.expect("a vacant name").is_none());
    let before = (snapshot(&case.root.join("dir")), snapshot(&outside));
    let refused = Err(std::io::ErrorKind::InvalidInput);
    for name in ["", ".", "..", "sub/..", "../outside", "/", "link/file"]
        .map(OsStr::new)
        .into_iter()
        .chain([OsStr::from_bytes(b"fi\0le")])
    {
        let kind = |error: std::io::Error| error.kind();
        let opened = match held.opened(name) {
            Err(super::Unreadable::Io(error)) => Err(error.kind()),
            other => Ok(other.is_ok()),
        };
        assert_eq!(
            (
                held.subdirectory(name).map(drop).map_err(kind),
                held.regular(name).map(drop).map_err(kind),
                opened.map(drop),
                held.unlink(name).map_err(kind),
                held.holds(name, &held).map(drop).map_err(kind),
            ),
            (refused, refused, refused, refused, refused),
            "{name:?}"
        );
    }
    let after = (snapshot(&case.root.join("dir")), snapshot(&outside));
    assert_eq!(after, before, "the held directory and the one outside");
}

#[test]
fn a_held_subdirectory_reaches_its_directory_whatever_takes_its_name() {
    use std::ffi::OsStr;
    let case = Case::new();
    let (held, outside) = linked(&case);
    let (sub, aside) = (case.root.join("dir/sub"), case.root.join("dir/aside"));
    fs::write(sub.join("file"), b"ours").expect("a file of the subdirectory");
    let within = held
        .subdirectory(OsStr::new("sub"))
        .expect("the open of a directory")
        .expect("the directory stands");
    assert_eq!(held.holds(OsStr::new("sub"), &within).ok(), Some(true));
    fs::rename(&sub, &aside).expect("the subdirectory moves aside");
    std::os::unix::fs::symlink(&outside, &sub).expect("a link takes its name");
    let before = snapshot(&outside);
    assert_eq!(
        (
            held.holds(OsStr::new("sub"), &within).ok(),
            held.holds(OsStr::new("aside"), &within).ok(),
            held.holds(OsStr::new("absent"), &within).ok(),
        ),
        (Some(false), Some(true), Some(false)),
        "the name a link took, the name the directory moved to, and a vacant name"
    );
    assert_eq!(within.names().expect("its listing"), ["file"]);
    let read = within.opened(OsStr::new("file")).expect("its file opens");
    assert_eq!(read.map(|opened| opened.len()), Some(4));
    within
        .unlink(OsStr::new("file"))
        .expect("its file is unlinked");
    assert!(
        !aside.join("file").exists(),
        "the file of the held directory"
    );
    assert_eq!(snapshot(&outside), before, "the directory the link names");
}

fn trim_of(held: &super::HeldDir, list: &super::Name) -> std::io::Result<()> {
    match held.listed(list)? {
        Some(mut opened) => opened.trim(1 << 20),
        None => Ok(()),
    }
}

fn append_to(held: &super::HeldDir, list: &super::Name, bytes: &[u8]) -> std::io::Result<()> {
    held.list(list)?.append(bytes)
}

#[test]
fn a_held_list_is_trimmed_and_appended_beneath_its_directory() {
    use std::io::Write;
    let case = Case::new();
    let held = super::HeldDir::open(&case.state).expect("the directory opens");
    let (list, path) = (name("list"), case.state.join("list"));
    trim_of(&held, &list).expect("the trim of a vacant name");
    assert!(!path.exists(), "a trim makes no file");
    let (appended, created) = scripted([], || append_to(&held, &list, b"first\n"));
    appended
        .expect("the append returns")
        .expect("the append that creates the list");
    let mode = fs::metadata(&path)
        .expect("the list's status")
        .permissions();
    assert_eq!(mode.mode() & 0o7777, 0o600, "the mode of a created list");
    let mut cut = fs::OpenOptions::new().append(true).open(&path);
    let written = cut.as_mut().map(|cut| cut.write_all(b"a cut rec"));
    assert!(matches!(written, Ok(Ok(()))), "premise: a partial record");
    trim_of(&held, &list).expect("the trim of a partial record");
    assert_eq!(fs::read(&path).ok().as_deref(), Some(b"first\n".as_slice()));
    let (appended, joined) = scripted([], || append_to(&held, &list, b"second\n"));
    appended
        .expect("the append returns")
        .expect("the append to a list that holds a record");
    let syncs = |reached: &[Step]| reached.iter().filter(|step| **step == Step::Sync).count();
    assert_eq!(
        (syncs(&created), syncs(&joined)),
        (2, 1),
        "the syncs of an append to an empty list, which syncs the held directory behind the \
         file, and of an append to a list that holds a record"
    );
    let synced = joined.iter().position(|step| *step == Step::Sync);
    let fault = (synced.expect("the file's sync"), Outcome::Errno(libc::EIO));
    let (failed, _) = scripted([fault], || append_to(&held, &list, b"third\n"));
    assert_eq!(
        failed.map(|failed| failed.map_err(|error| error.raw_os_error())),
        Some(Err(Some(libc::EIO))),
        "an append whose sync fails"
    );
    assert_eq!(
        fs::read(&path).ok().as_deref(),
        Some(b"first\nsecond\n".as_slice()),
        "the list behind two appends and an append that failed"
    );
}

#[test]
fn a_held_directory_makes_and_removes_a_tree_beneath_itself() {
    use std::ffi::OsStr;
    let case = Case::new();
    let held = super::HeldDir::open(&case.state).expect("the directory opens");
    let tree = case.state.join("tree");
    let made = held.make_dir(&name("tree")).expect("the directory is made");
    let mode = fs::metadata(&tree).expect("its status").permissions();
    assert_eq!(mode.mode() & 0o7777, 0o700, "the mode of a made directory");
    assert_eq!(held.holds(OsStr::new("tree"), &made).ok(), Some(true));
    made.replace(&name("leaf"), b"leaf")
        .expect("a file is written through the returned handle");
    made.make_dir(&name("deep"))
        .expect("a directory is made through the returned handle");
    assert_eq!(
        fs::read(tree.join("leaf")).ok().as_deref(),
        Some(&b"leaf"[..])
    );
    assert_eq!(
        held.make_dir(&name("tree"))
            .map(drop)
            .map_err(|error| error.kind()),
        Err(std::io::ErrorKind::AlreadyExists),
        "a directory made at a name that holds one"
    );
    assert!(
        tree.join("deep").is_dir(),
        "the standing directory's entries"
    );
    fs::write(case.state.join("plain"), b"plain").expect("a file beside the tree");
    assert_eq!(
        held.remove_tree(&name("plain"))
            .map_err(|error| error.raw_os_error()),
        Err(Some(libc::ENOTDIR)),
        "the tree removal of a regular file"
    );
    held.remove_tree(&name("tree"))
        .expect("the tree is removed");
    held.remove_tree(&name("tree"))
        .expect("a vacant name counts as removed");
    let left = held.names().expect("the listing");
    assert_eq!(left, ["plain"], "the entries behind the removals");
}

#[test]
fn a_held_type_read_returns_the_error_of_its_status_query() {
    use std::ffi::OsStr;
    let case = Case::new();
    let (held, _) = linked(&case);
    let vacant = held.regular(OsStr::new("absent"));
    assert_eq!(vacant.ok(), Some(false), "a vacant name");
    let (read, reached) = scripted([], || held.regular(OsStr::new("file")));
    assert_eq!(read.map(|read| read.ok()), Some(Some(true)));
    let status = reached.iter().position(|step| *step == Step::Stat);
    let fault = (
        status.expect("the status query"),
        Outcome::Errno(libc::ENOENT),
    );
    let (faulted, _) = scripted([fault], || held.regular(OsStr::new("file")));
    assert_eq!(
        faulted.map(|read| read.map_err(|error| error.raw_os_error())),
        Some(Err(Some(libc::ENOENT))),
        "the type of an entry whose status query reports no entry behind its open"
    );
}
