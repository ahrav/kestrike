//! `Host::shown_instance_and_boot` returns the original IDs when a rename replaces either ID file after its mount
//! check.

use std::cell::Cell;
use std::ffi::CString;
use std::fs;
use std::os::unix::fs::{MetadataExt, symlink};
use std::path::Path;
use std::rc::Rc;
use std::time::Duration;

use super::binder::OPENED;
use super::configfs_pin_tests::{NO_MOUNT, in_a_copy, mount_code, own_user_namespace};
use super::fixture::{BDF, Fixture, not_run, run_body};
use super::host::Host;
use super::identity::{JUDGED, Mounts};

const IDS: [&str; 2] = [
    "sys/devices/virtual/dmi/id/board_asset_tag",
    "proc/sys/kernel/random/boot_id",
];

#[test]
fn an_id_file_replaced_behind_the_mount_table_s_judgment_is_not_the_text_read() {
    type Reader = fn(&Host) -> Option<(String, String)>;
    let readers: [(&str, Reader); 2] = [
        ("a bind's and a start's read", Host::shown_instance_and_boot),
        ("a soak's read", |host| host.read_instance_and_boot().ok()),
    ];
    for (file, (reader, read)) in IDS.iter().flat_map(|file| readers.map(|read| (file, read))) {
        let fixture = Fixture::new(512);
        let recorded = fixture.host.instance_and_boot();
        assert!(recorded.is_some(), "premise: {file}");
        let entry = fixture.root.join(file);
        let planted = entry.with_extension("planted");
        fs::write(&planted, "another\n").unwrap();
        let swap = {
            let entry = entry.clone();
            move |judged: &Path| {
                if judged == entry && planted.exists() {
                    fs::rename(&planted, &entry).unwrap();
                }
            }
        };
        JUDGED.set(Some(Box::new(swap)));
        let shown = read(&fixture.host);
        JUDGED.set(None);
        let named = fs::read_to_string(&entry).unwrap();
        assert_eq!(named, "another\n", "{file}, {reader}: the swap ran");
        assert_eq!(shown, recorded, "{file}, {reader}");
    }
}

#[test]
fn the_instance_id_alone_is_the_text_its_mount_check_saw() {
    let fixture = Fixture::new(512);
    let recorded = fixture.host.instance_and_boot().map(|(id, _)| id);
    assert!(recorded.is_some(), "premise");
    let entry = fixture.root.join(IDS[0]);
    let planted = entry.with_extension("planted");
    fs::write(&planted, "another\n").unwrap();
    let swap = {
        let entry = entry.clone();
        move |judged: &Path| {
            if judged == entry && planted.exists() {
                fs::rename(&planted, &entry).unwrap();
            }
        }
    };
    JUDGED.set(Some(Box::new(swap)));
    let shown = fixture.host.shown_instance();
    JUDGED.set(None);
    assert_eq!(
        fs::read_to_string(&entry).unwrap(),
        "another\n",
        "the swap ran"
    );
    assert_eq!(shown, recorded);
}

#[test]
fn the_running_host_s_ids_read_as_the_plain_read_where_the_mount_table_passes_them() {
    let host = Host::system();
    let passed = IDS.iter().all(|file| {
        let entry = Path::new("/").join(file);
        entry.is_file() && host.kernel(&entry).is_ok()
    });
    if passed {
        assert_eq!(host.shown_instance_and_boot(), host.instance_and_boot());
    } else {
        eprintln!("not run: a mount covers an ID file of this host, or the file is absent");
    }
}

const BOOT: &str = "proc/sys/kernel/random/boot_id";
const TAG: &str = "sys/devices/virtual/dmi/id/board_asset_tag";

/// Each row expects `true` exactly when `table` shows that looking up `entry` reaches mount `id` of kind `own`.
fn listed(table: &str, rows: &[(u64, &str, &str, bool)]) {
    let fixture = Fixture::new(512);
    let mounts = Mounts::of(table, &fixture.host).unwrap();
    for &(id, own, entry, expected) in rows {
        let found = mounts.lists(id, own, Path::new(entry));
        assert_eq!(found, expected, "mount {id} as {own} for {entry}");
    }
}

#[test]
fn the_table_lists_a_pin_s_mount_only_as_a_reached_mount_of_its_kind_above_the_entry() {
    let plain = "20 20 0:20 / / rw - xfs /dev/root rw\n\
                 21 20 0:21 / /proc rw - proc proc rw\n\
                 22 20 0:22 / /sys rw - sysfs sysfs rw\n\
                 24 20 0:24 / /mnt rw - proc proc rw\n\
                 25 22 0:25 / /sys/devices/virtual rw - tmpfs tmpfs rw\n";
    listed(
        plain,
        &[
            (21, "proc", BOOT, true),
            (22, "sysfs", TAG, true),
            (25, "sysfs", TAG, false),
            (24, "proc", BOOT, false),
            (20, "proc", BOOT, false),
            (99, "proc", BOOT, false),
        ],
    );
    let bound = format!("{plain}23 21 0:21 /sys /proc/sys ro - proc proc ro\n");
    listed(
        &bound,
        &[(23, "proc", BOOT, true), (21, "proc", BOOT, true)],
    );
    let stacked = "20 20 0:20 / / rw - xfs /dev/root rw\n\
                   21 20 0:21 / /proc rw - proc proc rw\n\
                   27 21 0:21 /sys/kernel/random/uuid /proc/sys/kernel/random/boot_id rw - proc proc rw\n\
                   28 21 0:28 / /proc rw - proc proc rw\n";
    listed(
        stacked,
        &[(27, "proc", BOOT, false), (28, "proc", BOOT, true)],
    );
}

#[test]
fn a_directory_replaced_behind_the_mount_table_s_judgment_is_not_the_one_read() {
    type Row = (
        String,
        fn(&Fixture, &Path),
        fn(&Host) -> String,
        [&'static str; 2],
    );
    let rows: [Row; 2] = [
        (
            "sys/class/iommu".to_owned(),
            |_, _| {},
            |host| format!("{:?}", host.guest_iommu()),
            ["Some(true)", "Some(false)"],
        ),
        (
            format!("sys/bus/pci/devices/{BDF}"),
            |fixture, planted| {
                let driver = fixture.host.sys.join("bus/pci/drivers/ena");
                symlink(driver, planted.join("driver")).unwrap();
            },
            |host| format!("{:?}", host.driver(BDF)),
            [r#"Some("nvme")"#, r#"Some("ena")"#],
        ),
    ];
    for (directory, plant, read, [held, replacement]) in rows {
        let fixture = Fixture::new(512);
        fs::create_dir(fixture.host.sys.join("class/iommu/dmar0")).unwrap();
        assert_eq!(read(&fixture.host), held, "premise: {directory}");
        let entry = fixture.root.join(&directory);
        let (planted, aside) = (
            entry.with_extension("planted"),
            entry.with_extension("aside"),
        );
        fs::create_dir(&planted).unwrap();
        plant(&fixture, &planted);
        let swap = {
            let entry = entry.clone();
            move |judged: &Path| {
                if judged == entry && planted.exists() {
                    fs::rename(&entry, &aside).unwrap();
                    fs::rename(&planted, &entry).unwrap();
                }
            }
        };
        JUDGED.set(Some(Box::new(swap)));
        let shown = read(&fixture.host);
        JUDGED.set(None);
        assert_eq!(
            read(&fixture.host),
            replacement,
            "{directory}: the swap ran"
        );
        assert_eq!(shown, held, "{directory}");
    }
}

#[test]
fn the_iommu_class_reads_a_unit_or_none_and_every_other_state_as_unread() {
    const STOCK: &str = "/dev/nvme0n1p1 / xfs rw 0 0\nsysfs /sys sysfs rw 0 0\n";
    let class = |fixture: &Fixture| fixture.host.sys.join("class/iommu");
    type Row = (&'static str, fn(&Fixture), Option<bool>);
    let rows: [Row; 8] = [
        ("a unit", |_| {}, Some(true)),
        (
            "an empty class",
            |f| fs::remove_dir(f.host.sys.join("class/iommu/dmar0")).unwrap(),
            Some(false),
        ),
        (
            "an absent class",
            |f| fs::remove_dir_all(f.host.sys.join("class/iommu")).unwrap(),
            Some(false),
        ),
        (
            "a cover of the class",
            |f| f.mounts(&format!("{STOCK}tmpfs /sys/class/iommu tmpfs rw 0 0\n")),
            None,
        ),
        (
            "a cover of an absent class's directory",
            |f| {
                fs::remove_dir_all(f.host.sys.join("class/iommu")).unwrap();
                f.mounts(&format!("{STOCK}tmpfs /sys/class tmpfs rw 0 0\n"));
            },
            None,
        ),
        (
            "an unreadable table",
            |f| fs::remove_file(f.host.proc.join("thread-self/mountinfo")).unwrap(),
            None,
        ),
        (
            "an absent class under an unreadable table",
            |f| {
                fs::remove_dir_all(f.host.sys.join("class/iommu")).unwrap();
                fs::remove_file(f.host.proc.join("thread-self/mountinfo")).unwrap();
            },
            None,
        ),
        (
            "a class whose listing fails",
            |f| {
                fs::remove_dir_all(f.host.sys.join("class/iommu")).unwrap();
                fs::write(f.host.sys.join("class/iommu"), "").unwrap();
            },
            None,
        ),
    ];
    for (state, edit, read) in rows {
        let fixture = Fixture::new(512);
        fs::create_dir(class(&fixture).join("dmar0")).unwrap();
        edit(&fixture);
        assert_eq!(fixture.host.guest_iommu(), read, "{state}");
    }
}

#[test]
fn the_running_host_s_sysfs_reads_as_by_name_through_a_held_object() {
    let host = Host::system();
    let (net, functions) = (
        Path::new("/sys/class/net"),
        Path::new("/sys/bus/pci/devices"),
    );
    let absent = Path::new("/sys/class/net/lo/no-such-attribute");
    if [net, functions, absent]
        .iter()
        .any(|entry| host.kernel(entry).is_err())
    {
        eprintln!("not run: a mount covers sysfs on this host");
        return;
    }
    let sorted = |mut names: Vec<std::ffi::OsString>| {
        names.sort_unstable();
        names
    };
    let by_name = |directory: &Path| -> Vec<_> {
        let entries = fs::read_dir(directory).unwrap();
        sorted(entries.map(|entry| entry.unwrap().file_name()).collect())
    };
    assert_eq!(host.shown_names(net).map(sorted).unwrap(), by_name(net));
    assert_eq!(
        host.shown_names(absent).map_err(|error| error.kind()),
        Err(std::io::ErrorKind::NotFound)
    );
    let mut links = 0;
    for function in by_name(functions) {
        let link = functions.join(&function).join("driver");
        let named = match fs::read_link(&link) {
            Ok(target) => Some(target.file_name().unwrap().to_str().unwrap().to_owned()),
            Err(_) => None,
        };
        links += usize::from(named.is_some());
        assert_eq!(
            host.driver_link(function.to_str().unwrap()),
            Some(named),
            "{function:?}"
        );
        let address = functions.join(&function).join("vendor");
        assert_eq!(
            host.shown_text(&address, 64).ok(),
            fs::read_to_string(&address)
                .ok()
                .map(|text| text.trim().to_owned()),
            "{function:?}"
        );
    }
    eprintln!("read {links} driver links of this host");
}

const CHILD_DEADLINE: Duration = Duration::from_secs(60);
const CLASS: &str = "/sys/class/iommu";
/// A name the class lacks, which the second cover holds as a link to a file of `sysfs` itself.
const SUPPLIED: &str = "/sys/class/iommu/kestrike-supplied";
const NO_NAMESPACE: i32 = 30;
const UNCOVERED_REFUSED: i32 = 31;
const NOT_DETACHED: i32 = 32;
const STILL_LISTED: i32 = 33;
const COVER_HELD: i32 = 34;
const REFUSED_BEHIND_THE_DETACH: i32 = 35;
const NO_LINK: i32 = 36;
const LINK_NOT_DETACHED: i32 = 37;
const LINK_FOLLOWED: i32 = 38;
const LINK_READ_AS_ABSENT: i32 = 39;
const LINK_REFUSED_FOR_ANOTHER_CAUSE: i32 = 40;
/// The file of `sysfs` that the second cover's link leads to.
const COUNTER: &str = "/sys/kernel/uevent_seqnum";

/// `read` with the mount at [`CLASS`] detached when the way of an entry takes hold of the object at `at`, and
/// whether that detach ran and ended the mount.
fn with_the_cover_detached_at<T>(at: &'static Path, read: impl FnOnce() -> T) -> (Option<bool>, T) {
    let detached = Rc::new(Cell::new(None));
    let detach = {
        let (detached, point) = (Rc::clone(&detached), CString::new(CLASS).unwrap());
        move |kept: &Path| {
            if kept == at && detached.get().is_none() {
                // SAFETY: `point` is NUL-terminated and outlives the call.
                let gone = unsafe { libc::umount2(point.as_ptr(), libc::MNT_DETACH) } == 0;
                detached.set(Some(gone));
            }
        }
    };
    OPENED.set(Some(Box::new(detach)));
    let read = read();
    OPENED.set(None);
    (detached.get(), read)
}

fn held_around_a_detached_cover() -> i32 {
    if own_user_namespace(libc::CLONE_NEWNS).is_err() {
        return NO_NAMESPACE;
    }
    let (host, class) = (Host::system(), Path::new(CLASS));
    if host.held(class).is_err() {
        return UNCOVERED_REFUSED;
    }
    if let Err(refused) = mount_code(Path::new("none"), class, c"tmpfs", 0) {
        return refused;
    }
    let (detached, covered) = with_the_cover_detached_at(class, || host.held(class));
    if detached != Some(true) {
        return NOT_DETACHED;
    }
    if host.kernel(class).is_err() {
        return STILL_LISTED;
    }
    if covered.is_ok() {
        return COVER_HELD;
    }
    if host.held(class).is_err() {
        return REFUSED_BEHIND_THE_DETACH;
    }
    // A second cover holds a name the class lacks as a link into `sysfs` itself, and is gone when the
    // table is read: the link's target stands on the base's own mount.
    if let Err(refused) = mount_code(Path::new("none"), class, c"tmpfs", 0) {
        return refused;
    }
    let supplied = Path::new(SUPPLIED);
    let counter = Path::new(COUNTER);
    let identity = |at: &Path| fs::metadata(at).ok().map(|file| (file.dev(), file.ino()));
    // The premise is the link's target, by its device and inode: the counter's text moves with every
    // event of the host.
    if symlink("../../kernel/uevent_seqnum", supplied).is_err()
        || identity(counter).is_none()
        || identity(supplied) != identity(counter)
    {
        return NO_LINK;
    }
    // The cover goes once the walk holds the link's target: every step of the walk, the two steps up from
    // the cover among them, was taken while the cover stood.
    let (detached, text) = with_the_cover_detached_at(counter, || host.shown_text(supplied, 64));
    if detached != Some(true) || host.kernel(supplied).is_err() {
        return LINK_NOT_DETACHED;
    }
    match text {
        Ok(_) => LINK_FOLLOWED,
        Err(absent) if absent.kind() == std::io::ErrorKind::NotFound => LINK_READ_AS_ABSENT,
        // The walk was whole, so the refusal is the comparison of its entries with the accepted mount.
        Err(covered) if covered.to_string() == "a mount covers the entry" => 0,
        Err(_) => LINK_REFUSED_FOR_ANOTHER_CAUSE,
    }
}

/// [`Host::held`] takes hold of each object on an entry's way, then reads the mount table. A cover detached
/// between the two is held and has left the table: `held` compares the mount ID of each held object with the
/// mount the table's judgment accepted and refuses the way. That holds for the cover's own directory, and for
/// a name that the cover holds as a link to a file of `sysfs` itself: the link's target stands on the base's
/// own mount, and the link and the directory it is looked up in stand on the cover. The class reads again
/// behind the first detach.
#[test]
fn a_cover_detached_between_the_pin_and_the_table_s_read_is_refused() {
    run_body(
        "bind::shown_ids_tests::a_cover_detached_between_the_pin_and_the_table_s_read_is_refused",
        CHILD_DEADLINE,
        || match in_a_copy(held_around_a_detached_cover) {
            0 => {}
            NO_NAMESPACE | NO_MOUNT => {
                not_run("this host refuses a user namespace, a mount namespace or a mount in them");
            }
            UNCOVERED_REFUSED => {
                panic!("premise: this host's {CLASS} is held ahead of the mount over it")
            }
            NOT_DETACHED => {
                panic!("premise: the way's hold of {CLASS} detaches the mount that stands there")
            }
            STILL_LISTED => {
                panic!("premise: the table read behind the detach lists no mount over {CLASS}")
            }
            COVER_HELD => panic!(
                "the held root of the detached tmpfs is taken as {CLASS}: the table read behind the \
                 detach accepts no mount of that object's ID"
            ),
            REFUSED_BEHIND_THE_DETACH => panic!(
                "{CLASS} itself is refused behind the detach, under the table that refused the \
                 cover's object"
            ),
            NO_LINK => panic!(
                "premise: a link in a second cover of {CLASS} leads by name to the uevent counter of this \
                 host's sysfs"
            ),
            LINK_NOT_DETACHED => panic!(
                "premise: the walk's hold of the link's target detaches the link's cover, and the table \
                 read behind the detach shows the name as the kernel's own"
            ),
            LINK_FOLLOWED => panic!(
                "the uevent counter is read as {SUPPLIED}: the link that the detached cover \
                 supplied leads to a file of the accepted mount, and the link does not stand on it"
            ),
            LINK_READ_AS_ABSENT => panic!(
                "{SUPPLIED} reads as the kernel's own absence, where its way passed objects of \
                 a cover"
            ),
            LINK_REFUSED_FOR_ANOTHER_CAUSE => panic!(
                "{SUPPLIED} is refused for another cause than its entries' mounts, where the walk held \
                 every object down to the link's target"
            ),
            code => panic!("the copy exited {code}"),
        },
    );
}
