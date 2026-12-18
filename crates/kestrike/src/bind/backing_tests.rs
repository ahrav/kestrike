//! A stand-in mount table gives a scratch state directory and a stand-in volatile root the mount records of a
//! bind mount, which only a privileged caller can place.

use std::fs;
use std::marker::PhantomData;
use std::os::unix::fs::MetadataExt;
use std::path::Path;

use super::OwnerLock;
use super::authority_tests::{VolatileRoot, detour};
use super::backing::{STAND_IN_MOUNTS, StandInMounts};
use crate::failover::admission::AdmissionError;

/// A directory's device and inode, then the mount ID and the device the stand-in gives it.
type Shown = ((u64, u64), (u64, u64));

/// Dropping `Mounts` clears the calling thread's stand-in mount table.
#[must_use]
struct Mounts(PhantomData<*const ()>);

impl Mounts {
    fn shown(table: String, seen: &[Shown]) -> Self {
        assert!(
            STAND_IN_MOUNTS.with_borrow(Option::is_none),
            "a thread holds one stand-in mount table at a time"
        );
        STAND_IN_MOUNTS.set(Some(StandInMounts {
            table,
            seen: seen.to_vec(),
        }));
        Self(PhantomData)
    }
}

impl Drop for Mounts {
    fn drop(&mut self) {
        let cleared = STAND_IN_MOUNTS.try_with(|mounts| mounts.replace(None));
        drop(cleared);
    }
}

fn shown_as(path: &Path, mount: u64, device: u64) -> Shown {
    let meta = fs::metadata(path).unwrap();
    ((meta.dev(), meta.ino()), (mount, device))
}

fn record(id: u64, root: &str, at: &Path) -> String {
    let at = at.to_str().unwrap();
    assert!(
        !at.contains([' ', '\t', '\n', '\\']),
        "the premise: the mount point needs no escape"
    );
    format!("{id} 1 0:1 {root} {at} rw - tmpfs none rw\n")
}

/// `real_table` returns the calling thread's mount table and the next two IDs above its maximum mount ID.
fn real_table() -> (String, u64, u64) {
    let table = fs::read_to_string("/proc/thread-self/mountinfo").unwrap();
    let ids = table.lines().map(|line| {
        let id = line.split(' ').next().unwrap();
        id.parse::<u64>().unwrap()
    });
    let free = ids.max().unwrap() + 1;
    (table, free, free + 1)
}

const DEVICE: u64 = 77;

#[test]
fn both_gates_refuse_a_state_directory_that_its_mount_places_at_or_below_a_volatile_root() {
    let owner = fs::metadata("/proc/self").unwrap().uid();
    let scratch = VolatileRoot::new();
    let state = scratch.state("srv/kestrike");
    let volatile = scratch.base.join("volatile");
    let point = scratch.base.join("srv/kestrike");
    let live = super::fixture::Live::enter();
    let lock = OwnerLock::acquire(&state).unwrap();
    let roots = scratch.named();
    let (real, root_id, state_id) = real_table();
    let gates = || {
        (
            super::authority_directory(&state),
            lock.check_authority_directory(),
        )
    };
    let control = gates();
    let table = |root: &str, own: &str, at: &Path| {
        let root = record(root_id, root, &volatile);
        format!("{real}{root}{}", record(state_id, own, at))
    };
    let root = shown_as(&volatile, root_id, DEVICE);
    let on = |device: u64| [root, shown_as(&state, state_id, device)];
    let rows = [
        (
            "a bind mount of a directory below the root",
            table("/", "/kestrike", &point),
            on(DEVICE),
            true,
        ),
        (
            "the root's whole file system at another mount point",
            table("/", "/", &point),
            on(DEVICE),
            true,
        ),
        (
            "a bind mount from below a root that is a bind mount",
            table("/persist/run", "/persist/run/kestrike", &point),
            on(DEVICE),
            true,
        ),
        (
            "the directory a bound root shows, at another mount point",
            table("/persist/run", "/persist/run", &state),
            on(DEVICE),
            true,
        ),
        (
            "a durable directory on the device of a bound root",
            table("/persist/run", "/var/lib", &point),
            on(DEVICE),
            false,
        ),
        (
            "a place whose last name extends the root's",
            table("/persist/run", "/persist/runner", &point),
            on(DEVICE),
            false,
        ),
        (
            "another device, in a table with no record of the directory's mount",
            format!("{real}{}", record(root_id, "/", &volatile)),
            on(DEVICE + 1),
            false,
        ),
        (
            "beside the root on the root's mount, in a table with no record of that mount",
            real.clone(),
            [root, shown_as(&state, root_id, DEVICE)],
            false,
        ),
    ];
    let (mut seen, mut wanted) = (Vec::new(), Vec::new());
    for (row, table, shown, volatile) in rows {
        let mounts = Mounts::shown(table, &shown);
        seen.push((row, gates()));
        drop(mounts);
        let gate = match volatile {
            true => Err(AdmissionError::StateDirectory),
            false => Ok(owner),
        };
        wanted.push((row, (gate, gate)));
    }
    drop(roots);
    drop(lock);
    drop(live);
    assert_eq!(
        control,
        (Ok(owner), Ok(owner)),
        "the control on the thread's own mount table: (the path's gate, the lock's gate)"
    );
    assert_eq!(
        seen, wanted,
        "(the state directory's mount, (the path's gate, the lock's gate))"
    );
}

#[test]
fn both_gates_refuse_where_the_mount_table_gives_no_single_record_of_a_mount_they_read() {
    let owner = fs::metadata("/proc/self").unwrap().uid();
    let scratch = VolatileRoot::new();
    let state = scratch.state("srv/kestrike");
    let volatile = scratch.base.join("volatile");
    let point = scratch.base.join("srv/kestrike");
    let live = super::fixture::Live::enter();
    let lock = OwnerLock::acquire(&state).unwrap();
    let roots = scratch.named();
    let (real, root_id, state_id) = real_table();
    let shown = [
        shown_as(&volatile, root_id, DEVICE),
        shown_as(&state, state_id, DEVICE),
    ];
    let gates = || {
        (
            super::authority_directory(&state),
            lock.check_authority_directory(),
        )
    };
    let root = record(root_id, "/persist/run", &volatile);
    let own = record(state_id, "/var/lib", &point);
    let elsewhere = record(state_id, "/var/lib", &scratch.base.join("elsewhere"));
    let rows = [
        ("both records once", format!("{real}{root}{own}"), true),
        (
            "no record of the directory's mount",
            format!("{real}{root}"),
            false,
        ),
        (
            "two records of the directory's mount",
            format!("{real}{root}{own}{own}"),
            false,
        ),
        (
            "no record of the root's mount",
            format!("{real}{own}"),
            false,
        ),
        (
            "a record that does not parse",
            format!("{real}{root}{own}{state_id} 1 0:1\n"),
            false,
        ),
        (
            "a mount point outside the directory's path",
            format!("{real}{root}{elsewhere}"),
            false,
        ),
    ];
    let (mut seen, mut wanted) = (Vec::new(), Vec::new());
    for (row, table, read) in rows {
        let mounts = Mounts::shown(table, &shown);
        seen.push((row, gates()));
        drop(mounts);
        let gate = match read {
            true => Ok(owner),
            false => Err(AdmissionError::StateDirectory),
        };
        wanted.push((row, (gate, gate)));
    }
    drop(roots);
    drop(lock);
    drop(live);
    assert_eq!(
        seen, wanted,
        "(the stand-in table, (the path's gate, the lock's gate)): the first row is the control, a durable \
         directory on the root's device that both gates admit on a table they can read"
    );
}

#[test]
fn the_lock_s_gate_reads_the_held_directory_s_mount_record_while_its_path_names_another_place() {
    let owner = fs::metadata("/proc/self").unwrap().uid();
    let scratch = VolatileRoot::new();
    let (state, elsewhere) = (scratch.state("srv/kestrike"), scratch.state("durable"));
    let volatile = scratch.base.join("volatile");
    let (parent, aside) = (
        scratch.base.join("srv/kestrike"),
        scratch.base.join("srv/kestrike-aside"),
    );
    let live = super::fixture::Live::enter();
    let lock = OwnerLock::acquire(&state).unwrap();
    let roots = scratch.named();
    let (real, root_id, state_id) = real_table();
    let shown = [
        shown_as(&volatile, root_id, DEVICE),
        shown_as(&state, state_id, DEVICE),
    ];
    let checked = || {
        let detour = detour(&parent, &aside, elsewhere.parent().unwrap());
        let checked = lock.check_authority_directory();
        let swaps = detour.swaps.get();
        drop(detour);
        (checked, swaps, parent.is_symlink() || aside.exists())
    };
    let control = checked();
    let root = record(root_id, "/", &volatile);
    let own = record(state_id, "/kestrike", &parent);
    let mounts = Mounts::shown(format!("{real}{root}{own}"), &shown);
    let bound = checked();
    drop(mounts);
    drop(roots);
    drop(lock);
    drop(live);
    assert_eq!(
        control,
        (Ok(owner), 1, false),
        "the control on the thread's own mount table: (the check, the parent's swaps, the parent still \
         swapped)"
    );
    assert_eq!(
        bound,
        (Err(AdmissionError::StateDirectory), 0, false),
        "(the check, the parent's swaps, the parent still swapped): the held directory's record refuses \
         ahead of the walk, which would read a durable directory at the path"
    );
}
