//! [`Host::held`] holds every object on an entry's way to the mount that the cover check accepted. A fixture
//! makes no mount, so each case states the mounts of the objects it names and leaves the walk, the table's
//! judgment and the comparison to the product.

use std::cell::Cell;
use std::fs;
use std::io;
use std::os::unix::fs::symlink;
use std::path::{Path, PathBuf};
use std::rc::Rc;

use super::fixture::{BOOT, Fixture, INSTANCE, RELEASE, Slots, hold_ring, ring_info_listing};
use super::held_way::{End, KEPT, STOOD};
use super::host::{ATTRIBUTE_BYTES, Host};
use super::identity::{JUDGED, Mounts, PLANTED_BASE, TABLE_READ, opened_by};
use super::identity_tests::{RESPELLED_PROC, RESPELLED_ROOT, RESPELLED_SYS, respelled};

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
/// mount of the held object at or above the entry, by the spelling of the base's canonical name, and no
/// record stands there. So a healthy entry is refused on such a host, with the whole mounts alone and under
/// the admitted bind, and the binder reads no instance ID and no boot ID there.
///
/// Under each base's own spelling the same objects read, and the rows that refuse stay: a cover that is gone
/// from the table, under the tag and under the boot ID, an ID that no record of the table carries, the ID of a
/// record of another kind, and the whole `proc` under a table that answers for the entry by the bind.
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
}

/// When a case's swap of an entry runs.
#[derive(Clone, Copy, Debug)]
pub(super) enum Behind {
    /// At the first read of the mount table behind the hold of the entry, until the verdict on it: a mount
    /// placed between the hold and the table's read.
    Hold,
    /// At the verdict on the entry, ahead of the caller's read, until the next read of the mount table: a
    /// mount placed between the verdict and the read.
    Verdict,
}

/// A file of another text put in an entry's place, by a rename, for one stretch of the entry's held read, and
/// the entry's own file put back behind it, as a mount placed and taken away stands over a name. The acts are
/// gone when the value drops.
pub(super) struct Swap {
    ran: Rc<Cell<bool>>,
}

impl Swap {
    /// Arms the swap of `entry` for the text `another`, to stand for the stretch [`behind`](Behind) names
    /// of the next held read of `entry` on this thread.
    pub(super) fn of(entry: &Path, another: &str, behind: Behind) -> Self {
        let (planted, aside) = (
            entry.with_extension("planted"),
            entry.with_extension("aside"),
        );
        fs::write(&planted, another).unwrap();
        let ran = Rc::new(Cell::new(false));
        let (held, placed) = (Rc::new(Cell::new(false)), Rc::clone(&ran));
        // Puts the other file in the entry's place once, and the entry's own back once behind that.
        let turn = {
            let (entry, back) = (entry.to_owned(), Cell::new(false));
            move |put: bool| {
                if put && !placed.replace(true) {
                    fs::rename(&entry, &aside).unwrap();
                    fs::rename(&planted, &entry).unwrap();
                } else if !put && placed.get() && !back.replace(true) {
                    fs::rename(&aside, &entry).unwrap();
                }
            }
        };
        let turn = Rc::new(turn);
        let (at_table, at_verdict) = (Rc::clone(&turn), turn);
        // A table read stands behind the entry's hold only until the verdict on the entry.
        let (kept, read, judged) = (Rc::clone(&held), Rc::clone(&held), held);
        let named = entry.to_owned();
        KEPT.set(Some(Box::new(move |at: &Path| {
            kept.set(kept.get() || at == named);
        })));
        TABLE_READ.set(Some(Box::new(move |_: &Path| match behind {
            Behind::Hold if read.get() => at_table(true),
            Behind::Hold => {}
            Behind::Verdict => at_table(false),
        })));
        let named = entry.to_owned();
        JUDGED.set(Some(Box::new(move |entry: &Path| {
            if entry == named {
                at_verdict(matches!(behind, Behind::Verdict));
                judged.set(false);
            }
        })));
        Self { ran }
    }

    /// Whether the other file stood in the entry's place, which shows that the read passed the point the swap
    /// was armed behind.
    pub(super) fn ran(&self) -> bool {
        self.ran.get()
    }
}

impl Drop for Swap {
    fn drop(&mut self) {
        KEPT.set(None);
        TABLE_READ.set(None);
        JUDGED.set(None);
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

/// The walk never stands above its base and follows no absolute text, and each refusal is an error of another
/// kind than an absent name's. A link whose relative text climbs above `sys` and comes back is shown by the
/// table's judgment, which is a verdict on a path, and is refused on the held road; so is a link whose
/// absolute text leads outside the base, for which a test host has no answer of its own. Below `proc` a
/// task's `root`, `cwd` and `exe` are refused where the walk meets them, in a process's directory and in a
/// thread's, while the text links `thread-self` and `net` are followed.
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
    assert_eq!(
        host.shown_text(&held.join("inside"), ATTRIBUTE_BYTES).ok(),
        host.kernel_text(&counter),
        "premise: a link whose text steps up and stays below the base is followed"
    );
    assert!(
        host.kernel(&held.join("above")).is_ok(),
        "premise: the table's judgment shows a link whose text climbs above the base and comes back"
    );
    for (link, text) in [
        ("above", "climbs above the base"),
        ("absolute", "is absolute"),
    ] {
        let way = host.way(&host.sys, Path::new("held").join(link).as_path(), false);
        assert_eq!(
            way.err().map(|error| (error.kind(), error.to_string())),
            Some((
                io::ErrorKind::Other,
                "the entry's lookup leaves its base".to_owned()
            )),
            "the way of a link whose text {text}"
        );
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
                host.way(&host.proc, &below, true)
                    .err()
                    .map(|error| error.kind()),
                Some(io::ErrorKind::Other),
                "the way through {task}/{place}"
            );
            assert!(
                host.way(&host.proc, &below, false).is_ok(),
                "premise: the same link below a base that holds no task is a link like another"
            );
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
        let below = entry.strip_prefix(&host.sys).unwrap();
        let way = host.way(&host.sys, below, false).unwrap();
        assert_eq!(way.end(), End::Absent, "premise: the way ends {ended}");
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
    let way = host.way(&host.sys, Path::new("class/iommu/dmar0"), false);
    assert_eq!(
        way.unwrap().end(),
        End::Dangling,
        "premise: a link with no target"
    );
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

/// On the running host, the three entries that rest on the admitted bind and a device of the network class
/// read through a held object as they read by name, where the mount table passes them: the walk holds the
/// kernel's own directories and follows the class's own link by the mount IDs the kernel reports. A base
/// spelled through a process's `root` link is not followed: its open refuses the link, and the entry below
/// it is refused.
#[test]
fn the_running_host_s_entries_read_through_a_held_way_and_a_base_through_a_root_link_is_refused() {
    let host = Host::system();
    let device = Path::new("/sys/class/net/lo");
    let entries = [BOOT_ID, RELEASED, SWITCH].map(|below| host.proc.join(below));
    let shown = entries.iter().all(|entry| host.kernel(entry).is_ok());
    if !shown || host.kernel(device).is_err() {
        eprintln!("not run: a mount covers an entry of this host, or the entry is absent");
        return;
    }
    for entry in &entries {
        let by_name = fs::read_to_string(entry).unwrap().trim().to_owned();
        assert_eq!(
            host.shown_text(entry, ATTRIBUTE_BYTES).ok(),
            Some(by_name),
            "{entry:?}"
        );
    }
    assert!(
        fs::symlink_metadata(device).unwrap().is_symlink(),
        "premise: the class names its device by a link"
    );
    let mut by_name: Vec<_> = (fs::read_dir(device).unwrap())
        .map(|entry| entry.unwrap().file_name())
        .collect();
    let mut held = host.shown_names(device).unwrap();
    by_name.sort_unstable();
    held.sort_unstable();
    assert_eq!(
        held, by_name,
        "the device's directory, through the class's link"
    );
    let through = Host {
        proc: "/proc/self/root/proc".into(),
        ..Host::system()
    };
    assert!(
        fs::read_to_string(through.proc.join(RELEASED)).is_ok(),
        "premise: the release reads by name through the process's root link"
    );
    let opened = opened_by(None, &through.proc, libc::RESOLVE_NO_MAGICLINKS);
    assert_eq!(
        opened.err().and_then(|error| error.raw_os_error()),
        Some(libc::ELOOP),
        "the open of a base spelled through a root link"
    );
    let refused = through.held(&through.proc.join(RELEASED)).err();
    assert!(
        refused.is_some_and(|error| error.kind() != io::ErrorKind::NotFound),
        "the release below a base spelled through a root link"
    );
}
