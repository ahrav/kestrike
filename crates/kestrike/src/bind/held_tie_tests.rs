//! [`Host::held`] holds every object on an entry's way to the mount that the cover check accepted. A fixture
//! makes no mount, so each case states the mounts of the objects it names and leaves the walk, the table's
//! judgment and the comparison to the product.

use std::cell::Cell;
use std::fs;
use std::io;
use std::os::fd::AsRawFd;
use std::os::unix::fs::{DirBuilderExt, MetadataExt, symlink};
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::time::Duration;

use super::behind_open::{BehindOpen, Opened, STAND_IN_READ};
use super::behind_open_tests::StandIn;
use super::binder::{OPENED, STAND_IN_TYPE, private_canonical};
use super::binder_tests::private_base;
use super::eni::EniError;
use super::fixture::{
    BDF, BOOT, FakeKernel, Fixture, INSTANCE, RELEASE, Slots, euid, group_of, hold_ring, not_run,
    ring_info_listing, temp_base,
};
use super::held_directory::{PLACES_SPARED, UNPLACED, UNREPORTED};
use super::host::{ATTRIBUTE_BYTES, Host};
use super::identity::{JUDGED, Mounts, PLANTED_BASE, SPARED, STOOD, TABLE_AHEAD, TABLE_READ};
use super::identity_tests::{RESPELLED_PROC, RESPELLED_ROOT, RESPELLED_SYS, respelled};
use crate::exact_child;

/// The root file system, a whole `sysfs` and a whole `proc`, each with the ID a case plants at its base.
const WHOLE: &str = "20 1 259:1 / / rw - xfs /dev/nvme0n1p1 rw\n\
                     21 20 0:25 / /sys rw - sysfs sysfs rw\n\
                     22 20 0:24 / /proc rw - proc proc rw\n";
/// The bind of that `proc` instance's `sys` directory on itself.
const BIND: &str = "23 22 0:24 /sys /proc/sys ro - proc proc rw\n";
const TAG: &str = "devices/virtual/dmi/id/board_asset_tag";
const BOOT_ID: &str = "sys/kernel/random/boot_id";
const RELEASED: &str = "sys/kernel/osrelease";
const SWITCH: &str = "sys/net/ipv6/conf/default/disable_ipv6";

/// A case's statement of the mounts under its fixture, for the life of the value: it is gone when the value
/// drops, so no case reads another's.
struct Stated;

impl Stated {
    fn by(stated: impl FnMut(&Path) -> Option<u64> + 'static) -> Self {
        STOOD.set(Some(Box::new(stated)));
        Self
    }
}

impl Drop for Stated {
    fn drop(&mut self) {
        STOOD.set(None);
    }
}

/// Writes `table` as `fixture`'s mount table, holds it to the table's check, and plants at each base the ID of
/// the mount whose root the base is.
fn tabled(fixture: &Fixture, table: &str) {
    fixture.table(table);
    let text = fixture.host.mount_table().unwrap();
    let checked = Mounts::of(&text, &fixture.host).is_ok();
    assert!(checked, "premise: the table's check passes {table:?}");
    fs::write(fixture.host.sys.join(PLANTED_BASE), "21\n").unwrap();
    fs::write(fixture.host.proc.join(PLANTED_BASE), "22\n").unwrap();
}

/// The statement of a host whose every object stands where the kernel's own does: an object at or below `sys`
/// on mount 21, one at or below `proc` on mount 22, and one at or below `proc/sys` on `below_sys`, which is 23
/// under the bind. A base is taken by its spelling and by its canonical name. `moved` names the mounts of the
/// objects that stand elsewhere.
fn kernels_own(host: &Host, below_sys: u64, moved: Vec<(PathBuf, u64)>) -> Stated {
    let named = |base: &Path| [base.to_owned(), fs::canonicalize(base).unwrap()];
    let (sys, proc) = (named(&host.sys), named(&host.proc));
    Stated::by(move |path| {
        if let Some(&(_, mount)) = moved.iter().find(|(at, _)| at == path) {
            return Some(mount);
        }
        let at = |bases: &[PathBuf; 2]| bases.iter().any(|base| path.starts_with(base));
        let below_proc_sys = proc.iter().any(|base| path.starts_with(base.join("sys")));
        Some(if below_proc_sys {
            below_sys
        } else if at(&proc) {
            22
        } else if at(&sys) {
            21
        } else {
            20
        })
    })
}

/// The kind of the error that `held` gives for `entry`, and `None` where it hands out a descriptor.
fn refused(host: &Host, entry: &Path) -> Option<io::ErrorKind> {
    host.held(entry).err().map(|error| error.kind())
}

/// A mount stands over the tag's directory while the tag is held, holds the tag's
/// name as a link to another file of the `sysfs` at the base, and is gone when the table is read: the table
/// lists no cover, the link's target stands on the base's own mount, and the directory and the link do not.
/// The binder reads no instance ID there, by each of its three readers. The rows tell the forms of the
/// comparison apart: the directory alone on the other mount, the link alone, and both. A link of the
/// accepted mount itself with the same text is the kernel's own and is followed, as a function's link in
/// `bus/pci/devices` is, so the same tree with every object on the `sysfs` mount reads the target's text.
#[test]
fn a_link_that_a_mount_supplied_while_the_tag_was_held_gives_no_instance_id() {
    let fixture = Fixture::new(512);
    let host = &fixture.host;
    tabled(&fixture, WHOLE);
    let tag = host.sys.join(TAG);
    let directory = tag.parent().unwrap().to_owned();
    fs::remove_file(&tag).unwrap();
    symlink("../../../../kernel/uevent_seqnum", &tag).unwrap();
    let counter = fs::read_to_string(host.sys.join("kernel/uevent_seqnum")).unwrap();
    let counter = counter.trim().to_owned();
    {
        let _own = kernels_own(host, 22, Vec::new());
        assert_eq!(
            (host.shown_instance(), host.shown_instance_and_boot()),
            (
                Some(counter.clone()),
                Some((counter.clone(), BOOT.to_owned()))
            ),
            "premise: a link of the accepted mount itself is followed to its target"
        );
    }
    for (moved, supplied) in [
        (
            vec![(directory.clone(), 40), (tag.clone(), 40)],
            "the directory and the link",
        ),
        (vec![(directory.clone(), 40)], "the directory alone"),
        (vec![(tag.clone(), 40)], "the link alone"),
    ] {
        let _stated = kernels_own(host, 22, moved);
        assert_eq!(
            host.shown_instance(),
            None,
            "the instance ID with {supplied} on a mount that is gone from the table"
        );
        assert_eq!(
            host.shown_instance_and_boot(),
            None,
            "the pair with {supplied} on a mount that is gone from the table"
        );
        let read = host.read_instance_and_boot().map_err(|error| {
            error
                .strip_prefix(&format!("{}: ", tag.display()))
                .map(str::to_owned)
        });
        assert_eq!(
            read,
            Err(Some("a mount covers the entry".to_owned())),
            "a soak's read with {supplied} on a mount that is gone from the table"
        );
        assert_eq!(
            refused(host, &tag),
            Some(io::ErrorKind::Other),
            "the tag itself with {supplied} on that mount: an error of another kind than an absent name's"
        );
    }
}

/// The table prints each base's mount under another spelling than the base's canonical name, as under a
/// directory that folds case: the mount at `/views/SysFS` for a base whose canonical name is `views/sysfs`.
/// The cover rule shows such an entry by the mount's ID, and every held object is the kernel's own, on the
/// mount that answers. The held road turns the entry down all the same: it requires the table to list the
/// mount of the held object at or above the entry, by the spelling of the name the walk resolved, and no
/// record stands there. So a healthy entry is refused on such a host, with the whole mounts alone and under
/// the admitted bind, and the binder reads no instance ID and no boot ID there.
///
/// Under each base's own spelling the same objects read, and the rows that refuse stay: a cover that is gone
/// from the table, under the tag and under the boot ID, an ID that no record of the table carries, the ID of a
/// record of another kind, and the whole `proc` under a table that answers for the entry by the bind. Each
/// base is judged by itself: with one base's entry turned down, the other base's entry reads on.
#[test]
fn a_base_whose_mount_the_table_spells_otherwise_is_turned_down_with_its_held_objects_the_kernel_s_own()
 {
    let layouts = |bind: &'static str| {
        [
            ("", 22, "the whole mounts"),
            (bind, 23, "the admitted bind"),
        ]
    };
    let fixture = respelled();
    let host = &fixture.host;
    let (tag, boot) = (host.sys.join(TAG), host.proc.join(BOOT_ID));
    for (rows, below_sys, layout) in layouts("23 22 0:24 /sys /host/proc/sys ro - proc proc rw\n") {
        let records = format!("{RESPELLED_ROOT}{RESPELLED_SYS}{RESPELLED_PROC}{rows}");
        tabled(&fixture, &records);
        let _own = kernels_own(host, below_sys, Vec::new());
        assert!(
            host.kernel(&tag).is_ok() && host.kernel(&boot).is_ok(),
            "premise: the cover rule shows the tag and the boot ID under {layout}, by the ID of each base's mount"
        );
        assert_eq!(
            (refused(host, &tag), refused(host, &boot)),
            (Some(io::ErrorKind::Other), Some(io::ErrorKind::Other)),
            "the tag and the boot ID under {layout}: each held object stands on the mount that answers, and the \
             table prints that mount under another spelling than the base's canonical name, so it lists the \
             mount nowhere above the entry"
        );
        assert_eq!(
            host.shown_instance_and_boot(),
            None,
            "the pair under {layout}, each base's mount printed under another spelling"
        );
    }
    let fixture = Fixture::new(4096);
    let host = &fixture.host;
    let (tag, boot) = (host.sys.join(TAG), host.proc.join(BOOT_ID));
    let pair = Some((INSTANCE.to_owned(), BOOT.to_owned()));
    for (rows, below_sys, layout) in layouts(BIND) {
        tabled(&fixture, &format!("{WHOLE}{rows}"));
        let _own = kernels_own(host, below_sys, Vec::new());
        assert_eq!(
            host.shown_instance_and_boot(),
            pair,
            "the pair under {layout}, each base's mount printed at the base"
        );
        assert_eq!(
            (refused(host, &tag), refused(host, &boot)),
            (None, None),
            "the tag and the boot ID under {layout}"
        );
    }
    tabled(&fixture, WHOLE);
    for (entry, mount, cause) in [
        (&tag, 24, "the tag on a cover that is gone from the table"),
        (
            &boot,
            24,
            "the boot ID on a cover that is gone from the table",
        ),
        (&tag, 99, "the tag on a mount whose ID no record carries"),
        (&tag, 20, "the tag on the root file system's mount"),
        (&boot, 21, "the boot ID on the sysfs mount"),
        (&tag, 22, "the tag on the proc mount"),
    ] {
        let _stated = kernels_own(host, 22, vec![(entry.clone(), mount)]);
        assert_eq!(refused(host, entry), Some(io::ErrorKind::Other), "{cause}");
        let other = [&tag, &boot].into_iter().find(|other| other != &entry);
        assert_eq!(
            other.map(|other| refused(host, other)),
            Some(None),
            "the other base's entry reads on with {cause}"
        );
        assert_eq!(
            host.shown_instance_and_boot(),
            None,
            "the pair with {cause}"
        );
    }
    tabled(&fixture, &format!("{WHOLE}{BIND}"));
    let _stated = kernels_own(host, 22, Vec::new());
    assert_eq!(
        refused(host, &boot),
        Some(io::ErrorKind::Other),
        "the boot ID held on the whole proc under a table that answers for it by the bind"
    );
    // One base alone under another spelling: its entry is turned down, and the other base's entry reads on.
    tabled(
        &fixture,
        "20 1 259:1 / / rw - xfs /dev/nvme0n1p1 rw\n\
         21 20 0:25 / /elsewhere rw - sysfs sysfs rw\n\
         22 20 0:24 / /proc rw - proc proc rw\n",
    );
    let _stated = kernels_own(host, 22, Vec::new());
    assert_eq!(
        (refused(host, &tag), refused(host, &boot)),
        (Some(io::ErrorKind::Other), None),
        "(the tag, the boot ID) where the table prints the sysfs mount alone under another spelling"
    );
}

/// When a case's swap of an entry runs.
#[derive(Clone, Copy, Debug)]
pub(super) enum Behind {
    /// Behind the hold of the entry and ahead of the mount table's bytes: a mount placed between the hold and
    /// the table's read.
    Hold,
    /// At the verdict on the entry, ahead of the caller's read: a mount placed between the verdict and the
    /// read.
    Verdict,
}

/// A file of another text put in an entry's place, by a rename, at one point of the entry's held read, as a
/// mount placed over a name stands there. The other file stays in the entry's place through the result of the
/// read and behind it, so a reader that opens the name again, by any road, reads the other text. The entry's
/// own file comes back where the case [puts it back](Self::back), between two readings that it tells apart, or
/// when the value drops, which also ends the acts.
pub(super) struct Swap {
    ran: Rc<Cell<bool>>,
    back: Rc<dyn Fn()>,
}

impl Swap {
    /// Arms the swap of `entry` for the text `another`, to run at the point [`behind`](Behind) names of the
    /// next held read of `entry` on this thread.
    pub(super) fn of(entry: &Path, another: &str, behind: Behind) -> Self {
        let (planted, aside) = (
            entry.with_extension("planted"),
            entry.with_extension("aside"),
        );
        fs::write(&planted, another).unwrap();
        let ran = Rc::new(Cell::new(false));
        // Puts the other file in the entry's place, once.
        let put = {
            let (entry, aside, placed) = (entry.to_owned(), aside.clone(), Rc::clone(&ran));
            move || {
                if !placed.replace(true) {
                    fs::rename(&entry, &aside).unwrap();
                    fs::rename(&planted, &entry).unwrap();
                }
            }
        };
        // Puts the entry's own file back, once, where the other stands in its place.
        let back: Rc<dyn Fn()> = {
            let (entry, placed, returned) = (entry.to_owned(), Rc::clone(&ran), Cell::new(false));
            Rc::new(move || {
                if placed.get() && !returned.replace(true) {
                    fs::rename(&aside, &entry).unwrap();
                }
            })
        };
        let put = Rc::new(put);
        let (ahead, at_verdict) = (Rc::clone(&put), put);
        let held = Rc::new(Cell::new(false));
        let (kept, walked) = (Rc::clone(&held), fs::canonicalize(entry).unwrap());
        OPENED.set(Some(Box::new(move |at: &Path| {
            kept.set(kept.get() || at == walked);
        })));
        TABLE_AHEAD.set(Some(Box::new(move |_: &Path| {
            if matches!(behind, Behind::Hold) && held.get() {
                ahead();
            }
        })));
        let named = entry.to_owned();
        JUDGED.set(Some(Box::new(move |entry: &Path| {
            if matches!(behind, Behind::Verdict) && entry == named {
                at_verdict();
            }
        })));
        Self { ran, back }
    }

    /// Whether the other file was put in the entry's place, which shows that the read passed the point the
    /// swap was armed at.
    pub(super) fn ran(&self) -> bool {
        self.ran.get()
    }

    /// The act that puts the entry's own file back where the other stands in its place, once: for a case
    /// whose consumer reads the entry in more than one reading and that ends a reading by it.
    pub(super) fn back(&self) -> Rc<dyn Fn()> {
        Rc::clone(&self.back)
    }
}

impl Drop for Swap {
    fn drop(&mut self) {
        OPENED.set(None);
        TABLE_AHEAD.set(None);
        JUDGED.set(None);
        (self.back)();
    }
}

/// The boot ID is held ahead of the table's read and read through the kept file: a file put in its place
/// between the hold and the table's read, or between the verdict and the read, is not the one the pair's
/// reader gives. The kernel's release and the IPv6 switch, the two other reads that rest on the admitted
/// bind, have the cases below and the one of a bind's capture in `round_trip_tests`.
#[test]
fn a_file_put_in_the_boot_id_s_place_behind_its_hold_is_not_the_one_read() {
    for behind in [Behind::Hold, Behind::Verdict] {
        let fixture = Fixture::new(4096);
        let host = &fixture.host;
        let recorded = host.instance_and_boot();
        assert!(recorded.is_some(), "premise: the fixture's pair");
        let swap = Swap::of(&host.proc.join(BOOT_ID), "another\n", behind);
        let shown = host.shown_instance_and_boot();
        assert!(
            swap.ran(),
            "the read of the boot ID passed no hold and no verdict of a held read: nothing stood in its \
             place behind {behind:?}"
        );
        drop(swap);
        assert_eq!(shown, recorded, "the boot ID behind {behind:?}");
    }
}

/// The check of the running kernel reads the release through a file held ahead of the table's read: a file
/// of another release put in its place between the hold and the table's read, or between the verdict and the
/// read, is not the one the check compares with the manifest.
#[test]
fn a_file_put_in_the_release_s_place_behind_its_hold_is_not_the_one_the_kernel_s_check_reads() {
    for behind in [Behind::Hold, Behind::Verdict] {
        let fixture = Fixture::new(4096);
        let host = &fixture.host;
        let manifest = Fixture::manifest_of(host);
        let swap = Swap::of(&host.proc.join(RELEASED), "6.1.0-other\n", behind);
        let checked = host.check_wc_running(&manifest);
        assert!(
            swap.ran(),
            "the check's read of the release passed no hold and no verdict of a held read: nothing \
             stood in its place behind {behind:?}"
        );
        drop(swap);
        assert!(
            checked.is_ok(),
            "the running kernel's check read the release {RELEASE} through the held file behind {behind:?}"
        );
    }
}

/// The ring reading chooses its version by the release that a held read gave. It takes a count alone as a
/// whole table only on a release that counts under the ring's lock: with such a release held, a file of an
/// older release put in its place between the hold and the table's read, or between the verdict and the
/// read, leaves the count read as a whole table.
#[test]
fn a_file_put_in_the_release_s_place_behind_its_hold_is_not_the_one_the_ring_reading_chooses_by() {
    for behind in [Behind::Hold, Behind::Verdict] {
        let fixture = Fixture::new(4096);
        let host = &fixture.host;
        let release = host.proc.join(RELEASED);
        let empty = ring_info_listing(Slots::Filled, &["<none>", "<none>"]);
        hold_ring(&fixture, "4242", 5, &empty);
        fs::write(&release, "6.14.9\n").unwrap();
        assert_eq!(
            host.registered(|_| true),
            None,
            "premise: the older release reads a count alone as a short table"
        );
        fs::write(&release, "6.16.1\n").unwrap();
        let swap = Swap::of(&release, "6.14.9\n", behind);
        let registered = host.registered(|_| true);
        assert!(
            swap.ran(),
            "the ring reading's read of the release passed no hold and no verdict of a held read: \
             nothing stood in its place behind {behind:?}"
        );
        drop(swap);
        assert_eq!(
            registered,
            Some(Vec::new()),
            "the ring reading chose by the release it held, which counts under the lock, behind {behind:?}"
        );
    }
}

/// A walk that leaves its base is refused, and each refusal is an error of another
/// kind than an absent name's. A link whose relative text climbs above `sys` and comes back is shown by the
/// table's judgment, which is a verdict on a path, and is refused on the held road, since the walk passes the
/// base's parent behind the base; so is a link whose absolute text leads outside the base, whose walk passes
/// the root directory. Two links that name each other end the walk at its bound of links. Below `proc` an
/// entry through a task's `root`, `cwd` or `exe` is refused, in a process's directory and in a thread's,
/// while the text links `thread-self` and `net` are followed.
#[test]
fn a_link_whose_text_leaves_the_base_is_refused_on_the_held_road() {
    let fixture = Fixture::new(512);
    let host = &fixture.host;
    tabled(&fixture, WHOLE);
    let _own = kernels_own(host, 22, Vec::new());
    let held = host.sys.join("held");
    fs::create_dir(&held).unwrap();
    let counter = host.sys.join("kernel/uevent_seqnum");
    symlink("../kernel/uevent_seqnum", held.join("inside")).unwrap();
    symlink("../../sys/kernel/uevent_seqnum", held.join("above")).unwrap();
    symlink(fixture.root.join("boot"), held.join("absolute")).unwrap();
    let through = host
        .held(&held.join("inside"))
        .and_then(|held| held.metadata());
    let own = fs::metadata(&counter).unwrap();
    assert_eq!(
        through.ok().map(|held| (held.dev(), held.ino())),
        Some((own.dev(), own.ino())),
        "premise: a link whose text steps up and stays below the base is followed to the counter's own file"
    );
    assert!(
        host.kernel(&held.join("above")).is_ok(),
        "premise: the table's judgment shows a link whose text climbs above the base and comes back"
    );
    for (link, text) in [
        ("above", "climbs above the base"),
        ("absolute", "is absolute"),
    ] {
        assert_eq!(
            refused(host, &held.join(link)),
            Some(io::ErrorKind::Other),
            "a link whose text {text}"
        );
    }
    for task in ["4242", "4242/task/4243"] {
        let directory = host.proc.join(task);
        fs::create_dir_all(&directory).unwrap();
        fs::write(directory.join("stat"), "1\n").unwrap();
        for place in ["root", "cwd", "exe"] {
            symlink(".", directory.join(place)).unwrap();
            let below = Path::new(task).join(place).join("stat");
            assert_eq!(
                refused(host, &host.proc.join(&below)),
                Some(io::ErrorKind::Other),
                "an entry through {task}/{place}"
            );
        }
        assert_eq!(refused(host, &directory.join("stat")), None, "{task}/stat");
    }
    for entry in ["thread-self/net/dev", "net/dev"] {
        assert_eq!(
            refused(host, &host.proc.join(entry)),
            None,
            "{entry}, through text links of the proc mount"
        );
    }
    symlink("ring-b", held.join("ring-a")).unwrap();
    symlink("ring-a", held.join("ring-b")).unwrap();
    let ring = held.join("ring-a");
    assert_eq!(
        (super::binder::pinned(&ring).err()).and_then(|error| error.raw_os_error()),
        Some(libc::ELOOP),
        "the walk of two links that name each other ends at its bound of links"
    );
    assert!(
        refused(host, &ring).is_some_and(|kind| kind != io::ErrorKind::NotFound),
        "two links that name each other: an error of another kind than an absent name's"
    );
}

/// A link of a `proc` file system that prints an absolute text leads to a held place and not along its text,
/// as a task's `root` and a descriptor's link do, so a held read turns the walk down at such a link. A link of
/// `proc` with a relative text, as `self` and `net` are, is followed. The walk stops at the text it read,
/// ahead of any step along it: it opens no name of that text. A fixture makes no `proc`, and its own
/// links with an absolute text are followed: the case lets every object read as one of a `proc` file system,
/// and the same two links then differ.
#[test]
fn a_link_of_proc_with_an_absolute_text_is_turned_down_and_one_with_a_relative_text_is_followed() {
    let fixture = Fixture::new(512);
    let host = &fixture.host;
    tabled(&fixture, WHOLE);
    let task = host.proc.join("4242");
    fs::create_dir_all(&task).unwrap();
    fs::write(task.join("stat"), "1\n").unwrap();
    symlink(&task, host.proc.join("absolute")).unwrap();
    symlink("4242", host.proc.join("relative")).unwrap();
    let opened = Rc::new(Cell::new(0_usize));
    let read = || {
        ["absolute", "relative"].map(|link| {
            // Counts the entries that the walk opens behind the link.
            let (behind, link_at) = (Rc::clone(&opened), host.proc.join(link));
            let mut passed = false;
            behind.set(0);
            OPENED.set(Some(Box::new(move |at: &Path| {
                behind.set(behind.get() + usize::from(passed));
                passed |= at == link_at;
            })));
            let refused = refused(host, &host.proc.join(link).join("stat"));
            OPENED.set(None);
            (refused, opened.get() > 0)
        })
    };
    let plain = read();
    STAND_IN_TYPE.set(Some(|_| Ok(libc::PROC_SUPER_MAGIC)));
    let of_proc = read();
    STAND_IN_TYPE.set(None);
    assert_eq!(
        plain,
        [(None, true), (None, true)],
        "premise: (a fixture's link with an absolute text, one with a relative text) are followed, each \
         with whether the walk opens an entry behind the link"
    );
    assert_eq!(
        of_proc,
        [(Some(io::ErrorKind::Other), false), (None, true)],
        "(a link with an absolute text, one with a relative text) where each stands on a proc file system, \
         each with whether the walk opens an entry behind the link"
    );
}

/// An absent name reads `NotFound` only where the held directory that lacks it stands on the accepted mount.
/// The way ends at the first name its held directory lacks, at the entry's last name or at one above it, and
/// every object down to that directory is held to the mount. A directory on a cover that is gone from the
/// table lacks every name of the kernel's, so its answer is no absence; neither is a link with no target,
/// whose name the directory lists, nor a name below a file.
#[test]
fn an_absent_name_is_the_kernel_s_absence_only_in_a_held_directory_of_the_accepted_mount() {
    let fixture = Fixture::new(512);
    let host = &fixture.host;
    tabled(&fixture, WHOLE);
    let class = host.sys.join("class/iommu");
    let (absent, deeper) = (class.join("dmar0"), class.join("dmar0/devices"));
    for (entry, ended) in [
        (&absent, "at its last name"),
        (&deeper, "above its last name"),
    ] {
        let _own = kernels_own(host, 22, Vec::new());
        assert_eq!(
            refused(host, entry),
            Some(io::ErrorKind::NotFound),
            "a name absent {ended}, in a directory of the accepted mount"
        );
    }
    {
        let _stated = kernels_own(host, 22, vec![(class.clone(), 40)]);
        assert_eq!(
            refused(host, &absent),
            Some(io::ErrorKind::Other),
            "a name absent from a directory that stands on a cover gone from the table"
        );
        assert_eq!(
            host.guest_iommu(),
            None,
            "the class on such a cover reads as unread, and not as a host with no guest IOMMU"
        );
    }
    let _own = kernels_own(host, 22, Vec::new());
    assert_eq!(host.guest_iommu(), Some(false), "premise: an empty class");
    symlink("nowhere", &absent).unwrap();
    assert_eq!(
        refused(host, &absent),
        Some(io::ErrorKind::Other),
        "a link with no target"
    );
    let below_a_file = host.sys.join("kernel/uevent_seqnum/absent");
    assert_eq!(
        refused(host, &below_a_file),
        Some(io::ErrorKind::NotADirectory),
        "a name below a file"
    );
}

/// Whether no mount stands on the way from `base` to `entry` on the running host, by the mount ID that a
/// `statx` of each name reports: the case's own look, apart from the binder's judgment. `None` where a name
/// of the way is absent.
///
/// # Panics
///
/// Where a look fails otherwise, or the kernel reports no mount ID: that is a failed observation, and no
/// answer.
fn uncovered(base: &Path, entry: &Path) -> Option<bool> {
    let mount = |at: &Path| {
        let spelled = std::ffi::CString::new(at.as_os_str().as_encoded_bytes()).unwrap();
        let mut found = std::mem::MaybeUninit::<libc::statx>::zeroed();
        // SAFETY: `spelled` is NUL-terminated and `found` is writable for one `statx` record.
        let looked = unsafe {
            libc::statx(
                libc::AT_FDCWD,
                spelled.as_ptr(),
                libc::AT_SYMLINK_NOFOLLOW,
                libc::STATX_MNT_ID,
                found.as_mut_ptr(),
            )
        };
        if looked != 0 {
            let error = io::Error::last_os_error();
            assert_eq!(error.kind(), io::ErrorKind::NotFound, "the look at {at:?}");
            return None;
        }
        // SAFETY: the call filled the record.
        let found = unsafe { found.assume_init() };
        assert_ne!(
            found.stx_mask & libc::STATX_MNT_ID,
            0,
            "the kernel reports no mount ID for {at:?}"
        );
        Some(found.stx_mnt_id)
    };
    let own = mount(base)?;
    let below = entry.strip_prefix(base).unwrap();
    let mut at = base.to_owned();
    for name in below {
        at.push(name);
        if mount(&at)? != own {
            return Some(false);
        }
    }
    Some(true)
}

/// On the running host an entry that no mount covers reads through a held walk as it reads by name: the walk
/// keeps the kernel's own directories, by the mount IDs the kernel reports. The boot ID and the kernel's
/// release stand on every host whose `proc` is a `proc`, and each is asserted where the case's own look
/// finds no mount on its way: the held text is the text by name, which stands for a boot, and the held object
/// is the one the name leads to. The IPv6 switch and the loopback device of the network class are held where
/// they stand, and compared by their object alone, since a setting and a listing can change between two
/// reads. A host where a mount stands on the way to the two mandatory entries does not run the body.
#[test]
fn the_running_host_s_entries_read_through_a_held_walk() {
    let host = Host::system();
    let identity = |file: fs::Metadata| (file.dev(), file.ino());
    let held = |entry: &Path| {
        let held = host.held(entry).and_then(|held| held.metadata());
        held.map(identity).map_err(|error| error.to_string())
    };
    let by_name = |entry: &Path| fs::metadata(entry).map(identity).unwrap();
    let mandatory = [BOOT_ID, RELEASED].map(|below| host.proc.join(below));
    if mandatory
        .iter()
        .map(|entry| uncovered(&host.proc, entry))
        .any(|clear| clear != Some(true))
    {
        not_run("a mount stands on this host's way to the boot ID or to the kernel's release");
        return;
    }
    for entry in &mandatory {
        assert_eq!(
            held(entry),
            Ok(by_name(entry)),
            "the object held for {entry:?}"
        );
        assert_eq!(
            host.shown_text(entry, ATTRIBUTE_BYTES)
                .map_err(|error| error.to_string()),
            Ok(fs::read_to_string(entry).unwrap().trim().to_owned()),
            "the text of {entry:?}"
        );
    }
    let optional = [
        (&host.proc, host.proc.join(SWITCH)),
        (&host.sys, host.sys.join("class/net/lo")),
    ];
    for (base, entry) in &optional {
        match uncovered(base, entry) {
            Some(true) => assert_eq!(
                held(entry),
                Ok(by_name(entry)),
                "the object held for {entry:?}"
            ),
            Some(false) => {
                eprintln!("optional probe left out: a mount stands on the way to {entry:?}")
            }
            None => eprintln!("optional probe left out: this host has no {entry:?}"),
        }
    }
}

/// The walk of a held read stops at a link of `proc` that leads to a held place, on the running kernel's own
/// `proc`: a task's `root` prints an absolute text, and the walk turns it down where it reads that text, with
/// the error that names the link. The link `self`, whose text is relative, is followed to the task's own
/// directory.
#[test]
fn the_walk_of_a_held_read_stops_at_a_task_s_root_link_on_the_running_kernel() {
    let proc = Path::new("/proc");
    if uncovered(proc, &proc.join("self/root")) != Some(true) {
        not_run(
            "a mount stands on this host's way to its own task directory, or the host has none",
        );
        return;
    }
    let through = super::binder::pinned(&proc.join("self/root/proc/sys/kernel/osrelease"));
    assert_eq!(
        through.err().map(|error| (error.kind(), error.to_string())),
        Some((
            io::ErrorKind::Other,
            "a link of proc that leads to a held place".to_owned()
        )),
        "the walk through the task's `root` link"
    );
    let own = super::binder::pinned(&proc.join("self/stat"));
    assert!(
        own.is_ok_and(|walk| walk.missed.is_none()),
        "the walk through the link `self`, whose text is relative"
    );
}

/// The text of a held file counts only where the descriptor that is read shows its whole place, as the held one
/// does. Where the kernel reports no mount for one of the two, the reopen of an ordinary read takes them for
/// one file by device and inode alone, which is no proof for a read of evidence: the read is refused. The
/// mount is withheld from both looks, from the held descriptor's alone and from the read descriptor's alone,
/// so a comparison that asks one of the two alone reads where this one refuses.
#[test]
fn a_held_text_is_read_only_where_both_descriptors_show_their_whole_place() {
    let fixture = Fixture::new(512);
    let host = &fixture.host;
    tabled(&fixture, WHOLE);
    assert_eq!(
        host.shown_instance().as_deref(),
        Some(INSTANCE),
        "premise: the tag reads where the kernel reports each mount"
    );
    // The judgment's own looks read whole. The reopen looks at the descriptor it reads first and at the held
    // one behind it.
    let withheld = |arm: &dyn Fn()| {
        SPARED.set(64);
        arm();
        let read = host.shown_instance();
        let left = (UNPLACED.take().is_some(), PLACES_SPARED.replace(0));
        UNREPORTED.set(0);
        SPARED.set(0);
        (read, left)
    };
    assert_eq!(
        withheld(&|| UNREPORTED.set(libc::STATX_MNT_ID)),
        (None, (false, 0)),
        "the tag where the kernel reports no mount for the held descriptor and for the one that is read"
    );
    assert_eq!(
        withheld(&|| {
            PLACES_SPARED.set(1);
            UNREPORTED.set(libc::STATX_MNT_ID);
        }),
        (None, (false, 0)),
        "the tag where the kernel reports no mount for the held descriptor alone"
    );
    assert_eq!(
        withheld(&|| UNPLACED.set(Some((false, libc::EOPNOTSUPP)))),
        (None, (false, 0)),
        "the tag where the kernel does not report the place of the descriptor that is read, and reports \
         the held one's whole"
    );
}

/// A look at the descriptor of an entry that stands fails with `ENOENT` behind the verdict: the walk's own
/// look at the class passes, and the look that the held read takes at the kept descriptor fails. The entry is
/// then unread, and never absent: only a name that its held directory lacks is the kernel's absence, so the
/// class that stands reads as no answer and not as a host with no guest IOMMU. The error names the look.
#[test]
fn a_failed_look_at_an_entry_that_stands_is_unread_and_never_the_kernel_s_absence() {
    let fixture = Fixture::new(512);
    let host = &fixture.host;
    tabled(&fixture, WHOLE);
    let class = host.sys.join("class/iommu");
    fs::create_dir(class.join("dmar0")).unwrap();
    assert_eq!(
        host.guest_iommu(),
        Some(true),
        "premise: the class lists a unit"
    );
    let named = fs::canonicalize(&class).unwrap().display().to_string();
    // The second `fstat` of the class is the held read's look behind the verdict: the first is the walk's.
    let look = StandIn::not_found("fstat", &named, 1);
    let held = host.held(&class).map(drop).map_err(|error| {
        let look = BehindOpen::of(&error).map(|cause| cause.operation);
        (error.kind(), look)
    });
    let asked = look.asked_of(&named);
    drop(look);
    assert_eq!(
        asked,
        [("fstat", false), ("fstatfs", false), ("fstat", true)],
        "premise: the walk looked at the class and at its file system, and the look behind the verdict failed"
    );
    assert_eq!(
        held,
        Err((io::ErrorKind::Other, Some("fstat"))),
        "the held class, as the kind of its error and the look that the error names"
    );
    let look = StandIn::not_found("fstat", &named, 1);
    let unit = host.guest_iommu();
    let failed = look.asked_of(&named).contains(&("fstat", true));
    drop(look);
    assert!(failed, "premise: the look behind the verdict failed");
    assert_eq!(
        unit, None,
        "the guest IOMMU's answer where the look at the class's kept descriptor fails with ENOENT"
    );
}

/// A name that is absent at the walk and stands at the verdict is no absence. The class is absent when the walk
/// looks it up and is made at the table's read; the held read looks for the name once more in its held
/// directory behind the verdict, finds it, and gives no answer where an absent class is a host with no guest
/// IOMMU.
#[test]
fn a_name_that_comes_between_the_walk_and_the_verdict_is_no_absence() {
    let fixture = Fixture::new(512);
    let host = &fixture.host;
    tabled(&fixture, WHOLE);
    let class = host.sys.join("class/iommu");
    fs::remove_dir_all(&class).unwrap();
    assert_eq!(
        host.guest_iommu(),
        Some(false),
        "premise: an absent class reads as no guest IOMMU"
    );
    let came = Rc::new(Cell::new(false));
    let (once, made) = (Rc::clone(&came), class.clone());
    TABLE_READ.set(Some(Box::new(move |_: &Path| {
        if !once.replace(true) {
            fs::create_dir(&made).unwrap();
        }
    })));
    let read = host.guest_iommu();
    TABLE_READ.set(None);
    assert!(came.get(), "premise: the table was read behind the walk");
    assert_eq!(
        read, None,
        "the guest IOMMU's answer where the class comes between the walk and the verdict"
    );
}

/// The walk goes through the base under one name, and at the table's read the same directory on the same mount
/// stands under another name, where the base now leads and where the table prints its mount. The name the walk
/// resolved lies below no record of that mount, so the read is turned down, though each object is the one the
/// table's judgment shows. The moved base reads by itself behind the move.
#[test]
fn a_base_moved_between_the_walk_and_the_table_s_read_is_turned_down() {
    let fixture = Fixture::new(4096);
    let host = &fixture.host;
    let views = fixture.root.join("views");
    let (old, new) = (views.join("old"), views.join("new"));
    fs::create_dir(&views).unwrap();
    fs::rename(&host.sys, &old).unwrap();
    symlink(&old, &host.sys).unwrap();
    let table = |at: &str| {
        format!(
            "20 1 259:1 / / rw - xfs /dev/nvme0n1p1 rw\n\
             21 20 0:25 / /views/{at} rw - sysfs sysfs rw\n\
             22 20 0:24 / /proc rw - proc proc rw\n"
        )
    };
    tabled(&fixture, &table("old"));
    let _own = kernels_own(host, 22, Vec::new());
    assert_eq!(
        host.shown_instance().as_deref(),
        Some(INSTANCE),
        "premise: the tag reads below a base that is a link to the place the table prints"
    );
    // The table prints the mount at its new place, and the base moves there once the walk holds an object
    // below it.
    fixture.file("proc/thread-self/mountinfo", &table("new"));
    let moved = Rc::new(Cell::new(false));
    let (once, base) = (Rc::clone(&moved), host.sys.clone());
    let (from, to) = (fs::canonicalize(&old).unwrap(), new.clone());
    OPENED.set(Some(Box::new(move |at: &Path| {
        if at != from && at.starts_with(&from) && !once.replace(true) {
            fs::rename(&from, &to).unwrap();
            fs::remove_file(&base).unwrap();
            symlink(&to, &base).unwrap();
        }
    })));
    let read = host.shown_instance();
    OPENED.set(None);
    assert!(
        moved.get(),
        "premise: the base moved behind the walk's first hold"
    );
    assert_eq!(
        read, None,
        "the tag where the walk went through the base's old name and the table prints its mount at the new one"
    );
    let _own = kernels_own(host, 22, Vec::new());
    assert_eq!(
        host.shown_instance().as_deref(),
        Some(INSTANCE),
        "the tag below the moved base, read by itself"
    );
}

/// The base is a link. Between the walk and the table's read the directory it names is put aside, and another
/// directory of the same stated mount takes its name, with a tag of another text. The judgment then walks from
/// the new directory, while every descriptor the walk kept stands below the old one, each on the mount the
/// judgment accepts and under the name the table prints. The read is refused: no entry of the walk is the
/// directory the cover check walked from. Each directory reads by itself, ahead of the turn and behind it.
#[test]
fn a_base_turned_to_another_directory_behind_the_walk_is_not_the_one_the_judgment_walked_from() {
    let fixture = Fixture::new(4096);
    let host = &fixture.host;
    let views = fixture.root.join("views");
    let (now, next, aside) = (views.join("now"), views.join("next"), views.join("aside"));
    fs::create_dir(&views).unwrap();
    fs::rename(&host.sys, &now).unwrap();
    symlink(&now, &host.sys).unwrap();
    tabled(
        &fixture,
        "20 1 259:1 / / rw - xfs /dev/nvme0n1p1 rw\n\
         21 20 0:25 / /views/now rw - sysfs sysfs rw\n\
         22 20 0:24 / /proc rw - proc proc rw\n",
    );
    // The other directory holds the tag alone, with another text, and the ID of the same mount.
    let other = "i-0fedcba9876543210";
    let tag = Path::new(TAG);
    fs::create_dir_all(next.join(tag.parent().unwrap())).unwrap();
    fs::write(next.join(tag), format!("{other}\n")).unwrap();
    fs::write(next.join(PLANTED_BASE), "21\n").unwrap();
    let _own = kernels_own(host, 22, Vec::new());
    assert_eq!(
        host.shown_instance().as_deref(),
        Some(INSTANCE),
        "premise: the tag below the directory the base names first"
    );
    let turned = Rc::new(Cell::new(false));
    let once = Rc::clone(&turned);
    let (from, to, put) = (now.clone(), aside.clone(), next.clone());
    TABLE_AHEAD.set(Some(Box::new(move |_: &Path| {
        if !once.replace(true) {
            fs::rename(&from, &to).unwrap();
            fs::rename(&put, &from).unwrap();
        }
    })));
    let read = host.shown_instance();
    TABLE_AHEAD.set(None);
    assert!(turned.get(), "premise: the table was read behind the walk");
    assert_eq!(
        read, None,
        "the tag where the base's directory at the table's read is another one than the walk went through"
    );
    assert_eq!(
        host.shown_instance().as_deref(),
        Some(other),
        "the tag below the directory that took the base's name, read by itself"
    );
}

const CHILD_DEADLINE: Duration = Duration::from_secs(60);
/// The descriptors that a case's limit leaves free, and the levels of the directories a case makes below its
/// scratch, which are more.
const LEFT_FREE: libc::rlim_t = 6;
const LEVELS: usize = 16;

/// The process's soft limit of open descriptors, lowered to [`LEFT_FREE`] past the lowest free one until the
/// value drops. The limit is the process's, so a caller runs inside a one-case child.
struct FewDescriptors(libc::rlimit);

impl FewDescriptors {
    fn set() -> Self {
        let probe = fs::File::open("/").unwrap();
        let free = libc::rlim_t::try_from(probe.as_raw_fd()).unwrap();
        drop(probe);
        let mut kept = libc::rlimit {
            rlim_cur: 0,
            rlim_max: 0,
        };
        // SAFETY: `kept` is writable for one record.
        assert_eq!(
            unsafe { libc::getrlimit(libc::RLIMIT_NOFILE, &mut kept) },
            0
        );
        let low = libc::rlimit {
            rlim_cur: free + LEFT_FREE,
            ..kept
        };
        // SAFETY: `low` is one initialized record.
        assert_eq!(unsafe { libc::setrlimit(libc::RLIMIT_NOFILE, &low) }, 0);
        let lowered = Self(kept);
        // A descriptor in use above the lowest free one would leave fewer.
        let probes: Vec<_> = (0..LEFT_FREE).map(|_| fs::File::open("/")).collect();
        assert!(
            probes.iter().all(Result::is_ok) && fs::File::open("/").is_err(),
            "premise: {LEFT_FREE} descriptors open under the limit, and no more"
        );
        lowered
    }
}

impl Drop for FewDescriptors {
    fn drop(&mut self) {
        // SAFETY: the record is the one `getrlimit` filled.
        unsafe { libc::setrlimit(libc::RLIMIT_NOFILE, &self.0) };
    }
}

/// Runs `body` with [`LEFT_FREE`] descriptors free, and puts the limit back where it returns or unwinds.
fn with_few_descriptors<R>(body: impl FnOnce() -> R) -> R {
    let _few = FewDescriptors::set();
    body()
}

/// The walk keeps a descriptor of each entry for a held read alone. The walk of the state-directory rule closes
/// each entry's as it leaves the entry, so it passes a path of more names than the process may open further
/// descriptors.
#[test]
fn the_state_directory_rule_passes_a_path_of_more_names_than_the_process_may_open_descriptors() {
    exact_child::run(
        "bind::held_tie_tests::the_state_directory_rule_passes_a_path_of_more_names_than_the_process_may_open_descriptors",
        CHILD_DEADLINE,
        || {
            let scratch = crate::scratch::own_dir(&private_base(), "deep-walk", 0o700);
            let deep = (0..LEVELS).fold(scratch.clone(), |above, level| {
                above.join(format!("level-{level}"))
            });
            fs::DirBuilder::new()
                .recursive(true)
                .mode(0o700)
                .create(&deep)
                .unwrap();
            let owner = euid();
            let unbounded = private_canonical(&deep, owner);
            let bounded = with_few_descriptors(|| private_canonical(&deep, owner));
            fs::remove_dir_all(&scratch).unwrap();
            assert_eq!(
                unbounded.as_ref(),
                Ok(&deep),
                "premise: the rule passes the path"
            );
            assert_eq!(
                bounded,
                Ok(deep),
                "the rule's walk of more than {LEVELS} names where {LEFT_FREE} descriptors are free"
            );
        },
    );
}

/// A held read whose walk meets the limit of descriptors is unread, and never the kernel's absence: the walk
/// keeps a descriptor of each entry until the verdict, and the error of the one it cannot take is the limit's
/// own. The entry is a directory the case makes more levels below `sys` than the limit leaves descriptors,
/// whatever the depth of the fixture's own path. It is held ahead of the limit and again once the limit is
/// lifted.
#[test]
fn a_held_read_whose_walk_meets_the_limit_of_descriptors_is_unread_and_never_absent() {
    exact_child::run(
        "bind::held_tie_tests::a_held_read_whose_walk_meets_the_limit_of_descriptors_is_unread_and_never_absent",
        CHILD_DEADLINE,
        || {
            let fixture = Fixture::new(512);
            let host = &fixture.host;
            tabled(&fixture, WHOLE);
            let deep = (0..LEVELS).fold(host.sys.join("deep"), |above, level| {
                above.join(format!("level-{level}"))
            });
            fs::create_dir_all(&deep).unwrap();
            let read = || {
                let held = host.held(&deep).map(drop);
                held.map_err(|error| {
                    (
                        error.kind() == io::ErrorKind::NotFound,
                        error.raw_os_error(),
                    )
                })
            };
            let ahead = read();
            let at_the_limit = with_few_descriptors(read);
            let behind = read();
            assert_eq!(
                (ahead, behind),
                (Ok(()), Ok(())),
                "premise: the held directory ahead of the limit and behind it"
            );
            assert_eq!(
                at_the_limit,
                Err((false, Some(libc::EMFILE))),
                "the held directory, {LEVELS} levels below `sys`, as whether its error is an absent name's \
                 and the error's number, where {LEFT_FREE} descriptors are free"
            );
        },
    );
}

/// The sysfs mount printed at `views/real`, where a case's base leads by a link.
const AT_REAL: &str = "20 1 259:1 / / rw - xfs /dev/nvme0n1p1 rw\n\
                       21 20 0:25 / /views/real rw - sysfs sysfs rw\n\
                       22 20 0:24 / /proc rw - proc proc rw\n";

/// Puts the fixture's `sys` at `views/real`, makes the base a link with the text `text` gives for that
/// directory, and plants the table of [`AT_REAL`]. Returns `views` and `views/real`.
fn linked_base(fixture: &Fixture, text: impl Fn(&Path) -> PathBuf) -> (PathBuf, PathBuf) {
    let views = fixture.root.join("views");
    let real = views.join("real");
    fs::create_dir(&views).unwrap();
    fs::rename(&fixture.host.sys, &real).unwrap();
    symlink(text(&real), &fixture.host.sys).unwrap();
    tabled(fixture, AT_REAL);
    (views, real)
}

/// A cover stands at the base when the walk starts and holds `devices` as a link whose text leads through
/// the base again to another directory of the genuine `sys`. The cover is gone when the walk follows that
/// text: the walk then passes the genuine base and ends at another file, on the mount that answers, below the
/// place the table prints. The base of the walk is where the base as spelled was resolved, which is the
/// cover, so the other file's text is no instance ID. The genuine base reads by itself ahead of the cover
/// and behind it.
#[test]
fn a_cover_s_link_that_leads_through_the_genuine_base_to_another_file_gives_no_instance_id() {
    let fixture = Fixture::new(512);
    let host = &fixture.host;
    let (views, real) = linked_base(&fixture, Path::to_owned);
    let cover = views.join("cover");
    fs::create_dir(&cover).unwrap();
    symlink(host.sys.join("decoy"), cover.join("devices")).unwrap();
    let other = "i-0fedcba9876543210";
    let decoy = real
        .join("decoy")
        .join(Path::new(TAG).strip_prefix("devices").unwrap());
    fs::create_dir_all(decoy.parent().unwrap()).unwrap();
    fs::write(&decoy, format!("{other}\n")).unwrap();
    let _own = kernels_own(
        host,
        22,
        vec![(cover.clone(), 24), (cover.join("devices"), 24)],
    );
    assert_eq!(
        host.shown_instance().as_deref(),
        Some(INSTANCE),
        "premise: the tag below the genuine base"
    );
    // The cover stands at the base, and is gone once the walk holds it.
    fs::remove_file(&host.sys).unwrap();
    symlink(&cover, &host.sys).unwrap();
    let gone = Rc::new(Cell::new(false));
    let (once, base, held, genuine) = (Rc::clone(&gone), host.sys.clone(), cover, real);
    OPENED.set(Some(Box::new(move |at: &Path| {
        if at == held && !once.replace(true) {
            fs::remove_file(&base).unwrap();
            symlink(&genuine, &base).unwrap();
        }
    })));
    let read = host.shown_instance();
    OPENED.set(None);
    assert!(gone.get(), "premise: the walk held the cover at the base");
    assert_eq!(
        read, None,
        "the instance ID where the walk left a cover at the base by the cover's link and ended at another \
         file below the genuine base"
    );
    assert_eq!(
        host.shown_instance().as_deref(),
        Some(INSTANCE),
        "the tag below the genuine base, read by itself behind the cover"
    );
}

/// A base whose spelling visits its directory, leaves the mount and comes back is read: the base of the walk
/// is where the base as spelled was resolved, its own link followed to the end, and the directory outside the
/// mount lies ahead of it. The same spelling is turned down where it ends at another directory than the one
/// the judgment walked from: here at a directory below it, on the same mount, which holds a tag of another
/// text, with the base's link turned to the accepted directory at the table's read.
#[test]
fn a_base_whose_spelling_leaves_its_mount_and_comes_back_is_read() {
    let fixture = Fixture::new(512);
    let host = &fixture.host;
    let (_, real) = linked_base(&fixture, |real| real.join("../real"));
    let _own = kernels_own(host, 22, Vec::new());
    let tag = host.sys.join(TAG);
    assert!(
        host.kernel(&tag).is_ok(),
        "premise: the table's judgment shows the tag below a base whose link steps out of the mount and back"
    );
    assert_eq!(refused(host, &tag), None, "the held tag");
    assert_eq!(host.shown_instance().as_deref(), Some(INSTANCE));
    // The other side: the same spelling ends below the accepted directory while the walk runs.
    let other = "i-0fedcba9876543210";
    let decoy = real.join("decoy").join(TAG);
    fs::create_dir_all(decoy.parent().unwrap()).unwrap();
    fs::write(&decoy, format!("{other}\n")).unwrap();
    fs::remove_file(&host.sys).unwrap();
    symlink(real.join("../real/decoy"), &host.sys).unwrap();
    let turned = Rc::new(Cell::new(false));
    let (once, base, back) = (Rc::clone(&turned), host.sys.clone(), real.join("../real"));
    TABLE_AHEAD.set(Some(Box::new(move |_: &Path| {
        if !once.replace(true) {
            fs::remove_file(&base).unwrap();
            symlink(&back, &base).unwrap();
        }
    })));
    let read = host.shown_instance();
    TABLE_AHEAD.set(None);
    assert!(turned.get(), "premise: the table was read behind the walk");
    assert_eq!(
        read, None,
        "the tag where the same spelling ended at a directory below the accepted one while the walk ran"
    );
}

/// The tie of the base looks once at the base as spelled, and that look gives the directory and the mount it
/// stands on together. Here that look sees the base's directory on another mount than the whole one, as a
/// bind of the same directory is, while the table's record and every later look, the walk's among them, show
/// the whole mount. The read is refused: the place the judgment accepted is one observation, and its mount is
/// not the whole mount's.
#[test]
fn a_base_that_the_tie_saw_on_another_mount_than_the_whole_one_is_refused() {
    let fixture = Fixture::new(512);
    let host = &fixture.host;
    linked_base(&fixture, Path::to_owned);
    let _own = kernels_own(host, 22, Vec::new());
    assert_eq!(
        host.shown_instance().as_deref(),
        Some(INSTANCE),
        "premise: the tag where each look at the base shows the whole mount"
    );
    drop(_own);
    let own = kernels_own(host, 22, Vec::new());
    let spelled = host.sys.clone();
    let stated = STOOD.take().unwrap();
    drop(own);
    let mut stated = stated;
    let _tied = Stated::by(move |path| match path == spelled {
        true => Some(99),
        false => stated(path),
    });
    assert_eq!(
        host.shown_instance(),
        None,
        "the tag where the tie's look at the base as spelled saw mount 99 and the walk stands on mount 21"
    );
}

/// Runs `read` once for each look at the place of an open file that `read` makes behind the judgment of
/// `entry`, the looks of the held read of `entry` first, with that one look answering `ENOENT`, and returns
/// what each run read. It ends at the first ordinal for which the read makes no such look.
fn with_each_look_failing<T>(entry: &Path, read: impl Fn() -> T) -> Vec<T> {
    let mut answers = Vec::new();
    for spared in 0.. {
        let (held, armed) = (entry.to_owned(), Cell::new(false));
        JUDGED.set(Some(Box::new(move |judged: &Path| {
            if judged == held && !armed.replace(true) {
                PLACES_SPARED.set(spared);
                UNPLACED.set(Some((false, libc::ENOENT)));
            }
        })));
        let answer = read();
        JUDGED.set(None);
        PLACES_SPARED.set(0);
        if UNPLACED.take().is_some() {
            break;
        }
        answers.push(answer);
    }
    answers
}

/// A file that stands is held, and one look at its open descriptor behind the hold answers `ENOENT`: each look
/// that the read makes, in its turn. The file is then unread, and never absent, for the two readers that take
/// an absent file as an answer and that a fixture's host runs. The no-IOMMU parameter holds `Y`:
/// `Binder::vfio_ready` reads an absent parameter as the unsafe mode off, so its read is an error of another
/// kind than `NotFound`. The switch of soft offlining holds `1`: an absent switch beside no
/// `memory_failure_recovery` is a kernel that offlines no page, so `soft_offline` gives an error.
#[test]
fn a_look_at_a_held_file_that_answers_not_there_is_unread_and_never_the_file_s_absence() {
    let fixture = Fixture::new(512);
    let host = &fixture.host;
    let parameter = host
        .sys
        .join("module/vfio/parameters/enable_unsafe_noiommu_mode");
    fixture.file(
        "sys/module/vfio/parameters/enable_unsafe_noiommu_mode",
        "Y\n",
    );
    fixture.file("proc/sys/vm/enable_soft_offline", "1\n");
    let switch = host.proc.join("sys/vm/enable_soft_offline");
    let read = || {
        host.shown_text(&parameter, ATTRIBUTE_BYTES)
            .map_err(|error| error.kind() == io::ErrorKind::NotFound)
    };
    let offline = || host.soft_offline().map_err(|_| ());
    assert_eq!(
        (read(), offline()),
        (Ok("Y".to_owned()), Ok(Some(true))),
        "premise: (the parameter's text, the answer on soft offlining) where each look answers"
    );
    let parameters = with_each_look_failing(&parameter, read);
    let switches = with_each_look_failing(&switch, offline);
    assert!(
        parameters.len() >= 2 && switches.len() >= 2,
        "premise: each read looks at the place of the file it reads and of the held one: {} and {} looks",
        parameters.len(),
        switches.len()
    );
    assert!(
        parameters.iter().all(|read| *read == Err(false)),
        "the parameter's read, as whether its error is an absent name's, for each look that fails: \
         {parameters:?}"
    );
    assert!(
        switches.iter().all(|answer| *answer == Err(())),
        "the answer on soft offlining for each look that fails: {switches:?}"
    );
}

/// Scripts the next call of `operation` through the guard of an open object, on the object whose name ends
/// with `at`, to answer `ENOENT`, once. Returns whether the guard was asked for that call.
fn failing_once(operation: &'static str, at: &'static str) -> Rc<Cell<bool>> {
    let asked = Rc::new(Cell::new(false));
    let once = Rc::clone(&asked);
    STAND_IN_READ.set(Some(Box::new(move |called, opened| {
        let named = matches!(opened, Opened::Named(name) if Path::new(name).ends_with(at));
        (called == operation && named && !once.replace(true)).then_some(libc::ENOENT)
    })));
    asked
}

/// A listing of a held directory, a look at a pinned link, a read of the link's text and a read of a held
/// file's bytes that answer `ENOENT` are the object unread, for the readers that take an absent name as an
/// answer. The IOMMU class holds a unit: an absent class is a host with no guest IOMMU. A function's `driver`
/// link stands: an absent link is a function with no driver. The soft-offlining switch holds `1`: an absent
/// switch is a kernel that offlines no page. Each failure is scripted at the guard that the call goes
/// through, so each arm holds that the guard was asked.
#[test]
fn a_listing_a_link_s_look_and_a_read_that_answer_not_there_behind_their_hold_are_unread() {
    let fixture = Fixture::new(512);
    let host = &fixture.host;
    fs::create_dir(host.sys.join("class/iommu/dmar0")).unwrap();
    fixture.file("proc/sys/vm/enable_soft_offline", "1\n");
    let table = host.mount_table().unwrap();
    let mounts = Mounts::of(&table, host).unwrap();
    let driver = || host.driver_link_in(&mounts, BDF);
    let offline = || host.soft_offline().map_err(|_| ());
    assert_eq!(
        (host.guest_iommu(), driver(), offline()),
        (Some(true), Some(Some("nvme".to_owned())), Ok(Some(true))),
        "premise: (the guest IOMMU's answer, the function's driver, the answer on soft offlining)"
    );
    let asked = failing_once("list", "class/iommu");
    let unit = host.guest_iommu();
    assert!(
        asked.get(),
        "premise: the class's listing went through the guard"
    );
    assert_eq!(
        unit, None,
        "the guest IOMMU's answer where the class's listing answers ENOENT"
    );
    for operation in ["fstat", "readlink"] {
        let asked = failing_once(operation, "driver");
        let bound = driver();
        assert!(
            asked.get(),
            "premise: the link's {operation} went through the guard"
        );
        assert_eq!(
            bound, None,
            "the function's driver where the link's {operation} answers ENOENT"
        );
    }
    let asked = failing_once("read", "vm/enable_soft_offline");
    let switch = offline();
    STAND_IN_READ.set(None);
    assert!(
        asked.get(),
        "premise: the switch's read went through the guard"
    );
    assert_eq!(
        switch,
        Err(()),
        "the answer on soft offlining where the read of the switch's bytes answers ENOENT"
    );
}

/// A function's group has both group devices, `<group>` and `noiommu-<group>`, so its one device cannot be
/// told and the function reads as unknown. A look at an open `dev` file that answers `ENOENT` is that file
/// unread, and the function stays unknown. Read as absent, the first's number would leave the no-IOMMU
/// device alone, which is a function under no IOMMU, and the second's would leave the first, a function
/// under one.
#[test]
fn a_look_at_a_group_device_s_number_that_answers_not_there_leaves_the_function_unknown() {
    let fixture = Fixture::new(512);
    let host = &fixture.host;
    let pci = host.pci(BDF);
    fs::remove_file(pci.join("driver")).unwrap();
    let drivers = host.sys.join("bus/pci/drivers");
    symlink(drivers.join(super::VFIO), pci.join("driver")).unwrap();
    fs::create_dir(host.sys.join("class/iommu/dmar0")).unwrap();
    let group = group_of(BDF);
    let number = |prefix: &str| format!("class/vfio/{prefix}{group}/dev");
    fixture.file(&format!("sys/{}", number("noiommu-")), "1:3\n");
    assert_eq!(
        host.under_iommu(BDF),
        Some(false),
        "premise: the function's one group device is the no-IOMMU one"
    );
    fixture.file(&format!("sys/{}", number("")), "1:3\n");
    assert_eq!(
        host.under_iommu(BDF),
        None,
        "premise: sysfs names both group devices"
    );
    let answers = with_each_look_failing(&host.sys.join(number("")), || host.under_iommu(BDF));
    assert!(
        answers.len() >= 4,
        "premise: the read of each number looks at the place of the file it reads and of the held one: {} \
         looks",
        answers.len()
    );
    assert!(
        answers.iter().all(Option::is_none),
        "whether the function stands under an IOMMU, for each look at a group device's number that fails: \
         {answers:?}"
    );
}

/// The capture lists the directory of the ENI's device through the descriptor it holds, and takes an absent
/// directory on to the device's flags. A listing of the held directory that answers `ENOENT` is the
/// directory unread: the capture refuses with `"upper"`, as for an entry it cannot read, where a listing
/// read as absent would pass a device that others may be stacked on.
#[test]
fn a_listing_of_the_eni_s_held_directory_that_answers_not_there_refuses_the_capture() {
    let captured = |failing: bool| {
        let fixture = Fixture::new(512);
        let kernel = FakeKernel::new(&fixture.host);
        let asked = failing.then(|| failing_once("list", "class/net/ens6"));
        let captured = fixture.host.net_state(&kernel, "ens6").map(drop);
        STAND_IN_READ.set(None);
        (captured, asked.map(|asked| asked.get()))
    };
    assert_eq!(
        captured(false),
        (Ok(()), None),
        "premise: the fixture's device is admitted"
    );
    assert_eq!(
        captured(true),
        (Err(EniError::Unverifiable("upper")), Some(true)),
        "(the capture, whether the listing went through the guard) where the listing of the device's held \
         directory answers ENOENT"
    );
}

/// The walk misses a name under a cover of an intermediate directory, and the cover is gone when the answer is
/// given. The directory that stands there then lacks a name too: the same one, for the IOMMU class, and a
/// later one, for a group device's number. Neither is the kernel's absence: the walk's own directory, where
/// its lookup missed, stands on the cover, and no second walk's miss takes its place.
#[test]
fn a_miss_under_a_cover_that_is_gone_is_no_absence_whatever_the_next_directory_lacks() {
    let fixture = Fixture::new(512);
    let host = &fixture.host;
    tabled(&fixture, WHOLE);
    let (class, real, cover) = (
        host.sys.join("class"),
        host.sys.join("real-class"),
        host.sys.join("cover-class"),
    );
    fs::rename(&class, &real).unwrap();
    fs::create_dir(&cover).unwrap();
    fs::remove_dir_all(real.join("iommu")).unwrap();
    fs::create_dir_all(real.join("vfio/7")).unwrap();
    let number = class.join("vfio/7/dev");
    symlink("real-class", &class).unwrap();
    let _own = kernels_own(host, 22, vec![(cover.clone(), 24)]);
    assert_eq!(
        (host.guest_iommu(), refused(host, &number)),
        (Some(false), Some(io::ErrorKind::NotFound)),
        "premise: (the guest IOMMU's answer, the group device's number) where the kernel's class lacks each"
    );
    let covered = |read: &dyn Fn() -> Option<bool>| {
        fs::remove_file(&class).unwrap();
        symlink("cover-class", &class).unwrap();
        let gone = Rc::new(Cell::new(false));
        let (once, link, held) = (Rc::clone(&gone), class.clone(), cover.clone());
        OPENED.set(Some(Box::new(move |at: &Path| {
            if at == held && !once.replace(true) {
                fs::remove_file(&link).unwrap();
                symlink("real-class", &link).unwrap();
            }
        })));
        let read = read();
        OPENED.set(None);
        assert!(gone.get(), "premise: the walk held the cover's directory");
        read
    };
    assert_eq!(
        covered(&|| host.guest_iommu()),
        None,
        "the guest IOMMU's answer where the class missed under a cover that is gone"
    );
    assert_eq!(
        covered(&|| refused(host, &number).map(|kind| kind == io::ErrorKind::NotFound)),
        Some(false),
        "whether the group device's number is absent where `vfio` missed under a cover that is gone and the \
         kernel's own group lacks `dev`"
    );
}

/// The walk misses a name in a directory that it holds, and another directory of the same mount stands at
/// that directory's name when the answer is given. Held anew by its name, the directory is another one than
/// the walk's, and the name is not absent, whatever the second directory holds: with the name in it, where a
/// lookup in the walk's own directory alone would miss again, and with the name missing in it too, where a
/// lookup in the second directory alone would miss. The class that stays reads as the kernel's absence ahead
/// of the swap, and the class that stands reads by itself behind it.
#[test]
fn a_directory_put_in_the_place_of_the_one_that_lacks_a_name_is_no_absence() {
    for (with_the_name, behind) in [(true, Some(true)), (false, Some(false))] {
        let fixture = Fixture::new(512);
        let host = &fixture.host;
        tabled(&fixture, WHOLE);
        let (class, old, new) = (
            host.sys.join("class"),
            host.sys.join("old-class"),
            host.sys.join("new-class"),
        );
        fs::remove_dir_all(class.join("iommu")).unwrap();
        fs::create_dir(&new).unwrap();
        if with_the_name {
            fs::create_dir_all(new.join("iommu/dmar0")).unwrap();
        }
        let _own = kernels_own(host, 22, Vec::new());
        assert_eq!(
            (host.guest_iommu(), refused(host, &class.join("iommu"))),
            (Some(false), Some(io::ErrorKind::NotFound)),
            "premise: (the guest IOMMU's answer, the class's held read) where the kernel's class lacks \
             `iommu`"
        );
        let swapped = Rc::new(Cell::new(false));
        let (once, held) = (Rc::clone(&swapped), class.clone());
        OPENED.set(Some(Box::new(move |at: &Path| {
            if at == held && !once.replace(true) {
                fs::rename(&held, &old).unwrap();
                fs::rename(&new, &held).unwrap();
            }
        })));
        let unit = host.guest_iommu();
        OPENED.set(None);
        assert!(
            swapped.get(),
            "premise: the walk held the directory that lacks the name"
        );
        assert_eq!(
            unit, None,
            "the guest IOMMU's answer where the walk missed `iommu` in a class that another class stands \
             in the place of, the second with the name: {with_the_name}"
        );
        assert_eq!(
            host.guest_iommu(),
            behind,
            "the guest IOMMU's answer behind the swap, by a walk of the class that stands, with the name: \
             {with_the_name}"
        );
    }
}

/// A name of the base's own spelling is missing: the `sys` base is gone from the fixture's root. No entry
/// below it is absent by that, since no directory of an accepted mount was held to lack a name: the held
/// read gives an error of another kind, and the readers that take an absent name as an answer give none.
#[test]
fn a_miss_in_the_base_s_own_spelling_is_no_absence() {
    let fixture = Fixture::new(512);
    let host = &fixture.host;
    tabled(&fixture, WHOLE);
    let _own = kernels_own(host, 22, Vec::new());
    let class = host.sys.join("class/iommu");
    fs::remove_dir_all(&class).unwrap();
    assert_eq!(
        (host.guest_iommu(), refused(host, &class)),
        (Some(false), Some(io::ErrorKind::NotFound)),
        "premise: (the guest IOMMU's answer, the class's held read) where the kernel's class lacks `iommu`"
    );
    fs::rename(&host.sys, fixture.root.join("sys-gone")).unwrap();
    let kind = refused(host, &class);
    assert!(
        kind.is_some_and(|kind| kind != io::ErrorKind::NotFound),
        "the class's held read where the root directory lacks `sys`: {kind:?}"
    );
    assert_eq!(
        host.guest_iommu(),
        None,
        "the guest IOMMU's answer where the root directory lacks `sys`"
    );
}

/// An entry spelled past its last name, as `class/iommu/` and `class/iommu/.` are, names no child of a
/// directory, and a miss on its way is no absence: the held read turns it down as an input it does not
/// take. The same name with nothing behind it reads as absent, and the spelling reads where the directory
/// stands.
#[test]
fn a_miss_on_the_way_of_an_entry_spelled_past_its_last_name_is_turned_down_and_is_no_absence() {
    let fixture = Fixture::new(512);
    let host = &fixture.host;
    tabled(&fixture, WHOLE);
    let _own = kernels_own(host, 22, Vec::new());
    let class = host.sys.join("class");
    for spelled in ["iommu/", "iommu/."] {
        assert_eq!(
            refused(host, &class.join(spelled)),
            None,
            "premise: the held read of `class/{spelled}` where the directory stands"
        );
    }
    fs::remove_dir_all(class.join("iommu")).unwrap();
    assert_eq!(
        refused(host, &class.join("iommu")),
        Some(io::ErrorKind::NotFound),
        "premise: the held read of `class/iommu` where the class lacks the name"
    );
    for spelled in ["iommu/", "iommu/.", "iommu/../iommu"] {
        assert_eq!(
            refused(host, &class.join(spelled)),
            Some(io::ErrorKind::InvalidInput),
            "the held read of `class/{spelled}` where the class lacks `iommu`"
        );
    }
}

/// The listing of the network class reads each device's `address` by name, and its own steps are looks at a
/// directory that is open: a listing of the held class that answers `ENOENT` is the class unread, and no
/// absent name.
#[test]
fn a_listing_of_the_held_network_class_that_answers_not_there_is_the_class_unread() {
    let fixture = Fixture::new(512);
    let host = &fixture.host;
    let listed = || host.netdevs_with_mac([0; 6]).map_err(|error| error.kind());
    assert_eq!(
        listed(),
        Ok(Vec::new()),
        "premise: the class lists, and no device carries the address"
    );
    let asked = failing_once("list", "class/net");
    let unread = listed();
    STAND_IN_READ.set(None);
    assert_eq!(
        (asked.get(), unread),
        (true, Err(io::ErrorKind::Other)),
        "(whether the class's listing went through the guard of an open object, the devices of an address) \
         where the listing answers ENOENT"
    );
}

/// A reader that lists a held directory, or looks a child up in it, takes a duplicate of the descriptor it
/// holds, and the duplicate's look is a look at the directory that is open. The network class is held, and
/// the look of its duplicate answers `ENOENT`, behind the walk's look at the class and the held read's: the
/// class is then unread, with the look named, and is no absent name.
#[test]
fn a_duplicate_of_the_held_network_class_whose_look_answers_not_there_is_the_class_unread() {
    // Below the canonical name of its base, so that the walk names the class as the reader spells it.
    let fixture = Fixture::under(&fs::canonicalize(temp_base()).unwrap(), 512);
    let host = &fixture.host;
    let named = host.sys.join("class/net").display().to_string();
    let look = StandIn::not_found("fstat", &named, 2);
    let listed = host.netdevs_with_mac([0; 6]).map_err(|error| {
        let look = BehindOpen::of(&error).map(|cause| cause.operation);
        (error.kind(), look)
    });
    let asked = look.asked_of(&named);
    drop(look);
    assert_eq!(
        asked,
        [
            ("fstat", false),
            ("fstatfs", false),
            ("fstat", false),
            ("fstat", true)
        ],
        "premise: the walk looked at the class and at its file system, the held read looked at the kept \
         descriptor, and the duplicate's look failed"
    );
    assert_eq!(
        listed,
        Err((io::ErrorKind::Other, Some("fstat"))),
        "the devices of an address, as the kind of the error and the look that the error names"
    );
}

/// The walk of a path that is not absolute starts at the working directory. Where that directory stands and
/// lacks the path's first name, the walk hands out the miss. Where it is gone, the question for it answers
/// `ENOENT` ahead of every name: the walk is unread, and hands out no miss. The working directory is the
/// process's, so the case runs in a child of its own.
#[test]
fn a_walk_from_a_working_directory_that_is_gone_is_unread_and_hands_out_no_miss() {
    exact_child::run(
        "bind::held_tie_tests::a_walk_from_a_working_directory_that_is_gone_is_unread_and_hands_out_no_miss",
        CHILD_DEADLINE,
        || {
            let fixture = Fixture::new(512);
            let gone = fixture.root.join("gone");
            fs::create_dir(&gone).unwrap();
            std::env::set_current_dir(&gone).unwrap();
            let walked = || {
                let walk = super::binder::pinned(Path::new("class/iommu"));
                walk.map(|walk| walk.missed).map_err(|error| error.kind())
            };
            assert_eq!(
                walked(),
                Ok(Some("class".into())),
                "premise: the walk from a working directory that lacks the first name"
            );
            fs::remove_dir(&gone).unwrap();
            assert_eq!(
                std::env::current_dir().map_err(|error| error.kind()).err(),
                Some(io::ErrorKind::NotFound),
                "premise: the working directory is gone"
            );
            assert_eq!(
                walked(),
                Err(io::ErrorKind::Other),
                "the walk from a working directory that is gone"
            );
        },
    );
}
