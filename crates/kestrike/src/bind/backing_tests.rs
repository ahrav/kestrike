//! A stand-in mount table gives a scratch state directory and a stand-in volatile root the mount records of a
//! bind mount, which only a privileged caller can place.

use std::fs;
use std::io;
use std::marker::PhantomData;
use std::os::unix::ffi::OsStrExt;
use std::os::unix::fs::MetadataExt;
use std::path::Path;

use super::OwnerLock;
use super::authority::backed_volatile;
use super::authority_tests::{VolatileRoot, detour};
use super::backing::{STAND_IN_MOUNTS, StandIn, StandInMounts};
use crate::failover::admission::AdmissionError;

/// A directory's device and inode, then the stand-in for its mount observations.
type Shown = ((u64, u64), StandIn);

/// Dropping `Mounts` clears the calling thread's stand-in mount table.
#[must_use]
struct Mounts(PhantomData<*const ()>);

impl Mounts {
    fn shown(table: String, seen: &[Shown]) -> Self {
        Self::stand_in(Some(table), seen)
    }

    fn unread(seen: &[Shown]) -> Self {
        Self::stand_in(None, seen)
    }

    fn stand_in(table: Option<String>, seen: &[Shown]) -> Self {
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
    let mount_root = false;
    let seen = StandIn {
        mount,
        device,
        mount_root,
    };
    ((meta.dev(), meta.ino()), seen)
}

fn mounted_as(path: &Path, mount: u64, device: u64) -> Shown {
    let (at, seen) = shown_as(path, mount, device);
    let mount_root = true;
    (at, StandIn { mount_root, ..seen })
}

fn record(id: u64, root: &str, at: &Path) -> String {
    record_on("0:1", id, root, at)
}

fn record_on(device: &str, id: u64, root: &str, at: &Path) -> String {
    record_of("xfs", device, id, root, at)
}

fn record_of(kind: &str, device: &str, id: u64, root: &str, at: &Path) -> String {
    written(kind, device, id, &escaped(root.as_bytes()), at)
}

/// `written` takes the root field as the record spells it, with its escapes.
fn written(kind: &str, device: &str, id: u64, root: &str, at: &Path) -> String {
    let at = escaped(at.as_os_str().as_bytes());
    format!("{id} 1 {device} {root} {at} rw - {kind} none rw\n")
}

fn escaped(field: &[u8]) -> String {
    let mut bytes = Vec::with_capacity(field.len());
    for &byte in field {
        match byte {
            b' ' => bytes.extend_from_slice(b"\\040"),
            b'\t' => bytes.extend_from_slice(b"\\011"),
            b'\n' => bytes.extend_from_slice(b"\\012"),
            b'\\' => bytes.extend_from_slice(b"\\134"),
            other => bytes.push(other),
        }
    }
    super::Host::escaped(bytes)
}

/// `real_table` returns the calling thread's mount table and the next two IDs above its maximum mount ID.
fn real_table() -> (String, u64, u64) {
    let table = super::Host::escaped(fs::read("/proc/thread-self/mountinfo").unwrap());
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
    let read = || {
        (
            backed_volatile(lock.directory()).map_err(|error| error.to_string()),
            super::authority_directory(&state),
            lock.check_authority_directory(),
        )
    };
    let control = read();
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
            "a bind mount from below a root whose own mount point lies above it, in a table with no mount \
             point at or below the root",
            format!(
                "{real}{}{}",
                record(root_id, "/", &scratch.base),
                record(state_id, "/volatile/kestrike", &point)
            ),
            on(DEVICE),
            true,
        ),
        (
            "another device, in a table with no record of the directory's mount and no mount point at or \
             below the root",
            real.clone(),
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
        seen.push((row, read()));
        drop(mounts);
        let gate = match volatile {
            true => Err(AdmissionError::StateDirectory),
            false => Ok(owner),
        };
        wanted.push((row, (Ok(volatile), gate, gate)));
    }
    drop(roots);
    drop(lock);
    drop(live);
    assert_eq!(
        control,
        (Ok(false), Ok(owner), Ok(owner)),
        "the control on the thread's own mount table: (the held directory's reading, the path's gate, the \
         lock's gate)"
    );
    assert_eq!(
        seen, wanted,
        "(the state directory's mount, (the held directory's reading, the path's gate, the lock's gate))"
    );
}

#[test]
fn both_gates_refuse_where_statx_leaves_the_mount_root_attribute_of_a_root_unreported() {
    let owner = fs::metadata("/proc/self").unwrap().uid();
    let scratch = VolatileRoot::new();
    let state = scratch.state("srv/kestrike");
    let volatile = fs::metadata(scratch.base.join("volatile")).unwrap();
    let live = super::fixture::Live::enter();
    let lock = OwnerLock::acquire(&state).unwrap();
    let roots = scratch.named();
    let read = || {
        (
            backed_volatile(lock.directory()).map_err(|error| error.kind()),
            super::authority_directory(&state),
            lock.check_authority_directory(),
        )
    };
    let control = read();
    super::held_directory::ROOT_UNREPORTED.set(Some((volatile.dev(), volatile.ino())));
    let unreported = read();
    super::held_directory::ROOT_UNREPORTED.set(None);
    drop(roots);
    drop(lock);
    drop(live);
    assert_eq!(
        control,
        (Ok(false), Ok(owner), Ok(owner)),
        "the control on the kernel's own answers: (the held directory's reading, the path's gate, the \
         lock's gate)"
    );
    let refused = Err(AdmissionError::StateDirectory);
    assert_eq!(
        unreported,
        (Err(io::ErrorKind::Unsupported), refused, refused),
        "the root's answer without the mount-root bit in its attribute mask: (the reading, the path's \
         gate, the lock's gate)"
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
            "the record of the directory's mount written twice with the same bytes",
            format!("{real}{root}{own}{own}"),
            true,
        ),
        (
            "two records of the directory's mount that differ",
            format!(
                "{real}{root}{own}{}",
                record(state_id, "/var/lib/other", &point)
            ),
            false,
        ),
        (
            "no record of the root's mount",
            format!("{real}{own}"),
            false,
        ),
        (
            "the record of the root's mount written twice with the same bytes",
            format!("{real}{root}{root}{own}"),
            true,
        ),
        (
            "two records of the root's mount that differ",
            format!(
                "{real}{root}{}{own}",
                record(root_id, "/persist/other", &volatile)
            ),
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
        (
            "a root with a parent component in the record of the root's mount",
            format!(
                "{real}{}{own}",
                record(root_id, "/persist/../run", &volatile)
            ),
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

#[test]
fn both_gates_refuse_a_state_directory_whose_file_system_a_mount_shows_at_or_below_a_volatile_root()
{
    let owner = fs::metadata("/proc/self").unwrap().uid();
    let scratch = VolatileRoot::new();
    let state = scratch.state("srv/kestrike");
    let volatile = scratch.base.join("volatile");
    let point = scratch.base.join("srv/kestrike");
    let live = super::fixture::Live::enter();
    let lock = OwnerLock::acquire(&state).unwrap();
    let roots = scratch.named();
    let (real, state_id, first) = real_table();
    let other = scratch.base.join("var/run");
    fs::create_dir_all(&other).unwrap();
    let read = || {
        (
            backed_volatile(lock.directory()).map_err(|error| error.to_string()),
            super::authority_directory(&state),
            lock.check_authority_directory(),
        )
    };
    let control = read();
    let mounted = [
        ("0:65", "tmpfs", "/", volatile.clone()),
        ("0:61", "tmpfs", "/", volatile.join("user/1000")),
        ("0:62", "tmpfs", "/", volatile.join("lock")),
        ("8:17", "xfs", "/shown", volatile.join("media")),
        (
            "0:4",
            "nsfs",
            "net:[4026531840]",
            volatile.join("netns/one"),
        ),
        ("8:33", "xfs", "/shown/state", volatile.join("deep")),
        ("0:25", "tmpfs", "/udev", volatile.join("udev")),
        ("0:26", "ramfs", "/other", volatile.join("ram")),
        ("0:63", "tmpfs", "/", scratch.base.join("volatile-beside")),
    ];
    let mounted: String = (mounted.iter().zip(first..))
        .map(|((device, kind, root, at), id)| record_of(kind, device, id, root, at))
        .collect();
    let own = |device: &str, root: &str| record_on(device, state_id, root, &point);
    let beside = |own: &str| format!("{real}{mounted}{own}");
    let (aside, above) = (first + 10, first + 11);
    let disjoint = record_on("8:49", aside, "/other", &volatile.join("one"));
    let covering = record_on("8:49", above, "/shown", &volatile.join("two"));
    let apart = |device: &str, root: &str| {
        written(
            "xfs",
            device,
            first + 14,
            root,
            &scratch.base.join("elsewhere"),
        )
    };
    let malformed = "the mount table is malformed";
    let repeated = "the mount table repeats the mount";
    let omitted = "the mount table omits the mount";
    let rows = [
        (
            "a bind of a subdirectory of the tmpfs mounted at user/1000 below the root",
            beside(&own("0:61", "/kestrike")),
            Ok(true),
        ),
        (
            "a bind of the tmpfs mounted at lock below the root",
            beside(&own("0:62", "/")),
            Ok(true),
        ),
        (
            "a directory beside them on a device that no mount at or below the root shows",
            beside(&own("8:1", "/kestrike")),
            Ok(false),
        ),
        (
            "on a device whose minor number a mount below the root carries under another major number",
            beside(&own("8:61", "/kestrike")),
            Ok(false),
        ),
        (
            "on the device of a mount below the root, below the root that mount shows",
            beside(&own("8:17", "/shown/kestrike")),
            Ok(true),
        ),
        (
            "on the device of a mount below the root, beside the root that mount shows",
            beside(&own("8:17", "/shown-beside")),
            Ok(false),
        ),
        (
            "a bind of one directory of a tmpfs, beside a mount below the root that shows another directory \
             of it, as a container holds the host's /run/kestrike and /run/udev",
            beside(&record_of("tmpfs", "0:25", state_id, "/kestrike", &point)),
            Ok(true),
        ),
        (
            "on the device of a ramfs, beside the directory that its mount below the root shows",
            beside(&record_of("ramfs", "0:26", state_id, "/kestrike", &point)),
            Ok(true),
        ),
        (
            "on the device of a mount below the root that shows the directory itself",
            beside(&own("8:33", "/shown")),
            Ok(true),
        ),
        (
            "a bind of the tmpfs mounted at lock below the root, which a later mount covers there",
            beside(&format!(
                "{}{}",
                record_on("8:50", first + 12, "/", &volatile.join("lock")),
                own("0:62", "/")
            )),
            Ok(true),
        ),
        (
            "two mounts of one device below the root, the one beside the directory listed first",
            beside(&format!(
                "{disjoint}{covering}{}",
                own("8:49", "/shown/kestrike")
            )),
            Ok(true),
        ),
        (
            "two mounts of one device below the root, the one beside the directory listed second",
            beside(&format!(
                "{covering}{disjoint}{}",
                own("8:49", "/shown/kestrike")
            )),
            Ok(true),
        ),
        (
            "a mount beside the directory below the first root and a mount above it below the second root",
            beside(&format!(
                "{disjoint}{}{}",
                record_on("8:49", above, "/shown", &other.join("held")),
                own("8:49", "/shown/kestrike")
            )),
            Ok(true),
        ),
        (
            "a bind from the file system mounted at the root, whose descriptor device differs from the root's",
            beside(&own("0:65", "/kestrike")),
            Ok(true),
        ),
        (
            "on the device of a mount whose mount point extends the root's last name",
            beside(&own("0:63", "/")),
            Ok(false),
        ),
        (
            "the device numbers of the tmpfs at user/1000, written with leading zeros",
            beside(&own("00:061", "/kestrike")),
            Ok(true),
        ),
        (
            "on the device of a mount below the root whose root is no absolute path",
            beside(&own("0:4", "/")),
            Err(malformed),
        ),
        (
            "a relative root in the record of the directory's mount",
            beside(&own("0:61", "kestrike")),
            Err(malformed),
        ),
        (
            "a root with an escaped NUL byte in the record of the directory's mount",
            beside(&written("xfs", "0:61", state_id, "/kestrike\\000", &point)),
            Err(malformed),
        ),
        (
            "a device number past 32 bits in the record of the directory's mount",
            beside(&own("0:4294967296", "/kestrike")),
            Err(malformed),
        ),
        (
            "a record that does not parse behind the records the rule reads",
            beside(&format!("{}{first} 1 0:1\n", own("8:1", "/kestrike"))),
            Err(malformed),
        ),
        (
            "a record that does not parse behind a mount below the root that shows the directory",
            beside(&format!("{}{first} 1 0:1\n", own("0:61", "/kestrike"))),
            Err(malformed),
        ),
        (
            "a table cut behind the last field of its last record",
            beside(own("8:1", "/kestrike").trim_end_matches('\n')),
            Err(malformed),
        ),
        (
            "a malformed escape in the root of a record that stands outside the root on another device",
            beside(&format!(
                "{}{}",
                apart("8:70", "/bad\\04"),
                own("8:1", "/kestrike")
            )),
            Err(malformed),
        ),
        (
            "a major number past 12 bits in a record that stands outside the root",
            beside(&format!(
                "{}{}",
                apart("4096:0", "/"),
                own("8:1", "/kestrike")
            )),
            Err(malformed),
        ),
        (
            "a minor number past 20 bits in a record that stands outside the root",
            beside(&format!(
                "{}{}",
                apart("0:1048576", "/"),
                own("8:1", "/kestrike")
            )),
            Err(malformed),
        ),
        (
            "the widest major and minor numbers in a record that stands outside the root",
            beside(&format!(
                "{}{}",
                apart("4095:1048575", "/"),
                own("8:1", "/kestrike")
            )),
            Ok(false),
        ),
        (
            "a device number past 32 bits in the record of a mount below the root",
            beside(&format!(
                "{}{}",
                record_on("0:4294967296", first + 13, "/", &volatile.join("wide")),
                own("8:1", "/kestrike")
            )),
            Err(malformed),
        ),
        (
            "mounts at and below the root, in a table with no record of the directory's mount",
            beside(""),
            Err(omitted),
        ),
        (
            "mounts at and below the root, in a table that writes the record of the directory's mount twice \
             with the same bytes",
            beside(&own("8:1", "/kestrike").repeat(2)),
            Ok(false),
        ),
        (
            "mounts at and below the root, in a table with two records of the directory's mount that differ",
            beside(&format!(
                "{}{}",
                own("8:1", "/kestrike"),
                own("8:1", "/other")
            )),
            Err(repeated),
        ),
        (
            "a mount ID outside the gate's lookups that two records below the root carry, on other devices \
             than the directory's",
            beside(&format!(
                "{}{}",
                record_on("0:70", first + 1, "/", &volatile.join("user/1001")),
                own("8:1", "/kestrike")
            )),
            Ok(false),
        ),
        (
            "a mount ID outside the gate's lookups that two records below the root carry, the second on the \
             directory's device above its place",
            beside(&format!(
                "{}{}",
                record_on("8:1", first + 1, "/", &volatile.join("user/1001")),
                own("8:1", "/kestrike")
            )),
            Ok(true),
        ),
        (
            "mounts at and below the root, in a table that writes the record of the root's mount twice with \
             the same bytes",
            beside(&format!(
                "{}{}",
                record_of("tmpfs", "0:65", first, "/", &volatile),
                own("8:1", "/kestrike")
            )),
            Ok(false),
        ),
        (
            "mounts at and below the root, in a table with two records of the root's mount that differ",
            beside(&format!(
                "{}{}",
                record_of("tmpfs", "0:65", first, "/other", &volatile),
                own("8:1", "/kestrike")
            )),
            Err(repeated),
        ),
        (
            "a root that is the root of its mount, in a table with no record of that mount, as where a jail's \
             /run is a link through procfs to the host's /run",
            format!("{real}{}", own("8:1", "/kestrike")),
            Err(omitted),
        ),
        (
            "a root that is the root of its mount, in an empty table",
            String::new(),
            Err(omitted),
        ),
    ];
    let shown = [
        mounted_as(&volatile, first, libc::makedev(0, 65)),
        shown_as(&other, first + 9, libc::makedev(0, 66)),
        shown_as(&state, state_id, DEVICE),
    ];
    let (mut seen, mut wanted) = (Vec::new(), Vec::new());
    for (row, table, reading) in rows {
        let mounts = Mounts::shown(table, &shown);
        seen.push((row, read()));
        drop(mounts);
        let gate = match reading {
            Ok(false) => Ok(owner),
            Ok(true) | Err(_) => Err(AdmissionError::StateDirectory),
        };
        wanted.push((row, (reading.map_err(str::to_owned), gate, gate)));
    }
    drop(roots);
    drop(lock);
    drop(live);
    assert_eq!(
        control,
        (Ok(false), Ok(owner), Ok(owner)),
        "the control on the thread's own mount table: (the reading, the path's gate, the lock's gate)"
    );
    assert_eq!(
        seen, wanted,
        "(the state directory's mount record, (the held directory's reading, the path's gate, the lock's gate))"
    );
}

#[test]
fn both_gates_refuse_where_the_read_of_the_mount_table_fails() {
    let owner = fs::metadata("/proc/self").unwrap().uid();
    let scratch = VolatileRoot::new();
    let state = scratch.state("srv/kestrike");
    let volatile = scratch.base.join("volatile");
    let live = super::fixture::Live::enter();
    let lock = OwnerLock::acquire(&state).unwrap();
    let roots = scratch.named();
    let (_, root_id, state_id) = real_table();
    let shown = [
        shown_as(&volatile, root_id, DEVICE + 1),
        shown_as(&state, state_id, DEVICE),
    ];
    let read = || {
        (
            backed_volatile(lock.directory()).map_err(|error| error.to_string()),
            super::authority_directory(&state),
            lock.check_authority_directory(),
        )
    };
    let mounts = Mounts::shown(String::new(), &shown);
    let empty = read();
    drop(mounts);
    let mounts = Mounts::unread(&shown);
    let unread = read();
    drop(mounts);
    drop(roots);
    drop(lock);
    drop(live);
    assert_eq!(
        empty,
        (Ok(false), Ok(owner), Ok(owner)),
        "the control, a table that reads as empty under a root on another device that is no mount's root: \
         (the reading, the path's gate, the lock's gate)"
    );
    let refused = Err(AdmissionError::StateDirectory);
    assert_eq!(
        unread,
        (
            Err("the mount table is unreadable".to_owned()),
            refused,
            refused
        ),
        "a table whose read fails, under the same stand-ins: (the reading, the path's gate, the lock's gate)"
    );
}

#[test]
fn both_gates_decode_the_escapes_of_a_mount_point_and_a_root_that_hold_a_space() {
    let owner = fs::metadata("/proc/self").unwrap().uid();
    let scratch = VolatileRoot::new();
    let state = scratch.state("srv/held here");
    let volatile = scratch.base.join("volatile");
    let point = scratch.base.join("srv/held here");
    let live = super::fixture::Live::enter();
    let lock = OwnerLock::acquire(&state).unwrap();
    let roots = scratch.named();
    let (real, state_id, first) = real_table();
    let shown = [
        mounted_as(&volatile, first, libc::makedev(0, 65)),
        shown_as(&state, state_id, DEVICE),
    ];
    let read = || {
        (
            backed_volatile(lock.directory()).map_err(|error| error.to_string()),
            super::authority_directory(&state),
            lock.check_authority_directory(),
        )
    };
    let root = record_on("0:65", first, "/", &volatile);
    let own = record_on("8:65", state_id, "/shown here/kestrike", &point);
    let above = record_on("8:65", state_id, "/shown", &scratch.base.join("srv"));
    let below = |root: &str| record_on("8:65", first + 1, root, &volatile.join("held here"));
    let rows = [
        (
            "a mount below the root that shows a directory above the state directory's place",
            &own,
            below("/shown here"),
            Ok(true),
        ),
        (
            "a mount below the root that shows a directory whose name the place's first name extends",
            &own,
            below("/shown"),
            Ok(false),
        ),
        (
            "a mount below the root whose root spells as an escape the space that the directory's place \
             takes from its path below its mount point",
            &above,
            below("/shown/held here"),
            Ok(true),
        ),
        (
            "a mount below the root that shows a directory whose name that name of the place extends",
            &above,
            below("/shown/held"),
            Ok(false),
        ),
    ];
    let (mut seen, mut wanted) = (Vec::new(), Vec::new());
    for (row, own, below, reading) in rows {
        let mounts = Mounts::shown(format!("{real}{root}{below}{own}"), &shown);
        seen.push((row, read()));
        drop(mounts);
        let gate = match reading {
            Ok(false) => Ok(owner),
            Ok(true) | Err(_) => Err(AdmissionError::StateDirectory),
        };
        wanted.push((row, (reading.map_err(str::to_owned), gate, gate)));
    }
    drop(roots);
    drop(lock);
    drop(live);
    assert!(
        own.contains("/shown\\040here/kestrike") && own.contains("/srv/held\\040here "),
        "the premise: the record of the directory's mount spells the space in its root and in its mount \
         point as an escape: {own}"
    );
    assert!(
        !above.contains("\\040"),
        "the premise: the record of the directory's mount above its path's space holds no escape: {above}"
    );
    assert_eq!(
        seen, wanted,
        "(the mount below the root, (the held directory's reading, the path's gate, the lock's gate)): the \
         second and the fourth row are the controls, which both gates admit"
    );
}
const KERNEL_DEADLINE: std::time::Duration = std::time::Duration::from_secs(60);
const BOUND_ADMITTED: i32 = 40;
const BESIDE_REFUSED: i32 = 41;
const ELSEWHERE_REFUSED: i32 = 42;
const NO_LOCK: i32 = 43;
const HELD_REFUSED: i32 = 44;
const SHOWN_ADMITTED: i32 = 45;
const NO_DIRECTORY: i32 = 46;

/// Runs in a forked copy. In a user and a mount namespace the copy binds `root` over itself, binds `/proc` at
/// `proc`, mounts a tmpfs at `run` and at `srv/memory`, binds `run/kestrike` at `var/lib/kestrike` and enters
/// `root` by `chroot`. It then reads both gates with no stand-in root and no stand-in table, so the gates read
/// `/run` and the copy's own mount table, and it reads the lock's gate a second time once a bind shows `/srv` at
/// `/run/media`.
fn gates_on_real_mounts(root: &Path) -> i32 {
    use super::configfs_pin_tests::{NO_CHROOT, mount_code, own_user_namespace};
    use std::os::unix::fs::{DirBuilderExt, PermissionsExt};
    let refused = Err(AdmissionError::StateDirectory);
    let binds = libc::MS_BIND | libc::MS_REC;
    let tmpfs = |at: &str| -> Result<(), i32> {
        mount_code(Path::new("none"), &root.join(at), c"tmpfs", 0)?;
        let mode = fs::Permissions::from_mode(0o755);
        fs::set_permissions(root.join(at), mode).map_err(|_| NO_DIRECTORY)
    };
    let private = |at: &str| {
        let made = fs::DirBuilder::new().mode(0o700).create(root.join(at));
        made.map_err(|_| NO_DIRECTORY)
    };
    let placed = (|| {
        own_user_namespace(libc::CLONE_NEWNS)?;
        mount_code(root, root, c"", libc::MS_BIND)?;
        mount_code(Path::new("/proc"), &root.join("proc"), c"", binds)?;
        tmpfs("run")?;
        tmpfs("srv/memory")?;
        private("run/kestrike")?;
        private("srv/memory/state")?;
        let (bound, state) = (root.join("run/kestrike"), root.join("var/lib/kestrike"));
        mount_code(&bound, &state, c"", libc::MS_BIND)
    })();
    if let Err(code) = placed {
        return code;
    }
    let path = std::ffi::CString::new(root.as_os_str().as_bytes()).unwrap();
    // SAFETY: `path` is a NUL-terminated string that outlives the call.
    if unsafe { libc::chroot(path.as_ptr()) } != 0 || std::env::set_current_dir("/").is_err() {
        return NO_CHROOT;
    }
    if super::authority_directory(Path::new("/var/lib/kestrike")) != refused {
        return BOUND_ADMITTED;
    }
    if super::authority_directory(Path::new("/srv/state")).is_err() {
        return BESIDE_REFUSED;
    }
    if super::authority_directory(Path::new("/srv/memory/state")).is_err() {
        return ELSEWHERE_REFUSED;
    }
    let Ok(lock) = OwnerLock::acquire(Path::new("/srv/state")) else {
        return NO_LOCK;
    };
    if lock.check_authority_directory().is_err() {
        return HELD_REFUSED;
    }
    let shown = fs::create_dir("/run/media").map_err(|_| NO_DIRECTORY);
    let shown = shown.and_then(|()| {
        mount_code(
            Path::new("/srv"),
            Path::new("/run/media"),
            c"",
            libc::MS_BIND,
        )
    });
    if let Err(code) = shown {
        return code;
    }
    if lock.check_authority_directory() != refused {
        return SHOWN_ADMITTED;
    }
    0
}

#[test]
fn both_gates_read_real_mounts_under_the_names_of_run() {
    use super::configfs_pin_tests::{MOUNT_FAILED, NO_MOUNT, in_a_copy};
    use super::fixture::{not_run, run_body};
    use std::os::unix::fs::DirBuilderExt;
    run_body(
        "bind::backing_tests::both_gates_read_real_mounts_under_the_names_of_run",
        KERNEL_DEADLINE,
        || {
            let owner = fs::metadata("/proc/self").unwrap().uid();
            let states = super::authority_tests::states(owner);
            let root = crate::scratch::own_dir(&states, "kernel-table", 0o755);
            let root = fs::canonicalize(root).unwrap();
            let made = [
                ("proc", 0o755),
                ("run", 0o755),
                ("var/lib/kestrike", 0o700),
                ("srv/state", 0o700),
                ("srv/memory", 0o755),
            ];
            for (at, mode) in made {
                let mut builder = fs::DirBuilder::new();
                builder.mode(mode).recursive(true);
                builder.create(root.join(at)).unwrap();
            }
            let outcome = in_a_copy(|| gates_on_real_mounts(&root));
            fs::remove_dir_all(&root).unwrap();
            match outcome {
                0 => {}
                NO_MOUNT => not_run("this host refuses a mount in a user and mount namespace"),
                MOUNT_FAILED => panic!("premise: a mount fails with an error other than a refusal"),
                NO_DIRECTORY => panic!("premise: a directory of the layout is made"),
                BOUND_ADMITTED => {
                    panic!("a bind of `/run/kestrike` at `/var/lib/kestrike` is admitted")
                }
                BESIDE_REFUSED => panic!("a directory of the disk beside the bind is refused"),
                ELSEWHERE_REFUSED => {
                    panic!("a tmpfs that no mount shows at or below `/run` is refused")
                }
                NO_LOCK => panic!("premise: the owner lock of `/srv/state` is taken"),
                HELD_REFUSED => panic!("the lock's gate refuses the directory beside the bind"),
                SHOWN_ADMITTED => {
                    panic!(
                        "the lock's gate admits its directory behind a bind of `/srv` at `/run/media`"
                    )
                }
                code => panic!("the copy exited {code}"),
            }
        },
    );
}
