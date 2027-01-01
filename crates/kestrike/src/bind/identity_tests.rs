//! Controller resolution and the in-use checks over a fixture host tree.

use std::array;
use std::cell::{Cell, RefCell};
use std::collections::BTreeSet;
use std::ffi::OsStr;
use std::fs::{self, File, OpenOptions};
use std::io;
use std::os::fd::{AsRawFd, FromRawFd};
use std::os::unix::ffi::OsStrExt;
use std::os::unix::fs::{OpenOptionsExt, symlink};
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::mpsc;
use std::thread;
use std::time::Duration;

use super::binder::BindError;
use super::fixture::{
    BDF, BOOT, ENI_BDF, ENI_NETDEV, Fixture, INSTANCE, RELEASE, TRACER, VOLUME, held_at_opens,
    hold_readers, hold_ring, inotify_premise, listened_behind_opens, make_fifo, mountinfo, release,
    ring_info, temp_base, tmpfs_or_temp_dir,
};
use super::host::Host;
use super::identity::{Controller, ControllerIdentity, IdentityError, TABLE_READ, Try, walk_label};
use super::joined_threads::joined;
use super::kind::{DeviceKind, DeviceRequest};
use super::reading_label_tests::printed;
use super::rings::Kernel;
use super::tool::{Word, raw};
use super::walk::{Directory, Node, Unanswered};
use crate::exact_child;

/// The check's result is no wider with the path of the claimed node beside
/// the claim than with the claim alone, so a refusal moves the same bytes
/// as a check that returns the claim alone. A `PathBuf` in the result
/// fails this, 40 bytes against 32; a boxed path passes it.
#[test]
fn the_check_s_result_is_no_wider_for_the_claimed_node_s_path() {
    type Asked = RefCell<Vec<&'static str>>;
    type Pause<'p> = &'p dyn Fn(Duration) -> bool;
    fn width_of<T>(_: fn(&Host, &str, bool, &Asked, Pause<'_>) -> T) -> usize {
        size_of::<T>()
    }
    assert_eq!(
        width_of(Host::check_unused_through),
        size_of::<Result<File, IdentityError>>()
    );
}

#[test]
fn the_process_walk_returns_every_matching_descriptor_target() {
    let fixture = Fixture::new(4096);
    // 400 processes span several batches at `BATCH = 128` and several
    // `LISTING` reads of the process table; process `pid` holds `pid % 7`
    // descriptors, so some tables are empty.
    let mut targets: Vec<Node> = (1..=400)
        .flat_map(|pid| (0..pid % 7).map(move |fd| (pid, fd)))
        .map(|(pid, fd)| {
            let target = fixture.host.dev.join(format!("file{pid}-{fd}"));
            fixture.open(pid, &target);
            Host::node(&target).unwrap()
        })
        .collect();
    fixture.process(401);
    fixture.open(402, &fixture.host.dev.join("nvme1n1"));
    // A directory that holds a descriptor table under a name that is no
    // process ID, with the status the capability check reads there.
    fs::remove_file(fixture.host.proc.join("thread-self")).unwrap();
    fs::rename(
        fixture.host.proc.join("402"),
        fixture.host.proc.join("thread-self"),
    )
    .unwrap();
    fixture.file("proc/thread-self/status", TRACER);
    let found = fixture.host.opened(|_| true).expect("proc lists");
    targets.sort();
    assert_eq!(found, targets, "sorted, each node once");
    let one = Host::node(&fixture.host.dev.join("file10-2")).unwrap();
    assert_eq!(fixture.host.opened(|node| node == one), Some(vec![one]));
    let unlistable = Host {
        proc: fixture.host.proc.join("missing"),
        ..fixture.host.clone()
    };
    assert_eq!(unlistable.opened(|_| true), None);
}

#[test]
fn a_large_descriptor_table_is_read_completely() {
    let fixture = Fixture::new(4096);
    fixture.process(4242);
    let table = fixture.root.join("proc/4242/fd");
    fs::create_dir_all(&table).unwrap();
    // 1000 entries exceed one `getdents64` read of the table and span
    // several shares at `SHARE = 128`.
    let mut targets: Vec<Node> = (0..1000)
        .map(|fd| {
            let target = fixture.host.dev.join(format!("file{fd}"));
            fs::write(&target, "").unwrap();
            std::os::unix::fs::symlink(&target, table.join(fd.to_string())).unwrap();
            Host::node(&target).unwrap()
        })
        .collect();
    fixture.open(7, &fixture.host.dev.join("nvme1n1"));
    let found = fixture.host.opened(|_| true).expect("proc lists");
    targets.push(Host::node(&fixture.host.dev.join("nvme1n1")).unwrap());
    targets.sort();
    assert_eq!(found, targets);
}

#[test]
fn a_table_queuing_more_shares_than_walkers_is_read_completely() {
    // 4,500 descriptors queue 35 shares of `SHARE = 128`, more than the 32
    // walkers of `WALKERS`, so the walker listing the table reads the shares
    // past one per walker that others have not taken. Every descriptor is
    // still found, and a failing one still fails the walk.
    let fixture = Fixture::new(4096);
    let target = fixture.host.dev.join("held");
    fs::write(&target, "").unwrap();
    fixture.process(4243);
    let table = fixture.root.join("proc/4243/fd");
    fs::create_dir_all(&table).unwrap();
    for fd in 0..4500 {
        symlink(&target, table.join(fd.to_string())).unwrap();
    }
    let node = Host::node(&target).unwrap();
    assert_eq!(fixture.host.opened(|_| true), Some(vec![node]));
    // A link to itself fails its `statx` with `ELOOP`.
    symlink("4500", table.join("4500")).unwrap();
    assert_eq!(fixture.host.opened(|_| true), None);
}

#[test]
fn the_volume_resolves_to_its_controller_with_or_without_the_hyphen() {
    for sector in [512, 4096] {
        let fixture = Fixture::new(sector);
        let expected = Controller {
            bdf: BDF.into(),
            namespace: "nvme1n1".into(),
            nsid: 1,
            sector_size: sector,
            capacity: 64 << 30,
            kind: DeviceKind::Ebs,
            serial: "vol0123456789abcdef0".into(),
            pci: (0x1d0f, 0x8061),
        };
        assert_eq!(
            fixture.host.resolve(&DeviceRequest::ebs(VOLUME)),
            Ok(expected.clone())
        );
        assert_eq!(
            fixture
                .host
                .resolve(&DeviceRequest::ebs("vol0123456789abcdef0")),
            Ok(expected)
        );
    }
}

#[test]
fn ambiguous_foreign_and_malformed_identities_refuse() {
    let fixture = Fixture::new(4096);
    for bad in ["", "vol-", "vol-xyz", "VOL-0123"] {
        assert_eq!(
            fixture.host.resolve(&DeviceRequest::ebs(bad)),
            Err(IdentityError::VolumeId),
            "{bad:?}"
        );
    }
    assert_eq!(
        fixture
            .host
            .resolve(&DeviceRequest::ebs("vol-0123456789abcdef1")),
        Err(IdentityError::NotFound)
    );
    // A second controller reporting the same serial.
    fixture.controller("nvme2", "0000:00:1e.0", "vol0123456789abcdef0", 4096);
    assert_eq!(
        fixture.host.resolve(&DeviceRequest::ebs(VOLUME)),
        Err(IdentityError::Duplicate)
    );

    let wrong_model = Fixture::new(4096);
    wrong_model.file(
        "sys/class/nvme/nvme1/model",
        "Amazon EC2 NVMe Instance Storage\n",
    );
    assert_eq!(
        wrong_model.host.resolve(&DeviceRequest::ebs(VOLUME)),
        Err(IdentityError::KindModel {
            kind: DeviceKind::Ebs,
            read: Some("Amazon EC2 NVMe Instance Storage".to_owned())
        })
    );
    let wrong_device = Fixture::new(4096);
    wrong_device.file(&format!("sys/bus/pci/devices/{BDF}/device"), "0xcd00\n");
    assert_eq!(
        wrong_device.host.resolve(&DeviceRequest::ebs(VOLUME)),
        Err(IdentityError::KindPci {
            kind: DeviceKind::Ebs,
            read: Some((0x1d0f, 0xcd00))
        })
    );

    let two = Fixture::new(4096);
    fs::create_dir_all(two.host.sys.join("class/nvme/nvme1/nvme1n2")).unwrap();
    assert_eq!(
        two.host.resolve(&DeviceRequest::ebs(VOLUME)),
        Err(IdentityError::Namespaces(2))
    );
    let none = Fixture::new(4096);
    fs::remove_dir_all(none.host.sys.join("class/nvme/nvme1/nvme1n1")).unwrap();
    assert_eq!(
        none.host.resolve(&DeviceRequest::ebs(VOLUME)),
        Err(IdentityError::Namespaces(0))
    );
}

#[test]
fn a_namespace_name_with_a_leading_zero_is_refused_alone_and_beside_the_kernel_s_own() {
    let fixture = Fixture::new(4096);
    let class = fixture.host.sys.join("class/nvme");
    let resolved = || {
        let found = fixture.host.resolve(&DeviceRequest::ebs(VOLUME));
        found.map(|controller| controller.namespace)
    };
    let renamed = |from: &str, to: &str| fs::rename(class.join(from), class.join(to)).unwrap();
    fs::create_dir(class.join("nvme1/nvme1n01")).unwrap();
    assert_eq!(resolved(), Err(IdentityError::Namespaces(2)));
    fs::remove_dir(class.join("nvme1/nvme1n01")).unwrap();
    assert_eq!(resolved().as_deref(), Ok("nvme1n1"));

    let unnamed = Err(IdentityError::Attribute("namespace"));
    renamed("nvme1/nvme1n1", "nvme1/nvme1n01");
    assert_eq!(resolved(), unnamed);
    renamed("nvme1/nvme1n01", "nvme1/nvme1n0");
    assert_eq!(resolved(), unnamed);
    renamed("nvme1/nvme1n0", "nvme1/nvme1n10");
    assert_eq!(resolved().as_deref(), Ok("nvme1n10"));
    renamed("nvme1/nvme1n10", "nvme1/nvme01n1");
    renamed("nvme1", "nvme01");
    assert_eq!(resolved(), unnamed);
}

#[test]
fn a_namespace_with_a_number_the_kernel_does_not_print_names_no_character_node() {
    let checked = |controller: &str, namespace: &str| {
        let fixture = Fixture::new(4096);
        fixture.controller(controller, "0000:00:1d.0", "vol0123456789abcdef1", 4096);
        let class = format!("sys/class/nvme/{controller}");
        for entry in [&*class, "sys/block", "sys/class/block", "dev"] {
            let entry = fixture.root.join(entry);
            let made = entry.join(format!("{controller}n1"));
            fs::rename(made, entry.join(namespace)).unwrap();
        }
        fixture.host.check_unused(namespace).map(drop)
    };
    for (controller, namespace) in [
        ("nvme90", "nvme90n10"),
        ("nvme90", "nvme90n2147483647"),
        ("nvme2147483647", "nvme2147483647n1"),
    ] {
        assert_eq!(checked(controller, namespace), Ok(()), "{namespace}");
    }
    for (controller, namespace) in [
        ("nvme90", "nvme90n2147483648"),
        ("nvme2147483648", "nvme2147483648n1"),
        ("nvme090", "nvme090n1"),
        ("nvme90", "nvme90n01"),
        ("nvme90", "nvme90n00"),
        ("nvme90", "nvme90n0"),
        ("nvme90", "nvme90n"),
        ("nvme90", "nvme90n1x"),
    ] {
        let unnamed = Err(IdentityError::Unverifiable("devices"));
        assert_eq!(checked(controller, namespace), unnamed, "{namespace}");
    }
}

#[test]
fn an_unreadable_serial_on_any_controller_refuses_resolution() {
    let fixture = Fixture::new(4096);
    // The boot volume's serial cannot be read, so the volume's controller
    // cannot be shown unique.
    let serial = fixture.host.sys.join("class/nvme/nvme0/serial");
    fs::remove_file(&serial).unwrap();
    fs::create_dir(&serial).unwrap();
    assert_eq!(
        fixture.host.resolve(&DeviceRequest::ebs(VOLUME)),
        Err(IdentityError::Attribute("serial"))
    );
    // Space padding keeps the serial text fixed while the test varies the file length across the 64 KiB boundary.
    fs::remove_dir(&serial).unwrap();
    for (bytes, resolves) in [(65_536, true), (65_537, false)] {
        let name = "vol0aaaaaaaaaaaaaaaaa";
        let text = format!("{name}{}\n", " ".repeat(bytes - name.len() - 1));
        assert_eq!(text.len(), bytes, "premise");
        fs::write(&serial, text).unwrap();
        let resolved = fixture.host.resolve(&DeviceRequest::ebs(VOLUME)).map(drop);
        let expected = match resolves {
            true => Ok(()),
            false => Err(IdentityError::Attribute("serial")),
        };
        assert_eq!(resolved, expected, "a serial file of {bytes} bytes");
    }
}

#[test]
fn a_mounted_swapped_held_or_open_device_is_in_use() {
    let fixture = Fixture::new(4096);
    assert!(fixture.host.check_unused("nvme1n1").is_ok());
    assert_eq!(
        fixture.host.check_unused("nvme0n1").map(drop),
        Err(IdentityError::InUse("nvme0n1p1".into())),
        "the root device"
    );

    let swapped = Fixture::new(4096);
    swapped.file(
        "proc/swaps",
        "Filename Type\n/dev/nvme1n1 partition 0 0 -2\n",
    );
    assert_eq!(
        swapped.host.check_unused("nvme1n1").map(drop),
        Err(IdentityError::InUse("nvme1n1".into()))
    );

    let held = Fixture::new(4096);
    held.partition("nvme1n1", "nvme1n1p2");
    fs::write(
        held.host.sys.join("block/nvme1n1/nvme1n1p2/holders/dm-0"),
        "",
    )
    .unwrap();
    assert_eq!(
        held.host.check_unused("nvme1n1").map(drop),
        Err(IdentityError::InUse("nvme1n1p2".into()))
    );

    let open = Fixture::new(4096);
    open.open(4242, &open.host.dev.join("nvme1n1"));
    assert_eq!(
        open.host.check_unused("nvme1n1").map(drop),
        Err(IdentityError::InUse("nvme1n1".into()))
    );

    let open_partition = Fixture::new(4096);
    open_partition.partition("nvme1n1", "nvme1n1p2");
    open_partition.open(4242, &open_partition.host.dev.join("nvme1n1p2"));
    assert_eq!(
        open_partition.host.check_unused("nvme1n1").map(drop),
        Err(IdentityError::InUse("nvme1n1p2".into()))
    );
}

/// A namespace that backs a loop device, or has a partition that does, is in
/// use. The loop driver keeps the backing file open inside the kernel: the
/// process that configured it has closed its descriptor, the namespace gains
/// no holder, and the loop device is what a mount or swap table names. The
/// kernel names the backing file in `sys/block/loop<n>/loop/backing_file`.
/// A loop device that is not configured, or backs another file, leaves the
/// namespace unused, and a backing file entry that cannot be read refuses.
#[test]
fn a_namespace_backing_a_loop_device_is_in_use() {
    let fixture = Fixture::new(4096);
    fs::create_dir_all(fixture.host.sys.join("block/loop1")).unwrap();
    fixture.file("var/disk.img", "");
    fixture.loop_device("loop2", "/var/disk.img");
    fixture.file("dev/nvme1n10", "");
    fixture.loop_device("loop3", "/dev/nvme1n10");
    assert!(fixture.host.check_unused("nvme1n1").is_ok());
    fixture.loop_device("loop0", "/dev/nvme1n1");
    assert_eq!(
        fixture.host.check_unused("nvme1n1").map(drop),
        Err(IdentityError::InUse("nvme1n1".into())),
        "a loop device over the namespace"
    );

    let partition = Fixture::new(4096);
    partition.partition("nvme1n1", "nvme1n1p2");
    partition.loop_device("loop0", "/dev/nvme1n1p2");
    assert_eq!(
        partition.host.check_unused("nvme1n1").map(drop),
        Err(IdentityError::InUse("nvme1n1p2".into())),
        "a loop device over a partition"
    );

    let unreadable = Fixture::new(4096);
    fs::create_dir_all(unreadable.host.sys.join("block/loop0/loop/backing_file")).unwrap();
    assert_eq!(
        unreadable.host.check_unused("nvme1n1").map(drop),
        Err(IdentityError::Unverifiable("loops")),
        "a backing file entry that cannot be read"
    );
}

/// A namespace is not shown unused while the pNFS block layout client is
/// in use. `blocklayoutdriver` opens the block devices its servers' layouts
/// name inside the kernel with no holder, so such a device gains no holder
/// link, no exclusive claim and no descriptor in any process, and the mount
/// table names the NFS export. The kernel lists those devices nowhere; the
/// module's use count, `sys/module/blocklayoutdriver/refcnt`, is above zero
/// while an NFS mount uses the driver. A host without the module, or with
/// it loaded and unused, leaves the namespace unused.
#[test]
fn a_namespace_beside_an_active_pnfs_block_layout_client_is_not_shown_unused() {
    let fixture = Fixture::new(4096);
    assert!(fixture.host.check_unused("nvme1n1").is_ok());
    fixture.file("sys/module/blocklayoutdriver/refcnt", "0\n");
    assert!(fixture.host.check_unused("nvme1n1").is_ok());
    fixture.file("sys/module/blocklayoutdriver/refcnt", "1\n");
    assert_eq!(
        fixture.host.check_unused("nvme1n1").map(drop),
        Err(IdentityError::Unverifiable("layouts")),
        "an NFS mount uses the block layout driver"
    );
}

/// A block layout driver built into the kernel has no entry under
/// `sys/module`: the kernel makes one for a built-in only when it declares a
/// parameter or a version, and `blocklayoutdriver` declares neither. Its
/// mounts hold the namespace open as a loaded module's do, and no use count
/// tells whether one does. The kernel's symbol table lists the driver's
/// `bl_alloc_deviceid_node` with no module name, so the check refuses
/// whenever the driver is built in, and when no symbol table is readable. A
/// host whose symbol table lacks the driver, or names another module's
/// symbol of that name, leaves the namespace unused.
#[test]
fn a_namespace_beside_a_built_in_pnfs_block_layout_client_is_not_shown_unused() {
    const OTHER: &str = "ffffffffa1b2c3d0 T blk_mq_alloc_request\n";
    let fixture = Fixture::new(4096);
    fixture.file("proc/kallsyms", OTHER);
    assert!(fixture.host.check_unused("nvme1n1").is_ok());
    fixture.file(
        "proc/kallsyms",
        &format!("{OTHER}ffffffffc0a01230 t bl_alloc_deviceid_node\t[lookalike]\n"),
    );
    assert!(fixture.host.check_unused("nvme1n1").is_ok());
    fixture.file(
        "proc/kallsyms",
        &format!("{OTHER}ffffffff8145e2a0 T bl_alloc_deviceid_node\n"),
    );
    assert_eq!(
        fixture.host.check_unused("nvme1n1").map(drop),
        Err(IdentityError::Unverifiable("layouts")),
        "the kernel holds the block layout driver built in"
    );
    fs::remove_file(fixture.host.proc.join("kallsyms")).unwrap();
    assert_eq!(
        fixture.host.check_unused("nvme1n1").map(drop),
        Err(IdentityError::Unverifiable("layouts")),
        "no symbol table tells whether the driver is built in"
    );
}

/// A kernel with configfs keeps every target, gadget and heartbeat entry
/// whether or not configfs is mounted, so on such a kernel a mount table
/// with no configfs mount shows none of them: `sys/kernel/config` is an
/// empty directory while an enabled NVMe target namespace exports the
/// namespace. `proc/filesystems` lists configfs on that kernel, and the
/// check has no answer. A kernel without configfs has no such entry, and the
/// same table admits the namespace; so does a kernel with configfs mounted.
#[test]
fn a_kernel_with_configfs_and_no_configfs_mount_does_not_show_its_entries_absent() {
    let checked = |filesystems: Option<&str>, mounted: bool| {
        let fixture = Fixture::new(4096);
        fs::create_dir_all(fixture.host.sys.join("kernel/config")).unwrap();
        match filesystems {
            Some(text) => fixture.file("proc/filesystems", text),
            None => fs::remove_file(fixture.host.proc.join("filesystems")).unwrap(),
        }
        if mounted {
            fixture.mounts(
                "/dev/nvme0n1p1 / xfs rw 0 0\nconfigfs /sys/kernel/config configfs rw 0 0\n",
            );
        }
        fixture.host.check_unused("nvme1n1").map(drop)
    };
    let with = "nodev\tsysfs\nnodev\tproc\nnodev\tconfigfs\n\text4\n";
    let without = "nodev\tsysfs\nnodev\tproc\n\text4\n";
    let unverifiable = Err(IdentityError::Unverifiable("configfs"));
    assert_eq!(
        checked(Some(without), false),
        Ok(()),
        "a kernel without configfs"
    );
    assert_eq!(checked(Some(with), true), Ok(()), "configfs mounted");
    assert_eq!(
        checked(Some(with), false),
        unverifiable,
        "a kernel with configfs and no mount of it admitted"
    );
    assert_eq!(
        checked(None, false),
        unverifiable,
        "no list of the kernel's file systems"
    );
}

/// The kernel's symbol table is read at `proc/kallsyms`. A mount the mount
/// table lists at that path shows its own text there, here a table without
/// the driver's symbol, so a kernel that holds the block layout driver built
/// in reads as one without it. The check has no answer under the cover; the
/// same table with no mount over it leaves the namespace unused, and a mount
/// beside the table leaves it read.
#[test]
fn a_symbol_table_a_mount_covers_does_not_show_the_layout_driver_absent() {
    let checked = |tail: &str| {
        let fixture = Fixture::new(4096);
        fixture.file("proc/kallsyms", "ffffffffa1b2c3d0 T blk_mq_alloc_request\n");
        fixture.mounts(&format!(
            "/dev/nvme0n1p1 / xfs rw 0 0\nproc /proc proc rw 0 0\n{tail}"
        ));
        fixture.host.check_unused("nvme1n1").map(drop)
    };
    assert_eq!(
        checked(""),
        Ok(()),
        "premise: the table as the kernel shows it"
    );
    assert_eq!(
        checked("binfmt_misc /proc/sys/fs/binfmt_misc binfmt_misc rw 0 0\n"),
        Ok(()),
        "a mount beside the table"
    );
    assert_eq!(
        checked("tmpfs /proc/kallsyms tmpfs rw 0 0\n"),
        Err(IdentityError::Unverifiable("layouts")),
        "a covered symbol table admitted"
    );
}

/// A loop device whose backing file is another node of the namespace, not
/// its `/dev` node, still holds the namespace in use. The kernel names the
/// backing file by the path the loop device was configured with, so a loop
/// device over a bind mount of the namespace's node, as a container runtime
/// holds for a raw block volume, names the mount point, and one over a node
/// made with `mknod` names that node. Each such path is the namespace's node
/// under the host root.
#[test]
fn a_loop_device_over_another_node_of_the_namespace_is_in_use() {
    const PUBLISHED: &str =
        "var/lib/kubelet/plugins/kubernetes.io/csi/volumeDevices/publish/pvc-1/pod-1";
    let fixture = Fixture::new(4096);
    let node = fixture.host.dev.join("nvme1n1");
    let alias = fixture.root.join(PUBLISHED);
    fs::create_dir_all(alias.parent().unwrap()).unwrap();
    fs::hard_link(&node, &alias).unwrap();
    assert_eq!(Host::node(&alias), Host::node(&node), "premise: one node");
    fixture.loop_device("loop0", &format!("/{PUBLISHED}"));
    assert_eq!(
        fixture.host.check_unused("nvme1n1").map(drop),
        Err(IdentityError::InUse("nvme1n1".into())),
        "a loop device over a bind mount of the namespace's node"
    );

    let made = Fixture::new(4096);
    fs::create_dir_all(made.root.join("tmp")).unwrap();
    fs::hard_link(made.host.dev.join("nvme1n1"), made.root.join("tmp/disk")).unwrap();
    made.loop_device("loop0", "/tmp/disk");
    assert_eq!(
        made.host.check_unused("nvme1n1").map(drop),
        Err(IdentityError::InUse("nvme1n1".into())),
        "a loop device over a second node of the namespace"
    );
}

/// A loop device over a second node of the namespace keeps the namespace in
/// use after that node is unlinked. `mknod /run/volume b <major> <minor>`,
/// `losetup /dev/loop0 /run/volume`, `rm /run/volume` leaves the loop device
/// configured, and the kernel then names an unlinked backing file with a
/// ` (deleted)` suffix, a path that resolves to no node. While the node
/// exists the check refuses by node; once it is unlinked the check cannot
/// tell which device the loop device serves and refuses as unverifiable.
#[test]
fn a_loop_device_over_an_unlinked_node_of_the_namespace_is_not_admitted() {
    let fixture = Fixture::new(4096);
    let second = fixture.root.join("run/volume");
    fs::create_dir_all(second.parent().unwrap()).unwrap();
    fs::hard_link(fixture.host.dev.join("nvme1n1"), &second).unwrap();
    fixture.loop_device("loop0", "/run/volume");
    assert_eq!(
        fixture.host.check_unused("nvme1n1").map(drop),
        Err(IdentityError::InUse("nvme1n1".into())),
        "premise: the loop device over the linked node refuses"
    );

    fs::remove_file(&second).unwrap();
    fixture.file(
        "sys/block/loop0/loop/backing_file",
        "/run/volume (deleted)\n",
    );
    assert_eq!(
        fixture.host.check_unused("nvme1n1").map(drop),
        Err(IdentityError::Unverifiable("loops")),
        "a loop device whose backing file resolves to no node"
    );
}

/// Whether the check refuses the volume's namespace as in use on a host
/// where process 4242 holds the character node `node` open, after granting
/// the claim with the node present and closed. `sysfs` is the node's device
/// number entry.
fn refuses_open_character_node(node: &str, sysfs: &str) {
    let fixture = Fixture::new(4096);
    let path = fixture.host.dev.join(node);
    fs::write(&path, "").unwrap();
    fixture.file(sysfs, "241:1\n");
    assert!(
        fixture.host.check_unused("nvme1n1").is_ok(),
        "{node} present and closed"
    );
    fixture.open(4242, &path);
    assert_eq!(
        fixture.host.check_unused("nvme1n1").map(drop),
        Err(IdentityError::InUse("nvme1n1".into())),
        "{node} open in process 4242"
    );
}

#[test]
fn a_namespace_that_its_named_controller_does_not_list_is_unverifiable() {
    let fixture = Fixture::new(4096);
    let checked = || fixture.host.check_unused("nvme1n1").map(drop);
    assert_eq!(checked(), Ok(()));
    let controller = fixture.host.sys.join("class/nvme/nvme1");
    fs::rename(controller.join("nvme1n1"), controller.join("nvme1c1n1")).unwrap();
    let generic = fixture.host.dev.join("ng1n1");
    fs::write(&generic, "").unwrap();
    fixture.open(4242, &generic);
    assert_eq!(checked(), Err(IdentityError::Unverifiable("devices")));
}

/// A process that holds the namespace's generic node `ng<c>n<n>` open is a
/// use of the namespace: the node carries I/O commands to it. The open takes
/// no claim on the block device, so only the process walk can show it.
#[test]
fn a_namespace_open_through_its_generic_node_is_in_use() {
    refuses_open_character_node("ng1n1", "sys/class/nvme/nvme1/ng1n1/dev");
}

/// A process that holds the controller's node `nvme<c>` open is a use of the
/// namespace: the node carries I/O commands to a namespace by its ID.
#[test]
fn a_namespace_open_through_its_controller_node_is_in_use() {
    refuses_open_character_node("nvme1", "sys/class/nvme/nvme1/dev");
}

/// A namespace's character devices are the ones sysfs numbers in
/// `class/nvme/<controller>/dev` and `class/nvme/<controller>/ng<c>n<n>/dev`,
/// whatever file sits at their `/dev` paths. A process that holds one of
/// those devices open through any node is a use of the namespace. Here the
/// host's device nodes are real ones: sysfs gives the device the number of
/// the system's null device, a process holds `/dev/null` open, and the
/// fixture's `dev/nvme1` is a regular file, as a node put in the device's
/// place would be. Without the descriptor the check reaches its claim,
/// which a regular file refuses.
#[test]
fn a_character_device_open_through_another_node_is_in_use_whatever_its_dev_path_names() {
    use std::os::unix::fs::MetadataExt;
    let null = fs::metadata("/dev/null").unwrap().rdev();
    for attribute in ["sys/class/nvme/nvme1/dev", "sys/class/nvme/nvme1/ng1n1/dev"] {
        let fixture = Fixture::new(4096);
        fixture.file(
            attribute,
            &format!("{}:{}\n", libc::major(null), libc::minor(null)),
        );
        let host = Host {
            file_nodes: false,
            ..fixture.host.clone()
        };
        assert_eq!(
            host.check_unused("nvme1n1").map(drop),
            Err(IdentityError::Substituted("nvme1n1".into())),
            "premise: no process holds the device {attribute} numbers"
        );
        fixture.open(4242, Path::new("/dev/null"));
        assert_eq!(
            host.check_unused("nvme1n1").map(drop),
            Err(IdentityError::InUse("nvme1n1".into())),
            "the device {attribute} numbers, open through another node, admitted to the claim"
        );
    }
}

/// A character node the check cannot identify refuses with
/// `Unverifiable("devices")`: the controller's, or the generic node of a
/// generic device the kernel registers. A host whose kernel registers no
/// generic device grants the claim without that node.
#[test]
fn an_unidentified_character_node_is_unverifiable() {
    let fixture = Fixture::new(4096);
    assert!(
        fixture.host.check_unused("nvme1n1").is_ok(),
        "no generic device"
    );
    fixture.file("sys/class/nvme/nvme1/ng1n1/dev", "241:1\n");
    assert_eq!(
        fixture.host.check_unused("nvme1n1").map(drop),
        Err(IdentityError::Unverifiable("devices")),
        "a registered generic device without a node"
    );

    let fixture = Fixture::new(4096);
    fs::remove_file(fixture.host.dev.join("nvme1")).unwrap();
    assert_eq!(
        fixture.host.check_unused("nvme1n1").map(drop),
        Err(IdentityError::Unverifiable("devices")),
        "no controller node"
    );
}

/// A loop device is backed by a regular file or a block device and by
/// nothing else, so a backing path that resolves to a directory is not the
/// file the loop device serves. The kernel names a backing file on a mount
/// this process cannot reach by its path from that mount's root: a bind
/// mount of the namespace's node made inside another mount namespace reads
/// as `/`, and a node under a directory mounted there reads as a path that
/// may name a directory here. The check then cannot tell which device the
/// loop device serves and refuses as unverifiable. A loop device over a
/// regular file that is not the namespace's node admits the namespace.
#[test]
fn a_loop_device_whose_backing_path_names_a_directory_is_not_admitted() {
    let image = Fixture::new(4096);
    image.file("var/disk.img", "");
    image.loop_device("loop0", "/var/disk.img");
    assert!(
        image.host.check_unused("nvme1n1").is_ok(),
        "premise: a loop device over another regular file admits the namespace"
    );

    for path in ["/", "/run/volumes"] {
        let fixture = Fixture::new(4096);
        fs::create_dir_all(fixture.root.join("run/volumes")).unwrap();
        fixture.file("sys/block/loop0/loop/backing_file", &format!("{path}\n"));
        assert_eq!(
            fixture.host.check_unused("nvme1n1").map(drop),
            Err(IdentityError::Unverifiable("loops")),
            "a loop device whose backing path {path} names a directory"
        );
    }
}

/// A loop device over a second node of the namespace whose name ends with a
/// newline keeps the namespace in use. The kernel prints the backing file's
/// path and one newline after it, so the entry of a node `/run/volume\n`
/// ends with two newlines and names that node, not `/run/volume`. A regular
/// file at `/run/volume` is no loop device's backing file and does not
/// change which device the loop device serves.
#[test]
fn a_loop_device_over_a_node_whose_name_ends_with_a_newline_is_in_use() {
    let fixture = Fixture::new(4096);
    let second = fixture.root.join("run/volume\n");
    fs::hard_link(fixture.host.dev.join("nvme1n1"), &second).unwrap();
    assert_eq!(
        Host::node(&second),
        Host::node(&fixture.host.dev.join("nvme1n1")),
        "premise: one node"
    );
    fixture.file("run/volume", "");
    fixture.loop_device("loop0", "/run/volume");
    assert!(
        fixture.host.check_unused("nvme1n1").is_ok(),
        "premise: a loop device over the regular file admits the namespace"
    );

    fs::remove_file(fixture.host.dev.join("loop0")).unwrap();
    fixture.loop_device("loop0", "/run/volume\n");
    assert_eq!(
        fixture.host.check_unused("nvme1n1").map(drop),
        Err(IdentityError::InUse("nvme1n1".into())),
        "a loop device over the node the kernel names"
    );
}

/// A loop device whose backing path resolves to no node under the host root
/// is not admitted. A backing file on a mount this process cannot reach, as
/// in another mount namespace, prints a path that names nothing here, so the
/// path does not tell which device the loop device serves. The same path
/// over a regular file is the control: the loop device serves that file and
/// the namespace is unused.
#[test]
fn a_loop_device_whose_backing_path_resolves_to_no_node_is_not_admitted() {
    let fixture = Fixture::new(4096);
    fixture.file("sys/block/loop0/loop/backing_file", "/mnt/other/disk.img\n");
    assert_eq!(
        fixture.host.check_unused("nvme1n1").map(drop),
        Err(IdentityError::Unverifiable("loops")),
        "a backing path that names no node under the host root"
    );

    fixture.file("mnt/other/disk.img", "");
    fixture.loop_device("loop0", "/mnt/other/disk.img");
    assert_eq!(
        fixture.host.check_unused("nvme1n1").map(drop),
        Ok(()),
        "control: the same path over a regular file"
    );
}

/// A loop device over an unlinked second node of the namespace is not
/// admitted when another file holds the name the kernel prints for it. The
/// kernel names an unlinked backing file `/run/volume` as
/// `/run/volume (deleted)`, the same text it prints for a linked file of
/// that name, so the text does not tell which of the two the loop device
/// serves, and the regular file found at that path says nothing about the
/// unlinked node.
#[test]
fn a_loop_device_over_an_unlinked_node_is_not_admitted_by_a_file_named_as_deleted() {
    let fixture = Fixture::new(4096);
    fixture.file(
        "sys/block/loop0/loop/backing_file",
        "/run/volume (deleted)\n",
    );
    assert_eq!(
        fixture.host.check_unused("nvme1n1").map(drop),
        Err(IdentityError::Unverifiable("loops")),
        "premise: with no file of that name the loop device already refuses"
    );

    fixture.file("run/volume (deleted)", "");
    assert_eq!(
        fixture.host.check_unused("nvme1n1").map(drop),
        Err(IdentityError::Unverifiable("loops")),
        "a file at the path the kernel prints for the unlinked node"
    );
}

/// A loop device configured inside another mount namespace keeps the
/// namespace in use even when its backing path names a different file here.
/// The kernel names a backing file by its path within the mount namespace
/// that holds it, so a container whose private `/dev` holds the namespace's
/// node as `/dev/xvda` and runs `losetup /dev/loop0 /dev/xvda` leaves
/// `backing_file` reading `/dev/xvda`. On the host that path is another
/// device's node, the root volume's on a Nitro instance. The path then names
/// a block device, yet not the one the loop device serves. Here
/// `dev/loop0` is a hard link of the namespace's node: it stands in for the
/// kernel's own record of the backing file, which `LOOP_GET_STATUS64`
/// returns as `lo_rdevice`, `lo_device` and `lo_inode`.
#[test]
fn a_loop_device_whose_backing_path_names_another_device_here_is_not_admitted() {
    let fixture = Fixture::new(4096);
    let root = fixture.host.dev.join("nvme0n1");
    let named = fixture.host.dev.join("xvda");
    fs::hard_link(&root, &named).unwrap();
    fs::hard_link(
        fixture.host.dev.join("nvme1n1"),
        fixture.host.dev.join("loop0"),
    )
    .unwrap();
    assert_eq!(
        Host::node(&named),
        Host::node(&root),
        "premise: the path names nvme0n1"
    );
    assert_ne!(
        Host::node(&named),
        Host::node(&fixture.host.dev.join("nvme1n1")),
        "premise: the path does not name the namespace"
    );
    fixture.file("sys/block/loop0/loop/backing_file", "/dev/xvda\n");
    assert!(
        fixture.host.check_unused("nvme1n1").is_err(),
        "a loop device over the namespace whose backing path names nvme0n1 here"
    );
}

/// A namespace node swapped after resolution for another file, which the
/// exclusive open then returns, refuses with `Substituted`: the claim counts
/// only the descriptor the open returned. The swap happens while the check
/// reads the swap table, a FIFO here, after it resolved the namespace's node.
#[test]
fn a_node_swapped_after_resolution_refuses_the_claim() {
    use std::io::Write;

    let fixture = Fixture::new(4096);
    let swaps = fixture.host.proc.join("swaps");
    fs::remove_file(&swaps).unwrap();
    make_fifo(&swaps);
    let node = fixture.host.dev.join("nvme1n1");
    let writer = {
        let (swaps, node) = (swaps.clone(), node.clone());
        thread::spawn(move || {
            let mut sink = fs::OpenOptions::new().write(true).open(&swaps).unwrap();
            let staged = node.with_extension("staged");
            fs::write(&staged, "").unwrap();
            fs::rename(&staged, &node).unwrap();
            let _sent = sink.write_all(b"Filename Type Size Used Priority\n");
        })
    };
    let refused = fixture.host.check_unused("nvme1n1").map(drop);
    // A check that returned before it read the swap table releases the
    // writer here, so a wrong refusal fails the assertion below.
    let _reader = release(&swaps);
    assert_eq!(refused, Err(IdentityError::Substituted("nvme1n1".into())));
    writer.join().unwrap();
}

/// A FIFO at the namespace's node path opens at once, since the claim opens
/// nonblocking, and refuses with `Substituted`. The check runs on its own
/// thread; one that blocks in the open is released by a writer and fails the
/// test after five seconds.
#[test]
fn a_fifo_at_the_node_path_refuses_without_blocking_the_claim() {
    let fixture = Fixture::new(4096);
    let node = fixture.host.dev.join("nvme1n1");
    make_fifo(&node);
    let host = fixture.host.clone();
    let (done, outcome) = mpsc::channel();
    let check = thread::spawn(move || done.send(host.check_unused("nvme1n1").map(drop)).unwrap());
    let refused = outcome.recv_timeout(Duration::from_secs(5));
    if refused.is_err() {
        let _writer = fs::OpenOptions::new().write(true).open(&node);
    }
    check.join().unwrap();
    assert_eq!(
        refused,
        Ok(Err(IdentityError::Substituted("nvme1n1".into()))),
        "the claim's open returns at once on a FIFO"
    );
}

/// A namespace whose sysfs device number names another device than its node
/// refuses with `Substituted` once the open returns, and one whose sysfs
/// device number is missing or malformed is `Unverifiable("dev")` before the
/// open.
#[test]
fn a_sysfs_device_number_that_differs_or_is_unreadable_refuses_the_claim() {
    let dev = |fixture: &Fixture| fixture.host.sys.join("class/block/nvme1n1/dev");
    let other = Fixture::new(4096);
    let planted = fs::read_to_string(dev(&other)).unwrap();
    let (major, minor) = planted.trim().split_once(':').unwrap();
    let minor: u32 = minor.parse().unwrap();
    fs::write(dev(&other), format!("{major}:{}\n", minor + 1)).unwrap();
    assert_eq!(
        other.host.check_unused("nvme1n1").map(drop),
        Err(IdentityError::Substituted("nvme1n1".into()))
    );
    for edit in [
        |path: &Path| fs::remove_file(path).unwrap(),
        |path: &Path| fs::write(path, "259\n").unwrap(),
        |path: &Path| fs::write(path, "major:minor\n").unwrap(),
    ] {
        let fixture = Fixture::new(4096);
        edit(&dev(&fixture));
        assert_eq!(
            fixture.host.check_unused("nvme1n1").map(drop),
            Err(IdentityError::Unverifiable("dev"))
        );
    }
}

/// With the fixture accommodation clear, a host whose device nodes are
/// regular files refuses the claim with
/// `Substituted`, while the fixture host with the accommodation claims the
/// same node.
#[test]
fn a_regular_file_node_refuses_the_claim_without_the_fixture_accommodation() {
    let fixture = Fixture::new(4096);
    let host = Host {
        file_nodes: false,
        ..fixture.host.clone()
    };
    assert_eq!(
        host.check_unused("nvme1n1").map(drop),
        Err(IdentityError::Substituted("nvme1n1".into()))
    );
    assert!(fixture.host.check_unused("nvme1n1").is_ok());
}

#[test]
fn an_unlistable_partition_table_is_unverifiable() {
    let fixture = Fixture::new(4096);
    fixture.partition("nvme1n1", "nvme1n1p2");
    fixture.open(4242, &fixture.host.dev.join("nvme1n1p2"));
    fs::remove_dir_all(fixture.host.sys.join("block/nvme1n1")).unwrap();
    assert_eq!(
        fixture.host.check_unused("nvme1n1").map(drop),
        Err(IdentityError::Unverifiable("partitions"))
    );
}

#[test]
fn another_node_for_the_same_device_is_in_use() {
    let fixture = Fixture::new(4096);
    // Fixture device nodes are regular files, so a hard link stands for a
    // second node with the same device number.
    let alias = fixture.host.dev.join("xvdf");
    fs::hard_link(fixture.host.dev.join("nvme1n1"), &alias).unwrap();
    fixture.open(4242, &alias);
    assert_eq!(
        fixture.host.check_unused("nvme1n1").map(drop),
        Err(IdentityError::InUse("nvme1n1".into()))
    );
}

/// A procfs mounted with `hidepid` lists no process this one may not trace,
/// so the walk of a process without `CAP_SYS_PTRACE` proves no namespace
/// unused.
#[test]
fn a_walk_without_the_ptrace_capability_is_unverifiable() {
    let fixture = Fixture::new(4096);
    // Every capability of Linux 6.12 but bit 19, `CAP_SYS_PTRACE`.
    fixture.file(
        "proc/self/status",
        "Name:\ttest\nCapEff:\t000001fffff7ffff\n",
    );
    assert_eq!(fixture.host.opened(|_| true), None);
    let refused = fixture.host.opened_through(|_| true, true);
    assert_eq!(refused, Err(Unanswered::Capability));
    assert_eq!(
        refused.map_err(|cause| printed(walk_label(cause))),
        Err("kestrike-bind: identity: unverifiable what=processes-capability".to_owned())
    );
    assert_eq!(
        fixture.host.check_unused("nvme1n1").map(drop),
        Err(IdentityError::Unverifiable("processes-capability"))
    );
    fixture.file(
        "proc/self/status",
        "Name:\ttest\nCapEff:\t000001ffffffffff\n",
    );
    assert_eq!(fixture.host.opened(|_| true), Some(Vec::new()));
    assert_eq!(fixture.host.check_unused("nvme1n1").map(drop), Ok(()));
}

/// `CapEff` counts only in the reader's own user namespace, and a procfs
/// mounted with `hidepid` hides from a reader in a child user namespace
/// every process of an ancestor namespace that holds capabilities there,
/// so the walk of a process outside the initial user namespace proves no
/// namespace unused whatever its effective set.
#[test]
fn a_walk_outside_the_initial_user_namespace_is_unverifiable() {
    let fixture = Fixture::new(4096);
    let user = fixture.host.proc.join("self/ns/user");
    assert_eq!(fixture.host.opened(|_| true), Some(Vec::new()));
    // An ordinary inode, as every user namespace but the initial one has.
    fs::remove_file(&user).unwrap();
    fs::write(&user, "").unwrap();
    assert_eq!(fixture.host.opened(|_| true), None);
    assert_eq!(
        fixture.host.check_unused("nvme1n1").map(drop),
        Err(IdentityError::Unverifiable("processes-capability"))
    );
    fs::remove_file(&user).unwrap();
    assert_eq!(fixture.host.opened(|_| true), None);
    assert_eq!(
        fixture.host.opened_through(|_| true, true),
        Err(Unanswered::Capability),
        "a namespace file the walk cannot read shows no place in the initial namespace"
    );
}

/// The kernel refuses a caller without `CAP_SYS_PTRACE`, or outside the
/// initial user namespace, the descriptors of another user's process, and
/// the check's first reading of the processes, a ring reading, meets that
/// refusal as a failed read of its own. The check tests its caller ahead
/// of that reading, so such a caller reads the capability's label. Each
/// fixture's one process shows a file where its descriptor table stands,
/// which no reading can open: under a status with the capability and the
/// initial namespace's file that table refuses the check as `rings-unread`,
/// which `a_table_or_descriptor_that_cannot_be_read_fails_the_walk` holds.
#[test]
fn a_caller_the_walk_would_refuse_reads_the_capability_label_ahead_of_the_first_ring_reading() {
    let capability = Fixture::new(4096);
    capability.process(55);
    capability.file("proc/55/fd", "");
    // Every capability of Linux 6.12 but bit 19, `CAP_SYS_PTRACE`.
    capability.file(
        "proc/self/status",
        "Name:\ttest\nCapEff:\t000001fffff7ffff\n",
    );
    let refused = capability.host.check_unused("nvme1n1").map(drop);
    assert_eq!(
        refused,
        Err(IdentityError::Unverifiable("processes-capability")),
        "a caller without the capability"
    );
    assert_eq!(
        refused.map_err(|refusal| format!("kestrike-bind: {}", BindError::Identity(refusal))),
        Err("kestrike-bind: identity: unverifiable what=processes-capability".to_owned())
    );
    // The check a bind makes first, without closing passes, tests its
    // caller the same way.
    assert_eq!(
        (capability.host)
            .check_unused_through("nvme1n1", false, &RefCell::default(), &|_| true)
            .map(drop),
        Err(IdentityError::Unverifiable("processes-capability")),
        "a caller without the capability, in the check without closing passes"
    );
    // A cover of an entry the readings judge still answers first: the
    // test of the caller stands behind the test for a cover.
    let covered = Fixture::new(4096);
    covered.file(
        "proc/self/status",
        "Name:\ttest\nCapEff:\t000001fffff7ffff\n",
    );
    covered.mounts(
        "/dev/nvme0n1p1 / xfs rw 0 0\nproc /proc proc rw 0 0\nsysfs /sys sysfs rw 0 0\n\
         tmpfs /proc/stat tmpfs rw 0 0\n",
    );
    assert_eq!(
        covered.host.check_unused("nvme1n1").map(drop),
        Err(IdentityError::Unverifiable("processes-covered")),
        "a cover answers ahead of the test of the caller"
    );
    let namespace = Fixture::new(4096);
    namespace.process(55);
    namespace.file("proc/55/fd", "");
    // An ordinary inode, as every user namespace but the initial one has.
    let user = namespace.host.proc.join("self/ns/user");
    fs::remove_file(&user).unwrap();
    fs::write(&user, "").unwrap();
    assert_eq!(
        namespace.host.check_unused("nvme1n1").map(drop),
        Err(IdentityError::Unverifiable("processes-capability")),
        "a caller outside the initial user namespace"
    );
}

#[test]
fn a_table_or_descriptor_that_cannot_be_read_fails_the_walk() {
    let table = Fixture::new(4096);
    table.process(55);
    assert_eq!(
        table.host.opened(|_| true),
        Some(Vec::new()),
        "premise: the walk answers for the process"
    );
    table.file("proc/55/fd", "");
    assert_eq!(table.host.opened(|_| true), None);
    assert_eq!(
        table.host.opened_through(|_| true, true),
        Err(Unanswered::Unread)
    );
    assert_eq!(
        table.host.check_unused("nvme1n1").map(drop),
        Err(IdentityError::Unverifiable("rings-unread")),
        "the check's first reading, a ring reading, opens the same table"
    );
    let descriptor = Fixture::new(4096);
    descriptor.process(56);
    let fd = descriptor.host.proc.join("56/fd");
    fs::create_dir_all(&fd).unwrap();
    assert_eq!(
        descriptor.host.opened(|_| true),
        Some(Vec::new()),
        "premise: the walk answers for the empty table"
    );
    std::os::unix::fs::symlink("3", fd.join("3")).unwrap();
    assert_eq!(descriptor.host.opened(|_| true), None);
    assert_eq!(
        descriptor.host.opened_through(|_| true, true),
        Err(Unanswered::Unread)
    );
    assert_eq!(
        descriptor.host.check_unused("nvme1n1").map(drop),
        Err(IdentityError::Unverifiable("processes-unread")),
        "a ring reading reads the link's text and passes it; the walk cannot identify its file"
    );
}

#[test]
fn a_thread_s_table_is_read_when_the_process_leader_s_is_empty() {
    let fixture = Fixture::new(4096);
    // procfs reads a process's `fd` directory through its leader thread,
    // which releases its descriptor table when it exits. The leader's
    // `stat` entry then shows state `Z` and the tick it started in.
    let leader = format!("60 (leader) Z{} 0\n", " 0".repeat(18));
    fixture.file("proc/60/task/60/stat", &leader);
    fs::create_dir_all(fixture.host.proc.join("60/fd")).unwrap();
    fs::create_dir_all(fixture.host.proc.join("60/task/60/fd")).unwrap();
    let thread = fixture.host.proc.join("60/task/61/fd");
    fs::create_dir_all(&thread).unwrap();
    std::os::unix::fs::symlink(fixture.host.dev.join("nvme1n1"), thread.join("3")).unwrap();
    fixture.thread_started(60, 61, 0);
    assert_eq!(
        fixture.host.check_unused("nvme1n1").map(drop),
        Err(IdentityError::InUse("nvme1n1".into()))
    );
}

/// A process whose leader shows no start tick in two listings may be two
/// processes under one ID, of which the walk read the first alone. The
/// walk then has no answer and the check cannot show the namespace unused,
/// whether the process table shows a start tick for other processes or for
/// none. The check's first reading of the processes, a ring reading, lists
/// the process twice as well, so the check refuses under that reading's
/// label for a failed read.
#[test]
fn a_process_no_listing_reads_a_start_tick_for_leaves_the_walk_without_an_answer() {
    for others in [0, 3] {
        let fixture = Fixture::new(4096);
        for pid in 0..others {
            fixture.open(100 + pid, &fixture.host.dev.join("log"));
        }
        assert_eq!(
            fixture.host.check_unused("nvme1n1").map(drop),
            Ok(()),
            "premise: beside {others} processes with a start tick the namespace is unused"
        );
        fs::create_dir_all(fixture.host.proc.join("77/fd")).unwrap();
        assert_eq!(fixture.host.opened(|_| true), None, "{others} others");
        assert_eq!(
            fixture.host.check_unused("nvme1n1").map(drop),
            Err(IdentityError::Unverifiable("rings-unread")),
            "{others} others"
        );
    }
}

/// A thread under a command name outside UTF-8, as the kernel leaves a name
/// it cut inside a multibyte character, shows the walk the tick it started
/// in as any other thread does, so the walk reads its table and reports the
/// device it holds.
#[test]
fn a_device_open_in_a_thread_under_a_name_outside_utf8_is_in_use() {
    let fixture = Fixture::new(4096);
    fixture.open(70, &fixture.host.dev.join("other0"));
    fixture.open_on_thread(70, 71, &fixture.host.dev.join("nvme1n1"));
    let in_use = Err(IdentityError::InUse("nvme1n1".into()));
    assert_eq!(
        fixture.host.check_unused("nvme1n1").map(drop),
        in_use,
        "premise: the thread under a name that is text"
    );
    // Fifteen bytes: one letter, four characters of three bytes, and the
    // first two bytes of a fifth.
    let mut stat = b"71 (a".to_vec();
    stat.extend_from_slice(&"\u{8a9e}".repeat(5).as_bytes()[..14]);
    stat.extend_from_slice(format!(") S{} 0\n", " 0".repeat(18)).as_bytes());
    assert!(std::str::from_utf8(&stat).is_err());
    fs::write(fixture.host.proc.join("70/task/71/stat"), stat).unwrap();
    assert_eq!(fixture.host.check_unused("nvme1n1").map(drop), in_use);
}

#[test]
fn a_device_open_only_in_a_thread_s_own_table_is_in_use() {
    // Each leader's table is nonempty. In the first two cases it matches the
    // thread's table in size, and in the third it is larger. The thread's
    // table is read whatever the leader's table holds.
    let fixture = Fixture::new(4096);
    fixture.open(70, &fixture.host.dev.join("other0"));
    fixture.open_on_thread(70, 71, &fixture.host.dev.join("nvme1n1"));
    assert_eq!(
        fixture.host.check_unused("nvme1n1").map(drop),
        Err(IdentityError::InUse("nvme1n1".into()))
    );

    let partition = Fixture::new(4096);
    partition.partition("nvme1n1", "nvme1n1p2");
    // A second name under `/dev` for the partition's device.
    let alias = partition.host.dev.join("xvdf2");
    fs::hard_link(partition.host.dev.join("nvme1n1p2"), &alias).unwrap();
    partition.open(72, &partition.host.dev.join("other1"));
    partition.open_on_thread(72, 74, &alias);
    assert_eq!(
        partition.host.check_unused("nvme1n1").map(drop),
        Err(IdentityError::InUse("nvme1n1p2".into()))
    );

    let busy = Fixture::new(4096);
    for n in 0..3 {
        busy.open(75, &busy.host.dev.join(format!("other{n}")));
    }
    busy.open_on_thread(75, 76, &busy.host.dev.join("other0"));
    busy.open_on_thread(75, 77, &busy.host.dev.join("nvme1n1"));
    assert_eq!(
        busy.host.check_unused("nvme1n1").map(drop),
        Err(IdentityError::InUse("nvme1n1".into()))
    );
}

#[test]
fn threads_that_share_one_table_report_each_device_once() {
    // procfs shows one shared table under the leader and every thread.
    let fixture = Fixture::new(4096);
    let volume = fixture.host.dev.join("nvme1n1");
    fixture.open(80, &volume);
    for tid in 81..=83 {
        fixture.open_on_thread(80, tid, &volume);
    }
    // The leader's own `task` entry mirrors its table, which the walk reads
    // once, through `<pid>/fd`; a file there fails any read of that entry.
    let leader_entry = fixture.host.proc.join("80/task/80/fd");
    fs::remove_dir(&leader_entry).unwrap();
    fs::write(&leader_entry, "").unwrap();
    let node = Host::node(&volume).unwrap();
    assert_eq!(fixture.host.opened(|_| true), Some(vec![node]));
    assert_eq!(
        fixture.host.check_unused("nvme1n1").map(drop),
        Err(IdentityError::InUse("nvme1n1".into()))
    );
}

/// Gives the calling thread its own copy of the process's descriptor
/// table. In the case's fresh child the copy holds only the child's own
/// descriptors, so no lock file of a concurrent test stays locked through
/// it.
fn unshare_files() -> bool {
    crate::exact_child::child_only();
    // SAFETY: `unshare` takes no memory arguments.
    unsafe { libc::unshare(libc::CLONE_FILES) == 0 }
}

/// Bounds a case's fresh child: a descriptor case runs two threads and a
/// few fixture walks, and a ring case a few in-use checks over a fixture,
/// one of them under a listener of system calls.
const CHILD_DEADLINE: Duration = Duration::from_secs(60);

// Each descriptor case runs in a fresh child of the test executable that
// runs only that case, so `kcmp` compares this case's own threads and no
// concurrent test's threads or descriptor tables take part.
#[test]
fn a_thread_kcmp_reports_sharing_its_leader_s_table_is_read_through_the_leader() {
    exact_child::run(
        "bind::identity_tests::a_thread_kcmp_reports_sharing_its_leader_s_table_is_read_through_the_leader",
        CHILD_DEADLINE,
        a_thread_sharing_the_leader_s_table_is_read_through_the_leader,
    );
}

fn a_thread_sharing_the_leader_s_table_is_read_through_the_leader() {
    crate::exact_child::child_only();
    // The fixture's process is this test process, so `kcmp` compares its
    // real threads: one shares the leader's table and one holds its own
    // after `unshare(CLONE_FILES)`. procfs shows a shared table identically
    // under the leader and each sharing thread, so a file only in the
    // sharing thread's fixture table is found exactly when that table is
    // read. Linux assigns thread IDs below `PID_MAX_LIMIT`, which is
    // 4,194,304 on 64-bit hosts, so `kcmp` fails for thread ID 4,194,304
    // and the walk reads its table.
    let pid = std::process::id();
    let found = thread::scope(|scope| {
        let (sender, reported) = mpsc::channel();
        let mut releases = Vec::new();
        for private in [false, true] {
            let (release, released) = mpsc::channel::<()>();
            releases.push(release);
            let sender = sender.clone();
            scope.spawn(move || {
                let own = private && unshare_files();
                // SAFETY: `gettid` takes no arguments.
                sender.send((own, unsafe { libc::gettid() })).unwrap();
                // The thread keeps its table until its release drops.
                let _ = released.recv();
            });
        }
        let threads: Vec<(bool, i32)> = reported.iter().take(2).collect();
        assert!(
            threads.iter().any(|(own, _)| *own),
            "a thread unshared its table"
        );
        let walk = |status: &str| {
            let fixture = Fixture::new(4096);
            fixture.file("proc/self/status", status);
            let dev = &fixture.host.dev;
            fixture.open(pid, &dev.join("leader"));
            for (own, tid) in &threads {
                let held = dev.join(if *own { "own" } else { "shared" });
                fixture.open_on_thread(pid, u32::try_from(*tid).unwrap(), &held);
            }
            fixture.open_on_thread(pid, 4_194_304, &dev.join("uncompared"));
            let found = fixture.host.opened(|_| true)?;
            Some(
                ["leader", "own", "shared", "uncompared"]
                    .into_iter()
                    .filter(|name| found.contains(&Host::node(&dev.join(name)).unwrap()))
                    .collect::<Vec<_>>(),
            )
        };
        // One `NStgid` entry names this process's namespace. Two name a
        // procfs of an ancestor namespace, and none an older kernel's, so
        // `opened` reads every thread's fixture table.
        [
            walk(&format!("Name:\ttest\nNStgid:\t{pid}\n{TRACER}")),
            walk(&format!("Name:\ttest\nNStgid:\t7\t{pid}\n{TRACER}")),
            walk(&format!("Name:\ttest\n{TRACER}")),
        ]
    });
    let every = Some(vec!["leader", "own", "shared", "uncompared"]);
    assert_eq!(
        found,
        [
            Some(vec!["leader", "own", "uncompared"]),
            every.clone(),
            every
        ]
    );
}

// The case runs in a fresh child of the test executable, so the descriptor
// number it plants in the leader's table is free of every other test's files.
#[test]
fn a_network_device_opened_on_a_thread_with_its_own_table_is_read_through_that_table() {
    exact_child::run(
        "bind::identity_tests::a_network_device_opened_on_a_thread_with_its_own_table_is_read_through_that_table",
        CHILD_DEADLINE,
        a_network_device_is_read_through_the_calling_thread_s_table,
    );
}

/// A thread with its own descriptor table opens the ENI's device directory
/// at a number the leader's table holds for `ens5`, another function's
/// device; the index read through that opened directory is the ENI's.
fn a_network_device_is_read_through_the_calling_thread_s_table() {
    let fixture = Fixture::new(4096);
    let ((plant, planted), (place, placed)) = (mpsc::channel(), mpsc::channel::<()>());
    let host = &fixture.host;
    let index = thread::scope(|scope| {
        let reader = scope.spawn(move || {
            assert!(unshare_files(), "premise: the thread unshares its table");
            let free = fs::File::open("/dev/null").unwrap().as_raw_fd();
            plant.send(free).unwrap();
            placed.recv().unwrap();
            host.netdev_index_on(ENI_NETDEV, ENI_BDF)
        });
        let place = place;
        let free = planted.recv().unwrap();
        // SAFETY: `fcntl` with `F_GETFD` reads one descriptor's flags.
        let taken = unsafe { libc::fcntl(free, libc::F_GETFD) } != -1;
        assert!(!taken, "premise: {free} is free in the leader's table");
        let other = fs::File::open(fixture.host.sys.join("class/net/ens5")).unwrap();
        let _held = if other.as_raw_fd() == free {
            other
        } else {
            // SAFETY: `free` names no open file of this table, so `dup2`
            // closes none, and the returned `File` alone owns the copy.
            unsafe {
                assert_eq!(libc::dup2(other.as_raw_fd(), free), free);
                fs::File::from_raw_fd(free)
            }
        };
        place.send(()).unwrap();
        reader.join().unwrap()
    });
    assert_eq!(
        index,
        Some(6),
        "the ENI's index, read through the thread's own table"
    );
}

#[test]
fn a_share_read_through_a_thread_is_kept_only_while_that_thread_uses_the_leader_s_table() {
    exact_child::run(
        "bind::identity_tests::a_share_read_through_a_thread_is_kept_only_while_that_thread_uses_the_leader_s_table",
        CHILD_DEADLINE,
        a_share_is_kept_only_while_the_thread_uses_the_leader_s_table,
    );
}

fn a_share_is_kept_only_while_the_thread_uses_the_leader_s_table() {
    crate::exact_child::child_only();
    let pid = std::process::id();
    let found = thread::scope(|scope| {
        let (sender, reported) = mpsc::channel();
        let mut releases = Vec::new();
        for private in [false, true] {
            let (release, released) = mpsc::channel::<()>();
            releases.push(release);
            let sender = sender.clone();
            scope.spawn(move || {
                let own = private && unshare_files();
                // SAFETY: `gettid` takes no arguments.
                sender.send((own, unsafe { libc::gettid() })).unwrap();
                let _ = released.recv();
            });
        }
        let threads: Vec<(bool, i32)> = reported.iter().take(2).collect();
        let walk = |own: bool| {
            let (_, tid) = threads.iter().find(|(private, _)| *private == own)?;
            let tid = u32::try_from(*tid).unwrap();
            let fixture = Fixture::new(4096);
            fixture.file(
                "proc/self/status",
                &format!("Name:\ttest\nNStgid:\t{pid}\n{TRACER}"),
            );
            fs::create_dir_all(fixture.host.proc.join("self/fd")).unwrap();
            let dev = &fixture.host.dev;
            for fd in 0..300 {
                fixture.open(pid, &dev.join(format!("leader{fd}")));
                fixture.open_on_thread(pid, tid, &dev.join(format!("thread{fd}")));
            }
            let found = fixture.host.opened(|_| true)?;
            let count = |name: &str| {
                (0..300)
                    .filter(|fd| {
                        found.contains(&Host::node(&dev.join(format!("{name}{fd}"))).unwrap())
                    })
                    .count()
            };
            Some((count("leader"), count("thread")))
        };
        [walk(false), walk(true)]
    });
    // The leader's table is read a second time through the leader's own
    // directory, so every leader descriptor is found; the 172 found through
    // the thread show its shares were kept only while it shared the table.
    assert_eq!(found, [Some((300, 172)), Some((300, 300))]);
}

#[test]
fn a_thread_that_shares_the_leader_s_table_after_an_exec_is_read() {
    // A non-leader thread that execs takes over its process's ID with its
    // own table, every other thread exits, and a thread the new program
    // starts shares the replacement table, which `kcmp` then reports as the
    // leader's. The three threads here share the test process's real table.
    // The fixture uses the first thread's ID as its process ID to exercise
    // the walk's handling of another process. Until the exec releases the
    // old leader, the exec'ing thread's former ID lists that leader, dead
    // and in state `X`.
    let found = thread::scope(|scope| {
        let (sender, reported) = mpsc::channel();
        let mut releases = Vec::new();
        for _ in 0..3 {
            let (release, released) = mpsc::channel::<()>();
            releases.push(release);
            let sender = sender.clone();
            scope.spawn(move || {
                sender
                    .send(fs::read_link("/proc/thread-self").unwrap())
                    .unwrap();
                let _ = released.recv();
            });
        }
        let tids: Vec<u32> = reported
            .iter()
            .take(3)
            .map(|link| link.file_name().unwrap().to_str().unwrap().parse().unwrap())
            .collect();
        let (pid, early, late) = (tids[0], tids[1], tids[2]);
        let walk = |exec: Option<&str>| {
            let fixture = Fixture::new(4096);
            fixture.file(
                "proc/self/status",
                &format!("Name:\ttest\nNStgid:\t{}\n{TRACER}", std::process::id()),
            );
            let dev = &fixture.host.dev;
            fixture.open(pid, &dev.join("leader"));
            fixture.open_on_thread(pid, early, &dev.join("early"));
            fs::write(dev.join("late"), "").unwrap();
            // The last task ID the host gave, which the late thread's start changes.
            fixture.file("proc/loadavg", &format!("0.00 0.00 0.00 1/3 {early}\n"));
            let changed = std::sync::Once::new();
            let found = fixture.host.opened(|_| {
                if let Some(state) = exec {
                    changed.call_once(|| {
                        let task = fixture.host.proc.join(format!("{pid}/task/{early}"));
                        if state == "gone" {
                            fs::remove_dir_all(task).unwrap();
                        } else {
                            let fields = " 0".repeat(18);
                            fs::write(
                                task.join("stat"),
                                format!("{early} (t) {state}{fields} 0\n"),
                            )
                            .unwrap();
                        }
                        fixture.open_on_thread(pid, late, &dev.join("late"));
                        fixture.thread_started(pid, late, u64::MAX);
                        fixture.file("proc/loadavg", &format!("0.00 0.00 0.00 1/3 {late}\n"));
                    });
                }
                true
            })?;
            Some(
                ["leader", "early", "late"]
                    .into_iter()
                    .filter(|name| found.contains(&Host::node(&dev.join(name)).unwrap()))
                    .collect::<Vec<_>>(),
            )
        };
        [walk(None), walk(Some("gone")), walk(Some("X"))]
    });
    assert_eq!(
        found,
        [
            Some(vec!["leader"]),
            Some(vec!["leader", "late"]),
            Some(vec!["leader", "early", "late"]),
        ]
    );
}

#[test]
fn the_leader_s_table_is_read_again_when_an_exec_leaves_no_earlier_thread() {
    // A thread holding its own table execs once every other thread exits
    // and takes over the process's ID with that table, which the new
    // program's descriptors inherit. The walk read the old leader's table,
    // so it reads the process's table again when no thread that started
    // before the walk remains to prove the leader unchanged. Linux assigns
    // task IDs below 4,194,304, so the fixture's process ID lies outside
    // the live task-ID range.
    let (pid, early) = (4_194_304, 4_194_303);
    let fixture = Fixture::new(4096);
    fixture.file(
        "proc/self/status",
        &format!("Name:\ttest\nNStgid:\t{}\n{TRACER}", std::process::id()),
    );
    let dev = &fixture.host.dev;
    fixture.open(pid, &dev.join("leader"));
    fixture.open_on_thread(pid, early, &dev.join("early"));
    fs::write(dev.join("inherited"), "").unwrap();
    let changed = std::sync::Once::new();
    let found = fixture
        .host
        .opened(|_| {
            changed.call_once(|| {
                let task = fixture.host.proc.join(format!("{pid}/task/{early}"));
                fs::remove_dir_all(task).unwrap();
                fixture.open(pid, &dev.join("inherited"));
            });
            true
        })
        .unwrap();
    let names: Vec<&str> = ["leader", "early", "inherited"]
        .into_iter()
        .filter(|name| found.contains(&Host::node(&dev.join(name)).unwrap()))
        .collect();
    assert_eq!(names, ["leader", "inherited"]);
}

#[test]
fn the_leader_s_table_is_read_again_when_the_earlier_thread_dies_after_the_comparisons() {
    // A thread that started before the walk and survives the comparisons
    // proves the leader unchanged then. A thread holding its own table can
    // exec afterward: the earlier thread exits, the exec'ing thread takes
    // over the process's ID with that table, and its former ID vanishes
    // before the walk reads the table there. The walk checks the earlier
    // thread again once every queued table is read, and reads the table
    // under the process's ID when that thread is gone.
    let (pid, early, private) = (4_194_304, 4_194_303, 4_194_302);
    let fixture = Fixture::new(4096);
    fixture.file(
        "proc/self/status",
        &format!("Name:\ttest\nNStgid:\t{}\n{TRACER}", std::process::id()),
    );
    let dev = &fixture.host.dev;
    fixture.open(pid, &dev.join("leader"));
    fixture.open_on_thread(pid, early, &dev.join("early"));
    fixture.open_on_thread(pid, private, &dev.join("private"));
    fs::write(dev.join("inherited"), "").unwrap();
    let leader = Host::node(&dev.join("leader")).unwrap();
    let changed = std::sync::Once::new();
    let found = fixture
        .host
        .opened(|node| {
            if node != leader {
                changed.call_once(|| {
                    for tid in [early, private] {
                        let task = fixture.host.proc.join(format!("{pid}/task/{tid}"));
                        fs::remove_dir_all(task).unwrap();
                    }
                    fixture.open(pid, &dev.join("inherited"));
                });
            }
            true
        })
        .unwrap();
    assert!(found.contains(&leader));
    assert!(found.contains(&Host::node(&dev.join("inherited")).unwrap()));
}

#[test]
fn a_walker_that_panics_fails_the_walk() {
    let fixture = Fixture::new(4096);
    fixture.open(7, &fixture.host.dev.join("nvme1n1"));
    assert_eq!(fixture.host.opened(|_| panic!("the matcher panics")), None);
    assert_eq!(
        (fixture.host).opened_through(|_| panic!("the matcher panics"), true),
        Err(Unanswered::Walker)
    );
}

/// `refuse_new_threads` makes each later start of a thread by the calling thread fail with `EAGAIN`.
fn refuse_new_threads() {
    super::tool_tests::refuse(libc::SYS_clone3, libc::EAGAIN);
    super::tool_tests::refuse(libc::SYS_clone, libc::EAGAIN);
}

/// A walker thread that cannot start fails the walk as a failed walker. A
/// filter answers this thread's calls that start a thread with `EAGAIN`,
/// as a host at its limit of threads does, so no walker starts and the
/// table of the one process that holds the device stays unread. The walk
/// runs without closing passes, so no pass of the calling thread reads
/// that table in a walker's place: it has no answer, where the same walk
/// ahead of the filter names the device, and the check prints the cause
/// under the walker label.
#[test]
fn a_walker_that_cannot_start_fails_the_walk_under_the_walker_label() {
    exact_child::run(
        "bind::identity_tests::a_walker_that_cannot_start_fails_the_walk_under_the_walker_label",
        CHILD_DEADLINE,
        || {
            let fixture = Fixture::new(4096);
            let device = fixture.host.dev.join("nvme1n1");
            fixture.open(7, &device);
            let held = Host::node(&device).unwrap();
            assert_eq!(
                (fixture.host).opened_through(|node| node == held, false),
                Ok(vec![held]),
                "premise: a walk whose walkers start names the device"
            );
            refuse_new_threads();
            let refused = (fixture.host).opened_through(|node| node == held, false);
            assert_eq!(refused, Err(Unanswered::Walker));
            assert_eq!(
                refused.map_err(|cause| printed(walk_label(cause))),
                Err("kestrike-bind: identity: unverifiable what=processes-walker".to_owned())
            );
        },
    );
}

#[test]
fn a_vanished_thread_is_skipped_and_an_unreadable_thread_table_fails_the_walk() {
    let vanished = Fixture::new(4096);
    vanished.open(90, &vanished.host.dev.join("other0"));
    vanished.open_on_thread(90, 91, &vanished.host.dev.join("other1"));
    // A listed thread with a missing `fd` directory models a thread exiting
    // during the walk.
    fs::remove_dir_all(vanished.host.proc.join("90/task/91/fd")).unwrap();
    fs::create_dir_all(vanished.host.proc.join("90/task/92")).unwrap();
    vanished.thread_started(90, 92, 0);
    assert!(vanished.host.check_unused("nvme1n1").is_ok());
    // The walk still reads every other thread's table.
    vanished.open_on_thread(90, 95, &vanished.host.dev.join("nvme1n1"));
    assert_eq!(
        vanished.host.check_unused("nvme1n1").map(drop),
        Err(IdentityError::InUse("nvme1n1".into()))
    );

    let unreadable = Fixture::new(4096);
    unreadable.open(93, &unreadable.host.dev.join("other0"));
    unreadable.open_on_thread(93, 94, &unreadable.host.dev.join("other1"));
    fs::remove_dir_all(unreadable.host.proc.join("93/task/94/fd")).unwrap();
    // A file in place of the thread's table fails its open with `ENOTDIR`.
    unreadable.file("proc/93/task/94/fd", "");
    assert_eq!(unreadable.host.opened(|_| true), None);
    assert_eq!(
        unreadable.host.opened_through(|_| true, true),
        Err(Unanswered::Unread)
    );
    assert_eq!(
        unreadable.host.check_unused("nvme1n1").map(drop),
        Err(IdentityError::Unverifiable("rings-unread")),
        "the check's first reading, a ring reading, opens the same table"
    );
}

/// A namespace that a Xen block backend exports to a guest, or whose
/// partition one exports, is in use. The backend opens the device by number
/// inside the kernel without an exclusive claim, and the guest reads and
/// writes it: the device gains no holder, no mount or swap line and no
/// descriptor in any process. Sysfs prints the device's number in
/// hexadecimal in `bus/xen-backend/devices/vbd-<domain>-<handle>/physical_device`,
/// `0:0` until the backend is given a device. A backend over another
/// device, an unconfigured backend and a backend of another kind leave the
/// namespace unused; a backend number that does not parse, or a partition
/// whose sysfs number is unreadable while a backend exports something,
/// cannot be checked.
#[test]
fn a_namespace_exported_by_a_xen_block_backend_is_in_use() {
    /// One backend: its `physical_device` text from the namespace's number,
    /// the shift of the partition's sysfs minor from the namespace's, if it
    /// has one, and the check's answer.
    struct Case {
        name: &'static str,
        backend: fn(u32, u32) -> String,
        partition: Option<u32>,
        expected: Result<(), IdentityError>,
    }
    const DEVICES: &str = "sys/bus/xen-backend/devices";
    let exported = |backend: fn(u32, u32) -> String, partition: Option<u32>| {
        let fixture = Fixture::new(4096);
        let number = fs::read_to_string(fixture.host.sys.join("class/block/nvme1n1/dev")).unwrap();
        let (major, minor) = number.trim().split_once(':').unwrap();
        let (major, minor): (u32, u32) = (major.parse().unwrap(), minor.parse().unwrap());
        fixture.partition("nvme1n1", "nvme1n1p2");
        if let Some(shift) = partition {
            fixture.file(
                "sys/class/block/nvme1n1p2/dev",
                &format!("{major}:{}\n", minor + shift),
            );
        }
        fixture.file(&format!("{DEVICES}/vif-3-0/state"), "4\n");
        fixture.file(
            &format!("{DEVICES}/vbd-3-51728/physical_device"),
            &backend(major, minor),
        );
        fixture
    };
    let checked = |fixture: &Fixture| fixture.host.check_unused("nvme1n1").map(drop);

    let cases = [
        Case {
            name: "a backend over another device",
            backend: |major, minor| format!("{major:x}:{:x}\n", minor + 1),
            partition: Some(2),
            expected: Ok(()),
        },
        Case {
            name: "an unconfigured backend",
            backend: |_, _| "0:0\n".to_owned(),
            partition: None,
            expected: Ok(()),
        },
        Case {
            name: "a backend over the namespace",
            backend: |major, minor| format!("{major:x}:{minor:x}\n"),
            partition: Some(2),
            expected: Err(IdentityError::InUse("nvme1n1".into())),
        },
        Case {
            name: "a backend over a partition",
            backend: |major, minor| format!("{major:x}:{:x}\n", minor + 2),
            partition: Some(2),
            expected: Err(IdentityError::InUse("nvme1n1p2".into())),
        },
        Case {
            name: "a backend number that does not parse",
            backend: |_, _| "zz:1\n".to_owned(),
            partition: Some(2),
            expected: Err(IdentityError::Unverifiable("xen-backends")),
        },
        Case {
            name: "a partition with no sysfs number beside a backend",
            backend: |major, minor| format!("{major:x}:{:x}\n", minor + 1),
            partition: None,
            expected: Err(IdentityError::Unverifiable("dev")),
        },
    ];
    for case in cases {
        assert_eq!(
            checked(&exported(case.backend, case.partition)),
            case.expected,
            "{}",
            case.name
        );
    }
}

/// A namespace that an OCFS2 disk heartbeat region writes, or has a
/// partition that one does, is in use. The cluster tools hand the region a
/// descriptor of the device and close it; the kernel opens the device by
/// number without an exclusive claim, and its heartbeat thread reads and
/// writes the region's blocks every heartbeat interval, whether or not this
/// node mounts a volume there: the device gains no holder, no mount or swap
/// line and no descriptor in any process. Configfs prints the device's name
/// in `cluster/<cluster>/heartbeat/<region>/dev`. A region with no device,
/// or over another device, leaves the namespace unused, and a region whose
/// device entry cannot be read refuses.
#[test]
fn a_namespace_under_an_ocfs2_heartbeat_region_is_in_use() {
    const REGION: &str = "sys/kernel/config/cluster/c1/heartbeat/0123ABCD/dev";
    let configured = |device: &str| {
        let fixture = Fixture::new(4096);
        fixture.partition("nvme1n1", "nvme1n1p2");
        fixture.file(REGION, device);
        fixture
    };
    let checked = |fixture: &Fixture| fixture.host.check_unused("nvme1n1").map(drop);
    let in_use = |device: &str| Err(IdentityError::InUse(device.into()));

    for device in ["", "nvme0n1\n", "nvme1n10\n"] {
        assert_eq!(
            checked(&configured(device)),
            Ok(()),
            "a region over {device:?}"
        );
    }
    assert_eq!(
        checked(&configured("nvme1n1\n")),
        in_use("nvme1n1"),
        "a region over the namespace"
    );
    assert_eq!(
        checked(&configured("nvme1n1p2\n")),
        in_use("nvme1n1p2"),
        "a region over a partition"
    );
    let other = Fixture::new(4096);
    other.file("sys/kernel/config/cluster/c1/heartbeat/mode", "global\n");
    other.file("sys/kernel/config/cluster/c1/node/n1/num", "1\n");
    assert_eq!(checked(&other), Ok(()), "a cluster with no region");

    let unreadable = configured("nvme0n1\n");
    let entry = unreadable.root.join(REGION);
    fs::remove_file(&entry).unwrap();
    fs::create_dir(&entry).unwrap();
    assert_eq!(
        checked(&unreadable),
        Err(IdentityError::Unverifiable("heartbeats")),
        "a region whose device entry cannot be read"
    );
}

/// A namespace under an OCFS2 disk heartbeat region is in use whichever
/// directory configfs is mounted at; the mount table names that directory.
/// The same region listed under the conventional directory refuses, which
/// shows the listing is well formed, and a host with configfs mounted at the
/// other directory and no region stays unused.
#[test]
fn a_heartbeat_region_under_another_configfs_mount_is_in_use() {
    const MOUNTS: &str = "/dev/nvme0n1p1 / xfs rw 0 0\nconfigfs /config configfs rw,relatime 0 0\n";
    let region = |fixture: &Fixture, configfs: &str| {
        fixture.file(
            &format!("{configfs}/cluster/c1/heartbeat/0123ABCD/dev"),
            "nvme1n1\n",
        );
    };
    let conventional = Fixture::new(4096);
    region(&conventional, "sys/kernel/config");
    assert_eq!(
        conventional.host.check_unused("nvme1n1").map(drop),
        Err(IdentityError::InUse("nvme1n1".into())),
        "premise: the region refuses under the conventional mount"
    );
    let idle = Fixture::new(4096);
    idle.file("config/cluster/c1/heartbeat/mode", "global\n");
    idle.mounts(MOUNTS);
    assert_eq!(
        idle.host.check_unused("nvme1n1").map(drop),
        Ok(()),
        "premise: another configfs mount with no region leaves the namespace unused"
    );

    let elsewhere = Fixture::new(4096);
    region(&elsewhere, "config");
    elsewhere.mounts(MOUNTS);
    assert_eq!(
        elsewhere.host.check_unused("nvme1n1").map(drop),
        Err(IdentityError::InUse("nvme1n1".into())),
        "the same region with configfs mounted at /config"
    );
}

/// A namespace the RNBD server exports, or one with an exported partition,
/// is in use. The server opens the device inside the kernel without an
/// exclusive claim, and its remote clients read and write it: the namespace
/// gains no holder, no mount or swap line and no descriptor in any process.
/// Sysfs lists each exported device by its block device name under
/// `class/rnbd-server/ctl/devices`. An export of another device leaves the
/// namespace unused, and a listing that cannot be read refuses.
#[test]
fn a_namespace_the_rnbd_server_exports_is_in_use() {
    const DEVICES: &str = "sys/class/rnbd-server/ctl/devices";
    let exported = |device: &str| {
        let fixture = Fixture::new(4096);
        fixture.partition("nvme1n1", "nvme1n1p2");
        fixture.file(
            &format!("{DEVICES}/{device}/sessions/client1/mapping_path"),
            "volume\n",
        );
        fixture
    };
    let checked = |fixture: &Fixture| fixture.host.check_unused("nvme1n1").map(drop);
    let in_use = |device: &str| Err(IdentityError::InUse(device.into()));

    assert_eq!(
        checked(&exported("nvme1n1")),
        in_use("nvme1n1"),
        "an export of the namespace"
    );
    assert_eq!(
        checked(&exported("nvme1n1p2")),
        in_use("nvme1n1p2"),
        "an export of a partition"
    );

    for device in ["nvme0n1", "nvme1n10", "nvme1n1p20"] {
        assert_eq!(checked(&exported(device)), Ok(()), "an export of {device}");
    }
    let idle = Fixture::new(4096);
    fs::create_dir_all(idle.root.join(DEVICES)).unwrap();
    assert_eq!(checked(&idle), Ok(()), "a server that exports nothing");

    let unreadable = Fixture::new(4096);
    unreadable.file(DEVICES, "");
    assert_eq!(
        checked(&unreadable),
        Err(IdentityError::Unverifiable("rnbd")),
        "an export listing that cannot be read"
    );
}

/// A namespace moved from one loop device to another during the check, as
/// `losetup` on a free device and then `losetup -d` on the old one leave it,
/// backs a loop device at every instant, so it is in use. One reading of
/// the loop devices lists the block devices and then reads each backing
/// file: here the device listed first is free when it is read, the
/// namespace moves while the check reads the next device's backing file, a
/// FIFO for that one read, and the device listed last no longer backs it
/// when it is read. A reading after the move finds the device listed first.
#[test]
fn a_namespace_moved_between_loop_devices_during_the_check_is_in_use() {
    use std::io::Write;

    let fixture = Fixture::new(4096);
    fixture.file("var/disk.img", "");
    let block = fixture.host.sys.join("block");
    for name in ["loop0", "loop1", "loop2"] {
        fs::create_dir_all(block.join(name)).unwrap();
    }
    // The roles follow the order the listing yields, which the check sees too.
    let listed: Vec<_> = fs::read_dir(&block)
        .unwrap()
        .map(|entry| entry.unwrap().file_name().into_string().unwrap())
        .filter(|name| name.starts_with("loop"))
        .collect();
    let [free, pause, bound] = <[String; 3]>::try_from(listed).unwrap();
    let backing = |name: &str| block.join(name).join("loop/backing_file");
    fixture.loop_device(&bound, "/dev/nvme1n1");
    fixture.loop_device(&pause, "/var/disk.img");
    assert_eq!(
        fixture.host.check_unused("nvme1n1").map(drop),
        Err(IdentityError::InUse("nvme1n1".into())),
        "premise: the loop device listed last is found"
    );
    let fifo = backing(&pause);
    make_fifo(&fifo);
    let writer = {
        let (fifo, to, from) = (fifo.clone(), backing(&free), backing(&bound));
        let dev = &fixture.host.dev;
        let (node, to_node, from_node) = (dev.join("nvme1n1"), dev.join(&free), dev.join(&bound));
        thread::spawn(move || {
            let mut sink = fs::OpenOptions::new().write(true).open(&fifo).unwrap();
            fs::create_dir_all(to.parent().unwrap()).unwrap();
            fs::hard_link(&node, &to_node).unwrap();
            fs::write(&to, "/dev/nvme1n1\n").unwrap();
            fs::remove_dir_all(from.parent().unwrap()).unwrap();
            fs::remove_file(&from_node).unwrap();
            // A later reading of this device finds a file again, as the first premise did.
            fs::remove_file(&fifo).unwrap();
            fs::write(&fifo, "/var/disk.img\n").unwrap();
            let _sent = sink.write_all(b"/var/disk.img\n");
        })
    };
    let checked = fixture.host.check_unused("nvme1n1").map(drop);
    // A check that never read the FIFO releases the writer here.
    let _reader = release(&fifo);
    writer.join().unwrap();
    assert!(!backing(&bound).exists(), "premise: the move ran");
    assert_eq!(
        fixture.host.check_unused("nvme1n1").map(drop),
        Err(IdentityError::InUse("nvme1n1".into())),
        "premise: after the move the loop device listed first is found"
    );
    assert_eq!(
        checked,
        Err(IdentityError::InUse("nvme1n1".into())),
        "a namespace backing a loop device at every instant of the check was admitted"
    );
}

/// A namespace that backs a LUN of a USB gadget mass-storage function, or
/// has a partition that does, is in use. The function opens the LUN's
/// backing file inside the kernel without an exclusive claim, and the USB
/// host on the other side reads and writes it: the namespace gains no
/// holder, no mount or swap line and no descriptor in any process. Configfs
/// prints the open file's path in
/// `usb_gadget/<gadget>/functions/mass_storage.<name>/lun.<n>/file`, which
/// can be a second node of the device. A LUN with no file leaves the
/// namespace unused. A LUN over another file or device may have opened its
/// path in another mount namespace, where it can name the namespace, so the
/// use is unknown, and a LUN whose file names no node under the host root,
/// or whose entry cannot be read, refuses too.
#[test]
fn a_namespace_backing_a_usb_gadget_mass_storage_lun_is_in_use() {
    const LUN: &str = "sys/kernel/config/usb_gadget/g1/functions/mass_storage.usb0/lun.0/file";
    let configured = |file: &str| {
        let fixture = Fixture::new(4096);
        fixture.partition("nvme1n1", "nvme1n1p2");
        fixture.file("var/disk.img", "an image");
        fixture.file(LUN, file);
        fixture
    };
    let checked = |fixture: &Fixture| fixture.host.check_unused("nvme1n1").map(drop);
    let in_use = |device: &str| Err(IdentityError::InUse(device.into()));

    assert_eq!(
        checked(&configured("/dev/nvme1n1\n")),
        in_use("nvme1n1"),
        "a LUN over the namespace"
    );
    assert_eq!(
        checked(&configured("/dev/nvme1n1p2\n")),
        in_use("nvme1n1p2"),
        "a LUN over a partition"
    );
    let aliased = configured("/run/disk\n");
    fs::hard_link(
        aliased.host.dev.join("nvme1n1"),
        aliased.root.join("run/disk"),
    )
    .unwrap();
    assert_eq!(
        checked(&aliased),
        in_use("nvme1n1"),
        "a LUN over a second node of the namespace"
    );

    assert_eq!(checked(&configured("\n")), Ok(()), "a LUN with no file");
    let other = Fixture::new(4096);
    other.file(
        "sys/kernel/config/usb_gadget/g1/functions/ecm.usb0/dev_addr",
        "02:00:00:00:00:01\n",
    );
    assert_eq!(checked(&other), Ok(()), "a gadget with no mass storage");

    let unverifiable = Err(IdentityError::Unverifiable("gadgets"));
    for file in ["/var/disk.img\n", "/dev/nvme0n1\n"] {
        assert_eq!(
            checked(&configured(file)),
            unverifiable,
            "a LUN over {file:?}"
        );
    }
    assert_eq!(
        checked(&configured("/dev/nvme1n1 (deleted)\n")),
        unverifiable,
        "a LUN whose file names no node"
    );
    let unreadable = configured("/var/disk.img\n");
    let entry = unreadable.root.join(LUN);
    fs::remove_file(&entry).unwrap();
    fs::create_dir(&entry).unwrap();
    assert_eq!(
        checked(&unreadable),
        unverifiable,
        "a LUN whose file entry cannot be read"
    );
}

/// A mass-storage LUN prints its backing file's path and one newline, so a
/// newline before the last belongs to the path. A LUN over a second node of
/// the namespace whose name ends with a newline is in use, whatever file the
/// name without it names; a LUN over that other file leaves the namespace's
/// use unknown.
#[test]
fn a_gadget_lun_over_a_node_whose_name_ends_with_a_newline_is_in_use() {
    const LUN: &str = "sys/kernel/config/usb_gadget/g1/functions/mass_storage.usb0/lun.0/file";
    let fixture = Fixture::new(4096);
    fs::create_dir_all(fixture.root.join("run")).unwrap();
    fixture.file("run/volume", "another file");
    let checked = |fixture: &Fixture| fixture.host.check_unused("nvme1n1").map(drop);

    fixture.file(LUN, "/run/volume\n");
    assert_eq!(
        checked(&fixture),
        Err(IdentityError::Unverifiable("gadgets")),
        "a LUN over the other file"
    );

    fs::hard_link(
        fixture.host.dev.join("nvme1n1"),
        fixture.root.join("run/volume\n"),
    )
    .unwrap();
    fixture.file(LUN, "/run/volume\n\n");
    assert_eq!(
        checked(&fixture),
        Err(IdentityError::InUse("nvme1n1".to_owned())),
        "a LUN over a node of the namespace whose name ends with a newline"
    );
}

/// A gadget LUN over an unlinked second node of the namespace is not
/// admitted when another file holds the name the kernel prints for it. A
/// LUN's `file` prints the open file's path, and the kernel prints an
/// unlinked file `/run/volume` as `/run/volume (deleted)`, the same text
/// it prints for a linked file of that name. The text does not tell which
/// of the two the LUN serves, so the regular file found at that path says
/// nothing about the unlinked node, as for a loop device's backing file.
#[test]
fn a_gadget_lun_over_an_unlinked_node_is_not_admitted_by_a_file_named_as_deleted() {
    const LUN: &str = "sys/kernel/config/usb_gadget/g1/functions/mass_storage.usb0/lun.0/file";
    let fixture = Fixture::new(4096);
    fixture.file(LUN, "/run/volume (deleted)\n");
    assert_eq!(
        fixture.host.check_unused("nvme1n1").map(drop),
        Err(IdentityError::Unverifiable("gadgets")),
        "premise: with no file of that name the LUN already refuses"
    );

    fixture.file("run/volume (deleted)", "");
    assert_eq!(
        fixture.host.check_unused("nvme1n1").map(drop),
        Err(IdentityError::Unverifiable("gadgets")),
        "a file at the path the kernel prints for the unlinked node"
    );
}

/// A namespace that backs a LUN of a legacy mass-storage gadget module, or
/// has a partition that does, is in use. A legacy module (`g_mass_storage`
/// and the composite modules that carry the function) has no configfs
/// entry: it registers each LUN as a device under the gadget device of its
/// USB device controller, `class/udc/<controller>/device/gadget.<n>/lun<n>`
/// in sysfs, named `gadget` on kernels before 5.19 and `lun` for a
/// single LUN on older ones, and prints the open file's path in its `file`
/// as configfs does. A LUN with no file leaves the namespace unused, a LUN
/// over another file or device leaves its use unknown, and a LUN whose
/// entry cannot be read refuses.
#[test]
fn a_namespace_backing_a_legacy_gadget_module_lun_is_in_use() {
    const LUN: &str = "sys/class/udc/dummy_udc.0/device/gadget.0/lun0/file";
    let configured = |entry: &str, file: &str| {
        let fixture = Fixture::new(4096);
        fixture.partition("nvme1n1", "nvme1n1p2");
        fixture.file("var/disk.img", "an image");
        fixture.file(entry, file);
        fixture
    };
    let checked = |fixture: &Fixture| fixture.host.check_unused("nvme1n1").map(drop);
    let in_use = |device: &str| Err(IdentityError::InUse(device.into()));

    assert_eq!(
        checked(&configured(LUN, "\n")),
        Ok(()),
        "a LUN with no file"
    );
    for file in ["/var/disk.img\n", "/dev/nvme0n1\n"] {
        assert_eq!(
            checked(&configured(LUN, file)),
            Err(IdentityError::Unverifiable("gadgets")),
            "a LUN over {file:?}"
        );
    }
    let other = configured("sys/class/udc/dummy_udc.0/device/gadget.0/suspended", "0\n");
    assert_eq!(checked(&other), Ok(()), "a gadget with no mass storage");

    assert_eq!(
        checked(&configured(LUN, "/dev/nvme1n1\n")),
        in_use("nvme1n1"),
        "a LUN over the namespace"
    );
    assert_eq!(
        checked(&configured(LUN, "/dev/nvme1n1p2\n")),
        in_use("nvme1n1p2"),
        "a LUN over a partition"
    );
    assert_eq!(
        checked(&configured(
            "sys/class/udc/dummy_udc.0/device/gadget/lun/file",
            "/dev/nvme1n1\n"
        )),
        in_use("nvme1n1"),
        "a LUN under the gadget device's earlier names"
    );

    let unverifiable = Err(IdentityError::Unverifiable("gadgets"));
    assert_eq!(
        checked(&configured(LUN, "/dev/nvme1n1 (deleted)\n")),
        unverifiable,
        "a LUN whose file names no node"
    );
    let unreadable = configured(LUN, "/var/disk.img\n");
    let entry = unreadable.root.join(LUN);
    fs::remove_file(&entry).unwrap();
    fs::create_dir(&entry).unwrap();
    assert_eq!(
        checked(&unreadable),
        unverifiable,
        "a LUN whose file entry cannot be read"
    );
}

/// A process that holds the namespace open and, during the check, adds a
/// partition, opens it and closes its descriptor on the namespace keeps the
/// namespace in use at every instant: open in a process, then a partition of
/// it open in that process. The handoff happens while the walk reads the
/// uptime, a FIFO here, after the check listed the namespace's partitions and
/// before the walk reads any descriptor table.
#[test]
fn a_namespace_handed_to_a_partition_added_during_the_check_is_in_use() {
    use std::io::Write;

    let fixture = Fixture::new(4096);
    let node = fixture.host.dev.join("nvme1n1");
    fixture.open(4242, &node);
    assert_eq!(
        fixture.host.check_unused("nvme1n1").map(drop),
        Err(IdentityError::InUse("nvme1n1".into())),
        "premise: the descriptor alone is found"
    );
    let uptime = fixture.host.proc.join("uptime");
    make_fifo(&uptime);
    let (partition, node_of_partition, table) = (
        fixture.host.sys.join("block/nvme1n1/nvme1n1p2/holders"),
        fixture.host.dev.join("nvme1n1p2"),
        fixture.host.proc.join("4242/fd"),
    );
    assert_eq!(fs::read_link(table.join("3")).unwrap(), node, "premise");
    let writer = {
        let (uptime, partition, node_of_partition, table) = (
            uptime.clone(),
            partition.clone(),
            node_of_partition.clone(),
            table.clone(),
        );
        thread::spawn(move || {
            let mut sink = fs::OpenOptions::new().write(true).open(&uptime).unwrap();
            fs::create_dir_all(&partition).unwrap();
            fs::write(&node_of_partition, "").unwrap();
            std::os::unix::fs::symlink(&node_of_partition, table.join("4")).unwrap();
            fs::remove_file(table.join("3")).unwrap();
            let _sent = sink.write_all(b"100.00 400.00\n");
        })
    };
    let checked = fixture.host.check_unused("nvme1n1").map(drop);
    // A check that never read the uptime releases the writer here.
    let _reader = release(&uptime);
    writer.join().unwrap();
    fs::remove_file(&uptime).unwrap();
    fs::write(&uptime, "100.00 400.00\n").unwrap();
    assert_eq!(
        fixture.host.check_unused("nvme1n1").map(drop),
        Err(IdentityError::InUse("nvme1n1p2".into())),
        "premise: after the handoff the partition alone is found"
    );
    assert_eq!(
        checked,
        Err(IdentityError::Unverifiable("partitions")),
        "a namespace in use at every instant of the check was admitted"
    );
}

/// A partition deleted and added again during the check keeps its name and
/// is another device, with another node. A process that holds the namespace
/// open, replaces a listed partition so, opens the new partition and closes
/// its descriptor on the namespace keeps the namespace in use at every
/// instant, and the walk matches its descriptor against the node the
/// partition had before. The handoff happens while the walk reads the
/// uptime, a FIFO here, after the check resolved the partition's node and
/// before the walk reads any descriptor table.
#[test]
fn a_namespace_handed_to_a_listed_partition_added_again_during_the_check_is_in_use() {
    use std::io::Write;
    use std::os::unix::fs::MetadataExt;
    let fixture = Fixture::new(4096);
    let node = fixture.host.dev.join("nvme1n1");
    let node_of_partition = fixture.host.dev.join("nvme1n1p2");
    fs::create_dir_all(fixture.host.sys.join("block/nvme1n1/nvme1n1p2/holders")).unwrap();
    fs::write(&node_of_partition, "").unwrap();
    let listed = fs::metadata(&node_of_partition).unwrap().ino();
    assert_eq!(
        fixture.host.check_unused("nvme1n1").map(drop),
        Ok(()),
        "premise: the namespace and its listed partition are unused"
    );
    fixture.open(4242, &node);
    assert_eq!(
        fixture.host.check_unused("nvme1n1").map(drop),
        Err(IdentityError::InUse("nvme1n1".into())),
        "premise: the descriptor alone is found"
    );
    let uptime = fixture.host.proc.join("uptime");
    make_fifo(&uptime);
    let table = fixture.host.proc.join("4242/fd");
    assert_eq!(fs::read_link(table.join("3")).unwrap(), node, "premise");
    let writer = {
        let (uptime, node_of_partition, table) =
            (uptime.clone(), node_of_partition.clone(), table.clone());
        let added = fixture.host.dev.join("nvme1n1p2.added");
        thread::spawn(move || {
            let mut sink = fs::OpenOptions::new().write(true).open(&uptime).unwrap();
            // The new node exists beside the old one, so it is another file.
            fs::write(&added, "").unwrap();
            fs::rename(&added, &node_of_partition).unwrap();
            std::os::unix::fs::symlink(&node_of_partition, table.join("4")).unwrap();
            fs::remove_file(table.join("3")).unwrap();
            let _sent = sink.write_all(b"100.00 400.00\n");
        })
    };
    let checked = fixture.host.check_unused("nvme1n1").map(drop);
    // A check that never read the uptime releases the writer here.
    let _reader = release(&uptime);
    writer.join().unwrap();
    fs::remove_file(&uptime).unwrap();
    fs::write(&uptime, "100.00 400.00\n").unwrap();
    assert_ne!(
        fs::metadata(&node_of_partition).unwrap().ino(),
        listed,
        "premise: the partition added again has another node"
    );
    assert_eq!(
        fixture.host.check_unused("nvme1n1").map(drop),
        Err(IdentityError::InUse("nvme1n1p2".into())),
        "premise: after the handoff the partition alone is found"
    );
    assert_eq!(
        checked,
        Err(IdentityError::Unverifiable("partitions")),
        "a namespace in use at every instant of the check was admitted"
    );
}

/// A namespace that backs an enabled SCSI target file backstore is in use:
/// the target serves initiators from it. The file backstore opens its
/// backing path as a file inside the kernel, so no descriptor table,
/// `holders` entry, exclusive claim, mount or swap line shows the use;
/// configfs names the path under `target/core/fileio_<n>/<name>`, in
/// `udev_path` and in the `File:` field of `info`.
#[test]
fn a_namespace_backing_a_scsi_target_file_backstore_is_in_use() {
    let fixture = Fixture::new(4096);
    assert!(fixture.host.check_unused("nvme1n1").is_ok());
    let backstore = "sys/kernel/config/target/core/fileio_0/disk0";
    fixture.file(&format!("{backstore}/udev_path"), "/dev/nvme1n1\n");
    fixture.file(&format!("{backstore}/enable"), "1\n");
    fixture.file(
        &format!("{backstore}/info"),
        "Status: ACTIVATED  Max Queue Depth: 0  SectorSize: 512  HwMaxSectors: 16384\n        \
         TCM FILEIO ID: 0        File: /dev/nvme1n1  Size: 4096  Mode: O_DSYNC Async: 0\n",
    );
    let refused = fixture.host.check_unused("nvme1n1").map(drop);
    assert!(
        matches!(refused, Err(IdentityError::InUse(_))),
        "a file backstore over the namespace: {refused:?}"
    );
    // The path the kernel opens decides alone, and names a partition as it names the namespace.
    let partition = Fixture::new(4096);
    partition.partition("nvme1n1", "nvme1n1p2");
    partition.file(
        "sys/kernel/config/target/core/fileio_3/lun/info",
        "Status: DEACTIVATED  Max Queue Depth: 0  SectorSize: 512  HwMaxSectors: 16384\n        \
         TCM FILEIO ID: 3        File: /dev/nvme1n1p2  Size: 0  Mode: Buffered-WCE Async: 0\n",
    );
    assert_eq!(
        partition.host.check_unused("nvme1n1").map(drop),
        Err(IdentityError::InUse("nvme1n1p2".to_owned())),
        "a file backstore over a partition"
    );
    // A backstore of another kind and a host with no backstore leave the namespace unused.
    let other = Fixture::new(4096);
    other.file(
        "sys/kernel/config/target/core/fileio_0/hba_info",
        "HBA Index: 1 plugin: fileio\n",
    );
    other.file(
        "sys/kernel/config/target/core/iblock_0/disk0/udev_path",
        "/dev/nvme1n1\n",
    );
    other.file(
        "sys/kernel/config/target/core/alua/default_lu_gp/lu_gp_id",
        "0\n",
    );
    assert!(
        other.host.check_unused("nvme1n1").is_ok(),
        "other backstores"
    );
    // A file backstore over another file or device may have opened its path in another mount
    // namespace, where it can name the namespace, so the use is unknown.
    other.file("var/disk.img", "");
    other.file("dev/nvme1n10", "");
    other.file(
        "sys/kernel/config/target/core/fileio_0/image/udev_path",
        "/var/disk.img\n",
    );
    other.file(
        "sys/kernel/config/target/core/fileio_0/image/info",
        "File: /dev/nvme1n10  Size: 1\n",
    );
    assert_eq!(
        other.host.check_unused("nvme1n1").map(drop),
        Err(IdentityError::Unverifiable("targets")),
        "a file backstore over another file or device"
    );
    // An entry that cannot be read leaves the use unknown.
    let unreadable = Fixture::new(4096);
    fs::create_dir_all(
        unreadable
            .host
            .sys
            .join("kernel/config/target/core/fileio_0/disk0/udev_path"),
    )
    .unwrap();
    assert_eq!(
        unreadable.host.check_unused("nvme1n1").map(drop),
        Err(IdentityError::Unverifiable("targets")),
    );
}

/// A namespace the kernel's NVMe target exports, or whose partition it
/// exports, is in use: an enabled target namespace whose `device_path` names
/// it serves remote hosts from it. The target opens the device without a
/// holder, so no descriptor table, `holders` entry, mount or swap line shows
/// the use; configfs lists it under `nvmet/subsystems/<nqn>/namespaces/<nsid>`.
/// Mount namespaces can resolve `device_path` differently, so an enabled
/// target namespace backed by another device makes the check unverifiable.
#[test]
fn a_namespace_an_nvme_target_exports_is_in_use() {
    let fixture = Fixture::new(4096);
    let subsystem = "sys/kernel/config/nvmet/subsystems/nqn.2026-11.test:export";
    fixture.file(
        &format!("{subsystem}/namespaces/2/device_path"),
        "/dev/nvme1n1\n",
    );
    fixture.file(&format!("{subsystem}/namespaces/2/enable"), "0\n");
    assert!(fixture.host.check_unused("nvme1n1").is_ok());
    fixture.file(
        &format!("{subsystem}/namespaces/3/device_path"),
        "/dev/nvme1n10\n",
    );
    fixture.file(&format!("{subsystem}/namespaces/3/enable"), "1\n");
    fixture.file("dev/nvme1n10", "");
    assert_eq!(
        fixture.host.check_unused("nvme1n1").map(drop),
        Err(IdentityError::Unverifiable("targets")),
        "a target namespace backed by another device"
    );
    let exported = format!("{subsystem}/namespaces/1");
    fixture.file(&format!("{exported}/device_path"), "/dev/nvme1n1\n");
    fixture.file(&format!("{exported}/enable"), "1\n");
    assert_eq!(
        fixture.host.check_unused("nvme1n1").map(drop),
        Err(IdentityError::InUse("nvme1n1".into())),
        "a target namespace backed by the namespace"
    );

    let partition = Fixture::new(4096);
    partition.partition("nvme1n1", "nvme1n1p2");
    partition.file(&format!("{exported}/device_path"), "/dev/nvme1n1p2\n");
    partition.file(&format!("{exported}/enable"), "1\n");
    assert_eq!(
        partition.host.check_unused("nvme1n1").map(drop),
        Err(IdentityError::InUse("nvme1n1p2".into())),
        "a target namespace backed by a partition"
    );

    let unreadable = Fixture::new(4096);
    fs::create_dir_all(unreadable.root.join(format!("{exported}/enable"))).unwrap();
    assert_eq!(
        unreadable.host.check_unused("nvme1n1").map(drop),
        Err(IdentityError::Unverifiable("targets")),
        "a target namespace whose enable flag cannot be read"
    );

    let unlisted = Fixture::new(4096);
    unlisted.file(&format!("{subsystem}/namespaces"), "");
    assert_eq!(
        unlisted.host.check_unused("nvme1n1").map(drop),
        Err(IdentityError::Unverifiable("targets")),
        "a subsystem whose namespace listing cannot be read"
    );
}

/// A file backstore names its backing path as its creator wrote it, and the
/// kernel opens that path, following links. A backstore created over a
/// `/dev/disk/by-id` link to the namespace serves initiators from the
/// namespace as one created over `/dev/nvme1n1` does, so the namespace is in
/// use; one over a link to another device leaves its use unknown.
#[test]
fn a_file_backstore_over_a_link_to_the_namespace_is_in_use() {
    let link = "dev/disk/by-id/nvme-Amazon_Elastic_Block_Store_vol0123456789abcdef0";
    let linked = |target: &str| {
        let fixture = Fixture::new(4096);
        fixture.file("dev/nvme2n1", "");
        fs::create_dir_all(fixture.root.join("dev/disk/by-id")).unwrap();
        symlink(target, fixture.root.join(link)).unwrap();
        let backstore = "sys/kernel/config/target/core/fileio_0/disk0";
        fixture.file(&format!("{backstore}/udev_path"), &format!("/{link}\n"));
        fixture.file(&format!("{backstore}/enable"), "1\n");
        fixture.file(
            &format!("{backstore}/info"),
            &format!(
                "Status: ACTIVATED  Max Queue Depth: 0  SectorSize: 512  HwMaxSectors: 16384\n        \
                 TCM FILEIO ID: 0        File: /{link}  Size: 4096  Mode: O_DSYNC Async: 0\n"
            ),
        );
        fixture
    };
    let namespace = linked("../../nvme1n1");
    let refused = namespace.host.check_unused("nvme1n1").map(drop);
    assert!(
        matches!(refused, Err(IdentityError::InUse(_))),
        "a file backstore over a link to the namespace: {refused:?}"
    );
    let other = linked("../../nvme2n1");
    assert_eq!(
        other.host.check_unused("nvme1n1").map(drop),
        Err(IdentityError::Unverifiable("targets")),
        "a file backstore over a link to another device"
    );
}

/// Bounds the ring-pass case's fresh child, which makes the reads of 2000
/// passes over its own process table, and sixteen whole passes, beside
/// threads that start and exit.
const RING_PASS_DEADLINE: Duration = Duration::from_secs(300);

/// On the running kernel, [`Host::registered`] completes while threads of
/// the process it reads start and exit: procfs answers `EACCES` or `ESRCH`
/// for a thread released between two reads of the pass, and the pass
/// skips that thread as vanished. The process table read is the test
/// process's own, under its own process ID, where its leader's start tick
/// reads, and holds no ring, so each pass must complete.
///
/// A whole pass waits behind its closing pass, so the case makes the reads
/// of a pass 2000 times without that wait: the runs, as
/// [`Host::ring_runs`] makes them, and one closing pass, each of which
/// reads the process as the pass reads it. Sixteen whole passes follow
/// them.
///
/// The case runs in a fresh child of the test executable that runs only
/// this case, so the table holds this case's threads and descriptors and no
/// concurrent test's. Another test's descriptors, opened and closed at new
/// numbers through every pass, read as moved rings and fail the pass.
#[test]
fn a_thread_that_exits_during_the_ring_pass_is_skipped() {
    exact_child::run(
        "bind::identity_tests::a_thread_that_exits_during_the_ring_pass_is_skipped",
        RING_PASS_DEADLINE,
        a_ring_pass_beside_exiting_threads_completes,
    );
}

fn a_ring_pass_beside_exiting_threads_completes() {
    use std::sync::atomic::{AtomicBool, Ordering};

    let fixture = Fixture::new(4096);
    let own = fixture.root.join(format!("proc/{}", std::process::id()));
    symlink("/proc/self", own).unwrap();
    let stop = AtomicBool::new(false);
    std::thread::scope(|scope| {
        // Each of these handles drops at its spawn, which detaches a thread
        // that runs until `stop`. This thread sets `stop` behind the pass,
        // so no detach here runs beside its thread's exit.
        for _ in 0..4 {
            scope.spawn(|| {
                while !stop.load(Ordering::Relaxed) {
                    burst();
                }
            });
        }
        let kernel = Kernel::read(&fixture.host.proc);
        let every = |_: &str| true;
        let reads = || {
            let mut names = BTreeSet::new();
            (fixture.host).ring_runs(kernel, &every, &mut names).is_ok()
                && (fixture.host)
                    .ring_closing(kernel, &every, &mut names)
                    .is_ok()
        };
        let complete =
            (0..2000).all(|_| reads()) && (0..16).all(|_| fixture.host.registered(every).is_some());
        stop.store(true, Ordering::Relaxed);
        assert!(complete, "a pass beside exiting threads completes");
    });
}

/// The threads one [`burst`] starts.
pub(super) const BURST: usize = 8;

/// Starts [`BURST`] threads that each open a procfs file of this process
/// and exit, and returns once each of them has exited.
///
/// Each handle is kept and joined through [`joined`], so no handle goes
/// before its thread has exited. A handle that drops unjoined detaches its
/// thread, and the C library's detach reads the thread's descriptor after
/// it has published the detached state, while a thread that is exiting
/// frees that descriptor with its stack. A burst that left its handles to
/// the scope would make that call on each of its threads as the thread
/// exits.
pub(super) fn burst() {
    thread::scope(|short| {
        let mut started: [_; BURST] =
            array::from_fn(|_| Some(short.spawn(|| drop(fs::File::open("/proc/self/stat")))));
        joined(&mut started, || ());
    });
}

/// A namespace or partition a process registered with an io_uring instance
/// is open in that process after it closes the descriptor: the ring reads
/// and writes the device through its registered-file table. The process's
/// descriptor table then holds the ring alone, in the leader's table or in
/// a thread's private one, and the ring's `fdinfo` lists the device under
/// `UserFiles`. The check refuses the device the ring names. A ring that
/// holds other files, or an empty table, leaves the namespace unused.
#[test]
fn a_namespace_registered_with_an_io_uring_and_closed_is_in_use() {
    let in_use = |task: &str, files: &[&str]| {
        let fixture = Fixture::new(4096);
        fixture.partition("nvme1n1", "nvme1n1p1");
        assert!(fixture.host.check_unused("nvme1n1").is_ok());
        hold_ring(&fixture, task, 5, &ring_info(files));
        fixture.host.check_unused("nvme1n1").map(drop)
    };
    for task in ["4242", "4242/task/4243"] {
        for (files, device) in [
            (&["nvme1n1"][..], "nvme1n1"),
            (&["<none>", "log", "nvme1n1p1"][..], "nvme1n1p1"),
        ] {
            assert_eq!(
                in_use(task, files),
                Err(IdentityError::InUse(device.to_owned())),
                "a ring of {task} holding {files:?}"
            );
        }
        for files in [&[][..], &["<none>", "nvme0n1", "nvme1n10", "nvme1n"][..]] {
            assert_eq!(
                in_use(task, files),
                Ok(()),
                "a ring of {task} holding {files:?}"
            );
        }
    }
}

/// A ring's registered-file table the check cannot read whole leaves the
/// namespace unverifiable, not unused: a kernel that cannot take the ring's
/// lock prints the table's count and no slot, so a count with no slot line
/// after it, or a ring with no count, may hide the namespace. So may a ring
/// whose `fdinfo` is missing while its descriptor stands: no pass read its
/// table, and the check refuses under the rings' passes label. A ring that
/// vanished with its `fdinfo` holds nothing.
#[test]
fn a_ring_whose_table_is_not_listed_whole_is_unverifiable() {
    use super::rings::registered_files;

    let whole = ring_info(&["a", "dir/nvme1n1", "<none>"]);
    assert_eq!(
        registered_files(&whole, false),
        Some(vec!["a", "nvme1n1", "<none>"])
    );
    let unlisted = ring_info(&["a", "b"]).replace("    0: a\n    1: b\n", "");
    let uncounted = ring_info(&[]).replace("UserFiles:\t0\n", "");
    for info in [&unlisted, &uncounted] {
        assert_eq!(registered_files(info, false), None, "{info}");
        let fixture = Fixture::new(4096);
        hold_ring(&fixture, "4242", 5, info);
        assert_eq!(
            fixture.host.check_unused("nvme1n1").map(drop),
            Err(IdentityError::Unverifiable("rings-reads")),
            "{info}"
        );
    }
    let fixture = Fixture::new(4096);
    hold_ring(&fixture, "4242", 5, &whole);
    fs::remove_file(fixture.root.join("proc/4242/fdinfo/5")).unwrap();
    assert_eq!(
        fixture.host.check_unused("nvme1n1").map(drop),
        Err(IdentityError::Unverifiable("rings-passes")),
        "a ring's link with no record"
    );
    fs::remove_file(fixture.root.join("proc/4242/fd/5")).unwrap();
    assert!(
        fixture.host.check_unused("nvme1n1").is_ok(),
        "a ring that vanished with its record"
    );
}

/// Linux 6.12 prints a registered file's name as it is, a line break
/// included, so a table whose earlier names hold line breaks reads as more
/// lines than it has slots. The text below is what that kernel printed for
/// a ring holding three files: one named `"x\n    1: y"`, one named
/// `"q\nstop"`, and the namespace in the last slot. The same table under
/// plain names is the sibling, which the check refuses as in use. Under
/// the names with line breaks the table still holds the namespace, so the
/// check must not answer unused.
#[test]
fn a_registered_name_with_a_line_break_hides_no_later_slot() {
    const PRINTED: &str = "pos:\t0\nflags:\t02000002\nmnt_id:\t17\nino:\t18561241\nSqThread:\t-1\nSqThreadCpu:\t-1\nUserFiles:\t3\n    0: x\n    1: y\n    1: q\nstop\n    2: nvme1n1\nUserBufs:\t0\nPollList:\nCqOverflowList:\nNAPI:\tdisabled\n";
    let checked = |info: &str| {
        let fixture = Fixture::new(4096);
        assert!(fixture.host.check_unused("nvme1n1").is_ok());
        hold_ring(&fixture, "4242", 5, info);
        fixture.host.check_unused("nvme1n1").map(drop)
    };
    assert_eq!(
        checked(&ring_info(&["x", "q", "nvme1n1"])),
        Err(IdentityError::InUse("nvme1n1".to_owned())),
        "the same table under names without a line break"
    );
    let hidden = checked(PRINTED);
    assert!(
        hidden.is_err(),
        "a ring holding the namespace in its last slot left it unused: {hidden:?}"
    );
}

/// No line ends the read of a ring's table, since a registered name can
/// hold any line. The text is what Linux 6.12.115 prints for a ring holding
/// a file named `"x\n    1: y\nUserBufs:\t0"`, one named `q`, the namespace
/// and one registered buffer: the slots after the forged `UserBufs` line
/// are read, and the buffer's slot-shaped line adds its length as a name.
#[test]
fn a_registered_name_that_forges_the_end_of_the_table_hides_no_later_slot() {
    use super::rings::registered_files;

    const PRINTED: &str = "pos:\t0\nflags:\t02000002\nSqThreadCpu:\t-1\nSqTotalTime:\t0\nSqWorkTime:\t0\nUserFiles:\t3\n    0: x\n    1: y\nUserBufs:\t0\n    1: q\n    2: nvme1n1\nUserBufs:\t1\n    0: 0x7fd6777bd000/4096\nPollList:\nCqOverflowList:\nNAPI:\tdisabled\n";
    assert_eq!(
        registered_files(PRINTED, false),
        Some(vec!["x", "y", "q", "nvme1n1", "4096"])
    );
    let fixture = Fixture::new(4096);
    hold_ring(&fixture, "4242", 5, PRINTED);
    assert_eq!(
        fixture.host.check_unused("nvme1n1").map(drop),
        Err(IdentityError::InUse("nvme1n1".to_owned()))
    );
}

/// A descriptor table the ring pass cannot list while its task is present
/// leaves the namespace unverifiable: only a failure whose task is gone
/// reads as a vanished task.
#[test]
fn a_descriptor_table_unreadable_beside_its_task_is_unverifiable() {
    for task in ["4242", "4242/task/4243"] {
        let fixture = Fixture::new(4096);
        fixture.process(4242);
        fixture.file("proc/4242/fdinfo/5", &ring_info(&[]));
        assert_eq!(fixture.host.registered(|_| true), Some(Vec::new()));
        fixture.file(&format!("proc/{task}/fd"), "");
        assert_eq!(
            fixture.host.registered(|_| true),
            None,
            "a file in place of the table of {task}"
        );
    }
}

/// The fixture of the two tests below: the volume's namespace with its
/// generic node present and registered in sysfs, both character nodes
/// closed, and process 4242 holding one ring whose registered-file table
/// lists `file`. Returns what the check answers.
fn checks_beside_a_ring_holding(file: &str) -> Result<(), IdentityError> {
    let fixture = Fixture::new(4096);
    fs::write(fixture.host.dev.join("ng1n1"), "").unwrap();
    fixture.file("sys/class/nvme/nvme1/ng1n1/dev", "241:1\n");
    assert!(
        fixture.host.check_unused("nvme1n1").is_ok(),
        "premise: both character nodes present and closed, no ring"
    );
    hold_ring(&fixture, "4242", 5, &ring_info(&[file]));
    fixture.host.check_unused("nvme1n1").map(drop)
}

/// The same ring holding the namespace's block node refuses: the premise
/// that the fixture's ring is read.
#[test]
fn a_ring_holding_the_block_node_beside_closed_character_nodes_is_in_use() {
    assert_eq!(
        checks_beside_a_ring_holding("nvme1n1"),
        Err(IdentityError::InUse("nvme1n1".to_owned()))
    );
}

/// A process that opens the namespace's generic node `ng<c>n<n>` or its
/// controller's node `nvme<c>`, registers it with an io_uring instance and
/// closes the descriptor still sends the namespace commands through the
/// ring's registered-file table, as passthrough with fixed files does. Its
/// descriptor table then holds the ring alone, and the ring's `fdinfo`
/// lists the character node under `UserFiles`. The check refuses a
/// namespace open in any process.
#[test]
fn a_character_node_registered_with_an_io_uring_and_closed_is_in_use() {
    for node in ["ng1n1", "nvme1"] {
        assert_eq!(
            checks_beside_a_ring_holding(node),
            Err(IdentityError::InUse("nvme1n1".to_owned())),
            "a ring holding {node}"
        );
    }
}

/// An NVMe target namespace names its device path as its creator wrote it,
/// and the kernel opens that path, following links. A target namespace
/// enabled over a `/dev/disk/by-id` link to the namespace exports the
/// namespace as one enabled over `/dev/nvme1n1` does, so the namespace is in
/// use.
#[test]
fn an_nvme_target_namespace_over_a_link_to_the_namespace_is_in_use() {
    let link = "dev/disk/by-id/nvme-Amazon_Elastic_Block_Store_vol0123456789abcdef0";
    let linked = |target: &str| {
        let fixture = Fixture::new(4096);
        fixture.file("dev/nvme2n1", "");
        fs::create_dir_all(fixture.root.join("dev/disk/by-id")).unwrap();
        symlink(target, fixture.root.join(link)).unwrap();
        let exported = "sys/kernel/config/nvmet/subsystems/nqn.2026-11.test:export/namespaces/1";
        fixture.file(&format!("{exported}/device_path"), &format!("/{link}\n"));
        fixture.file(&format!("{exported}/enable"), "1\n");
        fixture
    };
    let namespace = linked("../../nvme1n1");
    let refused = namespace.host.check_unused("nvme1n1").map(drop);
    assert!(
        matches!(refused, Err(IdentityError::InUse(_))),
        "a target namespace over a link to the namespace: {refused:?}"
    );
    let other = linked("../../nvme2n1");
    assert_eq!(
        other.host.check_unused("nvme1n1").map(drop),
        Err(IdentityError::Unverifiable("targets")),
        "a target namespace over a link to another device"
    );
    // A path that resolves to no node does not tell which device the target exports.
    let dangling = linked("../../nvme3n1");
    assert_eq!(
        dangling.host.check_unused("nvme1n1").map(drop),
        Err(IdentityError::Unverifiable("targets")),
        "a target namespace over a dangling link"
    );
}

/// A file backstore keeps the file it opened while its recorded path names
/// nothing: after `mknod /run/volume`, a backstore created over it, and
/// `rm /run/volume`, `udev_path` and `info` still name `/run/volume` and the
/// backstore serves initiators from the namespace. The path tells no device,
/// so the check refuses, as it does for a backstore whose path names another
/// device.
#[test]
fn a_file_backstore_over_an_unlinked_node_is_not_admitted() {
    let backstore = |path: &str| {
        let fixture = Fixture::new(4096);
        fixture.file("dev/nvme2n1", "");
        let backstore = "sys/kernel/config/target/core/fileio_0/disk0";
        fixture.file(&format!("{backstore}/udev_path"), &format!("{path}\n"));
        fixture.file(&format!("{backstore}/enable"), "1\n");
        fixture.file(
            &format!("{backstore}/info"),
            &format!(
                "Status: ACTIVATED  Max Queue Depth: 0  SectorSize: 512  HwMaxSectors: 16384\n        \
                 TCM FILEIO ID: 0        File: {path}  Size: 4096  Mode: O_DSYNC Async: 0\n"
            ),
        );
        fixture
    };
    let other = backstore("/dev/nvme2n1");
    assert_eq!(
        other.host.check_unused("nvme1n1").map(drop),
        Err(IdentityError::Unverifiable("targets")),
        "a file backstore over another device"
    );
    let unlinked = backstore("/run/volume");
    let refused = unlinked.host.check_unused("nvme1n1").map(drop);
    assert!(
        matches!(
            refused,
            Err(IdentityError::Unverifiable(_) | IdentityError::InUse(_))
        ),
        "a file backstore whose path names no node: {refused:?}"
    );
}

/// A file backstore created inside another mount namespace keeps the
/// namespace in use even when its recorded path names a different device
/// here. The kernel opens a file backstore's path when it is enabled, in the
/// mount namespace of the process that writes `enable`, and keeps the path
/// text as written: a target run in a container whose private `/dev` holds
/// the namespace's node as `/dev/xvda` leaves `udev_path` and `info` naming
/// `/dev/xvda`. On a Nitro host that path is the udev link to the root
/// volume, `nvme0n1`. The path then names a block device, yet not the one the
/// backstore serves, and nothing in configfs records which device it opened.
#[test]
fn a_file_backstore_whose_path_names_another_device_here_is_not_admitted() {
    let fixture = Fixture::new(4096);
    let named = fixture.host.dev.join("xvda");
    symlink("nvme0n1", &named).unwrap();
    assert_eq!(
        Host::node(&named),
        Host::node(&fixture.host.dev.join("nvme0n1")),
        "premise: the path names nvme0n1 here"
    );
    assert_ne!(
        Host::node(&named),
        Host::node(&fixture.host.dev.join("nvme1n1")),
        "premise: the path does not name the namespace here"
    );
    let backstore = "sys/kernel/config/target/core/fileio_0/disk0";
    fixture.file(&format!("{backstore}/udev_path"), "/dev/xvda\n");
    fixture.file(&format!("{backstore}/enable"), "1\n");
    fixture.file(
        &format!("{backstore}/info"),
        "Status: ACTIVATED  Max Queue Depth: 0  SectorSize: 512  HwMaxSectors: 16384\n        \
         TCM FILEIO ID: 0        File: /dev/xvda  Size: 4096  Mode: O_DSYNC Async: 0\n",
    );
    let admitted = fixture.host.check_unused("nvme1n1").map(drop);
    assert!(
        admitted.is_err(),
        "a file backstore over the namespace whose path names nvme0n1 here: {admitted:?}"
    );
}

/// An enabled NVMe target's `device_path` can name different devices in the
/// container that enabled the target and in the checking process, so a path
/// that resolves in the checking process to a device other than the
/// namespace or a partition leaves the namespace's use unverifiable.
#[test]
fn an_nvme_target_namespace_whose_path_names_another_device_here_is_not_admitted() {
    let fixture = Fixture::new(4096);
    let named = fixture.host.dev.join("xvda");
    symlink("nvme0n1", &named).unwrap();
    assert_eq!(
        Host::node(&named),
        Host::node(&fixture.host.dev.join("nvme0n1")),
        "premise: the path names nvme0n1 here"
    );
    assert_ne!(
        Host::node(&named),
        Host::node(&fixture.host.dev.join("nvme1n1")),
        "premise: the path names a node other than the namespace's here"
    );
    let exported = "sys/kernel/config/nvmet/subsystems/nqn.2026-11.test:export/namespaces/1";
    fixture.file(&format!("{exported}/device_path"), "/dev/xvda\n");
    fixture.file(&format!("{exported}/enable"), "1\n");
    assert_eq!(
        fixture.host.check_unused("nvme1n1").map(drop),
        Err(IdentityError::Unverifiable("targets")),
        "a target namespace over the namespace whose path names nvme0n1 here"
    );
}

/// A mass-storage LUN opens its backing file in the mount namespace of the
/// process that wrote `file`, and prints the path it holds there. A path
/// that resolves in the checking process to a device other than the
/// namespace or a partition can name the namespace where the LUN opened it,
/// so it leaves the namespace's use unverifiable, under configfs and under a
/// legacy gadget module alike.
#[test]
fn a_gadget_lun_whose_path_names_another_device_here_is_not_admitted() {
    for lun in [
        "sys/kernel/config/usb_gadget/g1/functions/mass_storage.usb0/lun.0/file",
        "sys/class/udc/dummy_udc.0/device/gadget.0/lun0/file",
    ] {
        let fixture = Fixture::new(4096);
        let named = fixture.host.dev.join("xvda");
        symlink("nvme0n1", &named).unwrap();
        assert_eq!(
            Host::node(&named),
            Host::node(&fixture.host.dev.join("nvme0n1")),
            "premise: the path names nvme0n1 here"
        );
        assert_ne!(
            Host::node(&named),
            Host::node(&fixture.host.dev.join("nvme1n1")),
            "premise: the path names a node other than the namespace's here"
        );
        fixture.file(lun, "/dev/xvda\n");
        assert_eq!(
            fixture.host.check_unused("nvme1n1").map(drop),
            Err(IdentityError::Unverifiable("gadgets")),
            "{lun}: a LUN over the namespace whose path names nvme0n1 here"
        );
    }
}

/// A file backstore's `info` prints the path the kernel opens between
/// `File: ` and the `  Size: ` field that closes it, and that path can hold
/// two spaces or end with a space. A backstore over a second node of the
/// namespace under such a name serves initiators from the namespace, so the
/// namespace is in use, whatever file the name's first part names; a
/// backstore over that other file leaves its use unknown.
#[test]
fn a_file_backstore_over_a_node_whose_name_holds_two_spaces_is_in_use() {
    let backed = |name: &str| {
        let fixture = Fixture::new(4096);
        fs::create_dir_all(fixture.root.join("run")).unwrap();
        fixture.file("run/volume", "another file");
        if name != "volume" {
            let node = fixture.root.join("run").join(name);
            fs::hard_link(fixture.host.dev.join("nvme1n1"), node).unwrap();
        }
        let backstore = "sys/kernel/config/target/core/fileio_0/disk0";
        // A backstore whose creator recorded no path.
        fixture.file(&format!("{backstore}/udev_path"), "\n");
        fixture.file(&format!("{backstore}/enable"), "1\n");
        fixture.file(
            &format!("{backstore}/info"),
            &format!(
                "Status: ACTIVATED  Max Queue Depth: 0  SectorSize: 512  HwMaxSectors: 16384\n        \
                 TCM FILEIO ID: 0        File: /run/{name}  Size: 4096  Mode: O_DSYNC Async: 0\n"
            ),
        );
        fixture
    };
    let checked = |fixture: &Fixture| fixture.host.check_unused("nvme1n1").map(drop);

    assert_eq!(
        checked(&backed("volume")),
        Err(IdentityError::Unverifiable("targets")),
        "a file backstore over the other file"
    );
    for name in ["volume ", "volume  two", "volume  Size: 1  Mode: x"] {
        assert_eq!(
            checked(&backed(name)),
            Err(IdentityError::InUse("nvme1n1".to_owned())),
            "a file backstore over a node of the namespace named {name:?}"
        );
    }
}

/// An NVMe target subsystem in passthrough mode takes the controller its
/// `passthru/device_path` names inside the kernel and forwards every remote
/// host's commands to it, so that controller's namespace is in use while the
/// passthrough is enabled: no holder, mount, swap line or descriptor shows
/// it. The path is the one the passthrough was configured with, which can be
/// a second node of the controller. A passthrough that is not enabled leaves
/// the namespace unused, and an enabled passthrough whose path names no node
/// under the host root, or whose entries cannot be read, refuses.
#[test]
fn a_namespace_under_an_nvme_target_passthrough_controller_is_in_use() {
    const PASSTHRU: &str = "sys/kernel/config/nvmet/subsystems/nqn.2026-11.test:passthru/passthru";
    let configured = |device_path: &str, enable: &str| {
        let fixture = Fixture::new(4096);
        fixture.file("dev/nvme1", "controller 1");
        fixture.file("dev/nvme2", "controller 2");
        fixture.file(&format!("{PASSTHRU}/device_path"), device_path);
        fixture.file(&format!("{PASSTHRU}/enable"), enable);
        fixture
    };
    let checked = |fixture: &Fixture| fixture.host.check_unused("nvme1n1").map(drop);
    let in_use = Err(IdentityError::InUse("nvme1n1".into()));

    assert_eq!(
        checked(&configured("/dev/nvme1\n", "1\n")),
        in_use,
        "a passthrough of the namespace's controller"
    );
    let aliased = configured("/run/nvme-target\n", "1\n");
    fs::hard_link(
        aliased.host.dev.join("nvme1"),
        aliased.root.join("run/nvme-target"),
    )
    .unwrap();
    assert_eq!(
        checked(&aliased),
        in_use,
        "a passthrough of a second node of the namespace's controller"
    );

    for (device_path, enable) in [
        ("/dev/nvme2\n", "0\n"),
        ("/dev/nvme1\n", "0\n"),
        ("(null)\n", "0\n"),
    ] {
        assert_eq!(
            checked(&configured(device_path, enable)),
            Ok(()),
            "a passthrough of {device_path:?} with enable {enable:?}"
        );
    }
    let bare = Fixture::new(4096);
    fs::create_dir_all(
        bare.host
            .sys
            .join("kernel/config/nvmet/subsystems/nqn.bare"),
    )
    .unwrap();
    assert_eq!(checked(&bare), Ok(()), "a subsystem with no passthrough");

    let unverifiable = Err(IdentityError::Unverifiable("targets"));
    assert_eq!(
        checked(&configured("/dev/gone\n", "1\n")),
        unverifiable,
        "an enabled passthrough of a path that names no node"
    );
    let unreadable = configured("/dev/nvme2\n", "1\n");
    let device_path = unreadable.root.join(PASSTHRU).join("device_path");
    fs::remove_file(&device_path).unwrap();
    fs::create_dir(&device_path).unwrap();
    assert_eq!(
        checked(&unreadable),
        unverifiable,
        "an enabled passthrough whose device path cannot be read"
    );
}

/// A process that holds the namespace open and, during the check, makes it
/// the backing file of a loop device and closes its descriptor, as
/// `losetup` does, keeps the namespace in use at every instant: open in a
/// process until the loop device backs it. The handoff happens while the
/// walk reads the uptime, a FIFO here, after the check read the loop
/// devices' backing files and before the walk reads any descriptor table.
#[test]
fn a_namespace_handed_from_a_descriptor_to_a_loop_device_during_the_check_is_in_use() {
    use std::io::Write;

    let fixture = Fixture::new(4096);
    let node = fixture.host.dev.join("nvme1n1");
    fs::create_dir_all(fixture.host.sys.join("block/loop0")).unwrap();
    fixture.open(4242, &node);
    assert_eq!(
        fixture.host.check_unused("nvme1n1").map(drop),
        Err(IdentityError::InUse("nvme1n1".into())),
        "premise: the descriptor alone is found"
    );
    let uptime = fixture.host.proc.join("uptime");
    make_fifo(&uptime);
    let (backing, descriptor) = (
        fixture.host.sys.join("block/loop0/loop/backing_file"),
        fixture.host.proc.join("4242/fd/3"),
    );
    assert_eq!(fs::read_link(&descriptor).unwrap(), node, "premise");
    let writer = {
        let (uptime, backing, descriptor) = (uptime.clone(), backing.clone(), descriptor.clone());
        let (node, device) = (node.clone(), fixture.host.dev.join("loop0"));
        thread::spawn(move || {
            let mut sink = fs::OpenOptions::new().write(true).open(&uptime).unwrap();
            fs::create_dir_all(backing.parent().unwrap()).unwrap();
            fs::hard_link(&node, &device).unwrap();
            fs::write(&backing, "/dev/nvme1n1\n").unwrap();
            fs::remove_file(&descriptor).unwrap();
            let _sent = sink.write_all(b"100.00 400.00\n");
        })
    };
    let checked = fixture.host.check_unused("nvme1n1").map(drop);
    // A check that never read the uptime releases the writer here.
    let _reader = release(&uptime);
    writer.join().unwrap();
    fs::remove_file(&uptime).unwrap();
    fs::write(&uptime, "100.00 400.00\n").unwrap();
    assert_eq!(
        fixture.host.check_unused("nvme1n1").map(drop),
        Err(IdentityError::InUse("nvme1n1".into())),
        "premise: after the handoff the loop device alone is found"
    );
    assert_eq!(
        checked,
        Err(IdentityError::InUse("nvme1n1".into())),
        "a namespace in use at every instant of the check was admitted"
    );
}

/// The kernel opens a passthrough's `device_path` where the writer of the
/// configfs entry resolves it and prints the text back unchanged. A writer
/// in another mount namespace can name the namespace's controller by a path
/// that names a different controller under the host root, or a regular file,
/// and configfs keeps no other record of the controller the passthrough
/// holds. So an enabled passthrough whose path is not provably the
/// namespace's controller refuses rather than admitting the namespace; the
/// same paths with the passthrough disabled leave it unused.
#[test]
fn an_enabled_passthrough_whose_path_names_another_controller_here_is_not_admitted() {
    const PASSTHRU: &str = "sys/kernel/config/nvmet/subsystems/nqn.2026-11.test:foreign/passthru";
    let configured = |device_path: &str, enable: &str| {
        let fixture = Fixture::new(4096);
        fixture.file("dev/nvme1", "controller 1");
        fixture.file("dev/nvme2", "controller 2");
        fixture.file("srv/image", "a regular file");
        fixture.file(&format!("{PASSTHRU}/device_path"), device_path);
        fixture.file(&format!("{PASSTHRU}/enable"), enable);
        fixture
    };
    let checked = |fixture: &Fixture| fixture.host.check_unused("nvme1n1").map(drop);

    for device_path in ["/dev/nvme2\n", "/srv/image\n"] {
        assert_eq!(
            checked(&configured(device_path, "1\n")),
            Err(IdentityError::Unverifiable("targets")),
            "an enabled passthrough of {device_path:?}"
        );
        assert_eq!(
            checked(&configured(device_path, "0\n")),
            Ok(()),
            "a disabled passthrough of {device_path:?}"
        );
    }
}

/// Configfs mounts wherever the administrator puts it; `/sys/kernel/config`
/// is a convention. A namespace an enabled NVMe target namespace exports is
/// in use whichever directory shows the target's configuration, and the
/// mount table names that directory. The same export listed under the
/// conventional directory refuses, which shows the listing is well formed.
#[test]
fn an_nvme_target_export_under_another_configfs_mount_is_in_use() {
    let export = |fixture: &Fixture, configfs: &str| {
        let namespace = format!("{configfs}/nvmet/subsystems/nqn.2026-11.test:export/namespaces/1");
        fixture.file(&format!("{namespace}/device_path"), "/dev/nvme1n1\n");
        fixture.file(&format!("{namespace}/enable"), "1\n");
    };
    let conventional = Fixture::new(4096);
    export(&conventional, "sys/kernel/config");
    assert_eq!(
        conventional.host.check_unused("nvme1n1").map(drop),
        Err(IdentityError::InUse("nvme1n1".into())),
        "premise: the export refuses under the conventional mount"
    );

    let elsewhere = Fixture::new(4096);
    export(&elsewhere, "config");
    elsewhere.mounts("/dev/nvme0n1p1 / xfs rw 0 0\nconfigfs /config configfs rw,relatime 0 0\n");
    assert_eq!(
        elsewhere.host.check_unused("nvme1n1").map(drop),
        Err(IdentityError::InUse("nvme1n1".into())),
        "the same export with configfs mounted at /config"
    );
}

/// A configfs subtree mount exposes only entries beneath its mount root, so `check_unused` answers
/// `Unverifiable("configfs")` for a table whose top configfs mounts are subtrees.
#[test]
fn a_configfs_subtree_at_a_directory_does_not_show_configfs() {
    let fixture = Fixture::new(4096);
    let namespace = "config/nvmet/subsystems/nqn.2026-11.test:export/namespaces/1";
    fixture.file(&format!("{namespace}/device_path"), "/dev/nvme1n1\n");
    fixture.file(&format!("{namespace}/enable"), "1\n");
    let checked = |parts: &[(&str, &str)]| {
        fixture.rooted_mounts(parts);
        fixture.host.check_unused("nvme1n1").map(drop)
    };
    let root = ("/dev/nvme0n1p1 / xfs rw 0 0\n", "/");
    let configfs = "configfs /config configfs rw 0 0\n";
    assert_eq!(
        checked(&[root, (configfs, "/")]),
        Err(IdentityError::InUse("nvme1n1".into())),
        "premise: a whole configfs at /config shows the export"
    );
    let unverifiable = Err(IdentityError::Unverifiable("configfs"));
    for subtree in ["/usb_gadget", "/x\\04"] {
        assert_eq!(
            checked(&[root, (configfs, subtree)]),
            unverifiable,
            "a configfs subtree {subtree} alone"
        );
        assert_eq!(
            checked(&[root, (configfs, "/"), (configfs, subtree)]),
            unverifiable,
            "a configfs subtree {subtree} over a whole configfs"
        );
    }
    let unused = Fixture::new(4096);
    for (subtree, expected) in [("/", Ok(())), ("/usb_gadget", unverifiable)] {
        unused.rooted_mounts(&[root, (configfs, subtree)]);
        let checked = unused.host.check_unused("nvme1n1").map(drop);
        assert_eq!(checked, expected, "an unused namespace under {subtree}");
    }
}

/// A moved mount can precede configfs in mountinfo even when its parent link places it over configfs or inside it.
#[test]
fn a_mount_over_or_inside_configfs_is_placed_by_its_parent_link() {
    let fixture = Fixture::new(4096);
    let checked = |mounts: &str| {
        let root =
            "20 1 259:1 / / rw - xfs /dev/nvme0n1p1 rw\n21 20 0:25 / /sys rw - sysfs sysfs rw\n";
        fixture.table(&format!("{root}{mounts}"));
        fixture.host.check_unused("nvme1n1").map(drop)
    };
    let configfs = "31 20 0:61 / /config rw - configfs configfs rw\n";
    assert_eq!(checked(configfs), Ok(()), "premise");
    let unverifiable = Err(IdentityError::Unverifiable("configfs"));
    for moved in ["/config", "/config/nvmet"] {
        let tmpfs = format!("30 31 0:60 / {moved} rw - tmpfs tmpfs rw\n");
        assert_eq!(
            checked(&format!("{tmpfs}{configfs}")),
            unverifiable,
            "{moved}"
        );
        let after = checked(&format!("{configfs}{tmpfs}"));
        assert_eq!(after, unverifiable, "{moved} listed after configfs");
    }
    let lower = "29 20 0:59 / /config rw - tmpfs tmpfs rw\n";
    let stacked = "31 29 0:61 / /config rw - configfs configfs rw\n";
    let inside = "32 29 0:60 / /config/nvmet rw - tmpfs tmpfs rw\n";
    assert_eq!(
        checked(&format!("{lower}{stacked}{inside}")),
        Ok(()),
        "a mount on the lower mount"
    );
    let sysfs = "22 21 0:25 / /sys rw - sysfs sysfs rw\n";
    let conventional = "23 21 0:60 / /sys/kernel/config/nvmet rw - tmpfs tmpfs rw\n";
    assert_eq!(
        checked(&format!("{sysfs}{conventional}")),
        Ok(()),
        "a mount inside the conventional directory on the lower sysfs"
    );
}

#[test]
fn another_configfs_mount_is_read_as_the_conventional_one() {
    let mounted = |fixture: &Fixture, kind: &str| {
        fixture.mounts(&format!(
            "/dev/nvme0n1p1 / xfs rw 0 0\nnone /config {kind} rw,relatime 0 0\n"
        ));
    };
    let subsystem = "config/nvmet/subsystems/nqn.2026-11.test:export";
    let fixture = Fixture::new(4096);
    mounted(&fixture, "configfs");
    fixture.file(
        &format!("{subsystem}/namespaces/2/device_path"),
        "/dev/nvme1n1\n",
    );
    fixture.file(&format!("{subsystem}/namespaces/2/enable"), "0\n");
    assert!(fixture.host.check_unused("nvme1n1").is_ok());
    fixture.file("dev/nvme1n10", "");
    fixture.file(
        &format!("{subsystem}/namespaces/1/device_path"),
        "/dev/nvme1n10\n",
    );
    fixture.file(&format!("{subsystem}/namespaces/1/enable"), "1\n");
    assert_eq!(
        fixture.host.check_unused("nvme1n1").map(drop),
        Err(IdentityError::Unverifiable("targets")),
        "a target namespace over another device"
    );

    let unlisted = Fixture::new(4096);
    mounted(&unlisted, "configfs");
    unlisted.file(&format!("{subsystem}/namespaces"), "");
    assert_eq!(
        unlisted.host.check_unused("nvme1n1").map(drop),
        Err(IdentityError::Unverifiable("targets")),
        "a namespace listing that cannot be read"
    );

    let other = Fixture::new(4096);
    mounted(&other, "tmpfs");
    other.file(
        &format!("{subsystem}/namespaces/1/device_path"),
        "/dev/nvme1n1\n",
    );
    other.file(&format!("{subsystem}/namespaces/1/enable"), "1\n");
    assert!(other.host.check_unused("nvme1n1").is_ok());
}

/// A SCSI target file backstore over the namespace is in use whichever
/// directory configfs is mounted at; the mount table names that directory.
/// The same backstore listed under the conventional directory refuses, which
/// shows the listing is well formed.
#[test]
fn a_scsi_target_file_backstore_under_another_configfs_mount_is_in_use() {
    let backstore = |fixture: &Fixture, configfs: &str| {
        fixture.file(
            &format!("{configfs}/target/core/fileio_0/disk0/udev_path"),
            "/dev/nvme1n1\n",
        );
    };
    let conventional = Fixture::new(4096);
    backstore(&conventional, "sys/kernel/config");
    assert_eq!(
        conventional.host.check_unused("nvme1n1").map(drop),
        Err(IdentityError::InUse("nvme1n1".into())),
        "premise: the backstore refuses under the conventional mount"
    );

    let elsewhere = Fixture::new(4096);
    backstore(&elsewhere, "config");
    elsewhere.mounts("/dev/nvme0n1p1 / xfs rw 0 0\nconfigfs /config configfs rw,relatime 0 0\n");
    assert_eq!(
        elsewhere.host.check_unused("nvme1n1").map(drop),
        Err(IdentityError::InUse("nvme1n1".into())),
        "the same backstore with configfs mounted at /config"
    );
}

/// An enabled NVMe target passthrough of the namespace's controller is in use
/// whichever directory configfs is mounted at; the mount table names that
/// directory. The same passthrough listed under the conventional directory
/// refuses, which shows the listing is well formed.
#[test]
fn an_nvme_target_passthrough_under_another_configfs_mount_is_in_use() {
    let passthrough = |fixture: &Fixture, configfs: &str| {
        let passthru = format!("{configfs}/nvmet/subsystems/nqn.2026-11.test:passthru/passthru");
        fixture.file("dev/nvme1", "controller 1");
        fixture.file(&format!("{passthru}/device_path"), "/dev/nvme1\n");
        fixture.file(&format!("{passthru}/enable"), "1\n");
    };
    let conventional = Fixture::new(4096);
    passthrough(&conventional, "sys/kernel/config");
    assert_eq!(
        conventional.host.check_unused("nvme1n1").map(drop),
        Err(IdentityError::InUse("nvme1n1".into())),
        "premise: the passthrough refuses under the conventional mount"
    );

    let elsewhere = Fixture::new(4096);
    passthrough(&elsewhere, "config");
    elsewhere.mounts("/dev/nvme0n1p1 / xfs rw 0 0\nconfigfs /config configfs rw,relatime 0 0\n");
    assert_eq!(
        elsewhere.host.check_unused("nvme1n1").map(drop),
        Err(IdentityError::InUse("nvme1n1".into())),
        "the same passthrough with configfs mounted at /config"
    );
}

/// Another configfs mount is read as the conventional one is: a subsystem
/// listing there that cannot be read leaves the check unverifiable, and a
/// directory the mount table gives another type is not a target listing.
#[test]
fn a_passthrough_listing_under_another_mount_is_read_as_the_conventional_one() {
    let mounted = |fixture: &Fixture, kind: &str| {
        fixture.file("dev/nvme1", "controller 1");
        fixture.mounts(&format!(
            "/dev/nvme0n1p1 / xfs rw 0 0\nnone /config {kind} rw,relatime 0 0\n"
        ));
    };
    let unlisted = Fixture::new(4096);
    mounted(&unlisted, "configfs");
    unlisted.file("config/nvmet/subsystems", "");
    assert_eq!(
        unlisted.host.check_unused("nvme1n1").map(drop),
        Err(IdentityError::Unverifiable("targets")),
        "a subsystem listing that cannot be read"
    );

    let other = Fixture::new(4096);
    mounted(&other, "tmpfs");
    let passthru = "config/nvmet/subsystems/nqn.2026-11.test:passthru/passthru";
    other.file(&format!("{passthru}/device_path"), "/dev/nvme1\n");
    other.file(&format!("{passthru}/enable"), "1\n");
    assert!(other.host.check_unused("nvme1n1").is_ok());
}

/// A USB gadget mass-storage LUN over the namespace is in use whichever
/// directory configfs is mounted at; the mount table names that directory.
/// The same LUN listed under the conventional directory refuses, which shows
/// the listing is well formed.
#[test]
fn a_usb_gadget_lun_under_another_configfs_mount_is_in_use() {
    let lun = |fixture: &Fixture, configfs: &str| {
        fixture.file(
            &format!("{configfs}/usb_gadget/g1/functions/mass_storage.usb0/lun.0/file"),
            "/dev/nvme1n1\n",
        );
    };
    let conventional = Fixture::new(4096);
    lun(&conventional, "sys/kernel/config");
    assert_eq!(
        conventional.host.check_unused("nvme1n1").map(drop),
        Err(IdentityError::InUse("nvme1n1".into())),
        "premise: the LUN refuses under the conventional mount"
    );

    let elsewhere = Fixture::new(4096);
    lun(&elsewhere, "config");
    elsewhere.mounts("/dev/nvme0n1p1 / xfs rw 0 0\nconfigfs /config configfs rw,relatime 0 0\n");
    assert_eq!(
        elsewhere.host.check_unused("nvme1n1").map(drop),
        Err(IdentityError::InUse("nvme1n1".into())),
        "the same LUN with configfs mounted at /config"
    );
}

/// Under a configfs mount the mount table names, a gadget LUN with no
/// backing file leaves the namespace unused, one over another device leaves
/// its use unknown, and a LUN whose `file` cannot be read refuses. A mount
/// of another type at a directory with the same entries is no gadget
/// listing.
#[test]
fn another_configfs_mount_is_read_as_the_conventional_gadget_listing() {
    let mounted = |fixture: &Fixture, kind: &str| {
        fixture.mounts(&format!(
            "/dev/nvme0n1p1 / xfs rw 0 0\nnone /config {kind} rw,relatime 0 0\n"
        ));
    };
    let function = "config/usb_gadget/g1/functions/mass_storage.usb0";
    let fixture = Fixture::new(4096);
    mounted(&fixture, "configfs");
    fixture.file(&format!("{function}/lun.1/file"), "\n");
    assert_eq!(fixture.host.check_unused("nvme1n1").map(drop), Ok(()));
    fixture.file(&format!("{function}/lun.0/file"), "/dev/nvme0n1\n");
    assert_eq!(
        fixture.host.check_unused("nvme1n1").map(drop),
        Err(IdentityError::Unverifiable("gadgets")),
        "a LUN over another device"
    );

    let unreadable = Fixture::new(4096);
    mounted(&unreadable, "configfs");
    fs::create_dir_all(unreadable.root.join(function).join("lun.0/file")).unwrap();
    assert_eq!(
        unreadable.host.check_unused("nvme1n1").map(drop),
        Err(IdentityError::Unverifiable("gadgets")),
        "a LUN whose file cannot be read"
    );

    let other = Fixture::new(4096);
    mounted(&other, "tmpfs");
    other.file(&format!("{function}/lun.0/file"), "/dev/nvme1n1\n");
    assert_eq!(other.host.check_unused("nvme1n1").map(drop), Ok(()));
}

/// A process that holds the namespace open and, during the check, enables a
/// SCSI target file backstore over it and closes its descriptor keeps the
/// namespace in use at every instant: open in a process until the backstore
/// serves it. The file backstore opens its path inside the kernel and takes
/// no exclusive claim, so the final exclusive open does not see it either.
/// The handoff happens while the walk reads the uptime, a FIFO here, after
/// the check read the target's backstores and before the walk reads any
/// descriptor table.
#[test]
fn a_namespace_handed_from_a_descriptor_to_a_file_backstore_during_the_check_is_in_use() {
    use std::io::Write;

    let fixture = Fixture::new(4096);
    let node = fixture.host.dev.join("nvme1n1");
    fs::create_dir_all(fixture.host.sys.join("kernel/config/target/core")).unwrap();
    fixture.open(4242, &node);
    assert_eq!(
        fixture.host.check_unused("nvme1n1").map(drop),
        Err(IdentityError::InUse("nvme1n1".into())),
        "premise: the descriptor alone is found"
    );
    let uptime = fixture.host.proc.join("uptime");
    make_fifo(&uptime);
    let (backstore, descriptor) = (
        fixture
            .host
            .sys
            .join("kernel/config/target/core/fileio_0/disk0"),
        fixture.host.proc.join("4242/fd/3"),
    );
    assert_eq!(fs::read_link(&descriptor).unwrap(), node, "premise");
    let writer = {
        let (uptime, backstore, descriptor) =
            (uptime.clone(), backstore.clone(), descriptor.clone());
        thread::spawn(move || {
            let mut sink = fs::OpenOptions::new().write(true).open(&uptime).unwrap();
            fs::create_dir_all(&backstore).unwrap();
            fs::write(backstore.join("udev_path"), "/dev/nvme1n1\n").unwrap();
            fs::write(backstore.join("enable"), "1\n").unwrap();
            fs::write(
                backstore.join("info"),
                "Status: ACTIVATED  Max Queue Depth: 0  SectorSize: 512  HwMaxSectors: 16384\n        \
                 TCM FILEIO ID: 0        File: /dev/nvme1n1  Size: 4096  Mode: O_DSYNC Async: 0\n",
            )
            .unwrap();
            fs::remove_file(&descriptor).unwrap();
            let _sent = sink.write_all(b"100.00 400.00\n");
        })
    };
    let checked = fixture.host.check_unused("nvme1n1").map(drop);
    // A check that never read the uptime releases the writer here.
    let _reader = release(&uptime);
    writer.join().unwrap();
    fs::remove_file(&uptime).unwrap();
    fs::write(&uptime, "100.00 400.00\n").unwrap();
    assert_eq!(
        fixture.host.check_unused("nvme1n1").map(drop),
        Err(IdentityError::InUse("nvme1n1".into())),
        "premise: after the handoff the file backstore alone is found"
    );
    assert_eq!(
        checked,
        Err(IdentityError::InUse("nvme1n1".into())),
        "a namespace in use at every instant of the check was admitted"
    );
}

/// A namespace held by a device-mapper device that, during the check, a
/// process opens and the device-mapper device then releases is in use at
/// every instant: held by another block device until a descriptor holds it.
/// The process's descriptor takes no exclusive claim, so the final exclusive
/// open does not see it. A listener of system calls times the handoff by
/// two of the check's calls. It happens while the ring reading stands
/// inside its first open of the ring's `fdinfo` after the walk began by
/// reading `uptime`: inside the ring reading after the walk, once the walk
/// read every descriptor table and before the check reads the namespace's
/// holders again.
#[test]
fn a_namespace_handed_from_a_holder_to_a_descriptor_during_the_check_is_in_use() {
    exact_child::run(
        "bind::identity_tests::a_namespace_handed_from_a_holder_to_a_descriptor_during_the_check_is_in_use",
        CHILD_DEADLINE,
        || {
            let fixture = Fixture::new(4096);
            let node = fixture.host.dev.join("nvme1n1");
            let holder = fixture.host.sys.join("block/nvme1n1/holders/dm-0");
            fs::write(&holder, "").unwrap();
            hold_ring(&fixture, "5000", 3, &ring_info(&[]));
            fixture.process(4242);
            assert_eq!(
                fixture.host.check_unused("nvme1n1").map(drop),
                Err(IdentityError::InUse("nvme1n1".into())),
                "premise: the holder alone is found"
            );
            let info = fs::canonicalize(fixture.root.join("proc/5000/fdinfo/3")).unwrap();
            let uptime = fs::canonicalize(fixture.host.proc.join("uptime")).unwrap();
            let table = fixture.root.join("proc/4242/fd");
            let mut walking = false;
            let checked = listened_behind_opens(
                || fixture.host.check_unused("nvme1n1").map(drop),
                |call, open| {
                    if call == libc::SYS_read && open == uptime {
                        // The walk reads the uptime as it begins, after the
                        // ring reading before it.
                        walking = true;
                    } else if call == libc::SYS_statx && open == info && walking && holder.exists()
                    {
                        // The first open of the ring's record after the walk
                        // began is the ring reading after the walk.
                        fs::create_dir_all(&table).unwrap();
                        symlink(&node, table.join("3")).unwrap();
                        fs::remove_file(&holder).unwrap();
                    }
                    None
                },
            );
            assert!(!holder.exists(), "premise: the handoff ran");
            assert_eq!(
                fixture.host.check_unused("nvme1n1").map(drop),
                Err(IdentityError::InUse("nvme1n1".into())),
                "premise: after the handoff the descriptor alone is found"
            );
            assert_eq!(
                checked,
                Err(IdentityError::InUse("nvme1n1".into())),
                "a namespace in use at every instant of the check was admitted"
            );
        },
    );
}

/// The mount table lines among `lines`, each paired with the directory its
/// configfs mount shows, under which an enabled NVMe target namespace over
/// the volume is admitted as unused.
fn admitted_exports(lines: &[(&'static str, &'static str)]) -> Vec<&'static str> {
    lines
        .iter()
        .filter_map(|&(directory, line)| {
            let fixture = Fixture::new(4096);
            let namespace =
                format!("{directory}/nvmet/subsystems/nqn.2026-11.test:export/namespaces/1");
            fixture.file(&format!("{namespace}/device_path"), "/dev/nvme1n1\n");
            fixture.file(&format!("{namespace}/enable"), "1\n");
            fixture.mounts(&format!("/dev/nvme0n1p1 / xfs rw 0 0\n{line}\n"));
            let checked = fixture.host.check_unused("nvme1n1").map(drop);
            (checked != Err(IdentityError::InUse("nvme1n1".into()))).then_some(line)
        })
        .collect()
}

/// The kernel prints a mount made with an empty source name as a line that
/// starts with the field separator, so the directory is the line's first
/// word. An enabled NVMe target namespace over the volume is in use under
/// such a configfs mount, as under one whose source has a name.
#[test]
fn an_nvme_target_export_under_a_configfs_mount_with_no_source_name_is_in_use() {
    let admitted = admitted_exports(&[
        ("config", "configfs /config configfs rw,relatime 0 0"),
        ("config", " /config configfs rw,relatime 0 0"),
    ]);
    assert_eq!(
        admitted, [""; 0],
        "mount table lines whose export was admitted"
    );
}

/// A namespace moved between loop devices during each of the first two
/// passes over them backs a loop device at every instant, so it is in use. In
/// each of those passes the device listed first is free when it is read; at
/// the first pause the namespace moves to it from the device listed third,
/// which is then free when it is read; at the second pause, after both were
/// read, it moves back. Each move is a configure and a detach, and each sends
/// a uevent, as the loop driver does, so the host's uevent counter moves
/// across both passes and the check reads the devices again. Each pause is a
/// FIFO for one read of a device that backs another file.
#[test]
fn a_namespace_moved_during_each_reading_of_the_loop_devices_is_in_use() {
    use std::io::Write;

    use std::sync::Arc;
    use std::sync::atomic::{AtomicBool, Ordering};
    let fixture = Fixture::new(4096);
    fixture.file("var/disk.img", "");
    let block = fixture.host.sys.join("block");
    for name in ["loop0", "loop1", "loop2", "loop3"] {
        fs::create_dir_all(block.join(name)).unwrap();
    }
    // The roles follow the order the listing yields, which the check sees too.
    let listed: Vec<_> = fs::read_dir(&block)
        .unwrap()
        .map(|entry| entry.unwrap().file_name().into_string().unwrap())
        .filter(|name| name.starts_with("loop"))
        .collect();
    let [free, first, bound, second] = <[String; 4]>::try_from(listed).unwrap();
    let backing = |name: &str| block.join(name).join("loop/backing_file");
    fixture.loop_device(&bound, "/dev/nvme1n1");
    for pause in [&first, &second] {
        fixture.loop_device(pause, "/var/disk.img");
    }
    assert_eq!(
        fixture.host.check_unused("nvme1n1").map(drop),
        Err(IdentityError::InUse("nvme1n1".into())),
        "premise: the loop device listed third is found"
    );
    let fifos = [backing(&first), backing(&second)];
    for fifo in &fifos {
        make_fifo(fifo);
    }
    let counter = fixture.host.sys.join("kernel/uevent_seqnum");
    let dev = fixture.host.dev.clone();
    // Configure `to` over the namespace, then detach `from`; the kernel
    // sends one uevent for each. Each loop device's node stands for its
    // record of the backing node.
    let shift = move |to: &Path, from: &Path| {
        let name = |entry: &Path| {
            entry
                .ancestors()
                .nth(2)
                .unwrap()
                .file_name()
                .unwrap()
                .to_owned()
        };
        fs::create_dir_all(to.parent().unwrap()).unwrap();
        fs::hard_link(dev.join("nvme1n1"), dev.join(name(to))).unwrap();
        fs::write(to, "/dev/nvme1n1\n").unwrap();
        fs::remove_dir_all(from.parent().unwrap()).unwrap();
        fs::remove_file(dev.join(name(from))).unwrap();
        let sent: u64 = fs::read_to_string(&counter)
            .unwrap()
            .trim()
            .parse()
            .unwrap();
        fs::write(&counter, format!("{}\n", sent + 2)).unwrap();
    };
    let done = Arc::new(AtomicBool::new(false));
    // Moves the namespace at the four pauses of the first two passes, then
    // answers each later pause without a move, until the check has returned.
    let writer = {
        let (fifos, early, late) = (fifos.clone(), backing(&free), backing(&bound));
        let done = Arc::clone(&done);
        thread::spawn(move || {
            let mut moves = [(&early, &late), (&late, &early)]
                .into_iter()
                .cycle()
                .take(4);
            for fifo in fifos.iter().cycle() {
                let mut sink = fs::OpenOptions::new().write(true).open(fifo).unwrap();
                if done.load(Ordering::SeqCst) {
                    break;
                }
                if let Some((to, from)) = moves.next() {
                    shift(to, from);
                }
                let _sent = sink.write_all(b"/var/disk.img\n");
            }
            moves.count()
        })
    };
    let checked = fixture.host.check_unused("nvme1n1").map(drop);
    done.store(true, Ordering::SeqCst);
    // The writer waits for a reader of one of the FIFOs.
    while !writer.is_finished() {
        for fifo in &fifos {
            let _reader = release(fifo);
        }
        thread::sleep(Duration::from_millis(10));
    }
    assert_eq!(writer.join().unwrap(), 0, "premise: all four moves ran");
    assert!(!backing(&free).exists(), "premise: the moves ended");
    for fifo in &fifos {
        fs::remove_file(fifo).unwrap();
        fs::write(fifo, "/var/disk.img\n").unwrap();
    }
    assert_eq!(
        fixture.host.check_unused("nvme1n1").map(drop),
        Err(IdentityError::InUse("nvme1n1".into())),
        "premise: after the moves the loop device listed third is found"
    );
    assert_eq!(
        checked,
        Err(IdentityError::InUse("nvme1n1".into())),
        "a namespace backing a loop device at every instant of the check was admitted"
    );
}

/// The loop devices tell nothing of a host whose uevent counter is absent,
/// is not a number, or moves across every pass over them: a loop device
/// configured or detached during a pass can hide a backing file from it.
#[test]
fn loop_devices_are_unverifiable_without_a_still_uevent_counter() {
    use std::io::Write;

    use std::sync::Arc;
    use std::sync::atomic::{AtomicBool, Ordering};
    let fixture = Fixture::new(4096);
    let counter = fixture.host.sys.join("kernel/uevent_seqnum");
    let refused = Err(IdentityError::Unverifiable("loops"));
    assert!(fixture.host.check_unused("nvme1n1").is_ok(), "premise");
    for text in ["", "many\n", "-1\n"] {
        fs::write(&counter, text).unwrap();
        assert_eq!(fixture.host.check_unused("nvme1n1").map(drop), refused);
    }
    fs::remove_file(&counter).unwrap();
    assert_eq!(fixture.host.check_unused("nvme1n1").map(drop), refused);
    fs::write(&counter, "0\n").unwrap();
    assert!(fixture.host.check_unused("nvme1n1").is_ok());
    // Two loop devices over another file; a uevent is sent before each read
    // of either is answered. Each read is a FIFO, and the two alternate so
    // that the writer's next open waits for the check's next read.
    fixture.file("var/disk.img", "");
    let block = fixture.host.sys.join("block");
    for name in ["loop0", "loop1"] {
        fs::create_dir_all(block.join(name).join("loop")).unwrap();
        // The node stands for the loop device's record of its backing node.
        fs::hard_link(
            fixture.host.under_root(Path::new("/var/disk.img")),
            fixture.host.dev.join(name),
        )
        .unwrap();
    }
    // In the order the listing yields, which the check reads them in.
    let fifos: Vec<_> = fs::read_dir(&block)
        .unwrap()
        .map(|entry| entry.unwrap())
        .filter(|entry| entry.file_name().to_string_lossy().starts_with("loop"))
        .map(|entry| entry.path().join("loop/backing_file"))
        .collect();
    for fifo in &fifos {
        make_fifo(fifo);
    }
    let done = Arc::new(AtomicBool::new(false));
    let writer = {
        let (fifos, done) = (fifos.clone(), Arc::clone(&done));
        thread::spawn(move || {
            let mut sent = 0_u64;
            for fifo in fifos.iter().cycle() {
                let mut sink = fs::OpenOptions::new().write(true).open(fifo).unwrap();
                if done.load(Ordering::SeqCst) {
                    break;
                }
                sent += 1;
                fs::write(&counter, format!("{sent}\n")).unwrap();
                let _sent = sink.write_all(b"/var/disk.img\n");
            }
            sent
        })
    };
    let checked = fixture.host.check_unused("nvme1n1").map(drop);
    done.store(true, Ordering::SeqCst);
    while !writer.is_finished() {
        for fifo in &fifos {
            let _reader = release(fifo);
        }
        thread::sleep(Duration::from_millis(10));
    }
    assert_eq!(
        writer.join().unwrap(),
        16,
        "two uevents in each of eight passes"
    );
    assert_eq!(checked, refused);
}

/// The mass-storage function takes a LUN directory of any `<name>.<number>`
/// name: `lun.0` exists by default, and `mkdir partition.5` adds LUN 5. A
/// namespace backing a LUN in a directory named otherwise is in use as one
/// in `lun.<n>` is, and such a LUN over another file leaves its use unknown.
#[test]
fn a_gadget_lun_in_a_directory_not_named_lun_is_in_use() {
    const FUNCTION: &str = "sys/kernel/config/usb_gadget/g1/functions/mass_storage.usb0";
    let configured = |lun: &str, file: &str| {
        let fixture = Fixture::new(4096);
        fixture.file("var/disk.img", "an image");
        fixture.file(&format!("{FUNCTION}/stall"), "1\n");
        fixture.file(&format!("{FUNCTION}/lun.0/file"), "");
        fixture.file(&format!("{FUNCTION}/{lun}/file"), file);
        fixture
    };
    let checked = |fixture: &Fixture| fixture.host.check_unused("nvme1n1").map(drop);
    let in_use = Err(IdentityError::InUse("nvme1n1".to_owned()));

    assert_eq!(
        checked(&configured("lun.5", "/dev/nvme1n1\n")),
        in_use,
        "a LUN in lun.5 over the namespace"
    );
    assert_eq!(
        checked(&configured("partition.5", "/var/disk.img\n")),
        Err(IdentityError::Unverifiable("gadgets")),
        "a LUN in partition.5 over another file"
    );
    assert_eq!(
        checked(&configured("partition.5", "/dev/nvme1n1\n")),
        in_use,
        "a LUN in partition.5 over the namespace"
    );
}

/// The kernel prints a space, tab, newline or backslash of a mount's
/// directory in the mount table as a three-digit octal escape. An enabled
/// NVMe target namespace over the volume is in use under a configfs mount
/// at such a directory, as under `/config`.
#[test]
fn an_nvme_target_export_under_a_configfs_mount_at_an_escaped_directory_is_in_use() {
    let admitted = admitted_exports(&[
        ("config", "configfs /config configfs rw,relatime 0 0"),
        (
            "my config",
            "configfs /my\\040config configfs rw,relatime 0 0",
        ),
        (
            "my\tconfig",
            "configfs /my\\011config configfs rw,relatime 0 0",
        ),
        (
            "my\nconfig",
            "configfs /my\\012config configfs rw,relatime 0 0",
        ),
        (
            "my\\config",
            "configfs /my\\134config configfs rw,relatime 0 0",
        ),
    ]);
    assert_eq!(
        admitted, [""; 0],
        "mount table lines whose export was admitted"
    );
}

/// A configfs mount whose directory the mount table spells with a malformed
/// escape names no directory the tool can read, so the configfs listings
/// under it are unverifiable rather than empty, and the first that
/// `check_unused` reads refuses.
#[test]
fn a_configfs_mount_at_a_malformed_escape_leaves_the_listings_unverifiable() {
    let fixture = Fixture::new(4096);
    fixture
        .mounts("/dev/nvme0n1p1 / xfs rw 0 0\nconfigfs /my\\04config configfs rw,relatime 0 0\n");
    let checked = fixture.host.check_unused("nvme1n1").map(drop);
    assert!(
        matches!(checked, Err(IdentityError::Unverifiable(_))),
        "{checked:?}"
    );
}

/// A configfs mount the mount table lists is read through its directory, but a
/// later mount at that directory or at one above it covers it, and the
/// directory then shows the covering file system: the target, backstore, gadget
/// and heartbeat listings configfs holds cannot be read there, so a table that
/// lists configfs only at covered directories refuses. The same table without
/// the covering mount leaves the namespace unused, and a configfs mount no
/// later mount covers is still read beside a covered one.
#[test]
fn a_configfs_mount_another_mount_covers_is_not_read_as_an_empty_listing() {
    let host = |table: &str| {
        let fixture = Fixture::new(4096);
        fixture.mounts(&format!("/dev/nvme0n1p1 / xfs rw 0 0\n{table}"));
        fixture
    };
    let checked = |fixture: &Fixture| fixture.host.check_unused("nvme1n1").map(drop);
    for (configfs, covering) in [
        (
            "configfs /config configfs rw,relatime 0 0\n",
            "tmpfs /config tmpfs rw 0 0\n",
        ),
        (
            "configfs /sys/kernel/config configfs rw,relatime 0 0\n",
            "tmpfs /sys/kernel/config tmpfs rw 0 0\n",
        ),
        (
            "configfs /sys/kernel/config configfs rw,relatime 0 0\n",
            "tmpfs /sys/kernel tmpfs rw 0 0\n",
        ),
    ] {
        assert_eq!(
            checked(&host(configfs)),
            Ok(()),
            "premise: {configfs:?} uncovered leaves the namespace unused"
        );
        assert_eq!(
            checked(&host(&format!("{configfs}{covering}"))),
            Err(IdentityError::Unverifiable("configfs")),
            "{configfs:?} covered by {covering:?}"
        );
    }

    let beside = host(
        "configfs /config configfs rw,relatime 0 0\ntmpfs /config tmpfs rw 0 0\n\
         configfs /cfg configfs rw,relatime 0 0\n",
    );
    let namespace = "cfg/nvmet/subsystems/nqn.2026-11.test:export/namespaces/1";
    beside.file(&format!("{namespace}/device_path"), "/dev/nvme1n1\n");
    beside.file(&format!("{namespace}/enable"), "1\n");
    assert_eq!(
        checked(&beside),
        Err(IdentityError::InUse("nvme1n1".into())),
        "an export under the configfs mount no later mount covers"
    );
}

/// A mount listed after a configfs mount at a directory strictly inside the
/// configfs directory hides the configfs entries below that directory. The
/// fixture omits the hidden listing to exercise the case where a missing
/// listing would otherwise be read as no export, and the check answers
/// `Unverifiable("configfs")`.
#[test]
fn an_nvme_target_export_under_a_mount_inside_configfs_is_not_read_as_no_export() {
    let host = |table: &str| {
        let fixture = Fixture::new(4096);
        fixture.mounts(&format!("/dev/nvme0n1p1 / xfs rw 0 0\n{table}"));
        fixture
    };
    let checked = |fixture: &Fixture| fixture.host.check_unused("nvme1n1").map(drop);
    let conventional = "configfs /sys/kernel/config configfs rw,relatime 0 0\n";
    let elsewhere = "configfs /config configfs rw,relatime 0 0\n";
    for (configfs, inside) in [
        (
            conventional,
            "tmpfs /sys/kernel/config/nvmet tmpfs rw 0 0\n",
        ),
        (
            conventional,
            "tmpfs /sys/kernel/config/target/core tmpfs rw 0 0\n",
        ),
        (elsewhere, "tmpfs /config/usb_gadget tmpfs rw 0 0\n"),
        (elsewhere, "tmpfs /config/cluster tmpfs rw 0 0\n"),
    ] {
        assert_eq!(
            checked(&host(configfs)),
            Ok(()),
            "premise: {configfs:?} alone leaves the namespace unused"
        );
        assert_eq!(
            checked(&host(&format!("{configfs}{inside}"))),
            Err(IdentityError::Unverifiable("configfs")),
            "{configfs:?} with {inside:?} inside it"
        );
    }
    assert_eq!(
        checked(&host(&format!(
            "tmpfs /config/nvmet tmpfs rw 0 0\n{elsewhere}"
        ))),
        Ok(()),
        "a mount the configfs mount was made over"
    );
}

/// A process whose ring holds the namespace registered and that, during the
/// check, installs the registered file in its descriptor table
/// (`IORING_OP_FIXED_FD_INSTALL`) and then removes it from the ring keeps
/// the namespace open at every instant: registered with the ring until the
/// descriptor holds it. The handoff happens while a listener holds the
/// check's first read of the ring's `fdinfo` inside its open of the
/// record, which the case writes in place there; that read and every
/// later one find the ring's table empty. The listener reports the
/// reader's reads of the record as well, and none comes ahead of the
/// handoff: a reader that read a piece of the record ahead of its query
/// of the opened file's type would hold the table as it stood before the
/// handoff, and would find the namespace through the ring.
#[test]
fn a_namespace_handed_from_a_ring_to_a_descriptor_during_the_check_is_in_use() {
    exact_child::run(
        "bind::identity_tests::a_namespace_handed_from_a_ring_to_a_descriptor_during_the_check_is_in_use",
        CHILD_DEADLINE,
        || {
            let fixture = Fixture::new(4096);
            let node = fixture.host.dev.join("nvme1n1");
            hold_ring(&fixture, "4242", 5, &ring_info(&["nvme1n1"]));
            assert_eq!(
                fixture.host.check_unused("nvme1n1").map(drop),
                Err(IdentityError::InUse("nvme1n1".into())),
                "premise: the ring's registration alone is found"
            );
            let info = fs::canonicalize(fixture.host.proc.join("4242/fdinfo/5")).unwrap();
            let descriptor = fixture.host.proc.join("4242/fd/6");
            let mut handed = false;
            // Whether the reader read a piece of the record ahead of the
            // handoff.
            let mut read_ahead = false;
            let checked = listened_behind_opens(
                || fixture.host.check_unused("nvme1n1").map(drop),
                |call, open| {
                    if open == info && !handed {
                        if call == libc::SYS_read {
                            read_ahead = true;
                        } else {
                            handed = true;
                            symlink(&node, &descriptor).unwrap();
                            fs::write(&info, ring_info(&[])).unwrap();
                        }
                    }
                    None
                },
            );
            assert!(
                handed,
                "premise: the handoff ran at the check's first open of the ring's record"
            );
            assert!(
                !read_ahead,
                "premise: no read of the ring's record came ahead of the handoff"
            );
            assert_eq!(fs::read_link(&descriptor).unwrap(), node, "premise");
            assert_eq!(
                fixture.host.check_unused("nvme1n1").map(drop),
                Err(IdentityError::InUse("nvme1n1".into())),
                "premise: after the handoff the descriptor alone is found"
            );
            assert_eq!(
                checked,
                Err(IdentityError::InUse("nvme1n1".into())),
                "a namespace in use at every instant of the check was admitted"
            );
        },
    );
}

/// A process that holds the namespace through a descriptor and, during the
/// check, registers it with its ring and closes the descriptor keeps the
/// namespace open at every instant: through the descriptor until the ring
/// holds it. The handoff happens while a listener holds the check's first
/// read of the ring's `fdinfo` inside its open of the record: the case
/// puts a record that lists the namespace at the path, and the held reader
/// reads the file it opened. So that read finds the table empty, as a read
/// begun before the registration does, and every later one lists the
/// namespace.
#[test]
fn a_namespace_handed_from_a_descriptor_to_a_ring_during_the_check_is_in_use() {
    exact_child::run(
        "bind::identity_tests::a_namespace_handed_from_a_descriptor_to_a_ring_during_the_check_is_in_use",
        CHILD_DEADLINE,
        || {
            let fixture = Fixture::new(4096);
            let node = fixture.host.dev.join("nvme1n1");
            hold_ring(&fixture, "4242", 5, &ring_info(&[]));
            let descriptor = fixture.host.proc.join("4242/fd/6");
            symlink(&node, &descriptor).unwrap();
            assert_eq!(
                fixture.host.check_unused("nvme1n1").map(drop),
                Err(IdentityError::InUse("nvme1n1".into())),
                "premise: the descriptor alone is found"
            );
            let info = fs::canonicalize(fixture.host.proc.join("4242/fdinfo/5")).unwrap();
            let registered = fixture.root.join("registered");
            fs::write(&registered, ring_info(&["nvme1n1"])).unwrap();
            let mut handed = false;
            let checked = held_at_opens(
                || fixture.host.check_unused("nvme1n1").map(drop),
                |open| {
                    if open == info && !handed {
                        handed = true;
                        fs::rename(&registered, &info).unwrap();
                        fs::remove_file(&descriptor).unwrap();
                    }
                },
            );
            assert!(
                handed,
                "premise: the handoff ran at the check's first open of the ring's record"
            );
            assert!(fs::symlink_metadata(&descriptor).is_err(), "premise");
            assert_eq!(
                fixture.host.check_unused("nvme1n1").map(drop),
                Err(IdentityError::InUse("nvme1n1".into())),
                "premise: after the handoff the ring's registration alone is found"
            );
            assert_eq!(
                checked,
                Err(IdentityError::InUse("nvme1n1".into())),
                "a namespace in use at every instant of the check was admitted"
            );
        },
    );
}

/// What the check answers when process 4242 moves a ring that holds the
/// namespace registered to another descriptor number while the check reads
/// its rings. The table holds a ring with an empty table and the ring
/// holding the namespace, in the order its listing yields them. A move runs
/// while a ring reading has listed the table and a listener holds it inside
/// its open of the empty ring's `fdinfo`. With `onto` unset the ring moves
/// to a number the listing did not return and that lists after the empty
/// ring, as `dup2(ring, n)` and `close(ring)` leave it, so its old number
/// reads `ENOENT`; it moves so at each of the reading's first two opens of
/// the empty ring's record. With `onto` set it moves once onto the empty
/// ring's number, which the reading has read, and an `open` reuses its old
/// number, so no read fails: the held reader reads the empty table of the
/// file it opened. The process holds the ring as a descriptor at every
/// instant.
///
/// # Panics
///
/// When a premise fails: the ring is not found before the moves or behind
/// them, no number lists after the empty ring, or a move did not run
/// during the check.
fn checks_beside_a_ring_moved_during_the_pass(onto: bool) -> Result<(), IdentityError> {
    let fixture = Fixture::new(4096);
    fixture.file("var/log", "");
    let table = fixture.root.join("proc/4242/fd");
    let info = fixture.root.join("proc/4242/fdinfo");
    for fd in [5, 9] {
        hold_ring(&fixture, "4242", fd, &ring_info(&[]));
    }
    // The roles follow the order the listing yields, which the pass sees too.
    let listed = |table: &Path| -> Vec<String> {
        fs::read_dir(table)
            .unwrap()
            .map(|entry| entry.unwrap().file_name().into_string().unwrap())
            .filter(|name| name.bytes().all(|byte| byte.is_ascii_digit()))
            .collect()
    };
    let [pause, ring] = <[String; 2]>::try_from(listed(&table)).unwrap();
    fs::write(info.join(&ring), ring_info(&["nvme1n1"])).unwrap();
    assert_eq!(
        fixture.host.check_unused("nvme1n1").map(drop),
        Err(IdentityError::InUse("nvme1n1".into())),
        "premise: the ring listed last is found"
    );
    let paused = fs::canonicalize(info.join(&pause)).unwrap();
    let log = fixture.root.join("var/log");
    let shift = |from: &str, to: &str| {
        fs::rename(table.join(from), table.join(to)).unwrap();
        fs::rename(info.join(from), info.join(to)).unwrap();
    };
    // The ring moves to an unlisted number the next listing yields after
    // the empty ring, so that listing reaches the held open first.
    let away = |from: &str, numbers: std::ops::Range<u32>| {
        for number in numbers {
            let to = number.to_string();
            shift(from, &to);
            if listed(&table) != [pause.clone(), to.clone()] {
                // A file system that lists the newest name first
                // lists the empty ring first once its name is the
                // newer one. The pass stands inside its open meanwhile.
                fs::rename(table.join(&pause), table.join("renamed")).unwrap();
                fs::rename(table.join("renamed"), table.join(&pause)).unwrap();
            }
            if listed(&table) == [pause.clone(), to.clone()] {
                return to;
            }
            shift(&to, from);
        }
        panic!("premise: no number lists after the empty ring");
    };
    let wanted = if onto { 1 } else { 2 };
    let mut at = ring;
    let mut moves = 0u32;
    let checked = held_at_opens(
        || fixture.host.check_unused("nvme1n1").map(drop),
        |open| {
            if open != paused || moves == wanted {
                return;
            }
            if onto {
                shift(&at, &pause);
                symlink(&log, table.join(&at)).unwrap();
                at = pause.clone();
            } else {
                let numbers = if moves == 0 { 12..100 } else { 100..200 };
                at = away(&at, numbers);
            }
            moves += 1;
        },
    );
    assert_eq!(moves, wanted, "premise: each move ran during the check");
    assert_eq!(
        fs::read_to_string(info.join(&at)).unwrap(),
        ring_info(&["nvme1n1"]),
        "premise: the move ran"
    );
    assert_eq!(
        fixture.host.check_unused("nvme1n1").map(drop),
        Err(IdentityError::InUse("nvme1n1".into())),
        "premise: after the move the ring is found under its new number"
    );
    checked
}

/// A ring a process moves, in each of a ring reading's first two passes
/// over its table, to a descriptor number that pass's listing did not
/// return stays a descriptor of that process, and the namespace it holds
/// registered stays in use, though each of those passes reads `ENOENT`
/// under the ring's old number.
#[test]
fn a_ring_moved_to_an_unlisted_number_during_the_ring_pass_is_in_use() {
    exact_child::run(
        "bind::identity_tests::a_ring_moved_to_an_unlisted_number_during_the_ring_pass_is_in_use",
        CHILD_DEADLINE,
        || {
            assert_eq!(
                checks_beside_a_ring_moved_during_the_pass(false),
                Err(IdentityError::InUse("nvme1n1".into())),
                "a namespace registered with a ring some task held at every instant of the check \
                 was admitted"
            );
        },
    );
}

/// The same when the ring moves onto a number the pass already read and an
/// `open` reuses its old number, so the pass reads no vanished descriptor.
#[test]
fn a_ring_moved_onto_a_read_number_during_the_ring_pass_is_in_use() {
    exact_child::run(
        "bind::identity_tests::a_ring_moved_onto_a_read_number_during_the_ring_pass_is_in_use",
        CHILD_DEADLINE,
        || {
            assert_eq!(
                checks_beside_a_ring_moved_during_the_pass(true),
                Err(IdentityError::InUse("nvme1n1".into())),
                "a namespace registered with a ring some task held at every instant of the check \
                 was admitted"
            );
        },
    );
}

/// A ring a child inherits at a fork stays held as a descriptor when the
/// parent exits, and the namespace it holds registered stays in use. Here
/// the holder forks and exits at each of the in-use check's first
/// `READINGS` opens of another process's ring record, where a listener
/// holds the reader. Those opens are the check's first reading of that
/// process, in the first round of its first run, so each fork runs after
/// that round's listing of the process table passed the holder's ID. Each
/// child's ID is one no listing had returned and lists after the other
/// process, so that round finds the holder vanished and lists no child.
/// The last child holds the ring from then on, and every later listing of
/// the check returns it: the case holds that the check lists the process
/// table again behind the forks and reads the process it then finds. A
/// run of one round passes the case, since the run behind it lists the
/// last child.
#[test]
fn a_ring_inherited_by_a_child_forked_during_the_ring_pass_is_in_use() {
    exact_child::run(
        "bind::identity_tests::a_ring_inherited_by_a_child_forked_during_the_ring_pass_is_in_use",
        CHILD_DEADLINE,
        a_child_forked_during_the_ring_pass_inherits_the_ring,
    );
}

fn a_child_forked_during_the_ring_pass_inherits_the_ring() {
    /// The opens of the other process's ring record that a fork follows,
    /// the first the check makes: a reading reads a process's table twice
    /// before it lists the process's threads and twice behind them.
    const READINGS: u32 = 4;
    let fixture = Fixture::new(4096);
    let proc = fixture.root.join("proc");
    for pid in ["4242", "5000"] {
        hold_ring(&fixture, pid, 5, &ring_info(&[]));
    }
    // The roles follow the order the listing yields, which the pass sees too.
    let listed = |proc: &Path| -> Vec<String> {
        fs::read_dir(proc)
            .unwrap()
            .map(|entry| entry.unwrap().file_name().into_string().unwrap())
            .filter(|name| name.bytes().all(|byte| byte.is_ascii_digit()))
            .collect()
    };
    let [pause, parent] = <[String; 2]>::try_from(listed(&proc)).unwrap();
    fs::write(proc.join(&parent).join("fdinfo/5"), ring_info(&["nvme1n1"])).unwrap();
    assert_eq!(
        fixture.host.check_unused("nvme1n1").map(drop),
        Err(IdentityError::InUse("nvme1n1".into())),
        "premise: the parent's ring is found"
    );
    let paused = fs::canonicalize(proc.join(&pause).join("fdinfo/5")).unwrap();
    // Puts the process `from` under the ID `to`, its leader's
    // entry with it, as procfs shows a process.
    let renumber = |from: &str, to: &str| {
        fs::rename(proc.join(from), proc.join(to)).unwrap();
        let tasks = proc.join(to).join("task");
        fs::rename(tasks.join(from), tasks.join(to)).unwrap();
    };
    // The child holds what its parent held, the parent is gone, and
    // the child's ID lists after the paused process, so the next
    // listing reaches the held open first.
    let fork = |from: &str, ids: std::ops::Range<u32>| {
        for id in ids {
            let child = id.to_string();
            renumber(from, &child);
            if listed(&proc) != [pause.clone(), child.clone()] {
                // A file system that lists the newest name first
                // lists the paused process first once its name is
                // the newer one. The pass stands inside its open meanwhile.
                fs::rename(proc.join(&pause), proc.join("renamed")).unwrap();
                fs::rename(proc.join("renamed"), proc.join(&pause)).unwrap();
            }
            if listed(&proc) == [pause.clone(), child.clone()] {
                return child;
            }
            renumber(&child, from);
        }
        panic!("premise: no child ID lists after the paused process");
    };
    let mut holder = parent;
    let mut forks = 0u32;
    let checked = held_at_opens(
        || fixture.host.check_unused("nvme1n1").map(drop),
        |open| {
            if open != paused || forks == READINGS {
                return;
            }
            forks += 1;
            holder = fork(&holder, 6000 + 100 * forks..6100 + 100 * forks);
        },
    );
    assert_eq!(forks, READINGS, "premise: every fork ran during the check");
    assert!(
        proc.join(&holder).join("fd/5").is_symlink(),
        "premise: the last child holds the ring"
    );
    assert_eq!(
        fixture.host.check_unused("nvme1n1").map(drop),
        Err(IdentityError::InUse("nvme1n1".into())),
        "premise: after the forks the last child's ring is found"
    );
    assert_eq!(
        checked,
        Err(IdentityError::InUse("nvme1n1".into())),
        "a namespace registered with a ring some task held at every instant of the check was admitted"
    );
}

/// The Xen block backend, RNBD server and pNFS block layout listings are read at fixed sysfs paths, but a mount the
/// mount table lists at one of those directories, or above it, covers it, and the directory then shows the covering
/// file system: the backend, the export or the loaded driver the kernel lists there cannot be read, and the check
/// cannot show the namespace unexported. The same host without the covering mount leaves the namespace unused.
#[test]
fn a_sysfs_listing_another_mount_covers_is_not_read_as_an_empty_listing() {
    let checked = |covering: &str, kallsyms: &str| {
        let fixture = Fixture::new(4096);
        fixture.mounts(&format!(
            "/dev/nvme0n1p1 / xfs rw 0 0\nsysfs /sys sysfs rw 0 0\n{covering}"
        ));
        fixture.file("proc/kallsyms", kallsyms);
        fixture.host.check_unused("nvme1n1").map(drop)
    };
    let plain = "ffffffff81000000 T _stext\n";
    let loaded = "ffffffff81000000 T _stext\nffffffffc0000000 t bl_alloc_deviceid_node\t[blocklayoutdriver]\n";
    let mut admitted = Vec::new();
    for (covering, kallsyms) in [
        ("tmpfs /sys/bus/xen-backend tmpfs rw 0 0\n", plain),
        ("tmpfs /sys/bus tmpfs rw 0 0\n", plain),
        ("tmpfs /sys/class/rnbd-server tmpfs rw 0 0\n", plain),
        ("tmpfs /sys/module/blocklayoutdriver tmpfs rw 0 0\n", loaded),
    ] {
        assert_eq!(
            checked("", kallsyms),
            Ok(()),
            "premise: uncovered, {kallsyms:?} leaves the namespace unused"
        );
        if checked(covering, kallsyms).is_ok() {
            admitted.push(covering);
        }
    }
    assert!(
        admitted.is_empty(),
        "admitted under covering mounts: {admitted:?}"
    );
}

/// `sys/class/rnbd-server/ctl` is a link into
/// `sys/devices/virtual/rnbd-server/ctl`, and the mount table names a mount
/// by the directory a path resolves to. A tmpfs mounted over the resolved
/// `ctl/devices` hides the export listing behind the class link.
#[test]
fn an_rnbd_export_listing_a_mount_hides_behind_the_class_link_is_not_read_as_empty() {
    let host = |mounted: &str| {
        let fixture = Fixture::new(4096);
        fs::create_dir_all(fixture.root.join("sys/devices/virtual/rnbd-server/ctl")).unwrap();
        fs::create_dir_all(fixture.root.join("sys/class/rnbd-server")).unwrap();
        symlink(
            "../../devices/virtual/rnbd-server/ctl",
            fixture.root.join("sys/class/rnbd-server/ctl"),
        )
        .unwrap();
        fixture.mounts(&format!(
            "/dev/nvme0n1p1 / xfs rw 0 0\nsysfs /sys sysfs rw 0 0\n{mounted}"
        ));
        fixture
    };
    let checked = |fixture: &Fixture| fixture.host.check_unused("nvme1n1").map(drop);
    let listed = host("");
    listed.file(
        "sys/devices/virtual/rnbd-server/ctl/devices/nvme1n1/sessions/client1/mapping_path",
        "volume\n",
    );
    assert_eq!(
        checked(&listed),
        Err(IdentityError::InUse("nvme1n1".into())),
        "premise: the export is read through the class link"
    );
    assert_eq!(
        checked(&host("")),
        Ok(()),
        "premise: with no export and no mount the namespace is unused"
    );
    assert_eq!(
        checked(&host(
            "tmpfs /sys/devices/virtual/rnbd-server/ctl/devices tmpfs rw 0 0\n"
        )),
        Err(IdentityError::Unverifiable("rnbd")),
        "a tmpfs over the listing the class link resolves to"
    );
}

/// The mount table gives a bind mount of a sysfs subtree the type `sysfs`,
/// so a `sysfs` mount at the RNBD class directory can show another
/// subtree's entries in place of the export listing.
#[test]
fn a_sysfs_bind_mount_over_the_rnbd_class_is_not_read_as_no_export() {
    let fixture = Fixture::new(4096);
    fixture.mounts(
        "/dev/nvme0n1p1 / xfs rw 0 0\nsysfs /sys sysfs rw 0 0\n\
         sysfs /sys/class/rnbd-server sysfs rw 0 0\n",
    );
    assert_eq!(
        fixture.host.check_unused("nvme1n1").map(drop),
        Err(IdentityError::Unverifiable("rnbd"))
    );
}

/// A later `sysfs` mount below `sys` can be a bind mount of another sysfs subtree, so it covers a listing as a mount
/// of another type does, while a whole `sysfs` that parent links stack at `sys` uncovers the listing: attached to
/// the first `sysfs`, it hides a mount below `sys` that the first one holds, and attached to a mount on the first
/// at `sys`, it is on top of both. The same records with no parent link between them, as the fixture's helper
/// writes them, leave the mount on top at `sys` to the order of the list: the later `sysfs` is no mount the
/// links place above the first, and the check cannot verify its first read.
#[test]
fn a_mount_that_does_not_cover_a_sysfs_listing_leaves_the_namespace_unused() {
    let checked = |later: &str| {
        let fixture = Fixture::new(4096);
        fixture.mounts(&format!(
            "/dev/nvme0n1p1 / xfs rw 0 0\nsysfs /sys sysfs rw 0 0\n{later}"
        ));
        fixture.host.check_unused("nvme1n1").map(drop)
    };
    for later in [
        "tmpfs /sys/bus/xen-backend/devices/vbd-1-51712 tmpfs rw 0 0\n",
        "tmpfs /sys/bus/xen-backend-other tmpfs rw 0 0\n",
        "tmpfs /sys/class/rnbd-client tmpfs rw 0 0\n",
        "tmpfs /sys/module/blocklayoutdriver/refcnt/below tmpfs rw 0 0\n",
        "tmpfs /mnt/sys/bus tmpfs rw 0 0\n",
    ] {
        assert_eq!(checked(later), Ok(()), "not covered by {later:?}");
    }
    for stacked in [
        format!("22 21 0:40 / /sys/bus rw - tmpfs tmpfs rw\n{STACKED_SYS}"),
        "22 21 0:40 / /sys rw - tmpfs tmpfs rw\n23 22 0:25 / /sys rw - sysfs sysfs rw\n".to_owned(),
    ] {
        let fixture = Fixture::new(4096);
        fixture.table(&format!("{OWN_SYS_ROOT}{stacked}"));
        assert_eq!(
            fixture.host.check_unused("nvme1n1").map(drop),
            Ok(()),
            "not covered under a whole sysfs stacked by its parent link: {stacked:?}"
        );
    }
    for (later, listing) in [
        (
            "tmpfs /sys/bus/xen-backend/devices tmpfs rw 0 0\n",
            "xen-backends",
        ),
        ("tmpfs /sys/class/rnbd-server/ctl tmpfs rw 0 0\n", "rnbd"),
        (
            "tmpfs /sys/module/blocklayoutdriver/refcnt tmpfs rw 0 0\n",
            "layouts",
        ),
        (
            "sysfs /sys/bus sysfs rw 0 0\ntmpfs /sys/bus tmpfs rw 0 0\n",
            "xen-backends",
        ),
        (
            "tmpfs /sys/bus tmpfs rw 0 0\nsysfs /sys/bus sysfs rw 0 0\n",
            "xen-backends",
        ),
        (
            "tmpfs /sys\\040 tmpfs rw 0 0\ntmpfs /sys tmpfs rw 0 0\n",
            "dev",
        ),
        (
            "tmpfs /sys/bus tmpfs rw 0 0\nsysfs /sys sysfs rw 0 0\n",
            "dev",
        ),
        ("tmpfs /sys tmpfs rw 0 0\nsysfs /sys sysfs rw 0 0\n", "dev"),
    ] {
        assert_eq!(
            checked(later),
            Err(IdentityError::Unverifiable(listing)),
            "covered by {later:?}"
        );
    }
}

/// A process that holds the namespace open while an NFS mount starts to
/// use the pNFS block layout driver, and closes its descriptor once the
/// driver may hold the namespace, leaves no instant at which the check can
/// show the namespace unused: open in a process until the driver's use
/// count is above zero. The handoff happens while the walk reads the
/// uptime, a FIFO here, after the check read the driver's use count and
/// before the walk reads any descriptor table.
#[test]
fn a_namespace_handed_from_a_descriptor_to_a_pnfs_layout_during_the_check_is_not_admitted() {
    use std::io::Write;

    let fixture = Fixture::new(4096);
    let node = fixture.host.dev.join("nvme1n1");
    fixture.file("sys/module/blocklayoutdriver/refcnt", "0\n");
    fixture.open(4242, &node);
    assert_eq!(
        fixture.host.check_unused("nvme1n1").map(drop),
        Err(IdentityError::InUse("nvme1n1".into())),
        "premise: the descriptor alone is found"
    );
    let uptime = fixture.host.proc.join("uptime");
    make_fifo(&uptime);
    let (count, descriptor) = (
        fixture.host.sys.join("module/blocklayoutdriver/refcnt"),
        fixture.host.proc.join("4242/fd/3"),
    );
    assert_eq!(fs::read_link(&descriptor).unwrap(), node, "premise");
    let writer = {
        let (uptime, count, descriptor) = (uptime.clone(), count.clone(), descriptor.clone());
        thread::spawn(move || {
            let mut sink = fs::OpenOptions::new().write(true).open(&uptime).unwrap();
            fs::write(&count, "1\n").unwrap();
            fs::remove_file(&descriptor).unwrap();
            let _sent = sink.write_all(b"100.00 400.00\n");
        })
    };
    let checked = fixture.host.check_unused("nvme1n1").map(drop);
    // A check that never read the uptime releases the writer here.
    let _reader = release(&uptime);
    writer.join().unwrap();
    fs::remove_file(&uptime).unwrap();
    fs::write(&uptime, "100.00 400.00\n").unwrap();
    assert_eq!(
        fixture.host.check_unused("nvme1n1").map(drop),
        Err(IdentityError::Unverifiable("layouts")),
        "premise: after the handoff the driver's use count alone refuses"
    );
    assert_ne!(
        checked,
        Ok(()),
        "a namespace no reading could show unused at any instant of the check was admitted"
    );
}

/// The events queued on inotify instance `fd`, in queue order, each as its watch descriptor and whether it names the watched directory itself and no entry of it; blocks for the first when `fd` blocks, and returns none when a nonblocking `fd` holds none.
fn queued_watch_events(fd: i32) -> Vec<(i32, bool)> {
    let mut buffer = [0u8; 4096];
    // SAFETY: the kernel writes at most `buffer.len()` bytes into the buffer this call owns.
    let read = unsafe { libc::read(fd, buffer.as_mut_ptr().cast(), buffer.len()) };
    let mut events = Vec::new();
    let mut at = 0;
    while read > 0 && at + 16 <= read as usize {
        let word =
            |from: usize| u32::from_ne_bytes(buffer[at + from..at + from + 4].try_into().unwrap());
        events.push((word(0) as i32, word(12) == 0));
        at += 16 + word(12) as usize;
    }
    events
}

/// How one in-use check ended beside a SCSI target file backstore over `nvme1n1`, and whether each change of backstore fell where the check could not read it.
struct BackstoreCheck {
    checked: Result<(), IdentityError>,
    /// The first backstore reading read the early adapter, then the file changed backstores, then the reading read the late adapter; the file changed back while the process walk ran, before the second reading; and the second reading saw the same change as the first. Each of the three changes happened once.
    moved_inside: bool,
}

/// Runs [`Host::check_unused`] on `nvme1n1` once while a file backstore over `/dev/nvme1n1` exists at every instant.
/// `target/core` lists three file adapters in the order the fixture yields them. The middle one holds many backstore directories with no entry, which take a reading long enough for a change. With `moves`, the backstore starts under the last-listed adapter. Once the first reading opens the middle adapter, and again once the second reading first does, a backstore over the same file is created under the first-listed adapter and only then the last-listed one's is removed; once the process walk opens the process table, the backstore under the last-listed adapter is created again and only then the first-listed one's is removed. Without `moves` the backstore stays under the last-listed adapter.
fn check_beside_a_moving_backstore(moves: bool) -> BackstoreCheck {
    const PADDING: u32 = 20_000;
    const PROCESSES: u32 = 2_000;
    let fixture = Fixture::watched(4096);
    let core = fixture.host.sys.join("kernel/config/target/core");
    for adapter in 0..3 {
        fs::create_dir_all(core.join(format!("fileio_{adapter}"))).unwrap();
    }
    let order: Vec<_> = fs::read_dir(&core)
        .unwrap()
        .map(|entry| entry.unwrap().path())
        .collect();
    let [early, middle, late] = order.as_slice() else {
        panic!("premise: the fixture lists three adapters, not {order:?}");
    };
    for backstore in 0..PADDING {
        fs::create_dir_all(middle.join(format!("empty{backstore}"))).unwrap();
    }
    // The walk reads these processes, which hold nothing, long enough for the change back.
    for pid in 0..PROCESSES {
        fixture.process(10_000 + pid);
    }
    let create = |adapter: &Path| {
        let backstore = adapter.join("disk0");
        fs::create_dir(&backstore).unwrap();
        fs::write(backstore.join("udev_path"), "/dev/nvme1n1\n").unwrap();
        fs::write(
            backstore.join("info"),
            "Status: ACTIVATED  Max Queue Depth: 0  SectorSize: 512  HwMaxSectors: 16384\n        \
             TCM FILEIO ID: 0        File: /dev/nvme1n1  Size: 4096  Mode: O_DSYNC Async: 0\n",
        )
        .unwrap();
    };
    let remove = |adapter: &Path| fs::remove_dir_all(adapter.join("disk0")).unwrap();
    create(late);
    let marks = fixture.root.join("marks");
    fs::create_dir_all(&marks).unwrap();

    // SAFETY: the call takes no pointer.
    let watch = unsafe { libc::inotify_init1(libc::IN_CLOEXEC) };
    assert!(
        watch >= 0,
        "{}",
        inotify_premise(io::Error::last_os_error())
    );
    let add = |path: &Path, mask: u32| {
        let path = std::ffi::CString::new(path.as_os_str().as_encoded_bytes()).unwrap();
        // SAFETY: `path` is a NUL-terminated string that outlives the call.
        let wd = unsafe { libc::inotify_add_watch(watch, path.as_ptr(), mask) };
        assert!(wd >= 0);
        wd
    };
    let middle_opened = (add(middle, libc::IN_OPEN), true);
    let late_opened = (add(late, libc::IN_OPEN), true);
    let walk_opened = (add(&fixture.host.proc, libc::IN_OPEN), true);
    let moved = (add(&marks, libc::IN_CREATE), false);
    // An entry here ends the mover's wait when the check returned before the event it waits for.
    let ended = fixture.root.join("ended");
    fs::create_dir_all(&ended).unwrap();
    let stopped = (add(&ended, libc::IN_CREATE), false);

    let mut seen = Vec::new();
    let checked = thread::scope(|scope| {
        let mover = scope.spawn(|| {
            let mut seen = Vec::new();
            // Waits for `event`, counted only after `after` when one is given.
            let mut wait = |event: (i32, bool), after: Option<(i32, bool)>| {
                let found = |seen: &[(i32, bool)]| {
                    let from = match after {
                        Some(after) => seen.iter().position(|&found| found == after),
                        None => Some(0),
                    };
                    from.is_some_and(|from| seen[from..].contains(&event))
                };
                while !found(&seen) {
                    if seen.contains(&stopped) {
                        return false;
                    }
                    seen.extend(queued_watch_events(watch));
                }
                true
            };
            // Each change creates the new backstore before it removes the old one. The third waits for the first open of the middle adapter after the walk began, which is the second reading's.
            let steps = [
                (middle_opened, None, early, late),
                (walk_opened, None, late, early),
                (middle_opened, Some(walk_opened), early, late),
            ];
            for (step, (event, after, to, from)) in steps.into_iter().enumerate() {
                if !wait(event, after) {
                    break;
                }
                if moves {
                    create(to);
                    remove(from);
                }
                fs::write(marks.join(step.to_string()), "").unwrap();
            }
            seen
        });
        let checked = fixture.host.check_unused("nvme1n1").map(drop);
        fs::write(ended.join("check"), "").unwrap();
        seen = mover.join().unwrap();
        checked
    });
    // SAFETY: `watch` is an open descriptor this function owns; the calls take no pointer.
    unsafe {
        let flags = libc::fcntl(watch, libc::F_GETFL);
        assert_eq!(
            libc::fcntl(watch, libc::F_SETFL, flags | libc::O_NONBLOCK),
            0
        );
    }
    loop {
        let more = queued_watch_events(watch);
        if more.is_empty() {
            break;
        }
        seen.extend(more);
    }
    // SAFETY: `watch` is open and closed once.
    unsafe { libc::close(watch) };
    // The two readings' adapter opens, the walk's first open of the process table and the three changes, in order.
    let mut walked = false;
    let trace: Vec<&str> = seen
        .iter()
        .filter_map(|&event| {
            if event == middle_opened {
                Some("middle")
            } else if event == late_opened {
                Some("late")
            } else if event == moved {
                Some("moved")
            } else if event == walk_opened && !std::mem::replace(&mut walked, true) {
                Some("walk")
            } else {
                None
            }
        })
        .collect();
    // A reading that reads its adapters again adds opens after each of these runs and no change.
    let (first, second) = match trace.iter().position(|&event| event == "walk") {
        Some(walk) => (&trace[..walk], &trace[walk + 1..]),
        None => (&trace[..], &trace[..0]),
    };
    let changes = |events: &[&str]| events.iter().filter(|&&event| event == "moved").count();
    BackstoreCheck {
        checked,
        moved_inside: first.starts_with(&["middle", "moved", "late"])
            && changes(first) == 1
            && second.starts_with(&["moved", "middle", "moved", "late"])
            && changes(second) == 2,
    }
}

/// [`Host::check_unused`] refuses a namespace that is "the backing file ... of a SCSI target file backstore". A backstore over the namespace that is replaced by another over the same file under another adapter, the new one created before the old one is removed, serves the namespace at every instant, so the check refuses it wherever its two backstore readings fall.
#[test]
fn a_file_backstore_that_changes_adapters_during_each_reading_is_in_use() {
    let check = (0..5)
        .map(|_| check_beside_a_moving_backstore(true))
        .find(|check| check.moved_inside)
        .expect("premise: each change fell where the check could not read it in five tries");
    assert_eq!(
        check.checked,
        Err(IdentityError::InUse("nvme1n1".to_owned())),
        "the check admitted a namespace a file backstore served throughout"
    );
}

/// The sibling without the change: the same tree refuses the namespace when the backstore stays under the last-listed adapter for the whole check.
#[test]
fn a_file_backstore_that_keeps_its_adapter_during_the_check_is_in_use() {
    let check = check_beside_a_moving_backstore(false);
    assert_eq!(
        check.checked,
        Err(IdentityError::InUse("nvme1n1".to_owned()))
    );
}

/// A process that holds the namespace open and, during the check, hands it
/// to a use the kernel holds with no descriptor and closes its own keeps
/// the namespace in use at every instant: open in a process until the
/// kernel serves it. An NVMe target namespace or passthrough, a gadget LUN,
/// an RNBD export, a heartbeat region and a Xen block backend each take the
/// device inside the kernel without an exclusive claim, so the final
/// exclusive open does not see them either. Each handoff happens while the
/// walk reads the uptime, a FIFO here, after the check read the listing of
/// that use and before the walk reads any descriptor table.
#[test]
fn a_namespace_handed_from_a_descriptor_to_a_use_inside_the_kernel_during_the_check_is_in_use() {
    use std::io::Write;

    const SUBSYSTEM: &str = "sys/kernel/config/nvmet/subsystems/nqn.2026-11.test:handed";
    const LUN: &str = "sys/kernel/config/usb_gadget/g1/functions/mass_storage.usb0/lun.0/file";
    /// The entries a use shows, as paths under the root and their text, on
    /// a host whose namespace has the device number given.
    type Entries = fn(&str) -> Vec<(String, String)>;
    let uses: [(&str, Entries); 6] = [
        ("an NVMe target namespace", |_| {
            vec![
                (
                    format!("{SUBSYSTEM}/namespaces/1/device_path"),
                    "/dev/nvme1n1\n".into(),
                ),
                (format!("{SUBSYSTEM}/namespaces/1/enable"), "1\n".into()),
            ]
        }),
        ("an NVMe target passthrough", |_| {
            vec![
                (
                    format!("{SUBSYSTEM}/passthru/device_path"),
                    "/dev/nvme1\n".into(),
                ),
                (format!("{SUBSYSTEM}/passthru/enable"), "1\n".into()),
            ]
        }),
        ("a gadget LUN", |_| {
            vec![(LUN.into(), "/dev/nvme1n1\n".into())]
        }),
        ("an RNBD export", |_| {
            vec![(
                "sys/class/rnbd-server/ctl/devices/nvme1n1/sessions/client1/mapping_path".into(),
                "volume\n".into(),
            )]
        }),
        ("a heartbeat region", |_| {
            vec![(
                "sys/kernel/config/cluster/c1/heartbeat/0123ABCD/dev".into(),
                "nvme1n1\n".into(),
            )]
        }),
        ("a Xen block backend", |number| {
            let (major, minor) = number.trim().split_once(':').unwrap();
            let (major, minor): (u32, u32) = (major.parse().unwrap(), minor.parse().unwrap());
            vec![(
                "sys/bus/xen-backend/devices/vbd-3-51728/physical_device".into(),
                format!("{major:x}:{minor:x}\n"),
            )]
        }),
    ];
    let in_use = Err(IdentityError::InUse("nvme1n1".into()));
    let mut admitted = Vec::new();
    for (name, entries) in uses {
        let fixture = Fixture::new(4096);
        let node = fixture.host.dev.join("nvme1n1");
        let number = fs::read_to_string(fixture.host.sys.join("class/block/nvme1n1/dev")).unwrap();
        fixture.open(4242, &node);
        assert_eq!(
            fixture.host.check_unused("nvme1n1").map(drop),
            in_use,
            "premise: before {name} the descriptor alone is found"
        );
        let uptime = fixture.host.proc.join("uptime");
        make_fifo(&uptime);
        let descriptor = fixture.host.proc.join("4242/fd/3");
        assert_eq!(fs::read_link(&descriptor).unwrap(), node, "premise");
        let writer = {
            let (uptime, root) = (uptime.clone(), fixture.root.clone());
            thread::spawn(move || {
                let mut sink = fs::OpenOptions::new().write(true).open(&uptime).unwrap();
                for (entry, text) in entries(&number) {
                    let entry = root.join(entry);
                    fs::create_dir_all(entry.parent().unwrap()).unwrap();
                    fs::write(entry, text).unwrap();
                }
                fs::remove_file(&descriptor).unwrap();
                let _sent = sink.write_all(b"100.00 400.00\n");
            })
        };
        let checked = fixture.host.check_unused("nvme1n1").map(drop);
        // A check that never read the uptime releases the writer here.
        let _reader = release(&uptime);
        writer.join().unwrap();
        fs::remove_file(&uptime).unwrap();
        fs::write(&uptime, "100.00 400.00\n").unwrap();
        assert_eq!(
            fixture.host.check_unused("nvme1n1").map(drop),
            in_use,
            "premise: after the handoff {name} alone is found"
        );
        if checked != in_use {
            admitted.push((name, checked));
        }
    }
    assert_eq!(
        admitted,
        [],
        "uses a namespace in use at every instant of the check was handed to and admitted"
    );
}

/// The check's answer beside a use inside the kernel that a process holding
/// the namespace hands it to during the walk and, when `back` is given,
/// takes back before the check reads that use the second time. `idle`,
/// `active` and `back` are the use's entries, as paths under the root and
/// their text: the tree starts with the idle ones, the handoff writes the
/// active ones and the handback the ones in `back`. An entry without text
/// stands for a directory the use lacks: its parent's parent exists and its
/// parent does not. The first handoff happens while the walk reads the
/// uptime, a FIFO, after the first reading of the use. The second happens
/// while the second layout reading reads the block layout module's use
/// count, a FIFO for that one read, after the walk and before the second
/// reading of the use. With `handed` clear the tree and the pauses are the
/// same, no process holds the namespace and nothing changes hands.
fn check_beside_a_use_handed_over(
    idle: &[(&str, Option<&str>)],
    active: &[(&str, Option<&str>)],
    handed: bool,
    back: Option<&[(&str, Option<&str>)]>,
) -> Result<(), IdentityError> {
    use std::io::Write;
    use std::os::unix::fs::symlink;
    let fixture = Fixture::watched(4096);
    for (entry, text) in idle {
        match text {
            Some(text) => fixture.file(entry, text),
            None => {
                let made = fixture.root.join(entry);
                fs::create_dir_all(made.parent().unwrap().parent().unwrap()).unwrap();
            }
        }
    }
    fixture.file("sys/module/blocklayoutdriver/refcnt", "0\n");
    let count = fixture.host.sys.join("module/blocklayoutdriver/refcnt");
    let node = fixture.host.dev.join("nvme1n1");
    fixture.open(4242, &node);
    let descriptor = fixture.host.proc.join("4242/fd/3");
    assert_eq!(fs::read_link(&descriptor).unwrap(), node, "premise");
    if !handed {
        fs::remove_file(&descriptor).unwrap();
    }
    let uptime = fixture.host.proc.join("uptime");
    fs::remove_file(&uptime).unwrap();
    make_fifo(&uptime);
    let owned = |entries: &[(&str, Option<&str>)]| -> Vec<(std::path::PathBuf, Option<String>)> {
        entries
            .iter()
            .map(|(entry, text)| (fixture.root.join(entry), text.map(str::to_owned)))
            .collect()
    };
    let (active, back) = (owned(active), back.map(owned));
    let writer = {
        let (uptime, count) = (uptime.clone(), count.clone());
        let (node, descriptor) = (node.clone(), descriptor.clone());
        thread::spawn(move || {
            let write = |entries: &[(std::path::PathBuf, Option<String>)]| {
                for (entry, text) in entries {
                    let made = entry.parent().unwrap();
                    match text {
                        Some(text) => {
                            fs::create_dir_all(made).unwrap();
                            fs::write(entry, text).unwrap();
                        }
                        None => fs::remove_dir_all(made).unwrap(),
                    }
                }
            };
            let mut sink = fs::OpenOptions::new().write(true).open(&uptime).unwrap();
            if handed {
                write(&active);
                fs::remove_file(&descriptor).unwrap();
            }
            fs::remove_file(&count).unwrap();
            make_fifo(&count);
            fs::remove_file(&uptime).unwrap();
            fs::write(&uptime, "100.00 400.00\n").unwrap();
            let _sent = sink.write_all(b"100.00 400.00\n");
            drop(sink);
            let mut sink = fs::OpenOptions::new().write(true).open(&count).unwrap();
            if let Some(back) = back.filter(|_| handed) {
                symlink(&node, &descriptor).unwrap();
                write(&back);
            }
            fs::remove_file(&count).unwrap();
            fs::write(&count, "0\n").unwrap();
            let _sent = sink.write_all(b"0\n");
        })
    };
    let checked = fixture.host.check_unused("nvme1n1").map(drop);
    // A check that never read a FIFO releases the writer here.
    hold_readers(&[&uptime, &count], || writer.is_finished());
    writer.join().unwrap();
    checked
}

/// A process that holds the namespace open, hands it to a use inside the
/// kernel while the walk runs and takes it back before the check reads that
/// use the second time, keeps it in use at every instant: open in the
/// process, then served by the kernel, then open again. Neither reading of
/// the use and no descriptor table the walk read holds it. Each such use
/// under configfs changes by a write the kernel reports to a watch on its
/// directory, so the check refuses it. The last three rows start with the
/// use's listing absent, as it is until its module registers it, which the
/// kernel reports to no watch: the listing is there at the second reading,
/// and the check refuses by that. The same tree with the same pauses and no
/// handoff is admitted, and a use that keeps the namespace is found.
#[test]
fn a_namespace_handed_to_a_use_inside_the_kernel_and_back_during_the_check_is_not_admitted() {
    const SUBSYSTEM: &str = "sys/kernel/config/nvmet/subsystems/nqn.2026-11.test:handed";
    const LUN: &str = "sys/kernel/config/usb_gadget/g1/functions/mass_storage.usb0/lun.0/file";
    const REGION: &str = "sys/kernel/config/cluster/c1/heartbeat/0123ABCD/dev";
    const BACKSTORE: &str = "sys/kernel/config/target/core/fileio_0/disk/udev_path";
    let exported = format!("{SUBSYSTEM}/namespaces/1");
    let (path, enable) = (
        format!("{exported}/device_path"),
        format!("{exported}/enable"),
    );
    let (forwarded, passed) = (
        format!("{SUBSYSTEM}/passthru/device_path"),
        format!("{SUBSYSTEM}/passthru/enable"),
    );
    type Entries<'a> = Vec<(&'a str, Option<&'a str>)>;
    // Each use: its name, its label, and its entries idle, active and
    // handed back.
    let uses: [(&str, &'static str, Entries, Entries, Entries); 8] = [
        (
            "a gadget LUN",
            "gadgets",
            vec![(LUN, Some(""))],
            vec![(LUN, Some("/dev/nvme1n1\n"))],
            vec![(LUN, Some(""))],
        ),
        (
            "an NVMe target namespace",
            "targets",
            vec![(&path, Some("/dev/nvme1n1\n")), (&enable, Some("0\n"))],
            vec![(&enable, Some("1\n"))],
            vec![(&enable, Some("0\n"))],
        ),
        (
            "a heartbeat region",
            "heartbeats",
            vec![(REGION, Some(""))],
            vec![(REGION, Some("nvme1n1\n"))],
            vec![(REGION, Some(""))],
        ),
        (
            "an NVMe target passthrough",
            "targets",
            vec![(&forwarded, Some("/dev/nvme1\n")), (&passed, Some("0\n"))],
            vec![(&passed, Some("1\n"))],
            vec![(&passed, Some("0\n"))],
        ),
        (
            "a file backstore",
            "targets",
            vec![(BACKSTORE, None)],
            vec![(BACKSTORE, Some("/dev/nvme1n1\n"))],
            vec![(BACKSTORE, None)],
        ),
        (
            "a gadget LUN under a listing registered during the check",
            "gadgets",
            vec![],
            vec![(LUN, Some("/dev/nvme1n1\n"))],
            vec![(LUN, Some(""))],
        ),
        (
            "an NVMe target namespace under a listing registered during the check",
            "targets",
            vec![],
            vec![(&path, Some("/dev/nvme1n1\n")), (&enable, Some("1\n"))],
            vec![(&enable, Some("0\n"))],
        ),
        (
            "a heartbeat region under a listing registered during the check",
            "heartbeats",
            vec![],
            vec![(REGION, Some("nvme1n1\n"))],
            vec![(REGION, Some(""))],
        ),
    ];
    let mut admitted = Vec::new();
    for (name, label, idle, active, back) in &uses {
        assert_eq!(
            check_beside_a_use_handed_over(idle, active, false, None),
            Ok(()),
            "premise: the tree of {name} and the pauses alone are admitted"
        );
        assert_eq!(
            check_beside_a_use_handed_over(idle, active, true, None),
            Err(IdentityError::InUse("nvme1n1".into())),
            "premise: {name} that keeps the namespace is found"
        );
        let checked = check_beside_a_use_handed_over(idle, active, true, Some(back));
        if checked != Err(IdentityError::Unverifiable(label)) {
            admitted.push((*name, checked));
        }
    }
    assert_eq!(
        admitted,
        [],
        "uses a namespace was handed to and back from during the check, and the answers"
    );
}

/// The host's uevent counter spans every second reading of a use under
/// configfs: the check takes its second sample after the last of them, the
/// passthrough's. A module that registers a configfs listing after a use's
/// first reading and is unloaded before its second leaves the listing
/// absent at both and reports to no watch, and its load and unload each
/// send a uevent. Here a subsystem's `passthru/enable` is a link to a FIFO
/// outside configfs, so a read of it waits and reports to no watch. The
/// first reading is answered at once. The counter moves by two while the
/// second reading waits, and the try returns `Try::Moved`. With the same
/// pauses and an unchanged counter, `unused_try` returns `Ok` with a
/// variant other than `Try::Moved`.
#[test]
fn a_uevent_sent_during_the_last_second_configfs_reading_moves_the_try() {
    use std::io::Write;
    use std::os::unix::fs::symlink;
    let checked = |sent: bool| {
        let fixture = Fixture::new(4096);
        let passthru = "sys/kernel/config/nvmet/subsystems/nqn.2026-11.test:paused/passthru";
        fixture.file(&format!("{passthru}/device_path"), "/dev/nvme1\n");
        let enable = fixture.root.join("var/enable");
        fixture.file("var/.keep", "");
        make_fifo(&enable);
        symlink(&enable, fixture.root.join(passthru).join("enable")).unwrap();
        let counter = fixture.host.sys.join("kernel/uevent_seqnum");
        let uptime = fixture.host.proc.join("uptime");
        fs::remove_file(&uptime).unwrap();
        make_fifo(&uptime);
        let writer = {
            let (uptime, enable) = (uptime.clone(), enable.clone());
            thread::spawn(move || {
                let answer = |before: &dyn Fn()| {
                    let mut sink = fs::OpenOptions::new().write(true).open(&enable).unwrap();
                    before();
                    let _sent = sink.write_all(b"0\n");
                };
                answer(&|| ());
                // The walk reads the uptime after every first reading has
                // returned, so the second answer goes to the second reading.
                let mut sink = fs::OpenOptions::new().write(true).open(&uptime).unwrap();
                fs::remove_file(&uptime).unwrap();
                fs::write(&uptime, "100.00 400.00\n").unwrap();
                let _sent = sink.write_all(b"100.00 400.00\n");
                drop(sink);
                answer(&|| {
                    if sent {
                        fs::write(&counter, "7067\n").unwrap();
                    }
                });
            })
        };
        let checked =
            (fixture.host.unused_try("nvme1n1", true)).map(|answer| matches!(answer, Try::Moved));
        // A check that never read a FIFO releases the writer here.
        hold_readers(&[&uptime, &enable], || writer.is_finished());
        writer.join().unwrap();
        checked
    };
    assert_eq!(checked(false), Ok(false), "premise: the pauses alone");
    assert_eq!(
        checked(true),
        Ok(true),
        "uevents sent during the last second configfs reading went unseen"
    );
}

/// The check's answers before, during and after a namespace's use moves
/// between two LUNs of one mass-storage function, and the passes the check
/// made over the LUNs while it moved. The LUN the listing yields first has
/// no file and the one it yields third backs the namespace. The second
/// LUN's `file` links to a FIFO outside the gadget, so each pass waits there
/// between its reads of the first and the third. During the first wait, and
/// during every later one when `every_pass` is set, the LUN without the
/// namespace is given it and then the other gives it up, so some LUN backs
/// the namespace at every instant.
fn checked_across_lun_moves(every_pass: bool) -> ([Result<(), IdentityError>; 3], u32) {
    use std::io::Write;

    use std::sync::atomic::{AtomicBool, Ordering};
    const FUNCTION: &str = "sys/kernel/config/usb_gadget/g1/functions/mass_storage.usb0";
    const USED: &str = "/dev/nvme1n1\n";
    let fixture = Fixture::watched(4096);
    let function = fixture.root.join(FUNCTION);
    for lun in ["lun.0", "lun.1", "lun.2"] {
        fixture.file(&format!("{FUNCTION}/{lun}/file"), "\n");
    }
    // The roles follow the order the listing yields, which the check sees too.
    let order: Vec<_> = fs::read_dir(&function)
        .unwrap()
        .map(|entry| entry.unwrap().path().join("file"))
        .collect();
    let [first, between, third] = <[_; 3]>::try_from(order).unwrap();
    fs::write(&third, USED).unwrap();
    let checked = || fixture.host.check_unused("nvme1n1").map(drop);
    let before = checked();
    let pause = fixture.root.join("pause");
    let fifo = || make_fifo(&pause);
    fifo();
    fs::remove_file(&between).unwrap();
    symlink(&pause, &between).unwrap();
    let done = AtomicBool::new(false);
    let (during, passes) = thread::scope(|scope| {
        // Answers each pass's read of the FIFO as a LUN with no file, after
        // the move that pass is due.
        let writer = scope.spawn(|| {
            let mut passes = 0u32;
            loop {
                let mut sink = fs::OpenOptions::new().write(true).open(&pause).unwrap();
                if done.load(Ordering::SeqCst) {
                    break passes;
                }
                if passes == 0 || every_pass {
                    let (to, from) = if passes.is_multiple_of(2) {
                        (&first, &third)
                    } else {
                        (&third, &first)
                    };
                    fs::write(to, USED).unwrap();
                    fs::write(from, "\n").unwrap();
                }
                passes += 1;
                let _sent = sink.write_all(b"\n");
                // A new FIFO takes the path before this one's read ends, so
                // the next answer waits for the next pass's read.
                fs::remove_file(&pause).unwrap();
                fifo();
                drop(sink);
            }
        });
        let during = checked();
        done.store(true, Ordering::SeqCst);
        // The writer waits for a reader of the FIFO.
        while !writer.is_finished() {
            let _reader = release(&pause);
            thread::sleep(Duration::from_millis(10));
        }
        (during, writer.join().unwrap())
    });
    fs::remove_file(&between).unwrap();
    fs::write(&between, "\n").unwrap();
    ([before, during, checked()], passes)
}

/// A namespace whose use moves from a LUN not yet read to one already read
/// while the check reads the LUNs backs a LUN at every instant, so it is in
/// use (`check_unused`: refuses a namespace that is "the backing file ... of
/// a USB gadget mass-storage LUN"). The write that moves it changes the
/// gadget under the pass, so the check reads the LUNs again and finds it.
#[test]
fn a_namespace_moved_between_gadget_luns_during_the_reading_is_in_use() {
    let in_use = || Err(IdentityError::InUse("nvme1n1".into()));
    let ([before, during, after], passes) = checked_across_lun_moves(false);
    assert_eq!(before, in_use(), "premise: the third LUN is found");
    assert_eq!(after, in_use(), "premise: the first LUN is found");
    assert_eq!(
        during,
        in_use(),
        "a namespace some LUN backed at every instant of the check was admitted"
    );
    assert_eq!(
        passes, 3,
        "the pass the move crossed and one still pass, then the still pass of the reading after the walk"
    );
}

/// A namespace moved between two LUNs once during every pass over them is
/// in no pass the gadget stayed still across, so the check refuses it as
/// unverifiable after its last pass instead of admitting it.
#[test]
fn a_namespace_moved_between_gadget_luns_during_every_pass_is_unverifiable() {
    let in_use = || Err(IdentityError::InUse("nvme1n1".into()));
    let ([before, during, after], passes) = checked_across_lun_moves(true);
    assert_eq!(before, in_use(), "premise: the third LUN is found");
    assert_eq!(
        after,
        in_use(),
        "premise: an even count of moves ends at the third LUN"
    );
    assert_eq!(during, Err(IdentityError::Unverifiable("gadgets")));
    assert_eq!(passes, 8, "every pass the check allows itself");
}

/// The check's answers before, during and after a namespace's export moves
/// between two namespaces of one NVMe target subsystem, and the passes the
/// check made over the target namespaces while it moved. The namespace the
/// listing yields first is disabled and the one it yields third is enabled
/// over the namespace. The second's `enable` links to a FIFO outside the
/// subsystem, so each pass waits there between its reads of the first and
/// the third. During the first wait, and during every later one when
/// `every_pass` is set, the disabled namespace is enabled over the namespace
/// and then the other is disabled, so some enabled target namespace exports
/// it at every instant.
fn checked_across_target_moves(every_pass: bool) -> ([Result<(), IdentityError>; 3], u32) {
    use std::io::Write;

    use std::sync::atomic::{AtomicBool, Ordering};
    const NAMESPACES: &str =
        "sys/kernel/config/nvmet/subsystems/nqn.2026-11.test:export/namespaces";
    const USED: &str = "/dev/nvme1n1\n";
    let fixture = Fixture::watched(4096);
    let namespaces = fixture.root.join(NAMESPACES);
    for nsid in ["1", "2", "3"] {
        fixture.file(&format!("{NAMESPACES}/{nsid}/enable"), "0\n");
    }
    // The roles follow the order the listing yields, which the check sees too.
    let order: Vec<_> = fs::read_dir(&namespaces)
        .unwrap()
        .map(|entry| entry.unwrap().path())
        .collect();
    let [first, between, third] = <[_; 3]>::try_from(order).unwrap();
    let enable = |namespace: &Path| {
        fs::write(namespace.join("device_path"), USED).unwrap();
        fs::write(namespace.join("enable"), "1\n").unwrap();
    };
    let disable = |namespace: &Path| fs::write(namespace.join("enable"), "0\n").unwrap();
    enable(&third);
    let checked = || fixture.host.check_unused("nvme1n1").map(drop);
    let before = checked();
    let pause = fixture.root.join("pause");
    let fifo = || make_fifo(&pause);
    fifo();
    let paused = between.join("enable");
    fs::remove_file(&paused).unwrap();
    symlink(&pause, &paused).unwrap();
    let done = AtomicBool::new(false);
    let (during, passes) = thread::scope(|scope| {
        // Answers each pass's read of the FIFO as a disabled namespace,
        // after the move that pass is due.
        let writer = scope.spawn(|| {
            let mut passes = 0u32;
            loop {
                let mut sink = fs::OpenOptions::new().write(true).open(&pause).unwrap();
                if done.load(Ordering::SeqCst) {
                    break passes;
                }
                if passes == 0 || every_pass {
                    let (to, from) = if passes.is_multiple_of(2) {
                        (&first, &third)
                    } else {
                        (&third, &first)
                    };
                    enable(to);
                    disable(from);
                }
                passes += 1;
                let _sent = sink.write_all(b"0\n");
                // A new FIFO takes the path before this one's read ends, so
                // the next answer waits for the next pass's read.
                fs::remove_file(&pause).unwrap();
                fifo();
                drop(sink);
            }
        });
        let during = checked();
        done.store(true, Ordering::SeqCst);
        // The writer waits for a reader of the FIFO.
        while !writer.is_finished() {
            let _reader = release(&pause);
            thread::sleep(Duration::from_millis(10));
        }
        (during, writer.join().unwrap())
    });
    fs::remove_file(&paused).unwrap();
    fs::write(&paused, "0\n").unwrap();
    ([before, during, checked()], passes)
}

/// A namespace whose export moves from a target namespace not yet read to
/// one already read while the check reads the target namespaces is exported
/// at every instant, so it is in use (`check_unused`: refuses a namespace
/// "exported by an enabled NVMe target namespace"). The writes that move it
/// change the subsystem under the pass, so the check reads the target
/// namespaces again and finds it.
#[test]
fn a_namespace_moved_between_nvme_target_namespaces_during_the_reading_is_in_use() {
    let in_use = || Err(IdentityError::InUse("nvme1n1".into()));
    let ([before, during, after], passes) = checked_across_target_moves(false);
    assert_eq!(before, in_use(), "premise: the third namespace is found");
    assert_eq!(after, in_use(), "premise: the first namespace is found");
    assert_eq!(
        during,
        in_use(),
        "a namespace some enabled target namespace exported at every instant of the check was admitted"
    );
    assert_eq!(
        passes, 3,
        "the pass the move crossed and one still pass, then the still pass of the reading after the walk"
    );
}

/// A namespace whose export moves between two target namespaces once during
/// every pass over them is in no pass the target stayed still across, so
/// the check refuses it as unverifiable after its last pass instead of
/// admitting it.
#[test]
fn a_namespace_moved_between_nvme_target_namespaces_during_every_pass_is_unverifiable() {
    let in_use = || Err(IdentityError::InUse("nvme1n1".into()));
    let ([before, during, after], passes) = checked_across_target_moves(true);
    assert_eq!(before, in_use(), "premise: the third namespace is found");
    assert_eq!(
        after,
        in_use(),
        "premise: an even count of moves ends at the third namespace"
    );
    assert_eq!(during, Err(IdentityError::Unverifiable("targets")));
    assert_eq!(passes, 8, "every pass the check allows itself");
}

/// The check's answers before, during and after a namespace's heartbeat
/// moves between two OCFS2 heartbeat regions of one cluster, and the passes
/// the check made over the regions while it moved. The region the listing
/// yields first has no device and the one it yields third names the
/// namespace. The second region's `dev` links to a FIFO outside the
/// cluster, so each pass waits there between its reads of the first and
/// the third. During the first wait, and during every later one when
/// `every_pass` is set, the region without the namespace is given it and
/// then the other gives it up, so some region names the namespace at every
/// instant.
fn checked_across_heartbeat_moves(every_pass: bool) -> ([Result<(), IdentityError>; 3], u32) {
    use std::sync::atomic::{AtomicBool, Ordering};
    const HEARTBEAT: &str = "sys/kernel/config/cluster/c1/heartbeat";
    const USED: &str = "nvme1n1\n";
    let fixture = Fixture::watched(4096);
    let heartbeat = fixture.root.join(HEARTBEAT);
    for region in ["0123ABCD", "4567EF01", "89AB2345"] {
        fixture.file(&format!("{HEARTBEAT}/{region}/dev"), "");
    }
    // The roles follow the order the listing yields, which the check sees too.
    let order: Vec<_> = fs::read_dir(&heartbeat)
        .unwrap()
        .map(|entry| entry.unwrap().path().join("dev"))
        .collect();
    let [first, between, third] = <[_; 3]>::try_from(order).unwrap();
    fs::write(&third, USED).unwrap();
    let checked = || fixture.host.check_unused("nvme1n1").map(drop);
    let before = checked();
    let pause = fixture.root.join("pause");
    let fifo = || make_fifo(&pause);
    fifo();
    fs::remove_file(&between).unwrap();
    symlink(&pause, &between).unwrap();
    let done = AtomicBool::new(false);
    let (during, passes) = thread::scope(|scope| {
        // Answers each pass's read of the FIFO as a region with no device,
        // after the move that pass is due.
        let writer = scope.spawn(|| {
            let mut passes = 0u32;
            loop {
                let sink = fs::OpenOptions::new().write(true).open(&pause).unwrap();
                if done.load(Ordering::SeqCst) {
                    break passes;
                }
                if passes == 0 || every_pass {
                    let (to, from) = if passes.is_multiple_of(2) {
                        (&first, &third)
                    } else {
                        (&third, &first)
                    };
                    fs::write(to, USED).unwrap();
                    fs::write(from, "").unwrap();
                }
                passes += 1;
                // A new FIFO takes the path before this one's read ends, so
                // the next answer waits for the next pass's read.
                fs::remove_file(&pause).unwrap();
                fifo();
                drop(sink);
            }
        });
        let during = checked();
        done.store(true, Ordering::SeqCst);
        // The writer waits for a reader of the FIFO.
        while !writer.is_finished() {
            let _reader = release(&pause);
            thread::sleep(Duration::from_millis(10));
        }
        (during, writer.join().unwrap())
    });
    fs::remove_file(&between).unwrap();
    fs::write(&between, "").unwrap();
    ([before, during, checked()], passes)
}

/// A namespace whose heartbeat moves from a region not yet read to one
/// already read while the check reads the regions is a region's device at
/// every instant, so it is in use (`check_unused`: refuses a namespace that
/// is "the device of an OCFS2 disk heartbeat region"). The write that moves
/// it changes the cluster under the pass, so the check reads the regions
/// again and finds it.
#[test]
fn a_namespace_moved_between_heartbeat_regions_during_the_reading_is_in_use() {
    let in_use = || Err(IdentityError::InUse("nvme1n1".into()));
    let ([before, during, after], passes) = checked_across_heartbeat_moves(false);
    assert_eq!(before, in_use(), "premise: the third region is found");
    assert_eq!(after, in_use(), "premise: the first region is found");
    assert_eq!(
        during,
        in_use(),
        "a namespace some region named at every instant of the check was admitted"
    );
    assert_eq!(
        passes, 3,
        "the pass the move crossed and one still pass, then the still pass of the reading after the walk"
    );
}

/// A namespace moved between two heartbeat regions once during every pass
/// over them is in no pass the cluster stayed still across, so the check
/// refuses it as unverifiable after its last pass instead of admitting it.
#[test]
fn a_namespace_moved_between_heartbeat_regions_during_every_pass_is_unverifiable() {
    let in_use = || Err(IdentityError::InUse("nvme1n1".into()));
    let ([before, during, after], passes) = checked_across_heartbeat_moves(true);
    assert_eq!(before, in_use(), "premise: the third region is found");
    assert_eq!(
        after,
        in_use(),
        "premise: an even count of moves ends at the third region"
    );
    assert_eq!(during, Err(IdentityError::Unverifiable("heartbeats")));
    assert_eq!(passes, 8, "every pass the check allows itself");
}

/// A fixture with `count` Xen block backends that export nothing, the
/// backends' `physical_device` entries in the order the listing yields,
/// which the check reads them in, and the text of a backend that exports
/// the namespace.
fn xen_backends(count: usize) -> (Fixture, Vec<std::path::PathBuf>, String) {
    let fixture = Fixture::new(4096);
    let number = fs::read_to_string(fixture.host.sys.join("class/block/nvme1n1/dev")).unwrap();
    let (major, minor) = number.trim().split_once(':').unwrap();
    let (major, minor): (u32, u32) = (major.parse().unwrap(), minor.parse().unwrap());
    let devices = fixture.host.sys.join("bus/xen-backend/devices");
    for handle in 0..count {
        let backend = devices.join(format!("vbd-1-{handle}"));
        fs::create_dir_all(&backend).unwrap();
        fs::write(backend.join("physical_device"), "0:0\n").unwrap();
    }
    let listed = fs::read_dir(&devices)
        .unwrap()
        .map(|entry| entry.unwrap().path().join("physical_device"))
        .collect();
    (fixture, listed, format!("{major:x}:{minor:x}\n"))
}

/// The bytes written to the FIFO behind `sink` that no reader has taken.
fn queued(sink: &fs::File) -> libc::c_int {
    use std::os::fd::AsRawFd;
    let mut bytes: libc::c_int = 0;
    // SAFETY: `FIONREAD` writes one `c_int` through the pointer, which is valid for the call.
    let status = unsafe { libc::ioctl(sink.as_raw_fd(), libc::FIONREAD, &raw mut bytes) };
    assert_eq!(status, 0);
    bytes
}

/// Whether a descriptor of this process is open on the file at `path`.
fn held_open(path: &Path) -> bool {
    use std::os::unix::fs::MetadataExt;
    let file = fs::metadata(path).unwrap();
    fs::read_dir("/proc/self/fd")
        .unwrap()
        .flatten()
        .any(|entry| {
            fs::metadata(entry.path())
                .is_ok_and(|open| (open.dev(), open.ino()) == (file.dev(), file.ino()))
        })
}

/// The check's answer while every read of the FIFO `pause` is answered `0:0`
/// after `at_read` ran with the number of reads answered before it.
fn checked_with_paused_backend(
    fixture: &Fixture,
    pause: &Path,
    at_read: impl Fn(usize) + Sync,
) -> Result<(), IdentityError> {
    use std::io::Write;

    use std::sync::atomic::{AtomicBool, Ordering};
    let done = AtomicBool::new(false);
    thread::scope(|scope| {
        let writer = scope.spawn(|| {
            for read in 0.. {
                let mut sink = fs::OpenOptions::new().write(true).open(pause).unwrap();
                if done.load(Ordering::SeqCst) {
                    break;
                }
                at_read(read);
                let _sent = sink.write_all(b"0:0\n");
                // The reader holds a descriptor once it has taken the answer.
                while queued(&sink) != 0 {
                    thread::sleep(Duration::from_millis(1));
                }
                drop(sink);
                // The read ends when the reader has closed the FIFO: until
                // then a second open would add its answer to the same read.
                // The next read waits in its open with no descriptor, so
                // this wait does not open the FIFO and end that read empty.
                // `done` signals that `check_unused` has completed its FIFO
                // reads.
                while held_open(pause) {
                    if done.load(Ordering::SeqCst) {
                        return;
                    }
                    thread::sleep(Duration::from_millis(1));
                }
            }
        });
        let checked = fixture.host.check_unused("nvme1n1").map(drop);
        done.store(true, Ordering::SeqCst);
        // The writer waits for a reader of the FIFO.
        while !writer.is_finished() {
            let _reader = release(pause);
            thread::sleep(Duration::from_millis(10));
        }
        writer.join().unwrap();
        checked
    })
}

/// Adds `sent` to the fixture's uevent counter.
fn send_uevents(fixture: &Fixture, sent: u64) {
    let counter = fixture.host.sys.join("kernel/uevent_seqnum");
    let before: u64 = fs::read_to_string(&counter)
        .unwrap()
        .trim()
        .parse()
        .unwrap();
    fs::write(&counter, format!("{}\n", before + sent)).unwrap();
}

/// A namespace whose export moves between two Xen block backends while the
/// check reads the backends is exported to a guest at every instant, so it
/// is in use (`check_unused`: refuses a namespace exported "to a guest by a
/// Xen block backend"). The backend listed first exports nothing when the
/// check reads it; while the check waits on the second, the first is given
/// the namespace and the backend listed last, which exported it, is
/// removed, so the listing no longer yields it. The kernel sends a uevent
/// when it removes a backend, so the host's uevent counter moves across the
/// pass and the check reads the backends again. The listing is longer than
/// one read of the directory returns, so the removed backend was not yet
/// listed.
#[test]
fn a_namespace_moved_between_xen_block_backends_while_they_are_read_is_in_use() {
    let (fixture, listed, exporting) = xen_backends(3000);
    let (free, pause, bound) = (&listed[0], &listed[1], &listed[listed.len() - 1]);
    let in_use = || Err(IdentityError::InUse("nvme1n1".into()));
    let checked = || fixture.host.check_unused("nvme1n1").map(drop);
    assert_eq!(
        checked(),
        Ok(()),
        "premise: no backend exports the namespace"
    );
    fs::write(bound, &exporting).unwrap();
    assert_eq!(checked(), in_use(), "premise: the last backend is found");
    make_fifo(pause);
    let during = checked_with_paused_backend(&fixture, pause, |read| {
        if read == 0 {
            fs::write(free, &exporting).unwrap();
            fs::remove_dir_all(bound.parent().unwrap()).unwrap();
            send_uevents(&fixture, 1);
        }
    });
    assert!(!bound.exists(), "premise: the move ran");
    fs::remove_file(pause).unwrap();
    fs::write(pause, "0:0\n").unwrap();
    assert_eq!(checked(), in_use(), "premise: the first backend is found");
    assert_eq!(
        during,
        in_use(),
        "a namespace some backend exported at every instant of the check was admitted"
    );
}

/// The Xen block backends tell nothing of a host whose uevent counter moves
/// across every pass over them: a backend removed during a pass can hide an
/// export from it. The sibling whose counter stands still is admitted.
#[test]
fn xen_block_backends_are_unverifiable_without_a_still_uevent_counter() {
    let (fixture, listed, _) = xen_backends(2);
    let pause = &listed[0];
    make_fifo(pause);
    let still = checked_with_paused_backend(&fixture, pause, |_| {});
    assert_eq!(
        still,
        Ok(()),
        "premise: a still counter admits the namespace"
    );
    let moving = checked_with_paused_backend(&fixture, pause, |_| send_uevents(&fixture, 1));
    assert_eq!(moving, Err(IdentityError::Unverifiable("xen-backends")));
}

/// Every kernel file and listing the in-use check takes as evidence is the
/// kernel's own only where no mount covers it. A mount the mount table
/// lists at one of them shows the mount's text or entries there, which can
/// read as an idle host: an empty swap table, a counter that stands still,
/// a backend with no device. Each row lists a mount over one such entry of
/// a host the check otherwise admits, leaves the entry's content as it is,
/// and the check refuses under that reading's label. The same host under
/// the mounts a stock distribution lists below `proc` and `sys` is
/// admitted.
#[test]
fn an_entry_a_mount_covers_is_no_evidence_that_the_namespace_is_unused() {
    const STOCK: &str = "/dev/nvme0n1p1 / xfs rw 0 0\n\
        proc /proc proc rw 0 0\n\
        sysfs /sys sysfs rw 0 0\n\
        securityfs /sys/kernel/security securityfs rw 0 0\n\
        cgroup2 /sys/fs/cgroup cgroup2 rw 0 0\n\
        efivarfs /sys/firmware/efi/efivars efivarfs rw 0 0\n\
        binfmt_misc /proc/sys/fs/binfmt_misc binfmt_misc rw 0 0\n\
        tracefs /sys/kernel/tracing tracefs rw 0 0\n\
        debugfs /sys/kernel/debug debugfs rw 0 0\n\
        configfs /sys/kernel/config configfs rw 0 0\n";
    let host = || {
        let fixture = Fixture::new(4096);
        fixture.file("var/disk.img", "");
        fs::create_dir_all(fixture.host.sys.join("block/loop0")).unwrap();
        fixture.loop_device("loop0", "/var/disk.img");
        fixture.file(
            "sys/bus/xen-backend/devices/vbd-3-51728/physical_device",
            "0:0\n",
        );
        fixture.file("sys/class/rnbd-server/ctl/devices/.keep", "");
        fixture
    };
    let fixture = host();
    fixture.mounts(STOCK);
    assert_eq!(
        fixture.host.check_unused("nvme1n1").map(drop),
        Ok(()),
        "premise: the host under a stock mount table is admitted"
    );
    let rows: [(&str, &'static str); 14] = [
        ("/sys/class/block/nvme1n1/dev", "dev"),
        ("/sys/block/nvme1n1", "partitions"),
        ("/proc/swaps", "swaps"),
        ("/sys/kernel/uevent_seqnum", "loops"),
        ("/sys/block/loop0/loop/backing_file", "loops"),
        ("/sys/block/loop0/dev", "loops"),
        (
            "/sys/bus/xen-backend/devices/vbd-3-51728/physical_device",
            "xen-backends",
        ),
        ("/sys/block/nvme1n1/holders", "holders"),
        ("/sys/class/nvme/nvme1/dev", "devices"),
        ("/proc/loadavg", "processes-covered"),
        ("/proc/uptime", "processes-covered"),
        ("/proc/stat", "processes-covered"),
        ("/proc/sys/kernel/osrelease", "processes-covered"),
        ("/proc/sys", "processes-covered"),
    ];
    let mut read = Vec::new();
    for (covered, label) in rows {
        let fixture = host();
        fixture.mounts(&format!("{STOCK}tmpfs {covered} tmpfs rw 0 0\n"));
        let checked = fixture.host.check_unused("nvme1n1").map(drop);
        if checked != Err(IdentityError::Unverifiable(label)) {
            read.push((covered, checked));
        }
    }
    assert_eq!(read, [], "entries read as the kernel's under a mount");
}

/// `check_unused` on a host whose kernel keeps the use `configure` sets up, read through a fixed sysfs path under
/// `covered`, first as written and then with a tmpfs the mount table lists at `covered`, which shows an empty
/// directory there in place of the kernel's entries.
fn checked_with_cover(configure: fn(&Fixture), covered: &str) -> [Result<(), IdentityError>; 2] {
    [false, true].map(|cover| {
        let fixture = Fixture::new(4096);
        configure(&fixture);
        let mut mounts = String::from("/dev/nvme0n1p1 / xfs rw 0 0\nsysfs /sys sysfs rw 0 0\n");
        if cover {
            let directory = fixture.root.join(covered);
            fs::remove_dir_all(&directory).unwrap();
            fs::create_dir_all(&directory).unwrap();
            mounts.push_str(&format!("tmpfs /{covered} tmpfs rw 0 0\n"));
        }
        fixture.mounts(&mounts);
        fixture.host.check_unused("nvme1n1").map(drop)
    })
}

/// A legacy gadget module's LUN is read at the fixed sysfs path `class/udc/<controller>/device/gadget.<n>/lun<n>`. A
/// mount the mount table lists at `/sys/class/udc` covers it, so a LUN the kernel keeps open over the namespace
/// cannot be read there, and the check cannot show the namespace unused. Without the cover the LUN refuses as in use.
#[test]
fn a_legacy_gadget_lun_under_a_covered_udc_listing_is_not_read_as_no_lun() {
    let [uncovered, covered] = checked_with_cover(
        |fixture| {
            fixture.file(
                "sys/class/udc/dummy_udc.0/device/gadget.0/lun0/file",
                "/dev/nvme1n1\n",
            )
        },
        "sys/class/udc",
    );
    assert_eq!(
        uncovered,
        Err(IdentityError::InUse("nvme1n1".into())),
        "premise"
    );
    assert_ne!(covered, Ok(()), "a LUN under a covered class/udc admitted");
}

/// A mount the mount table lists below `class/udc` covers part of the legacy LUN listing: one at a controller, its
/// device, the gadget device or the LUN shows a directory without the LUN, and one at the LUN's `file` shows another
/// file's text, here an empty one. Each hides a LUN the kernel keeps open over the namespace, so the check cannot
/// show the namespace unused. Without the cover the LUN refuses as in use.
#[test]
fn a_legacy_gadget_lun_under_a_mount_below_class_udc_is_not_read_as_no_lun() {
    const LUN: &str = "sys/class/udc/dummy_udc.0/device/gadget.0/lun0";
    let unverifiable = Err(IdentityError::Unverifiable("gadgets"));
    for covered in [
        "sys/class/udc/dummy_udc.0",
        "sys/class/udc/dummy_udc.0/device",
        "sys/class/udc/dummy_udc.0/device/gadget.0",
        LUN,
    ] {
        let [uncovered, covered_at] = checked_with_cover(
            |fixture| fixture.file(&format!("{LUN}/file"), "/dev/nvme1n1\n"),
            covered,
        );
        assert_eq!(
            uncovered,
            Err(IdentityError::InUse("nvme1n1".into())),
            "premise under {covered}"
        );
        assert_eq!(covered_at, unverifiable, "a LUN under a cover of {covered}");
    }
    let fixture = Fixture::new(4096);
    fixture.file(&format!("{LUN}/file"), "");
    fixture.mounts(&format!(
        "/dev/nvme0n1p1 / xfs rw 0 0\nsysfs /sys sysfs rw 0 0\ntmpfs /{LUN}/file tmpfs rw 0 0\n"
    ));
    assert_eq!(
        fixture.host.check_unused("nvme1n1").map(drop),
        unverifiable,
        "a LUN whose file a mount covers"
    );
}

/// A mount that leaves `class/udc` uncovered leaves the legacy LUN listing readable: a tmpfs beside it covers
/// nothing the listing reads, and a whole sysfs that its parent link stacks at `/sys` over the sysfs holding a
/// tmpfs at `/sys/class/udc` uncovers it again, so a LUN over the namespace still refuses as in use and a host
/// without one still shows it unused. A later sysfs at `/sys` with no parent link to the first leaves the mount
/// on top there to the order of the list, and the check cannot verify its first read.
#[test]
fn a_mount_that_does_not_cover_class_udc_leaves_the_lun_listing_read() {
    let lun = "sys/class/udc/dummy_udc.0/device/gadget.0/lun0/file";
    let root_and_sysfs = "/dev/nvme0n1p1 / xfs rw 0 0\nsysfs /sys sysfs rw 0 0\n";
    let beside = mountinfo(
        &format!("{root_and_sysfs}tmpfs /sys/class/udc_spare tmpfs rw 0 0\n"),
        "/",
    );
    let stacked =
        format!("{OWN_SYS_ROOT}22 21 0:40 / /sys/class/udc rw - tmpfs tmpfs rw\n{STACKED_SYS}");
    let unlinked = mountinfo(
        &format!("{root_and_sysfs}tmpfs /sys/class/udc tmpfs rw 0 0\nsysfs /sys sysfs rw 0 0\n"),
        "/",
    );
    for (table, read) in [(&beside, true), (&stacked, true), (&unlinked, false)] {
        for backing in [true, false] {
            let fixture = Fixture::new(4096);
            fixture.file(lun, if backing { "/dev/nvme1n1\n" } else { "\n" });
            fixture.table(table);
            let expected = match (read, backing) {
                (false, _) => Err(IdentityError::Unverifiable("dev")),
                (true, true) => Err(IdentityError::InUse("nvme1n1".into())),
                (true, false) => Ok(()),
            };
            assert_eq!(
                fixture.host.check_unused("nvme1n1").map(drop),
                expected,
                "{table:?} with a backing LUN: {backing}"
            );
        }
    }
}

/// The process walk and the ring pass read each process's tables at `proc/<pid>/fd` and skip a table that answers
/// `ENOENT` as a process that exited. A mount the mount table lists at `/proc/4242` covers that process's
/// directory, so its tables answer `ENOENT` while the process still holds the namespace open, or holds it
/// registered with a ring, and the check cannot show the namespace unused. A mount at `/proc/4242/fd` shows an
/// empty table instead. Each cover refuses as unverifiable; without it each use refuses as in use.
#[test]
fn a_use_by_a_process_whose_proc_directory_a_mount_covers_is_not_read_as_ended() {
    let checked = |ring: bool, shown: Option<&str>, listed: Option<&str>| {
        let fixture = Fixture::new(4096);
        if ring {
            hold_ring(&fixture, "4242", 5, &ring_info(&["nvme1n1"]));
        } else {
            fixture.open(4242, &fixture.host.dev.join("nvme1n1"));
        }
        let mut mounts = String::from(
            "/dev/nvme0n1p1 / xfs rw 0 0\nproc /proc proc rw 0 0\n\
             binfmt_misc /proc/sys/fs/binfmt_misc binfmt_misc rw 0 0\n",
        );
        match shown {
            Some("/proc/4242") => {
                let directory = fixture.root.join("proc/4242");
                fs::remove_dir_all(&directory).unwrap();
                fs::create_dir_all(&directory).unwrap();
                fixture.process(4242);
            }
            // A cover of the table alone shows an empty table, with no `ENOENT` for the walk to skip.
            Some("/proc/4242/fd") => {
                let table = fixture.root.join("proc/4242/fd");
                fs::remove_dir_all(&table).unwrap();
                fs::create_dir_all(&table).unwrap();
            }
            Some(other) => panic!("no fixture for a cover at {other}"),
            None => {}
        }
        if let Some(at) = listed {
            mounts.push_str(&format!("tmpfs {at} tmpfs rw 0 0\n"));
        }
        fixture.mounts(&mounts);
        fixture.host.check_unused("nvme1n1").map(drop)
    };
    for ring in [false, true] {
        assert_eq!(
            checked(ring, None, None),
            Err(IdentityError::InUse("nvme1n1".into())),
            "premise, ring {ring}"
        );
    }
    let covers = ["/proc/4242", "/proc/4242/fd"];
    let cases = || {
        [false, true]
            .into_iter()
            .flat_map(|ring| covers.map(|at| (ring, at)))
    };
    for (ring, at) in cases() {
        assert_eq!(
            checked(ring, Some(at), None),
            Ok(()),
            "premise: with no mount listed, the directory a cover at {at} shows admits the namespace, \
             ring {ring}"
        );
    }
    let admitted: Vec<(bool, &str)> = cases()
        .filter(|&(ring, at)| {
            checked(ring, Some(at), Some(at))
                != Err(IdentityError::Unverifiable("processes-covered"))
        })
        .collect();
    assert!(
        admitted.is_empty(),
        "a namespace in use by a process under a covered proc directory not refused as unverifiable \
         (ring, cover): {admitted:?}"
    );
}

/// A mount inside `proc` outside every process's directory, such as the `binfmt_misc` mount most hosts carry,
/// covers no descriptor table, so an unused namespace is still admitted under it.
#[test]
fn a_mount_inside_proc_outside_every_process_directory_admits_an_unused_namespace() {
    let fixture = Fixture::new(4096);
    fixture.mounts(
        "proc /proc proc rw 0 0\nbinfmt_misc /proc/sys/fs/binfmt_misc binfmt_misc rw 0 0\n",
    );
    assert_eq!(fixture.host.check_unused("nvme1n1").map(drop), Ok(()));
}

/// The generic node `ng<c>n<n>` is counted only when its entry under the fixed sysfs path `class/nvme/<controller>`
/// exists, and a missing entry is read as a kernel that registers no generic device. A mount the mount table lists at
/// `/sys/class/nvme/nvme1` covers the entry, so a process holding the generic node open cannot be matched, and the
/// check cannot show the namespace unused. Without the cover the open node refuses as in use.
#[test]
fn a_generic_node_under_a_covered_controller_directory_is_not_read_as_unregistered() {
    let checked = |cover: bool| {
        let fixture = Fixture::new(4096);
        let path = fixture.host.dev.join("ng1n1");
        fs::write(&path, "").unwrap();
        fixture.file("sys/class/nvme/nvme1/ng1n1/dev", "241:1\n");
        fixture.open(4242, &path);
        let mut mounts = String::from("/dev/nvme0n1p1 / xfs rw 0 0\nsysfs /sys sysfs rw 0 0\n");
        if cover {
            let directory = fixture.root.join("sys/class/nvme/nvme1");
            fs::remove_dir_all(&directory).unwrap();
            fs::create_dir_all(&directory).unwrap();
            mounts.push_str("tmpfs /sys/class/nvme/nvme1 tmpfs rw 0 0\n");
        }
        fixture.mounts(&mounts);
        fixture.host.check_unused("nvme1n1").map(drop)
    };
    assert_eq!(
        checked(false),
        Err(IdentityError::InUse("nvme1n1".into())),
        "premise"
    );
    assert_ne!(
        checked(true),
        Ok(()),
        "an open generic node under a covered controller directory admitted"
    );
}

/// On a kernel's sysfs `class/nvme/<controller>` is a link into
/// `sys/devices`, and the mount table names a mount by its resolved
/// directory. A cover of the resolved controller directory, of
/// `sys/devices` above it, which leaves the link leading nowhere, or of
/// `class/nvme` hides the generic entry of an open generic node.
#[test]
fn a_generic_node_hidden_behind_the_class_link_is_not_read_as_unregistered() {
    const SYSFS: &str = "/dev/nvme0n1p1 / xfs rw 0 0\nsysfs /sys sysfs rw 0 0\n";
    let linked = |generic: bool| {
        let fixture = Fixture::new(4096);
        let device = fixture.root.join("sys/devices/pci0/nvme");
        fs::create_dir_all(&device).unwrap();
        let class = fixture.root.join("sys/class/nvme/nvme1");
        fs::rename(&class, device.join("nvme1")).unwrap();
        symlink("../../devices/pci0/nvme/nvme1", &class).unwrap();
        if generic {
            let path = fixture.host.dev.join("ng1n1");
            fs::write(&path, "").unwrap();
            fixture.file("sys/devices/pci0/nvme/nvme1/ng1n1/dev", "241:1\n");
            fixture.open(4242, &path);
        }
        fixture
    };
    let checked = |generic: bool, cover: Option<&str>, mount: &str| {
        let fixture = linked(generic);
        if let Some(cover) = cover {
            let directory = fixture.root.join(cover);
            fs::remove_dir_all(&directory).unwrap();
            fs::create_dir_all(&directory).unwrap();
        }
        fixture.mounts(&format!("{SYSFS}{mount}"));
        fixture.host.check_unused("nvme1n1").map(drop)
    };
    assert_eq!(
        checked(true, None, ""),
        Err(IdentityError::InUse("nvme1n1".into())),
        "premise: the open generic node is found through the link"
    );
    assert_eq!(
        checked(false, None, ""),
        Ok(()),
        "premise: no generic device and no cover"
    );
    assert_eq!(
        checked(false, None, "cgroup2 /sys/fs/cgroup cgroup2 rw 0 0\n"),
        Ok(()),
        "premise: no generic device and a mount beside the entry"
    );
    for cover in [
        "sys/devices/pci0/nvme/nvme1",
        "sys/devices",
        "sys/class/nvme",
    ] {
        assert_eq!(
            checked(true, Some(cover), &format!("tmpfs /{cover} tmpfs rw 0 0\n")),
            Err(IdentityError::Unverifiable("devices")),
            "an open generic node under a cover of {cover}"
        );
    }
}

/// What the runs of one ring pass reported beside a ring that holds `nvme1n1` registered, and whether the ring's change of process fell inside the first run.
struct RingReading {
    names: Option<Vec<String>>,
    /// The first run read the early process's table, then the ring changed processes, then that run read the late process's.
    moved_inside: bool,
}

/// Makes the runs of one ring pass ([`Host::ring_runs`]) while a ring that holds `nvme1n1` registered is descriptor 5 of some process at every instant. A whole pass follows its runs with a closing pass, which reads every process after the change and would report the ring whatever the runs read, so the cases judge the runs alone.
/// Three processes are listed in the order the fixture's `proc` yields them. With `moves`, the ring starts in the last-listed process; once the pass opens the middle process's many tasks, the first-listed process receives the ring (as over `SCM_RIGHTS` or by `pidfd_getfd`) and only then the last-listed one closes it. Without `moves`, the first-listed process holds the ring throughout when `early_holds`, else the last-listed one.
fn read_beside_a_moving_ring(moves: bool, early_holds: bool) -> RingReading {
    const TASKS: u32 = 20_000;
    let fixture = Fixture::new(4096);
    let proc = fixture.root.join("proc");
    for pid in [4242, 5151, 6060] {
        fixture.process(pid);
        fs::create_dir_all(proc.join(format!("{pid}/fd"))).unwrap();
        fs::create_dir_all(proc.join(format!("{pid}/fdinfo"))).unwrap();
    }
    let order: Vec<String> = fs::read_dir(&proc)
        .unwrap()
        .map(|entry| entry.unwrap().file_name().into_string().unwrap())
        .filter(|name| name.bytes().all(|byte| byte.is_ascii_digit()))
        .collect();
    let [early, middle, late] = order.as_slice() else {
        panic!("premise: the fixture lists three processes, not {order:?}");
    };
    let holder = if moves || !early_holds { late } else { early };
    hold_ring(&fixture, holder, 5, &ring_info(&["nvme1n1"]));
    // The middle process holds no ring; listing its tasks takes the pass long enough for the change.
    let tasks = proc.join(format!("{middle}/task"));
    for tid in 0..TASKS {
        fs::create_dir_all(tasks.join((100_000 + tid).to_string())).unwrap();
    }
    // The ring's link and `fdinfo` the change renames into the receiver's table, and the directory that marks its end.
    let staged = fixture.root.join("staged");
    let marks = fixture.root.join("marks");
    fs::create_dir_all(&staged).unwrap();
    fs::create_dir_all(&marks).unwrap();
    symlink("anon_inode:[io_uring]", staged.join("ring")).unwrap();
    fs::write(staged.join("info"), ring_info(&["nvme1n1"])).unwrap();

    // SAFETY: the call takes no pointer.
    let watch = unsafe { libc::inotify_init1(libc::IN_CLOEXEC) };
    assert!(
        watch >= 0,
        "{}",
        inotify_premise(io::Error::last_os_error())
    );
    let add = |path: &Path, mask: u32| {
        let path = std::ffi::CString::new(path.as_os_str().as_encoded_bytes()).unwrap();
        // SAFETY: `path` is a NUL-terminated string that outlives the call.
        let wd = unsafe { libc::inotify_add_watch(watch, path.as_ptr(), mask) };
        assert!(wd >= 0);
        wd
    };
    let middle_opened = add(&tasks, libc::IN_OPEN);
    let late_opened = add(&proc.join(format!("{late}/fd")), libc::IN_OPEN);
    let moved = add(&marks, libc::IN_CREATE);

    let mut seen = Vec::new();
    let names = thread::scope(|scope| {
        let mover = scope.spawn(|| {
            let mut seen = Vec::new();
            while !seen.contains(&middle_opened) {
                seen.extend(queued_watch_events(watch).into_iter().map(|(wd, _)| wd));
            }
            if moves {
                // The first-listed process holds the ring before the last-listed one closes it.
                fs::rename(staged.join("info"), proc.join(format!("{early}/fdinfo/5"))).unwrap();
                fs::rename(staged.join("ring"), proc.join(format!("{early}/fd/5"))).unwrap();
                fs::remove_file(proc.join(format!("{late}/fd/5"))).unwrap();
                fs::remove_file(proc.join(format!("{late}/fdinfo/5"))).unwrap();
            }
            fs::write(marks.join("moved"), "").unwrap();
            seen
        });
        let kernel = Kernel::read(&fixture.host.proc);
        let mut names = BTreeSet::new();
        let made = (fixture.host).ring_runs(kernel, &|_: &str| true, &mut names);
        seen = mover.join().unwrap();
        made.ok().map(|()| names.into_iter().collect())
    });
    // SAFETY: `watch` is an open descriptor this function owns; the calls take no pointer.
    unsafe {
        let flags = libc::fcntl(watch, libc::F_GETFL);
        assert_eq!(
            libc::fcntl(watch, libc::F_SETFL, flags | libc::O_NONBLOCK),
            0
        );
    }
    loop {
        let more = queued_watch_events(watch);
        if more.is_empty() {
            break;
        }
        seen.extend(more.into_iter().map(|(wd, _)| wd));
    }
    // SAFETY: `watch` is open and closed once.
    unsafe { libc::close(watch) };
    let at = |wd: i32| seen.iter().position(|&event| event == wd);
    RingReading {
        names,
        moved_inside: matches!(
            (at(middle_opened), at(moved), at(late_opened)),
            (Some(opened), Some(moved), Some(late)) if opened < moved && moved < late
        ),
    }
}

/// The ring pass reports "the name of every file a ring some task holds as a descriptor has registered" ([`Host::registered`]). A ring that holds the namespace registered and that changes processes during the pass, the receiver holding it before the sender closes it, is a descriptor of some task at every instant, so the pass reports the namespace. The run after the change reads the receiver, so the runs report it before any closing pass.
#[test]
fn a_ring_that_changes_processes_during_the_ring_pass_is_reported() {
    let reading = (0..5)
        .map(|_| read_beside_a_moving_ring(true, false))
        .find(|reading| reading.moved_inside)
        .expect("premise: the ring changed processes inside a first run in five tries");
    assert_eq!(
        reading.names,
        Some(vec!["nvme1n1".to_owned()]),
        "the runs missed a ring a process held throughout"
    );
}

/// The siblings without the change: the same tree reports the namespace whichever of the two processes holds the ring for the whole pass.
#[test]
fn a_ring_either_process_keeps_during_the_ring_pass_is_reported() {
    for early_holds in [true, false] {
        let reading = read_beside_a_moving_ring(false, early_holds);
        assert_eq!(
            reading.names,
            Some(vec!["nvme1n1".to_owned()]),
            "early_holds {early_holds}"
        );
    }
}

/// A process that holds the namespace open, hands it to a loop device while
/// the walk runs and takes it back before the check reads that loop device
/// the second time, keeps it in use at every instant: open in the process,
/// then backing the loop device, then open again. The first handoff happens
/// while the walk reads the uptime, a FIFO, after the first loop reading.
/// The second happens while the second loop reading reads the backing file
/// of the device listed first, a FIFO for that one read, so the device
/// listed last is detached when its turn comes and the pass read again
/// after the detach's uevent finds no loop device over the namespace. The
/// kernel sends a uevent at each handoff, so the counter the second reading
/// settles on is not the one the first reading settled on, and the check
/// retries once: the second try finds the descriptor.
#[test]
fn a_namespace_handed_to_a_loop_device_and_back_during_the_check_is_in_use() {
    use std::io::Write;
    use std::os::unix::fs::symlink;
    let fixture = Fixture::new(4096);
    fixture.file("var/disk.img", "");
    let node = fixture.host.dev.join("nvme1n1");
    let block = fixture.host.sys.join("block");
    let counter = fixture.host.sys.join("kernel/uevent_seqnum");
    for name in ["loop0", "loop1"] {
        fs::create_dir_all(block.join(name)).unwrap();
    }
    // The roles follow the order the listing yields, which the check sees too.
    let listed: Vec<_> = fs::read_dir(&block)
        .unwrap()
        .map(|entry| entry.unwrap().file_name().into_string().unwrap())
        .filter(|name| name.starts_with("loop"))
        .collect();
    let [pause, bound] = <[String; 2]>::try_from(listed).unwrap();
    let backing = |name: &str| block.join(name).join("loop/backing_file");
    fixture.loop_device(&pause, "/var/disk.img");
    fixture.open(4242, &node);
    let descriptor = fixture.host.proc.join("4242/fd/3");
    assert_eq!(fs::read_link(&descriptor).unwrap(), node, "premise");
    assert_eq!(
        fixture.host.check_unused("nvme1n1").map(drop),
        Err(IdentityError::InUse("nvme1n1".into())),
        "premise: the descriptor alone is found"
    );
    let uptime = fixture.host.proc.join("uptime");
    fs::remove_file(&uptime).unwrap();
    make_fifo(&uptime);
    let writer = {
        let (uptime, fifo, to) = (uptime.clone(), backing(&pause), backing(&bound));
        let (node, descriptor, counter) = (node.clone(), descriptor.clone(), counter.clone());
        let device = fixture.host.dev.join(&bound);
        thread::spawn(move || {
            let mut sink = fs::OpenOptions::new().write(true).open(&uptime).unwrap();
            fs::create_dir_all(to.parent().unwrap()).unwrap();
            fs::hard_link(&node, &device).unwrap();
            fs::write(&to, "/dev/nvme1n1\n").unwrap();
            fs::write(&counter, "7066\n").unwrap();
            fs::remove_file(&descriptor).unwrap();
            fs::remove_file(&fifo).unwrap();
            make_fifo(&fifo);
            fs::remove_file(&uptime).unwrap();
            fs::write(&uptime, "100.00 400.00\n").unwrap();
            let _sent = sink.write_all(b"100.00 400.00\n");
            drop(sink);
            let mut sink = fs::OpenOptions::new().write(true).open(&fifo).unwrap();
            symlink(&node, &descriptor).unwrap();
            fs::remove_dir_all(to.parent().unwrap()).unwrap();
            fs::remove_file(&device).unwrap();
            fs::write(&counter, "7067\n").unwrap();
            fs::remove_file(&fifo).unwrap();
            fs::write(&fifo, "/var/disk.img\n").unwrap();
            let _sent = sink.write_all(b"/var/disk.img\n");
        })
    };
    let asked = RefCell::default();
    let checked = (fixture.host)
        .check_unused_through("nvme1n1", true, &asked, &|_| true)
        .map(drop);
    // A check that never read a FIFO releases the writer here.
    while !writer.is_finished() {
        for fifo in [&uptime, &backing(&pause)] {
            let _reader = release(fifo);
        }
        thread::sleep(Duration::from_millis(10));
    }
    writer.join().unwrap();
    assert!(!backing(&bound).exists(), "premise: both handoffs ran");
    assert_eq!(
        fs::read_to_string(&counter).unwrap(),
        "7067\n",
        "premise: each handoff sent a uevent"
    );
    assert_eq!(fs::read_link(&descriptor).unwrap(), node, "premise");
    assert_eq!(
        fixture.host.check_unused("nvme1n1").map(drop),
        Err(IdentityError::InUse("nvme1n1".into())),
        "premise: after both handoffs the descriptor alone is found"
    );
    assert_eq!(
        (asked.take(), checked),
        (vec!["loops"], Err(IdentityError::InUse("nvme1n1".into()))),
        "(retries, answer): a namespace in use at every instant of the check was admitted"
    );
}

/// `check_unused` with `loop0` configured over the namespace, first as written and then with a tmpfs the mount table
/// lists at `covered`, which shows an empty directory there in place of the kernel's entries.
fn checked_with_covered_loop(covered: &str) -> [Result<(), IdentityError>; 2] {
    [false, true].map(|cover| {
        let fixture = Fixture::new(4096);
        fixture.loop_device("loop0", "/dev/nvme1n1");
        let mut mounts = String::from("/dev/nvme0n1p1 / xfs rw 0 0\nsysfs /sys sysfs rw 0 0\n");
        if cover {
            let directory = fixture.root.join(covered);
            fs::remove_dir_all(&directory).unwrap();
            fs::create_dir_all(&directory).unwrap();
            mounts.push_str(&format!("tmpfs /{covered} tmpfs rw 0 0\n"));
        }
        fixture.mounts(&mounts);
        fixture.host.check_unused("nvme1n1").map(drop)
    })
}

/// A loop device's backing file is read at the fixed sysfs path `block/loop<n>/loop/backing_file`, and a missing
/// entry is read as an unconfigured loop device. A mount the mount table lists over the loop device's sysfs directory
/// covers the entry, so a loop device the kernel keeps configured over the namespace cannot be read, and the check
/// cannot show the namespace unused. Without the cover the loop device refuses as in use.
#[test]
fn a_loop_device_under_a_covered_sysfs_directory_is_not_read_as_unconfigured() {
    for covered in ["sys/block/loop0", "sys/block/loop0/loop"] {
        let [uncovered, covered] = checked_with_covered_loop(covered);
        assert_eq!(
            uncovered,
            Err(IdentityError::InUse("nvme1n1".into())),
            "premise"
        );
        assert_eq!(covered, Err(IdentityError::Unverifiable("loops")));
    }
}

/// The loop devices are found by the `sys/block` listing. A mount the mount table lists at `/sys/block` shows its own
/// entries there, so one that names the namespace and no loop device hides a loop device the kernel keeps configured
/// over the namespace, and the listing cannot show the namespace unused. Without the cover the loop device refuses
/// as in use, and a mount beside the listing leaves it read.
#[test]
fn a_loop_device_a_mount_over_the_block_listing_hides_is_not_read_as_absent() {
    let checked = |cover: Option<&str>| {
        let fixture = Fixture::new(4096);
        fixture.loop_device("loop0", "/dev/nvme1n1");
        let mut mounts = String::from("/dev/nvme0n1p1 / xfs rw 0 0\nsysfs /sys sysfs rw 0 0\n");
        if let Some(cover) = cover {
            if cover == "sys/block" {
                fs::remove_dir_all(fixture.root.join("sys/block/loop0")).unwrap();
            }
            mounts.push_str(&format!("tmpfs /{cover} tmpfs rw 0 0\n"));
        }
        fixture.mounts(&mounts);
        fixture.host.check_unused("nvme1n1").map(drop)
    };
    let in_use = Err(IdentityError::InUse("nvme1n1".into()));
    assert_eq!(checked(None), in_use, "premise");
    assert_eq!(
        checked(Some("sys/block_spare")),
        in_use,
        "a mount beside the listing"
    );
    assert_eq!(
        checked(Some("sys/block")),
        Err(IdentityError::Unverifiable("partitions")),
        "a loop device under a covered block listing admitted"
    );
}

/// The kernel lists a loop device in `sys/block` as a link into `sys/devices`, and the mount table names a mount over
/// the device's directory, or over a directory above it, by the link's target. The covered entry is judged at that
/// target too, including when the cover hides the target itself and leaves the link dangling.
#[test]
fn a_loop_device_covered_at_or_above_its_link_target_is_not_read_as_unconfigured() {
    for covered in [
        "sys/devices/virtual/block/loop0",
        "sys/devices/virtual/block",
        "sys/devices/virtual",
    ] {
        let fixture = Fixture::new(4096);
        fixture.loop_device("loop0", "/dev/nvme1n1");
        let device = fixture.root.join("sys/devices/virtual/block/loop0");
        fs::create_dir_all(device.parent().unwrap()).unwrap();
        fs::rename(fixture.root.join("sys/block/loop0"), &device).unwrap();
        std::os::unix::fs::symlink(
            "../devices/virtual/block/loop0",
            fixture.root.join("sys/block/loop0"),
        )
        .unwrap();
        let table = "/dev/nvme0n1p1 / xfs rw 0 0\nsysfs /sys sysfs rw 0 0\n";
        fixture.mounts(table);
        assert_eq!(
            fixture.host.check_unused("nvme1n1").map(drop),
            Err(IdentityError::InUse("nvme1n1".into())),
            "premise under {covered}"
        );
        let directory = fixture.root.join(covered);
        fs::remove_dir_all(&directory).unwrap();
        fs::create_dir_all(&directory).unwrap();
        fixture.mounts(&format!("{table}tmpfs /{covered} tmpfs rw 0 0\n"));
        assert_eq!(
            fixture.host.check_unused("nvme1n1").map(drop),
            Err(IdentityError::Unverifiable("loops")),
            "{covered}"
        );
    }
}

/// The cover refusal is scoped to a mount that can hide the entry: an unconfigured loop device under no other mount,
/// under a tmpfs beside its directory, or under a tmpfs that a whole sysfs stacked at `/sys` by its parent link
/// hides in turn, leaves the namespace unused. A later sysfs at `/sys` with no parent link to the first leaves the
/// mount on top there to the order of the list, and the check cannot verify its first read.
#[test]
fn an_unconfigured_loop_device_no_mount_covers_leaves_the_namespace_unused() {
    let root_and_sysfs = "/dev/nvme0n1p1 / xfs rw 0 0\nsysfs /sys sysfs rw 0 0\n";
    let listed = |extra: &str| mountinfo(&format!("{root_and_sysfs}{extra}"), "/");
    let stacked =
        format!("{OWN_SYS_ROOT}22 21 0:40 / /sys/block/loop0 rw - tmpfs tmpfs rw\n{STACKED_SYS}");
    let unlinked = listed("tmpfs /sys/block/loop0 tmpfs rw 0 0\nsysfs /sys sysfs rw 0 0\n");
    for (table, unused) in [
        (listed(""), Ok(())),
        (listed("tmpfs /sys/block/loop1 tmpfs rw 0 0\n"), Ok(())),
        (listed("tmpfs /mnt/sys/block/loop0 tmpfs rw 0 0\n"), Ok(())),
        (stacked, Ok(())),
        (unlinked, Err(IdentityError::Unverifiable("dev"))),
    ] {
        let fixture = Fixture::new(4096);
        fs::create_dir_all(fixture.root.join("sys/block/loop0/loop")).unwrap();
        fixture.table(&table);
        assert_eq!(
            fixture.host.check_unused("nvme1n1").map(drop),
            unused,
            "{table:?}"
        );
    }
}

/// Judging a loop device's link target is scoped to that target: an unconfigured loop device listed by a link into
/// `sys/devices` leaves the namespace unused under a tmpfs beside its target directory.
#[test]
fn an_unconfigured_linked_loop_device_beside_a_covered_directory_leaves_the_namespace_unused() {
    let fixture = Fixture::new(4096);
    fs::create_dir_all(fixture.root.join("sys/devices/virtual/block/loop0/loop")).unwrap();
    fs::create_dir_all(fixture.root.join("sys/devices/virtual/block/loop1")).unwrap();
    std::os::unix::fs::symlink(
        "../devices/virtual/block/loop0",
        fixture.root.join("sys/block/loop0"),
    )
    .unwrap();
    fixture.mounts("/dev/nvme0n1p1 / xfs rw 0 0\nsysfs /sys sysfs rw 0 0\ntmpfs /sys/devices/virtual/block/loop1 tmpfs rw 0 0\n",
    );
    assert_eq!(fixture.host.check_unused("nvme1n1").map(drop), Ok(()));
}

/// A ring that lists the namespace is held at every instant of the check
/// while a thread execs with it in each of the check's first four
/// readings, and the check finds it. The check reads the rings before and
/// after the descriptor walk, each time in two runs over the process table
/// and then in its closing passes; each run and each closing pass reads
/// every process, and is a reading here. Thread 4243 holds the ring in a
/// private table and execs, so the ring comes under the process's ID and
/// the thread's entry goes. The process then starts a thread without
/// `CLONE_FILES`, which gets a copy of the table, and closes the ring in
/// its own table and opens an empty one. That thread execs in the next
/// reading, and so on through the check's first four readings. Each exec
/// comes after a reading read the table under the process's ID for the
/// last time before it lists the threads, so readings that read that
/// table only before the threads find the ring in none of those four.
///
/// A listener holds each ring reading inside its opens of the two
/// processes' ring records, and the fixture times the moves by those
/// opens. A reading reads the process's table twice before it lists the
/// threads, and each exec comes at the second of those opens of the
/// process's empty ring: the case puts the record of the ring that lists
/// the namespace at the path, and the held reader reads the empty table
/// of the file it opened. The start of a thread comes at an open of the
/// ring of process 5000, the first such open after an exec: that is after
/// one reading listed the threads of 4242 and before the next reads its
/// table, in whichever order a reading lists the two processes.
#[test]
fn a_ring_a_thread_execs_with_in_each_ring_reading_is_in_use() {
    exact_child::run(
        "bind::identity_tests::a_ring_a_thread_execs_with_in_each_ring_reading_is_in_use",
        CHILD_DEADLINE,
        a_thread_execs_with_the_ring_in_each_ring_reading,
    );
}

fn a_thread_execs_with_the_ring_in_each_ring_reading() {
    /// The moves of the ring: an exec in each of the check's first four
    /// readings and the start of a thread between two.
    const MOVES: u8 = 7;
    /// The ID of the thread that execs in the first reading; the thread
    /// of each later reading has the next ID.
    const FIRST: usize = 4243;

    let fixture = Fixture::new(4096);
    let root = fixture.root.clone();
    let process = fixture.host.proc.join("4242");
    hold_ring(&fixture, "4242", 5, &ring_info(&[]));
    hold_ring(&fixture, "4242/task/4243", 5, &ring_info(&["nvme1n1"]));
    hold_ring(&fixture, "5000", 5, &ring_info(&[]));
    assert_eq!(
        fixture.host.check_unused("nvme1n1").map(drop),
        Err(IdentityError::InUse("nvme1n1".into())),
        "premise: the ring in the first thread's table is found"
    );
    let info = fs::canonicalize(process.join("fdinfo/5")).unwrap();
    let other_info = fs::canonicalize(fixture.host.proc.join("5000/fdinfo/5")).unwrap();
    // Puts a link to `file` at `at` in one step.
    let place = {
        let staged = root.join("staged");
        move |file: &Path, at: &Path| {
            fs::hard_link(file, &staged).unwrap();
            fs::rename(&staged, at).unwrap();
        }
    };
    let held = root.join("held");
    fs::write(&held, ring_info(&["nvme1n1"])).unwrap();
    let empty = root.join("empty");
    fs::write(&empty, ring_info(&[])).unwrap();
    // The moves made so far: an odd count after an exec, an even one after
    // the start of the next thread.
    let mut moves = 0u8;
    // The opens of the process's empty ring since a thread last started.
    let mut opens = 0u8;
    let checked = held_at_opens(
        || fixture.host.check_unused("nvme1n1").map(drop),
        |open| {
            let empty_ring = moves.is_multiple_of(2);
            // The reading the next exec falls in, counted from zero. The
            // thread that execs in it has the ID `FIRST + reading`.
            let reading = usize::from(moves).div_ceil(2);
            if open == info && empty_ring {
                opens += 1;
                if opens == 2 {
                    // The exec: the thread's table, with the ring that
                    // lists the namespace as descriptor 5, becomes the
                    // process's, and the thread's own entry goes.
                    place(&held, &info);
                    let thread = format!("task/{}", FIRST + reading);
                    fs::remove_dir_all(process.join(thread)).unwrap();
                    moves += 1;
                }
            } else if open == other_info && !empty_ring && moves < MOVES {
                // The process starts a thread on a copy of its table,
                // closes its own descriptor for the ring and opens an
                // empty ring, which takes the freed number.
                let thread = process.join(format!("task/{}", FIRST + reading));
                fs::create_dir_all(thread.join("fd")).unwrap();
                // Start tick 0, as the fixture gives the first thread.
                let stat = format!("{} (thread) S{} 0\n", FIRST + reading, " 0".repeat(18));
                fs::write(thread.join("stat"), stat).unwrap();
                fs::create_dir_all(thread.join("fdinfo")).unwrap();
                fs::hard_link(&held, thread.join("fdinfo/5")).unwrap();
                // The file the descriptor names, as `hold_ring` gives a
                // table: an open descriptor always resolves.
                fs::write(thread.join("fd/anon_inode:[io_uring]"), "").unwrap();
                symlink("anon_inode:[io_uring]", thread.join("fd/5")).unwrap();
                place(&empty, &info);
                opens = 0;
                moves += 1;
            }
        },
    );
    assert_eq!(
        moves, MOVES,
        "premise: every exec and every start of a thread came during the check"
    );
    assert_eq!(
        fixture.host.check_unused("nvme1n1").map(drop),
        Err(IdentityError::InUse("nvme1n1".into())),
        "premise: after the last exec the ring in the process's table is found"
    );
    assert_eq!(
        checked,
        Err(IdentityError::InUse("nvme1n1".into())),
        "a namespace a ring held at every instant of the check was admitted"
    );
}

/// How one in-use check ended beside an RNBD export of `nvme1n1` or its partition `nvme1n1p2`, and where the three changes of export fell among the check's readings of the export listing.
struct ExportCheck {
    checked: Result<(), IdentityError>,
    /// A reading had returned its first entries, then the export changed to the namespace, then the reading returned more; the process walk began, and the export changed back to the partition before the listing was read again; then a reading had returned its first entries, the export changed to the namespace again, and the reading returned more.
    moved_inside: bool,
    /// Where the namespace's export lists after the last change, counted from the first entry.
    namespace_at: Option<usize>,
    /// The partition whose export the check began beside.
    partition: String,
}

/// The names a directory lists, in the order of one listing.
fn listed(directory: &Path) -> Vec<String> {
    fs::read_dir(directory)
        .unwrap()
        .map(|entry| entry.unwrap().file_name().into_string().unwrap())
        .collect()
}

/// The order one directory lists its entries in, as far as [`check_beside_a_moving_export`] builds on it. The order belongs to the file system that holds the directory.
enum ListingOrder {
    /// The newest entry lists first, as on tmpfs.
    NewestFirst,
    /// The names alone decide the order, as on ext4, which lists by a hash of each name that it keys with a seed of the one file system. `partition` is the partition of `nvme1n1`, of sixteen, whose name lists last, after the namespace's.
    ByName { partition: String },
    /// Neither of the two, and a new entry comes to list first once the first-listed entry is removed: it takes the free slot at the front, as on xfs. [`a_new_entry_takes_the_front_slot`] reads that, and the fixture asserts it again where it builds on it.
    BySlot,
}

/// The partition whose name lists last in `order`, a by-name listing of the namespace's name and its partitions', or `None` where the namespace's name lists last: no export of a partition then lists after the namespace's.
fn last_listed_partition(order: &[String]) -> Option<&str> {
    order
        .last()
        .map(String::as_str)
        .filter(|&last| last != "nvme1n1")
}

/// The name a directory lists first, or `None` for an empty one.
fn first_listed(directory: &Path) -> Option<String> {
    let entry = fs::read_dir(directory).unwrap().next()?.unwrap();
    Some(entry.file_name().into_string().unwrap())
}

/// Whether a new entry of a directory comes to list first once the directory's first-listed entry is removed. The call makes `directory` with enough entries that it has left the forms a file system keeps a short directory in, removes the first-listed, and makes new entries until one lists first: on xfs a new entry of the same size takes a later free slot first, and the front one once those are filled. Where none of the new entries lists first, a new entry lists behind the older ones. The call removes `directory` again.
fn a_new_entry_takes_the_front_slot(directory: &Path) -> bool {
    const ENTRIES: u32 = 2_000;
    const FILLERS: u32 = 10_000;
    for entry in 0..ENTRIES {
        fs::create_dir_all(directory.join(format!("nvme0n{entry}"))).unwrap();
    }
    let first = first_listed(directory).unwrap();
    fs::remove_dir(directory.join(first)).unwrap();
    let took = (0..FILLERS).any(|filler| {
        let name = format!("nvme2n{filler}");
        fs::create_dir(directory.join(&name)).unwrap();
        first_listed(directory).as_ref() == Some(&name)
    });
    fs::remove_dir_all(directory).unwrap();
    took
}

fn listing_probe(base: &Path) -> PathBuf {
    crate::scratch::own_dir(base, "listing-order", 0o700)
}

#[test]
fn the_listing_order_probe_is_private_under_an_open_umask() {
    exact_child::run(
        "bind::identity_tests::the_listing_order_probe_is_private_under_an_open_umask",
        CHILD_DEADLINE,
        || {
            use std::os::unix::fs::PermissionsExt;
            // SAFETY: `umask` accepts any `mode_t` value. The dedicated child confines the process-wide mask
            // change to this case.
            unsafe { libc::umask(0) };
            let probe = listing_probe(&temp_base());
            let mode = fs::symlink_metadata(&probe).unwrap().permissions().mode() & 0o7777;
            fs::remove_dir(&probe).unwrap();
            assert_eq!(mode, 0o700, "the probe admits its owner alone");
        },
    );
}

/// Reads the order a directory under `base` lists in, from directories it makes there and removes again. `None` where the fixture cannot be built on the order, which is a fixed property of the file system in both cases. In one the names alone decide the order and the namespace's name lists after each of its sixteen partitions', one seed in seventeen on ext4: a fixture there cannot list a partition's export after the namespace's. In the other a new entry lists behind every older one, as on a tmpfs that lists the oldest entry first: a fixture there cannot make the namespace's export ahead of a reading's position.
fn listing_order(base: &Path) -> Option<ListingOrder> {
    let probe = listing_probe(base);
    let probed = |made: &[String]| -> Vec<String> {
        let directory = probe.join("made");
        for name in made {
            fs::create_dir_all(directory.join(name)).unwrap();
        }
        let order = listed(&directory);
        fs::remove_dir_all(&directory).unwrap();
        order
    };
    let ascending: Vec<String> = (0..8).map(|entry| entry.to_string()).collect();
    let descending: Vec<String> = ascending.iter().rev().cloned().collect();
    let order = probed(&ascending);
    // Two directories that make the same entries in opposite orders list them alike only where the names alone decide the order.
    let found = if order == probed(&descending) {
        let names: Vec<String> = (1..=16)
            .map(|number| format!("nvme1n1p{number}"))
            .chain(["nvme1n1".to_owned()])
            .collect();
        last_listed_partition(&probed(&names)).map(|partition| ListingOrder::ByName {
            partition: partition.to_owned(),
        })
    } else if order == descending {
        Some(ListingOrder::NewestFirst)
    } else if a_new_entry_takes_the_front_slot(&probe.join("slot")) {
        Some(ListingOrder::BySlot)
    } else {
        None
    };
    fs::remove_dir_all(&probe).unwrap();
    found
}

/// [`last_listed_partition`] takes the partition that lists last, and none from a listing that ends with the namespace's name: the fixture's export of a partition has to list after the namespace's.
#[test]
fn the_export_fixture_takes_a_partition_that_lists_after_the_namespace() {
    let order = |names: &[&str]| -> Vec<String> { names.iter().map(ToString::to_string).collect() };
    assert_eq!(
        last_listed_partition(&order(&["nvme1n1p3", "nvme1n1", "nvme1n1p1", "nvme1n1p2"])),
        Some("nvme1n1p2")
    );
    assert_eq!(
        last_listed_partition(&order(&["nvme1n1p3", "nvme1n1p1", "nvme1n1p2", "nvme1n1"])),
        None
    );
}

/// Runs [`Host::check_unused`] on `nvme1n1` once while the RNBD server exports the namespace or one of its partitions at every instant: `nvme1n1p2`, or on a filesystem that lists entries by name the partition there named to list after the namespace.
/// The listing holds many exports of other devices, which take one reading long enough for a change, and the partition's export lists in its second half. With `moves`, the export changes three times, each new export created before the old one ends. Once the check's first reading has returned its first entries, the namespace's export is created at the front of the listing, and the partition's ends. Once the process walk has opened `proc`, the partition's export is created again, in the second half, and the namespace's ends, while the walk waits at its read of the uptime, a FIFO here. Once the next reading after that has returned its first entries, the export changes to the namespace as the first time. On the kernel the listing is ordered by name hash, so an export created during a reading lists before the reading's position whenever its hash is lower; the front of the listing stands in for that order. Without `moves` the partition's export stays.
/// Where a new entry lists depends on the filesystem that holds the fixture. Where the newest entry lists first, as on tmpfs, a new export is at the front, and the partition's is put in the second half by more entries of other devices made after it. Where entries list by their names alone, as on ext4, which orders by name hash, the partition is the one of sixteen whose name lists last after the namespace's, and only names of other devices that list after the namespace's are kept, until more than half of them list before the partition's. Otherwise the directory keeps one free entry slot, at the front of the listing, which the namespace's export takes and frees again, and the partition's export is made while the slot is taken, so it lists after the other exports.
/// Of the file system that holds `base` the fixture rests on that order alone, and reads it before it builds on it ([`listing_order`]). `None` where the fixture cannot be built under `base`: where `listing_order` reads an order it cannot build on, and where a by-name order puts no more than half of `OTHERS` names between the namespace's and the partition's among sixteen times `OTHERS` names made, which the file system's seed decides and only the making shows. An order that is neither by name nor newest first gives a new entry the front slot the fixture freed, which the fixture asserts where it builds. Where the host's scheduling puts the changes among the check's readings is a premise of the two cases that run the fixture, each over five tries under the first base that holds it ([`on_a_base_that_holds_the_fixture`]).
fn check_beside_a_moving_export(base: &Path, moves: bool) -> Option<ExportCheck> {
    use std::io::Write;
    const OTHERS: u32 = 50_000;
    const DEVICES: &str = "sys/class/rnbd-server/ctl/devices";
    let order = listing_order(base)?;
    let fixture = Fixture::under(base, 4096);
    let devices = fixture.root.join(DEVICES);
    let by_name = matches!(order, ListingOrder::ByName { .. });
    let newest_first = matches!(order, ListingOrder::NewestFirst);
    fs::create_dir_all(&devices).unwrap();
    let partition = match order {
        ListingOrder::ByName { partition } => partition,
        ListingOrder::NewestFirst | ListingOrder::BySlot => "nvme1n1p2".to_owned(),
    };
    fixture.partition("nvme1n1", &partition);
    let export = |device: &str| {
        let session = devices.join(device).join("sessions/client1");
        fs::create_dir_all(&session).unwrap();
        fs::write(session.join("mapping_path"), "volume\n").unwrap();
    };
    let others = AtomicU32::new(0);
    let other = || {
        let other = others.fetch_add(1, Ordering::Relaxed);
        fs::create_dir_all(devices.join(format!("nvme0n{other}"))).unwrap();
    };
    // The export of `to` begins before the export of `from` ends. The export of the partition, made `back`, lists in the second half.
    let change = |from: &str, to: &str, back: bool| {
        export(to);
        if back && newest_first {
            (0..OTHERS / 2 + 1).for_each(|_| other());
        }
        fs::remove_dir_all(devices.join(from)).unwrap();
    };
    if newest_first {
        export(&partition);
        (0..OTHERS).for_each(|_| other());
    } else if by_name {
        // A stand-in for the namespace's export lists where its export will; other devices' exports are made, and those that list before the stand-in removed, until more than half of `OTHERS` list between it and the partition's.
        export(&partition);
        fs::create_dir(devices.join("nvme1n1")).unwrap();
        loop {
            let order = listed(&devices);
            let at = |device: &str| order.iter().position(|name| name == device).unwrap();
            let namespace = at("nvme1n1");
            for name in &order[..namespace] {
                fs::remove_dir(devices.join(name)).unwrap();
            }
            if at(&partition) - namespace > OTHERS as usize / 2 + 1 {
                break;
            }
            if others.load(Ordering::Relaxed) >= 16 * OTHERS {
                // The seed puts the partition's name too close behind the namespace's for half of `OTHERS` names to list between them.
                return None;
            }
            (0..OTHERS / 2).for_each(|_| other());
        }
        fs::remove_dir(devices.join("nvme1n1")).unwrap();
    } else {
        (0..OTHERS).for_each(|_| other());
        export(&partition);
        // Leave one free entry slot, at the front of the listing, by freeing the first-listed export and then filling every later slot: each filler of the same entry size takes a later free slot first, and the first that lists first took the front one and is removed again.
        let first = first_listed(&devices).unwrap();
        assert!(
            first.starts_with("nvme0n"),
            "premise: the export of another device lists first, not {first}"
        );
        fs::remove_dir(devices.join(first)).unwrap();
        for filler in 0.. {
            assert!(filler < 10_000, "premise: a filler took the front slot");
            let name = format!("nvme2n{filler}");
            fs::create_dir(devices.join(&name)).unwrap();
            if first_listed(&devices).as_ref() == Some(&name) {
                fs::remove_dir(devices.join(&name)).unwrap();
                break;
            }
        }
    }
    let late = |device: &str| {
        listed(&devices).iter().position(|name| name == device) > Some(OTHERS as usize / 2)
    };
    assert!(
        late(&partition),
        "premise: the partition's export lists in the second half"
    );
    // The first two changes, made once before the check, leave the listing as it began: the partition's export in the second half and, where entries take free slots, the front slot free.
    change(&partition, "nvme1n1", false);
    assert_eq!(
        first_listed(&devices).as_deref(),
        Some("nvme1n1"),
        "premise: a new export of the namespace lists first"
    );
    change("nvme1n1", &partition, true);
    assert!(
        late(&partition),
        "premise: the partition's export lists in the second half after it changes back"
    );
    let marks = fixture.root.join("marks");
    fs::create_dir_all(&marks).unwrap();
    let ended = fixture.root.join("ended");
    fs::create_dir_all(&ended).unwrap();
    // The walk reads the uptime once, after it opened `proc` and before it reads any descriptor table; a FIFO here holds the check there until the change back has been made.
    let uptime = fixture.host.proc.join("uptime");
    make_fifo(&uptime);

    // SAFETY: the call takes no pointer.
    let watch = unsafe { libc::inotify_init1(libc::IN_CLOEXEC) };
    assert!(
        watch >= 0,
        "{}",
        inotify_premise(io::Error::last_os_error())
    );
    let add = |path: &Path, mask: u32| {
        let path = std::ffi::CString::new(path.as_os_str().as_encoded_bytes()).unwrap();
        // SAFETY: `path` is a NUL-terminated string that outlives the call.
        let wd = unsafe { libc::inotify_add_watch(watch, path.as_ptr(), mask) };
        assert!(wd >= 0);
        wd
    };
    // Each `getdents` call on the listing queues one access of the directory itself.
    let read_some = (add(&devices, libc::IN_ACCESS), true);
    // The process walk opens `proc` itself; the check reads the export listing once more only after the walk.
    let walked = (add(&fixture.root.join("proc"), libc::IN_OPEN), true);
    let moved = (add(&marks, libc::IN_CREATE), false);
    // An entry here ends the mover's wait when the check returned before the event it waits for.
    let stopped = (add(&ended, libc::IN_CREATE), false);

    let mut seen = Vec::new();
    let checked = thread::scope(|scope| {
        let mover = scope.spawn(|| {
            let mut seen = Vec::new();
            let mut read = 0;
            // For the change `back`, once the awaited event came, the mover opens the uptime, which waits until the walk opens it, and writes it only after the change.
            let steps = [
                (read_some, false, partition.as_str(), "nvme1n1"),
                (walked, true, "nvme1n1", partition.as_str()),
                (read_some, false, partition.as_str(), "nvme1n1"),
            ];
            for (step, (awaited, back, from, to)) in steps.into_iter().enumerate() {
                // Only an event queued after the last step's wait ended counts for this one.
                loop {
                    if let Some(at) = seen[read..].iter().position(|&event| event == awaited) {
                        read += at + 1;
                        break;
                    }
                    if seen[read..].contains(&stopped) {
                        return seen;
                    }
                    read = seen.len();
                    seen.extend(queued_watch_events(watch));
                }
                let held = back.then(|| OpenOptions::new().write(true).open(&uptime).unwrap());
                if moves {
                    change(from, to, back);
                }
                fs::write(marks.join(step.to_string()), "").unwrap();
                if let Some(mut held) = held {
                    let _sent = held.write_all(b"100.00 400.00\n");
                }
            }
            seen
        });
        let checked = fixture.host.check_unused("nvme1n1").map(drop);
        fs::write(ended.join("check"), "").unwrap();
        // A check that never read the uptime releases the mover's wait for it here.
        let _reader = OpenOptions::new()
            .read(true)
            .custom_flags(libc::O_NONBLOCK)
            .open(&uptime)
            .unwrap();
        seen = mover.join().unwrap();
        checked
    });
    // SAFETY: `watch` is an open descriptor this function owns; the calls take no pointer.
    unsafe {
        let flags = libc::fcntl(watch, libc::F_GETFL);
        assert_eq!(
            libc::fcntl(watch, libc::F_SETFL, flags | libc::O_NONBLOCK),
            0
        );
    }
    loop {
        let more = queued_watch_events(watch);
        if more.is_empty() {
            break;
        }
        seen.extend(more);
    }
    // SAFETY: `watch` is open and closed once.
    unsafe { libc::close(watch) };
    let marks: Vec<usize> = (0..seen.len()).filter(|&at| seen[at] == moved).collect();
    let moved_inside = match marks.as_slice() {
        &[first, back, last] => {
            let walk = seen[first..back].iter().position(|&event| event == walked);
            seen[..first].contains(&read_some)
                && walk.is_some_and(|walk| {
                    seen[first..first + walk].contains(&read_some)
                        && !seen[first + walk..back].contains(&read_some)
                })
                && seen[back..last].contains(&read_some)
                && seen[last..].contains(&read_some)
        }
        _ => false,
    };
    Some(ExportCheck {
        checked,
        moved_inside,
        namespace_at: listed(&devices).iter().position(|name| name == "nvme1n1"),
        partition,
    })
}

/// The export fixture tries the scratch base first, then `/dev/shm` if it is a distinct tmpfs base.
fn export_bases() -> Vec<PathBuf> {
    let temp = temp_base();
    let shm = tmpfs_or_temp_dir();
    if shm == temp {
        vec![temp]
    } else {
        vec![temp, shm]
    }
}

/// What a case of the export fixture reports where no base holds the fixture.
const NO_BASE_HOLDS_THE_EXPORT_FIXTURE: &str = "not run: neither the scratch base nor `/dev/shm` lists its entries in an order the export fixture can be built on";

/// Runs `check` under the first of `bases` that holds its fixture, up to five times there, and returns the first run that `placed` what the case needs placed. A run answers `None` where the file system under its base cannot hold the fixture, which is fixed for the base, so the first run under a base decides: the next base is then taken, and the answer is `None` where no base holds the fixture.
///
/// # Panics
///
/// With `premise`, if none of the five runs under the base that holds the fixture placed it.
fn on_a_base_that_holds_the_fixture<T>(
    bases: &[PathBuf],
    check: impl Fn(&Path) -> Option<T>,
    placed: impl Fn(&T) -> bool,
    premise: &str,
) -> Option<T> {
    bases.iter().find_map(|base| {
        let mut runs = (0..5).map_while(|_| check(base)).peekable();
        runs.peek()?;
        Some(runs.find(&placed).expect(premise))
    })
}

/// [`on_a_base_that_holds_the_fixture`] leaves a base whose first run answers that it cannot hold the fixture, without a second run there, and takes the next; under a base that holds the fixture it returns the first of the runs that placed; and it answers `None` where no base holds the fixture.
#[test]
fn the_export_fixture_takes_the_first_base_that_holds_it() {
    let bases = [PathBuf::from("seeded"), PathBuf::from("ordered")];
    let left = AtomicU32::new(0);
    let check = |base: &Path| {
        if base == Path::new("seeded") {
            left.fetch_add(1, Ordering::Relaxed);
            None
        } else {
            Some(base.to_path_buf())
        }
    };
    assert_eq!(
        on_a_base_that_holds_the_fixture(&bases, check, |_| true, "premise"),
        Some(PathBuf::from("ordered"))
    );
    assert_eq!(left.load(Ordering::Relaxed), 1);
    let runs = AtomicU32::new(0);
    assert_eq!(
        on_a_base_that_holds_the_fixture(
            &bases[1..],
            |_| Some(runs.fetch_add(1, Ordering::Relaxed)),
            |&run| run == 3,
            "premise"
        ),
        Some(3)
    );
    assert_eq!(
        on_a_base_that_holds_the_fixture(&bases, |_| None::<u32>, |_| true, "premise"),
        None
    );
}

/// [`Host::check_unused`] refuses a namespace "exported ... by the RNBD server", and a namespace with an exported partition. It reads the export listing before the process walk and after it. An export of the partition that is replaced by an export of the whole namespace during the reading before the walk, replaced by one of the partition during the walk, and replaced by one of the namespace again during the reading after it, each new export created before the old one ends, exports the namespace's blocks at every instant, so the check refuses it wherever its readings of the export listing fall. Of the host the case rests on what its fixture does: [`check_beside_a_moving_export`] states it. On a host where neither base holds the fixture the scenario cannot be made: the case reports that it did not run and asserts nothing.
#[test]
fn an_rnbd_export_that_moves_from_a_partition_to_the_namespace_during_the_check_is_in_use() {
    let Some(check) = on_a_base_that_holds_the_fixture(
        &export_bases(),
        |base| check_beside_a_moving_export(base, true),
        |check| check.moved_inside && check.namespace_at.is_some_and(|at| at < 100),
        "premise: in five tries each change to the namespace fell inside a reading, the namespace's export before its position, and the change back fell between the walk's start and the next reading",
    ) else {
        eprintln!("{NO_BASE_HOLDS_THE_EXPORT_FIXTURE}");
        return;
    };
    assert_eq!(
        check.checked,
        Err(IdentityError::InUse("nvme1n1".to_owned())),
        "the check admitted a namespace the RNBD server exported throughout"
    );
}

/// The sibling of [`an_rnbd_export_that_moves_from_a_partition_to_the_namespace_during_the_check_is_in_use`] with the partition's export left in place: the same listing and the same readings refuse the partition. It rests on the host as its sibling does, through the one fixture, and reports that it did not run where its sibling does.
#[test]
fn an_rnbd_export_of_a_partition_that_stays_during_the_check_is_in_use() {
    let Some(check) = on_a_base_that_holds_the_fixture(
        &export_bases(),
        |base| check_beside_a_moving_export(base, false),
        |check| check.moved_inside,
        "premise: in five tries the marks fell where the changes fall",
    ) else {
        eprintln!("{NO_BASE_HOLDS_THE_EXPORT_FIXTURE}");
        return;
    };
    assert_eq!(check.checked, Err(IdentityError::InUse(check.partition)),);
}

/// A serial is padded with spaces alone, so a serial field that holds a tab
/// or a no-break space beside `vol0123abcd` states another serial, and
/// resolving `vol-0123abcd` answers `NotFound`. Each case first resolves the
/// controller under its well-formed serial, so the serial field alone
/// decides the refusal. Every case is resolved, and the cases that answer
/// anything else are reported together.
#[test]
fn a_serial_that_is_the_volume_id_only_after_a_tab_or_no_break_space_is_removed_is_not_found() {
    // A short volume ID, so its serial and the added character fit within
    // the field's 20 bytes.
    let volume = "vol-0123abcd";
    let resolved: Vec<_> = [
        "\tvol0123abcd        \n",
        "vol0123abcd\t        \n",
        "vol0123abcd\u{a0}      \n",
    ]
    .into_iter()
    .filter_map(|serial| {
        let fixture = Fixture::new(4096);
        fixture.controller("nvme2", "0000:00:1e.0", "vol0123abcd", 4096);
        assert!(fixture.host.resolve(&DeviceRequest::ebs(volume)).is_ok());
        fixture.file("sys/class/nvme/nvme2/serial", serial);
        let found = fixture
            .host
            .resolve(&DeviceRequest::ebs(volume))
            .map(|found| found.bdf);
        (found != Err(IdentityError::NotFound)).then_some((serial, found))
    })
    .collect();
    assert_eq!(
        resolved,
        [],
        "no controller's serial is the volume ID, so each resolution answers NotFound"
    );
}

/// A model is padded with spaces alone, so a model field that holds a tab
/// before the EBS model, after it or after its padding, or a no-break space
/// after it, states another model, and resolving the controller's volume
/// answers `KindModel`. Each case first resolves the controller under the EBS
/// model, so the model field alone decides the refusal. Every case is
/// resolved, and the cases that answer anything else are reported together.
#[test]
fn a_model_that_is_the_ebs_model_only_after_a_tab_or_no_break_space_is_removed_is_not_ebs() {
    let volume = "vol-0123abcd";
    let ebs = ControllerIdentity::EBS.model;
    let mut accepted = Vec::new();
    for model in [
        format!("\t{ebs}             \n"),
        format!("{ebs}\t             \n"),
        format!("{ebs}             \t\n"),
        format!("{ebs}\u{a0}            \n"),
    ] {
        let fixture = Fixture::new(4096);
        fixture.controller("nvme2", "0000:00:1e.0", "vol0123abcd", 4096);
        assert!(fixture.host.resolve(&DeviceRequest::ebs(volume)).is_ok());
        fixture.file("sys/class/nvme/nvme2/model", &model);
        let answer = fixture
            .host
            .resolve(&DeviceRequest::ebs(volume))
            .map(|found| found.bdf);
        if !matches!(
            answer,
            Err(IdentityError::KindModel {
                kind: DeviceKind::Ebs,
                ..
            })
        ) {
            accepted.push((model, answer));
        }
    }
    assert_eq!(accepted, [], "models resolved as an EBS volume's");
}

/// The target of the kernel's own class link `sys/class/rnbd-server/ctl`.
const OWN: &str = "../../devices/virtual/rnbd-server/ctl";

/// The target of the link a mount at `sys/class/rnbd-server` shows as `ctl`: the directory of
/// another class, as `mount --bind /sys/class/rnbd-client /sys/class/rnbd-server` shows it.
const OTHER: &str = "../../devices/virtual/rnbd-client/ctl";

/// The target of the link a mount at `sys/devices/virtual/rnbd-server` shows as `ctl`.
const BESIDE: &str = "../rnbd-client/ctl";

/// The path the binder reads the export listing by, and the same listing named by its
/// directory under `sys/devices`.
const BY_CLASS: &str = "class/rnbd-server/ctl/devices";
const BY_DEVICE: &str = "devices/virtual/rnbd-server/ctl/devices";

/// A fixture host with the directory `sys/devices/virtual/rnbd-client/ctl`, which no mount
/// covers, whose `sys/class/rnbd-server/ctl` is the link `class` when one is given, whose
/// `sys/devices/virtual/rnbd-server/ctl` is the link `device` when one is given and else the
/// directory of a server that exports nvme1n1, and whose mount table ends with `mounted`.
fn host(class: Option<&str>, device: Option<&str>, mounted: &str) -> Fixture {
    let fixture = Fixture::new(4096);
    fs::create_dir_all(fixture.root.join("sys/devices/virtual/rnbd-client/ctl")).unwrap();
    fs::create_dir_all(fixture.root.join("sys/devices/virtual/rnbd-server")).unwrap();
    fs::create_dir_all(fixture.root.join("sys/class/rnbd-server")).unwrap();
    match device {
        Some(device) => {
            symlink(
                device,
                fixture.root.join("sys/devices/virtual/rnbd-server/ctl"),
            )
            .unwrap();
        }
        None => fixture.file(
            "sys/devices/virtual/rnbd-server/ctl/devices/nvme1n1/sessions/client1/mapping_path",
            "volume\n",
        ),
    }
    if let Some(class) = class {
        symlink(class, fixture.root.join("sys/class/rnbd-server/ctl")).unwrap();
    }
    fixture.mounts(&format!(
        "/dev/nvme0n1p1 / xfs rw 0 0\nsysfs /sys sysfs rw 0 0\n{mounted}"
    ));
    fixture
}

/// Whether `Host::shown` refuses `listing`, a path below `sys`, as unreadable: with an error of
/// a kind other than `NotFound`.
fn refused(fixture: &Fixture, listing: &str) -> bool {
    let entry = fixture.host.sys.join(listing);
    let text = fixture.host.mount_table().unwrap();
    let mounts = super::identity::Mounts::of(&text, &fixture.host).unwrap();
    matches!(fixture.host.shown(&mounts, &entry), Err(error) if error.kind() != io::ErrorKind::NotFound)
}

/// A link is an entry of the directory that holds it, so a link inside a
/// mount is the mount's entry, and what it leads to is no evidence about the
/// kernel, also when its target lies in a part of `sys` that no mount
/// covers: `Host::shown` refuses a path that reaches such a link as
/// unreadable. The kernel resolves a path one name at a time and walks a
/// link's target the same way, so a path reaches a mount's link in three
/// ways, and each is scripted with a mount of type `sysfs`, which a bind
/// mount of a sysfs subtree keeps, and of type `tmpfs`:
///
/// - `class`: the mount is at `sys/class/rnbd-server`, and the path names
///   the link `ctl` there;
/// - `named`: the mount is at `sys/devices/virtual/rnbd-server`, and the
///   path names the link `ctl` there by the directory's own name;
/// - `behind`: the same mount, and the path comes to that link through the
///   kernel's own class link `sys/class/rnbd-server/ctl`, whose target
///   passes through the mounted directory.
///
/// Every assertion is on `Host::shown`, which reads the fixture's tree and
/// mount table alone, so the result does not depend on the user namespace
/// or the capabilities of the process that runs the test.
#[test]
fn an_entry_behind_a_link_that_a_mount_shows_is_refused_as_unreadable() {
    assert!(
        !refused(&host(Some(OWN), None, ""), BY_CLASS),
        "premise: with no mount the listing behind the class link is the kernel's own"
    );
    assert!(
        !refused(&host(Some(OWN), Some(BESIDE), ""), BY_CLASS),
        "premise: with no mount a listing behind two links is the kernel's own"
    );
    assert!(
        !refused(
            &host(Some(OWN), None, "tmpfs /sys/fs/cgroup tmpfs rw 0 0\n"),
            BY_CLASS
        ),
        "premise: a mount beside the path covers no name of it"
    );
    let mut accepted = Vec::new();
    for kind in ["sysfs", "tmpfs"] {
        let over_class = format!("{kind} /sys/class/rnbd-server {kind} rw 0 0\n");
        let over_device = format!("{kind} /sys/devices/virtual/rnbd-server {kind} rw 0 0\n");
        assert!(
            refused(&host(None, None, &over_class), BY_CLASS),
            "premise: a mount at the class directory that shows no link is refused: {kind}"
        );
        if !refused(&host(Some(OTHER), None, &over_class), BY_CLASS) {
            accepted.push(("class", kind));
        }
        if !refused(&host(Some(OWN), Some(BESIDE), &over_device), BY_DEVICE) {
            accepted.push(("named", kind));
        }
        if !refused(&host(Some(OWN), Some(BESIDE), &over_device), BY_CLASS) {
            accepted.push(("behind", kind));
        }
    }
    assert!(
        accepted.is_empty(),
        "the listing behind a link that a mount shows was returned as the kernel's own: {accepted:?}"
    );
}

/// A `..` on an entry's way keeps the cover of the directory it steps out of: a tmpfs over a directory the entry
/// descends into and leaves again covers the entry where the table lists the tmpfs behind the whole sysfs at the
/// base. A whole sysfs that its parent link stacks at the base, over the sysfs that holds the tmpfs, hides the
/// tmpfs, and the entry reads. The tmpfs listed ahead of a sysfs with no parent link between the two leaves the
/// mount on top at the base to the order of the list, and the entry counts as covered. An entry that does not
/// pass the directory reads under each table. Where an entry reads, the case reads its text: an answer that the
/// entry is absent is no refusal either.
#[test]
fn a_parent_step_keeps_the_cover_of_the_directory_it_leaves() {
    let fixture = Fixture::new(4096);
    fixture.file("sys/example/visited/deep/value", "1\n");
    fixture.file("sys/example/result", "2\n");
    let entry = "example/visited/deep/../../result";
    let cover = "tmpfs /\\163ys/example/visited tmpfs rw 0 0\r\n";
    let own = "sysfs /sys sysfs rw 0 0\n";
    let stacked = format!(
        "{OWN_SYS_ROOT}22 21 0:40 / /\\163ys/example/visited rw - tmpfs tmpfs rw\n{STACKED_SYS}"
    );

    for (table, expected) in [
        (mountinfo(&format!("{own}{cover}"), "/"), true),
        (mountinfo(&format!("{cover}{own}"), "/"), true),
        (stacked, false),
    ] {
        fixture.table(&table);
        assert_eq!(refused(&fixture, entry), expected, "{table:?}");
        assert!(!refused(&fixture, "example/result"));
        let read = |listing: &str| fixture.host.kernel_text(&fixture.host.sys.join(listing));
        assert_eq!(
            read(entry).as_deref(),
            (!expected).then_some("2"),
            "the text behind the parent steps, {table:?}"
        );
        assert_eq!(
            read("example/result").as_deref(),
            Some("2"),
            "the text of the entry that passes no directory, {table:?}"
        );
    }
}

#[test]
fn the_instance_and_boot_reads_refuse_a_file_one_byte_past_their_bound() {
    let fixture = Fixture::new(512);
    let (instance, boot) = fixture.host.instance_and_boot().unwrap();
    for (file, first) in [
        ("sys/devices/virtual/dmi/id/board_asset_tag", true),
        ("proc/sys/kernel/random/boot_id", false),
    ] {
        fixture.file(file, &"i".repeat(4096));
        let fits = fixture.host.instance_and_boot().unwrap();
        assert_eq!(if first { fits.0 } else { fits.1 }, "i".repeat(4096));
        fixture.file(file, &"i".repeat(4097));
        assert_eq!(fixture.host.instance_and_boot(), None, "{file}");
        fixture.file(file, if first { &instance } else { &boot });
    }
    assert_eq!(fixture.host.instance_and_boot(), Some((instance, boot)));
}

/// `instance_and_boot` and `shown_instance_and_boot` apply the 4096-byte limit before trimming either ID.
#[test]
fn the_binder_s_and_the_attach_s_id_reads_share_one_bound_and_one_trim() {
    let fixture = Fixture::new(512);
    let recorded = fixture.host.instance_and_boot();
    assert_eq!(fixture.host.shown_instance_and_boot(), recorded);
    let (instance, boot) = recorded.unwrap();
    for (file, first) in [
        ("sys/devices/virtual/dmi/id/board_asset_tag", true),
        ("proc/sys/kernel/random/boot_id", false),
    ] {
        for (text, id) in [
            ("i".repeat(4096), "i".repeat(4096)),
            (format!(" \t{}\n", "i".repeat(4093)), "i".repeat(4093)),
        ] {
            fixture.file(file, &text);
            let attach = fixture.host.instance_and_boot().unwrap();
            assert_eq!(if first { &attach.0 } else { &attach.1 }, &id, "{file}");
            assert_eq!(
                fixture.host.shown_instance_and_boot(),
                Some(attach),
                "{file}"
            );
        }
        for text in ["i".repeat(4097), format!("{}\n", "i".repeat(4096))] {
            fixture.file(file, &text);
            assert_eq!(fixture.host.instance_and_boot(), None, "{file}");
            assert_eq!(fixture.host.shown_instance_and_boot(), None, "{file}");
        }
        fixture.file(file, if first { &instance } else { &boot });
    }
}

#[test]
fn the_report_s_instance_is_the_binder_s_shown_id_where_that_is_an_instance_id() {
    use crate::failover::attachments::InstanceId;
    use crate::failover::report::shown_instance;
    let fixture = Fixture::new(512);
    let shown = fixture.host.shown_instance_and_boot();
    assert_eq!(shown, Some((INSTANCE.to_owned(), BOOT.to_owned())));
    let stated = shown_instance(&fixture.host);
    assert_eq!(
        stated.map(|id| id.as_str().to_owned()),
        Some(INSTANCE.to_owned())
    );
    assert_eq!(stated, InstanceId::new(INSTANCE));
    for text in [
        "i".repeat(4097),
        "i-0123".to_owned(),
        "I-0123456789ABCDEF0".to_owned(),
        String::new(),
    ] {
        fixture.file("sys/devices/virtual/dmi/id/board_asset_tag", &text);
        assert_eq!(shown_instance(&fixture.host), None, "{text:?}");
    }
    fixture.file("sys/devices/virtual/dmi/id/board_asset_tag", INSTANCE);
    fs::remove_file(fixture.host.proc.join("sys/kernel/random/boot_id")).unwrap();
    assert_eq!(fixture.host.shown_instance_and_boot(), None);
    assert_eq!(shown_instance(&fixture.host), InstanceId::new(INSTANCE));
}

/// On a five-second timeout, the helper tries to unblock the reader before joining it and failing the test.
fn within_five_seconds<T: Send + 'static>(
    fifo: &Path,
    read: impl FnOnce() -> T + Send + 'static,
) -> T {
    let (done, outcome) = mpsc::channel();
    let reader = thread::spawn(move || done.send(read()).unwrap());
    let answer = outcome.recv_timeout(Duration::from_secs(5));
    while answer.is_err() && !reader.is_finished() {
        drop(
            OpenOptions::new()
                .write(true)
                .custom_flags(libc::O_NONBLOCK)
                .open(fifo),
        );
        thread::sleep(Duration::from_millis(10));
    }
    reader.join().unwrap();
    answer.expect("the read returned within five seconds")
}

#[test]
fn a_fifo_in_a_bounded_read_s_place_reads_as_unreadable_without_blocking() {
    let fixture = Fixture::new(512);
    let status = format!("Name:\ttest\nNStgid:\t{}\n{TRACER}", std::process::id());
    fixture.file("proc/self/status", &status);
    let ids = fixture.host.instance_and_boot();
    let table = fixture.host.mount_table().ok();
    assert!(ids.is_some() && table.is_some());
    let reads = |host: &Host| {
        (
            host.instance_and_boot(),
            host.shown_instance_and_boot(),
            host.mount_table().ok(),
            super::walk::numbers_tasks_as_kcmp(&host.proc),
        )
    };
    assert_eq!(
        reads(&fixture.host),
        (ids.clone(), ids.clone(), table.clone(), true)
    );
    for (file, expected) in [
        (
            "sys/devices/virtual/dmi/id/board_asset_tag",
            (None, None, table.clone(), true),
        ),
        (
            "proc/sys/kernel/random/boot_id",
            (None, None, table.clone(), true),
        ),
        (
            "proc/thread-self/mountinfo",
            (ids.clone(), None, None, true),
        ),
        (
            "proc/self/status",
            (ids.clone(), ids.clone(), table.clone(), false),
        ),
    ] {
        let path = fixture.root.join(file);
        let text = fs::read_to_string(&path).unwrap();
        make_fifo(&path);
        let host = fixture.host.clone();
        let read = within_five_seconds(&path, move || reads(&host));
        assert_eq!(read, expected, "{file}");
        fs::remove_file(&path).unwrap();
        fixture.file(file, &text);
    }
    assert_eq!(reads(&fixture.host), (ids.clone(), ids, table, true));
}

struct FailsBehind(usize);

impl io::Read for FailsBehind {
    fn read(&mut self, buffer: &mut [u8]) -> io::Result<usize> {
        let given = self.0.min(buffer.len());
        if given == 0 {
            return Err(io::Error::from(io::ErrorKind::ConnectionReset));
        }
        buffer[..given].fill(b'i');
        self.0 -= given;
        Ok(given)
    }
}

#[test]
fn a_read_that_fails_behind_a_valid_prefix_returns_its_error_and_no_text() {
    for limit in [8, 9, 4096] {
        let failed = Host::fitting(FailsBehind(8), limit);
        assert_eq!(
            failed.map_err(|error| error.kind()),
            Err(io::ErrorKind::ConnectionReset),
            "{limit}"
        );
        assert_eq!(Host::bounded(FailsBehind(8), limit), None, "{limit}");
    }
    assert_eq!(Host::fitting(FailsBehind(8), 7).unwrap(), None);
    assert_eq!(
        Host::fitting(&b"iiiiiiii"[..], 8).unwrap().as_deref(),
        Some("iiiiiiii")
    );
}

#[test]
fn the_mount_table_read_refuses_a_file_one_byte_past_its_bound() {
    let fixture = Fixture::new(512);
    let table = fixture.host.mount_table().unwrap();
    let mounts = fs::OpenOptions::new()
        .write(true)
        .open(fixture.host.proc.join("thread-self/mountinfo"))
        .unwrap();
    mounts.set_len(super::host::MOUNT_TABLE_BYTES).unwrap();
    let fits = fixture.host.mount_table().unwrap();
    assert!(fits.starts_with(&table) && fits.len() == 64 << 20);
    mounts.set_len(super::host::MOUNT_TABLE_BYTES + 1).unwrap();
    let refused = fixture
        .host
        .mount_table()
        .map_err(|error| error.to_string());
    assert_eq!(
        refused,
        Err("the mount table exceeds 67108864 bytes".to_owned())
    );
    std::os::unix::fs::FileExt::write_all_at(
        &mounts,
        "\u{e9}".as_bytes(),
        super::host::MOUNT_TABLE_BYTES,
    )
    .unwrap();
    assert_eq!(
        mounts.metadata().unwrap().len(),
        super::host::MOUNT_TABLE_BYTES + 2
    );
    let cut = fixture
        .host
        .mount_table()
        .map_err(|error| error.to_string());
    assert_eq!(
        cut,
        Err("the mount table exceeds 67108864 bytes".to_owned())
    );
    let table = fixture.host.proc.join("thread-self/mountinfo");
    fs::remove_file(&table).unwrap();
    let absent = fixture
        .host
        .mount_table()
        .map_err(|error| (error.kind(), error.to_string()));
    let cause = io::Error::from_raw_os_error(libc::ENOENT);
    let line = format!(
        "the mount table is unreadable: {}: {cause}",
        table.display()
    );
    assert_eq!(absent, Err((io::ErrorKind::Other, line)));
}

#[test]
fn a_mount_table_whose_open_meets_the_descriptor_limit_reads_as_that_limit() {
    exact_child::run(
        "bind::identity_tests::a_mount_table_whose_open_meets_the_descriptor_limit_reads_as_that_limit",
        CHILD_DEADLINE,
        || {
            let fixture = Fixture::new(512);
            let read = fixture.host.mount_table().is_ok();
            let mut limit = libc::rlimit {
                rlim_cur: 0,
                rlim_max: 0,
            };
            // SAFETY: `limit` is writable for one record.
            assert_eq!(
                unsafe { libc::getrlimit(libc::RLIMIT_NOFILE, &mut limit) },
                0
            );
            let zero = libc::rlimit {
                rlim_cur: 0,
                ..limit
            };
            // SAFETY: `zero` is one initialized record; the lowered limit stays inside this one-case child.
            assert_eq!(unsafe { libc::setrlimit(libc::RLIMIT_NOFILE, &zero) }, 0);
            let refused = fixture.host.mount_table();
            // SAFETY: `limit` is one initialized record.
            let restored = unsafe { libc::setrlimit(libc::RLIMIT_NOFILE, &limit) };
            assert_eq!(restored, 0, "{}", io::Error::last_os_error());
            let cause = refused.as_ref().err().and_then(|error| {
                let source = std::error::Error::source(error.get_ref()?)?;
                source.downcast_ref::<io::Error>()?.raw_os_error()
            });
            let said = refused.map_err(|error| (error.kind(), error.to_string()));
            let line = format!(
                "the mount table is unreadable: {}: Too many open files (os error 24)",
                fixture.host.proc.join("thread-self/mountinfo").display()
            );
            drop(fixture);
            assert_eq!(
                (read, said, cause),
                (true, Err((io::ErrorKind::Other, line)), Some(libc::EMFILE)),
                "(the table reads ahead of the limit, the read at a soft limit of no descriptor, the error \
                 number of its cause)"
            );
        },
    );
}

fn own_thread_status(fixture: &Fixture) {
    let thread = fixture.host.proc.join("thread-self");
    fs::remove_file(&thread).unwrap();
    fs::create_dir(&thread).unwrap();
}

#[test]
fn the_walk_s_status_reads_refuse_a_file_one_byte_past_their_bound() {
    let fixture = Fixture::new(512);
    own_thread_status(&fixture);
    let limit = usize::try_from(super::host::STATUS_BYTES).unwrap();
    let padded = |status: String| format!("{status}{}", " ".repeat(limit - status.len()));
    let leader = padded(format!(
        "Name:\ttest\nNStgid:\t{}\nCapEff:\t0000000000000000\n",
        std::process::id()
    ));
    let thread = padded(format!("Name:\ttest\n{TRACER}"));
    fixture.file("proc/self/status", &leader);
    fixture.file("proc/thread-self/status", &thread);
    assert!(super::walk::numbers_tasks_as_kcmp(&fixture.host.proc));
    assert!(fixture.host.opened(|_| true).is_some());
    fixture.file("proc/thread-self/status", &format!("{thread} "));
    assert!(super::walk::numbers_tasks_as_kcmp(&fixture.host.proc));
    assert_eq!(fixture.host.opened(|_| true), None);
    assert_eq!(
        fixture.host.opened_through(|_| true, true),
        Err(Unanswered::Capability),
        "a status the walk refuses to read shows no capability"
    );
    fixture.file("proc/thread-self/status", &thread);
    fixture.file("proc/self/status", &format!("{leader} "));
    assert!(!super::walk::numbers_tasks_as_kcmp(&fixture.host.proc));
    fixture.file("proc/self/status", &leader);
    assert!(fixture.host.opened(|_| true).is_some());
    fixture.file("proc/self/status", &thread);
    fixture.file("proc/thread-self/status", &leader);
    assert!(!super::walk::numbers_tasks_as_kcmp(&fixture.host.proc));
    assert_eq!(fixture.host.opened(|_| true), None);
}

#[test]
fn the_walk_s_status_reads_find_their_fields_beside_a_name_outside_utf8() {
    let fixture = Fixture::new(512);
    own_thread_status(&fixture);
    let proc = &fixture.host.proc;
    let named = |fields: String| {
        let mut status = b"Name:\tcache\xff\xfe\n".to_vec();
        status.extend_from_slice(fields.as_bytes());
        assert!(std::str::from_utf8(&status).is_err());
        status
    };
    let leader = named(format!("NStgid:\t{}\n", std::process::id()));
    fs::write(proc.join("self/status"), &leader).unwrap();
    fs::write(proc.join("thread-self/status"), named(TRACER.to_owned())).unwrap();
    assert!(super::walk::numbers_tasks_as_kcmp(proc));
    assert!(fixture.host.opened(|_| true).is_some());
    let mut torn = named(String::new());
    torn.extend_from_slice(b"CapEff:\t000001ffffffffff\xff\n");
    fs::write(proc.join("thread-self/status"), torn).unwrap();
    assert_eq!(fixture.host.opened(|_| true), None);
    assert_eq!(
        fixture.host.opened_through(|_| true, true),
        Err(Unanswered::Capability),
        "a malformed `CapEff` line shows no capability"
    );
    let mut other = leader.clone();
    other.truncate(leader.len() - 1);
    other.extend_from_slice(b"\xff\n");
    fs::write(proc.join("self/status"), other).unwrap();
    assert!(!super::walk::numbers_tasks_as_kcmp(proc));
}

#[test]
fn a_bounded_read_counts_its_bytes_ahead_of_decoding_them() {
    let cut = "a\u{e9}".as_bytes();
    assert_eq!(cut.len(), 3);
    assert_eq!(Host::fitting(cut, 1).unwrap(), None);
    assert_eq!(Host::fitting(cut, 2).unwrap(), None);
    assert_eq!(Host::fitting(cut, 3).unwrap().as_deref(), Some("a\u{e9}"));
    let outside = Host::fitting(&b"a\xff"[..], 2);
    assert_eq!(
        outside.map_err(|error| error.kind()),
        Err(io::ErrorKind::InvalidData)
    );
    assert_eq!(Host::fitting(&b"a\xff"[..], 1).unwrap(), None);
    assert_eq!(
        Host::bytes_within(&b"a\xff"[..], 2).unwrap().as_deref(),
        Some(&b"a\xff"[..])
    );
}

#[test]
fn a_mount_at_a_path_outside_utf8_stays_a_row_of_the_table_and_covers_what_lies_under_it() {
    let fixture = Fixture::new(512);
    let host = &fixture.host;
    let rows = "/dev/nvme0n1p1 / xfs rw 0 0\nsysfs /sys sysfs rw 0 0\nproc /proc proc rw 0 0\n\
                tmpfs /sys/fs/cgroup tmpfs rw 0 0\ntmpfs /sys/fs/caf\u{e9} tmpfs rw 0 0\n";
    let netdev = |name: &[u8]| {
        let dir = host.sys.join("class/net").join(OsStr::from_bytes(name));
        fs::create_dir_all(&dir).unwrap();
        fs::write(dir.join("address"), "0a:00:00:00:00:07\n").unwrap();
        dir.join("address")
    };
    let (below, beside) = (netdev(b"eth\xff"), netdev(b"eth\xfe"));
    let judged = [
        host.sys.join("class/net/ens5/address"),
        host.sys.join("kernel/uevent_seqnum"),
        host.proc.join("uptime"),
        host.sys.join("fs/cgroup/cgroup.procs"),
        host.sys.join("fs/caf\u{e9}/state"),
    ];
    let kernel_s_own = |entry: &Path| {
        let text = host.mount_table().unwrap();
        let mounts = super::identity::Mounts::of(&text, &fixture.host).unwrap();
        match host.shown(&mounts, entry) {
            Ok(_) => true,
            Err(error) => {
                assert_ne!(error.kind(), io::ErrorKind::NotFound);
                false
            }
        }
    };
    let verdicts = || {
        judged
            .iter()
            .map(|entry| kernel_s_own(entry))
            .collect::<Vec<_>>()
    };

    fixture.mounts(rows);
    let plain = verdicts();
    assert_eq!(plain, [true, true, true, false, false]);
    assert!(
        kernel_s_own(&below) && kernel_s_own(&beside),
        "premise: with no mount over them both entries are the kernel's own"
    );

    let records = mountinfo(rows, "/");
    let mut table = records.as_bytes().to_vec();
    table.extend_from_slice(b"30 1 0:30 / /sys/class/net/eth\xff rw - tmpfs tmpfs rw\n");
    table.extend_from_slice(b"31 1 0:31 / /mnt/p\xff rw - proc proc rw\n");
    assert!(std::str::from_utf8(&table).is_err());
    fs::write(host.proc.join("thread-self/mountinfo"), &table).unwrap();
    let mounts = host.mount_table().unwrap();
    let mut kept = mounts.lines();
    for row in records.lines() {
        assert_eq!(kept.next(), Some(row));
    }
    assert_eq!(
        kept.next(),
        Some("30 1 0:30 / /sys/class/net/eth\\377 rw - tmpfs tmpfs rw")
    );
    assert_eq!(
        kept.next(),
        Some("31 1 0:31 / /mnt/p\\377 rw - proc proc rw")
    );
    assert_eq!(kept.next(), None);
    assert_eq!(verdicts(), plain);
    assert!(
        !kernel_s_own(&below),
        "the entry below the mount is the mount's own"
    );
    assert!(kernel_s_own(&beside));
    assert_eq!(
        host.proc_mounts().unwrap(),
        [
            fixture.root.join("proc"),
            fixture.root.join("mnt").join(OsStr::from_bytes(b"p\xff"))
        ]
    );
}

/// A mount over the controller listing, or over a directory above it, shows the mount's entries in place of the
/// kernel's, and a listing that exists and fails to open is unread. Either way no scan read the kernel's controllers,
/// so resolution answers `Unverifiable("controllers")`, which keeps an unread listing apart from a device that is
/// gone.
#[test]
fn a_controller_listing_under_a_mount_or_that_fails_to_open_is_unverifiable() {
    let fixture = Fixture::new(4096);
    assert!(
        fixture.host.resolve(&DeviceRequest::ebs(VOLUME)).is_ok(),
        "premise: the stock fixture resolves"
    );
    fixture.mounts("/dev/nvme0n1p1 / xfs rw 0 0\ntmpfs /sys/fs/x tmpfs rw 0 0\n");
    assert!(
        fixture.host.resolve(&DeviceRequest::ebs(VOLUME)).is_ok(),
        "premise: a mount beside the listing leaves it read"
    );
    for cover in ["/sys/class/nvme", "/sys/class"] {
        fixture.mounts(&format!(
            "/dev/nvme0n1p1 / xfs rw 0 0\ntmpfs {cover} tmpfs rw 0 0\n"
        ));
        assert_eq!(
            fixture.host.resolve(&DeviceRequest::ebs(VOLUME)),
            Err(IdentityError::Unverifiable("controllers")),
            "a mount at {cover}"
        );
    }
    let unopened = Fixture::new(4096);
    let class = unopened.host.sys.join("class/nvme");
    fs::remove_dir_all(&class).unwrap();
    fs::write(&class, "").unwrap();
    assert_eq!(
        unopened.host.resolve(&DeviceRequest::ebs(VOLUME)),
        Err(IdentityError::Unverifiable("controllers")),
        "a listing that is a file fails its open with an error other than not found"
    );
}

/// An absent controller listing that no mount covers is the kernel's own absence: the kernel lists no controller,
/// so no controller holds the serial. Under a mount the same absence is the mount's, and resolution answers
/// `Unverifiable("controllers")`. With no `sysfs` in the table a listing that holds the serial is read only
/// where the fixture plants no mount ID at the base and so states nothing of the mount the base stands on; with
/// the root file system's ID planted there the listing is refused.
#[test]
fn an_absent_controller_listing_is_not_found_with_no_mount_over_it_and_unverifiable_under_one() {
    let fixture = Fixture::new(4096);
    fs::remove_dir_all(fixture.host.sys.join("class/nvme")).unwrap();
    assert_eq!(
        fixture.host.resolve(&DeviceRequest::ebs(VOLUME)),
        Err(IdentityError::NotFound)
    );
    for cover in ["/sys/class/nvme", "/sys/class"] {
        fixture.mounts(&format!(
            "/dev/nvme0n1p1 / xfs rw 0 0\ntmpfs {cover} tmpfs rw 0 0\n"
        ));
        assert_eq!(
            fixture.host.resolve(&DeviceRequest::ebs(VOLUME)),
            Err(IdentityError::Unverifiable("controllers")),
            "an absent listing under a mount at {cover}"
        );
        fixture.mounts(&format!(
            "/dev/nvme0n1p1 / xfs rw 0 0\nsysfs /sys sysfs rw 0 0\ntmpfs {cover} tmpfs rw 0 0\n"
        ));
        assert_eq!(
            fixture.host.resolve(&DeviceRequest::ebs(VOLUME)),
            Err(IdentityError::Unverifiable("controllers")),
            "an absent listing under a mount at {cover} over a whole sysfs"
        );
    }
    let rooted = |root: &str| {
        fixture.rooted_mounts(&[
            ("/dev/nvme0n1p1 / xfs rw 0 0\n", "/"),
            ("sysfs /sys sysfs rw 0 0\n", root),
        ]);
        fixture.host.resolve(&DeviceRequest::ebs(VOLUME))
    };
    assert_eq!(rooted("/"), Err(IdentityError::NotFound), "premise");
    for root in ["/devices", "/class", "/class\\040x", "/x\\04"] {
        assert_eq!(
            rooted(root),
            Err(IdentityError::Unverifiable("controllers")),
            "an absent listing under a sysfs subtree {root} at the base"
        );
    }
    fixture.mounts("/dev/nvme0n1p1 / xfs rw 0 0\n");
    assert_eq!(
        fixture.host.resolve(&DeviceRequest::ebs(VOLUME)),
        Err(IdentityError::Unverifiable("controllers")),
        "an absent listing with no sysfs at the base"
    );

    let listed = Fixture::new(4096);
    let unmatched = DeviceRequest::ebs("vol-0bbbbbbbbbbbbbbbb");
    assert_eq!(
        listed.host.resolve(&unmatched),
        Err(IdentityError::NotFound),
        "a clean end with no match under a whole sysfs"
    );
    listed.mounts("/dev/nvme0n1p1 / xfs rw 0 0\n");
    assert_eq!(
        listed.host.resolve(&unmatched),
        Err(IdentityError::Unverifiable("controllers")),
        "a clean end with no match and no sysfs at the base"
    );
    assert!(
        listed.host.resolve(&DeviceRequest::ebs(VOLUME)).is_ok(),
        "a found answer with no sysfs at the base and no mount ID planted there, where the fixture states nothing \
         of the mount the base stands on"
    );
    fs::write(listed.host.sys.join(super::identity::PLANTED_BASE), "20\n").unwrap();
    assert_eq!(
        listed.host.resolve(&DeviceRequest::ebs(VOLUME)),
        Err(IdentityError::Unverifiable("controllers")),
        "a listing that holds the serial, with no sysfs at the base and the base on the root file system"
    );
}

/// In `mountinfo`, ` - ` ends the optional fields. If a record lacks the separator, `resolve` and `check_unused`
/// return `Unverifiable("mounts")`, but `mount_table` returns the raw text.
#[test]
fn the_mount_table_s_records_split_at_their_separator_and_one_without_it_is_unreadable() {
    let fixture = Fixture::new(4096);
    fs::remove_dir_all(fixture.host.sys.join("class/nvme")).unwrap();
    let table = |sysfs: &str| {
        let root = "20 1 259:1 / / rw,relatime shared:1 - xfs /dev/nvme0n1p1 rw\n";
        fixture.file("proc/thread-self/mountinfo", &format!("{root}{sysfs}"));
    };
    table("21 20 0:25 / /sys rw shared:2 master:7 propagate_from:3 - sysfs sysfs rw\n");
    assert_eq!(
        fixture.host.resolve(&DeviceRequest::ebs(VOLUME)),
        Err(IdentityError::NotFound),
        "a whole sysfs behind three optional fields"
    );
    table("21 20 0:25 / /sys rw sysfs sysfs rw\n");
    assert_eq!(
        fixture.host.resolve(&DeviceRequest::ebs(VOLUME)),
        Err(IdentityError::Unverifiable("mounts")),
        "a record with no separator"
    );
    assert_eq!(
        fixture.host.check_unused("nvme1n1").map(drop),
        Err(IdentityError::Unverifiable("mounts"))
    );
    assert!(
        fixture
            .host
            .mount_table()
            .unwrap()
            .ends_with("/sys rw sysfs sysfs rw")
    );
    let seqnum = fixture.host.sys.join("kernel/uevent_seqnum");
    assert_eq!(
        fixture.host.kernel_text(&seqnum),
        None,
        "a reader of the unchecked table reads every entry as covered"
    );
    assert_eq!(
        fixture.host.proc_mounts().map_err(|error| error.kind()),
        Err(io::ErrorKind::InvalidData)
    );
    table("21 20 0:25 / /sys - sysfs sysfs rw\n");
    assert_eq!(
        fixture.host.resolve(&DeviceRequest::ebs(VOLUME)),
        Err(IdentityError::Unverifiable("mounts")),
        "a record that lacks its options field"
    );
    table("21 20 0:25 / /sys rw - sysfs sysfs\n");
    assert_eq!(
        fixture.host.resolve(&DeviceRequest::ebs(VOLUME)),
        Err(IdentityError::Unverifiable("mounts")),
        "a record that lacks its superblock options"
    );
    table("21 20 0:25 / /sys rw - sysfs sysfs rw\n");
    assert_eq!(fixture.host.kernel_text(&seqnum), Some("7065".to_owned()));
    for record in [
        "2x 20 0:25 / /sys rw - sysfs sysfs rw\n",
        "21 2x 0:25 / /sys rw - sysfs sysfs rw\n",
        "21 20 0:25 / /sys  - sysfs sysfs rw\n",
        "21 20 0:25 / /sys shared:2 - sysfs sysfs rw\n",
        "21 20 0:25 / /sys rw - sysfs sysfs shared:2\n",
    ] {
        table(record);
        assert_eq!(
            fixture.host.resolve(&DeviceRequest::ebs(VOLUME)),
            Err(IdentityError::Unverifiable("mounts")),
            "{record}"
        );
    }
    table("21 20 0:25 / /sys rw - sysfs - rw\n");
    assert_eq!(
        fixture.host.resolve(&DeviceRequest::ebs(VOLUME)),
        Err(IdentityError::NotFound),
        "a whole sysfs whose source is -"
    );
    table(
        "21 20 0:25 / /sys rw - sysfs sysfs rw\n22 21 0:30 / /sys/fs/cgroup rw - cgroup2 cgroup2 rw\n",
    );
    assert_eq!(
        fixture.host.resolve(&DeviceRequest::ebs(VOLUME)),
        Err(IdentityError::NotFound),
        "a whole sysfs with a mount below it beside the listing"
    );
}

#[test]
fn a_record_with_an_empty_or_malformed_mandatory_field_makes_the_table_unreadable() {
    let fixture = Fixture::new(4096);
    fs::remove_dir_all(fixture.host.sys.join("class/nvme")).unwrap();
    let root = "20 1 259:1 / / rw - xfs /dev/nvme0n1p1 rw\n";
    let table = |rows: &str| fixture.file("proc/thread-self/mountinfo", &format!("{root}{rows}"));
    table("21 20 0:25 / /sys rw - sysfs sysfs rw\n");
    assert_eq!(
        fixture.host.resolve(&DeviceRequest::ebs(VOLUME)),
        Err(IdentityError::NotFound),
        "premise: a whole sysfs and an absent listing"
    );
    table("21 20 0:25 / /sys ro,nosuid - sysfs sysfs ro\n");
    assert_eq!(
        fixture.host.resolve(&DeviceRequest::ebs(VOLUME)),
        Err(IdentityError::NotFound),
        "a whole sysfs mounted read-only, ro first in both options fields"
    );
    let cover =
        "21 20 0:25 / /sys rw - sysfs sysfs rw\n22 21 0:40 / /sys/class/nvme rw - tmpfs tmpfs rw\n";
    table(cover);
    assert_eq!(
        fixture.host.resolve(&DeviceRequest::ebs(VOLUME)),
        Err(IdentityError::Unverifiable("controllers")),
        "premise: a tmpfs over the listing covers it"
    );
    for rows in [
        "21 20  / /sys rw - sysfs sysfs rw\n".to_owned(),
        "21 20 x:25 / /sys rw - sysfs sysfs rw\n".to_owned(),
        "21 20 025 / /sys rw - sysfs sysfs rw\n".to_owned(),
        "21 20 :25 / /sys rw - sysfs sysfs rw\n".to_owned(),
        "21 20 0: / /sys rw - sysfs sysfs rw\n".to_owned(),
        "21 20 0:x / /sys rw - sysfs sysfs rw\n".to_owned(),
        "+21 20 0:25 / /sys rw - sysfs sysfs rw\n".to_owned(),
        "21 +20 0:25 / /sys rw - sysfs sysfs rw\n".to_owned(),
        "21 20 0:25  /sys rw - sysfs sysfs rw\n".to_owned(),
        "21 20 0:25 / sys rw - sysfs sysfs rw\n".to_owned(),
        "21 20 0:25 / /sys rw -  sysfs rw\n".to_owned(),
        format!("{cover}23 21 0:41 /  rw - tmpfs tmpfs rw\n"),
    ] {
        table(&rows);
        assert_eq!(
            fixture.host.resolve(&DeviceRequest::ebs(VOLUME)),
            Err(IdentityError::Unverifiable("mounts")),
            "{rows}"
        );
        assert_eq!(
            fixture.host.proc_mounts().map_err(|error| error.kind()),
            Err(io::ErrorKind::InvalidData),
            "{rows}"
        );
    }
}

/// The kernel lists mounts by ID, and a mount moved over another keeps its older ID, so it can list ahead of the
/// mount it stands on. Each table holds the root file system and two mounts in the order the witness's
/// `mount --move` leaves them: the first listed stands on the second by its parent link.
#[test]
fn a_mount_moved_over_another_is_on_top_by_its_parent_link_wherever_the_table_lists_it() {
    let fixture = Fixture::new(4096);
    fs::remove_dir_all(fixture.host.sys.join("class/nvme")).unwrap();
    let seqnum = fixture.host.sys.join("kernel/uevent_seqnum");
    let read = |moved: &str, under: &str| {
        let root = "20 1 259:1 / / rw - xfs /dev/nvme0n1p1 rw\n";
        let table =
            format!("{root}30 31 {moved} rw - sysfs sysfs rw\n31 20 {under} rw - sysfs sysfs rw\n");
        fixture.table(&table);
        let found = fixture.host.resolve(&DeviceRequest::ebs(VOLUME));
        (found, fixture.host.kernel_text(&seqnum).is_some())
    };
    let (whole, subtree) = ("0:25 / /sys", "0:25 /devices /sys");
    let covered = Err(IdentityError::Unverifiable("controllers"));
    assert_eq!(
        read(subtree, whole),
        (covered.clone(), false),
        "a subtree moved over a whole sysfs"
    );
    assert_eq!(
        read(whole, subtree),
        (Err(IdentityError::NotFound), true),
        "a whole sysfs moved over a subtree"
    );
    let root = "20 1 259:1 / / rw - xfs /dev/nvme0n1p1 rw\n";
    let listing =
        "30 31 0:40 / /sys/class/nvme rw - tmpfs tmpfs rw\n31 20 0:25 / /sys rw - sysfs sysfs rw\n";
    fixture.table(&format!("{root}{listing}"));
    assert_eq!(
        fixture.host.resolve(&DeviceRequest::ebs(VOLUME)),
        covered,
        "a mount moved onto the listing over a whole sysfs"
    );
}

/// Path lookup follows the upper `/sys` mount in the stack.
#[test]
fn a_mount_attached_under_a_stacked_mount_is_hidden_from_every_cover() {
    let fixture = Fixture::new(4096);
    fixture.file("sys/kernel/debug/state", "1\n");
    fs::remove_dir_all(fixture.host.sys.join("class/nvme")).unwrap();
    let root = "20 1 259:1 / / rw - xfs /dev/nvme0n1p1 rw\n";
    let stack = "21 20 0:25 / /sys rw - sysfs sysfs rw\n22 21 0:25 / /sys rw - sysfs sysfs rw\n";
    let resolve = |table: &str| {
        fixture.table(table);
        fixture.host.resolve(&DeviceRequest::ebs(VOLUME))
    };
    let covered = Err(IdentityError::Unverifiable("controllers"));
    for (parent, expected) in [(21, Err(IdentityError::NotFound)), (22, covered.clone())] {
        let listing = format!("23 {parent} 0:40 / /sys/class/nvme rw - tmpfs tmpfs rw\n");
        let last = resolve(&format!("{root}{stack}{listing}"));
        let first = resolve(&format!("{root}{listing}{stack}"));
        assert_eq!(
            (&last, &first),
            (&expected, &expected),
            "a listing mount on {parent}"
        );
    }
    let over = "22 20 0:50 / / rw - tmpfs tmpfs rw\n21 20 0:25 / /sys rw - sysfs sysfs rw\n";
    assert_eq!(
        resolve(&format!("{root}{over}")),
        Err(IdentityError::NotFound),
        "a whole sysfs on the root mount beside a mount stacked on the root"
    );
    let stacked = concat!(
        "231 20 0:25 / /sys rw - sysfs sysfs rw\n",
        "259 20 0:50 / / rw - tmpfs tmpfs rw\n",
        "260 259 0:25 / /sys rw - sysfs sysfs rw\n",
        "261 231 0:51 / /sys rw - tmpfs tmpfs rw\n",
    );
    let seqnum = fixture.host.sys.join("kernel/uevent_seqnum");
    assert_eq!(
        (
            resolve(&format!("{root}{stacked}")),
            fixture.host.kernel_text(&seqnum)
        ),
        (covered.clone(), None),
        "a tmpfs over the root mount's sysfs, beside a whole sysfs on a mount stacked on the root"
    );
    let child =
        "22 20 0:50 / / rw - tmpfs tmpfs rw\n23 20 0:40 / /sys/class/nvme rw - tmpfs tmpfs rw\n";
    fixture.file("sys/class/nvme/state", "1\n");
    assert_eq!(
        resolve(&format!("{root}{child}")),
        covered,
        "a tmpfs on the root mount over the listing, beside a mount stacked on the root"
    );
    let listed = fixture.host.sys.join("class/nvme/state");
    assert_eq!(
        fixture.host.kernel_text(&listed),
        None,
        "a reader under the tmpfs over the listing"
    );
    let hidden =
        "22 20 0:50 / / rw - tmpfs tmpfs rw\n23 22 0:40 / /sys/class/nvme rw - tmpfs tmpfs rw\n";
    assert_eq!(
        (
            resolve(&format!("{root}{hidden}")),
            fixture.host.kernel_text(&listed)
        ),
        (covered.clone(), None),
        "every candidate on a mount stacked on the root, so nothing proves a whole sysfs"
    );
    fs::remove_dir_all(fixture.host.sys.join("class/nvme")).unwrap();
    let state = fixture.host.sys.join("kernel/debug/state");
    let debug = |tmpfs: &str, debugfs: u32| {
        let debugfs = format!("24 {debugfs} 0:7 / /sys/kernel/debug rw - debugfs debugfs rw\n");
        fixture.table(&format!("{root}{stack}{tmpfs}{debugfs}"));
        fixture.host.kernel_text(&state).is_some()
    };
    let tmpfs = "23 22 0:40 / /sys/kernel/debug rw - tmpfs tmpfs rw\n";
    assert!(debug("", 22), "premise: a debugfs on the upper sysfs");
    assert!(
        !debug(tmpfs, 21),
        "a tmpfs over a debugfs on the lower sysfs"
    );
}

/// A parent ID that names no record, or the record's own ID, ends its links, as the root mount of a namespace does.
/// A table whose links form a loop, or that lists one ID twice, is unreadable.
#[test]
fn a_mount_table_whose_parent_links_loop_or_repeat_an_id_is_unreadable() {
    let fixture = Fixture::new(4096);
    fs::remove_dir_all(fixture.host.sys.join("class/nvme")).unwrap();
    let seqnum = fixture.host.sys.join("kernel/uevent_seqnum");
    let read = |links: [&str; 2], linked: bool| {
        let [root, sysfs] = links;
        let table = format!(
            "{root} 259:1 / / rw - xfs /dev/nvme0n1p1 rw\n{sysfs} 0:25 / /sys rw - sysfs sysfs rw\n"
        );
        let checked = super::identity::Mounts::of(&table, &fixture.host).is_ok();
        assert_eq!(checked, linked, "the links of {links:?}");
        fixture.file("proc/thread-self/mountinfo", &table);
        let unused = fixture.host.check_unused("nvme1n1").err();
        (
            fixture.host.resolve(&DeviceRequest::ebs(VOLUME)),
            unused,
            fixture.host.kernel_text(&seqnum).is_some(),
        )
    };
    for links in [["20 999", "21 20"], ["20 20", "21 20"]] {
        assert_eq!(
            read(links, true).0,
            Err(IdentityError::NotFound),
            "{links:?}"
        );
    }
    let unreadable = Some(IdentityError::Unverifiable("mounts"));
    for links in [["20 21", "21 20"], ["21 1", "21 20"], ["20 1", "20 20"]] {
        let refused = (
            Err(IdentityError::Unverifiable("mounts")),
            unreadable.clone(),
            false,
        );
        assert_eq!(read(links, false), refused, "{links:?}");
    }
}

const LISTED_ONCE: &str =
    "20 20 259:1 / / rw - xfs /dev/nvme0n1p1 rw\n21 20 0:25 / /sys rw - sysfs sysfs rw\n";
const LISTED_TWICE: &str = "20 20 259:1 / / rw - xfs /dev/nvme0n1p1 rw\n21 20 0:25 / /sys rw - sysfs sysfs rw\n\
                            21 20 0:26 / /mnt rw - tmpfs tmpfs rw\n";

fn judged_over(tables: &[&str]) -> (bool, usize) {
    let fixture = Fixture::new(512);
    let seqnum = fixture.host.sys.join("kernel/uevent_seqnum");
    fixture.file("proc/thread-self/mountinfo", tables[0]);
    let reads = Rc::new(Cell::new(0));
    let next = {
        let reads = Rc::clone(&reads);
        let later: Vec<String> = tables[1..].iter().map(|&table| table.to_owned()).collect();
        move |table: &Path| {
            if let Some(text) = later.get(reads.get()) {
                fs::write(table, text).unwrap();
            }
            reads.set(reads.get() + 1);
        }
    };
    TABLE_READ.set(Some(Box::new(next)));
    let admitted = fixture.host.kernel(&seqnum).is_ok();
    TABLE_READ.set(None);
    (admitted, reads.get())
}

#[test]
fn a_mount_table_that_lists_an_id_twice_is_read_again_at_most_twice() {
    let twice = LISTED_TWICE;
    assert_eq!(judged_over(&[LISTED_ONCE, twice]), (true, 1), "premise");
    assert_eq!(
        judged_over(&[twice, LISTED_ONCE]),
        (true, 2),
        "an ID listed twice at the first read alone"
    );
    assert_eq!(
        judged_over(&[twice, twice, LISTED_ONCE]),
        (true, 3),
        "an ID listed twice at the first two reads"
    );
    assert_eq!(
        judged_over(&[twice, twice, twice, LISTED_ONCE]),
        (false, 3),
        "an ID listed twice at each of the three reads"
    );
}

#[test]
fn a_mount_table_with_another_fault_than_an_id_listed_twice_is_refused_at_its_first_read() {
    let looped =
        "20 21 259:1 / / rw - xfs /dev/nvme0n1p1 rw\n21 20 0:25 / /sys rw - sysfs sysfs rw\n";
    let unparsed = format!("{LISTED_ONCE}22 20 0:26 / /mnt rw\n");
    let unparsed_twice = format!("{LISTED_TWICE}22 20 0:26 / /mnt rw\n");
    for (fault, table) in [
        ("a loop of parent links", looped),
        ("a record with no separator", &unparsed[..]),
        (
            "a record with no separator beside an ID listed twice",
            &unparsed_twice[..],
        ),
    ] {
        assert_eq!(judged_over(&[table, LISTED_ONCE]), (false, 1), "{fault}");
    }
}

/// When sysfs, proc, or debugfs mounts a subtree at its usual base, `kernel_text` treats entries beneath that base
/// as covered. A mount rooted at `/` preserves their visibility: at `sys` it is a second `sysfs` that its parent
/// link stacks on the whole one. The same second record with no parent link to the first, as the fixture's helper
/// writes it, leaves the mount on top at `sys` to the order of the list and covers the entry under either root.
#[test]
fn a_subtree_of_the_base_s_own_file_system_at_the_base_covers_it_for_every_reader() {
    let fixture = Fixture::new(4096);
    fixture.file("sys/kernel/debug/state", "1\n");
    let host = &fixture.host;
    let seqnum = host.sys.join("kernel/uevent_seqnum");
    let entries = [
        (21, "0:25", "/sys", "sysfs", &seqnum),
        (20, "0:24", "/proc", "proc", &host.proc.join("uptime")),
        (
            21,
            "0:7",
            "/sys/kernel/debug",
            "debugfs",
            &host.sys.join("kernel/debug/state"),
        ),
    ];
    for (parent, device, at, kind, entry) in entries {
        for (root, shown) in [("/", true), ("/kernel", false), ("/x\\04", false)] {
            fixture.table(&format!(
                "{OWN_SYS_ROOT}22 {parent} {device} {root} {at} rw - {kind} {kind} rw\n"
            ));
            let read = host.kernel_text(entry);
            assert_eq!(
                read.is_some(),
                shown,
                "{kind} at {at} with root {root}: {read:?}"
            );
        }
    }
    for root in ["/", "/kernel"] {
        fixture.rooted_mounts(&[
            (
                "/dev/nvme0n1p1 / xfs rw 0 0\nsysfs /sys sysfs rw 0 0\n",
                "/",
            ),
            ("sysfs /sys sysfs rw 0 0\n", root),
        ]);
        assert_eq!(
            host.kernel_text(&seqnum),
            None,
            "a second sysfs at /sys with root {root} and no parent link to the first"
        );
    }
}

/// The root file system and a whole `sysfs` attached to it: the records ahead of the `proc` records in the tables
/// on the bind of `/proc/sys` on itself, and the mounts under a stack that a table states by its parent links.
const OWN_SYS_ROOT: &str =
    "20 1 259:1 / / rw - xfs /dev/nvme0n1p1 rw\n21 20 0:25 / /sys rw - sysfs sysfs rw\n";
/// A second whole `sysfs` at `/sys`, attached to the one of [`OWN_SYS_ROOT`]: the upper mount of a stack that a
/// table states by its parent link. It hides a mount below `/sys` that the lower one holds.
const STACKED_SYS: &str = "23 21 0:25 / /sys rw - sysfs sysfs rw\n";
/// A whole `proc` at `/proc`, on device `0:24`.
const OWN_SYS_PROC: &str = "22 20 0:24 / /proc rw,nosuid,nodev,noexec,relatime - proc proc rw\n";
/// The bind of that `proc` instance's `sys` directory on itself, remounted read-only.
const OWN_SYS_BIND: &str =
    "23 22 0:24 /sys /proc/sys ro,nosuid,nodev,noexec,relatime - proc proc rw\n";

/// A container runtime keeps `/proc/sys` read-only by binding the directory on itself and remounting the bind
/// read-only. The bind's record names the `proc` instance's own `sys` directory: type `proc`, root `/sys`, the
/// whole `proc` mount on top at `/proc` as its parent and that mount's device. Path lookup reaches the same
/// directory with the bind as without it, so each entry below it is the kernel's own: the binder's read of the
/// instance and boot IDs gives the pair, and the kernel release and the default IPv6 switch read as their texts.
/// Where two `proc` mounts stand at `/proc`, the bind shows the directory of the one on top by its parent link,
/// wherever the table lists that mount, and names its device; a bind on the lower mount is hidden under the upper
/// one and changes no read. The upper mount is the one on top by that link whichever of the two has the larger
/// mount ID. Two mounts of one instance at `/proc` name one device, so the parent link alone tells the one on top
/// from the one under it, and the bind on the upper one reads. A mount of another type under the `proc` mount at
/// `/proc` changes no read either: the mount on top
/// there decides, and the layout asks of a mount under it only that the parent links place it there. The layout
/// holds the record's place, type, root, parent and device and neither its source nor its access
/// mode: a `proc` instance mounted under another source name and the bind ahead of its read-only remount read the
/// same. The runtime's other default mounts below `/proc`, read-only binds of other entries on
/// themselves and masks over a directory and over a file, and a mount below `/proc/sys` with the copy the recursive
/// bind makes of it, stand off the lookup of these entries and change no read.
#[test]
fn a_bind_of_the_proc_instance_s_sys_directory_on_itself_covers_no_entry_below_it() {
    let fixture = Fixture::new(4096);
    let host = &fixture.host;
    let one = format!("{OWN_SYS_ROOT}{OWN_SYS_PROC}{OWN_SYS_BIND}");
    let bind = (super::identity::records(&one).flatten())
        .find(|mount| mount.at == "/proc/sys")
        .unwrap();
    assert_eq!(
        (bind.root, bind.device),
        ("/sys", "0:24"),
        "the bind's record keeps the device it names"
    );
    let upper = "24 22 0:62 / /proc rw,relatime - proc proc rw\n";
    let on_upper = "25 24 0:62 /sys /proc/sys ro,relatime - proc proc rw\n";
    let stacked = format!("{OWN_SYS_ROOT}{OWN_SYS_PROC}{upper}{on_upper}");
    let moved = format!("{OWN_SYS_ROOT}{upper}{OWN_SYS_PROC}{on_upper}");
    let hidden = format!("{one}{upper}{on_upper}");
    let third = format!(
        "{OWN_SYS_ROOT}{OWN_SYS_PROC}{upper}26 24 0:63 / /proc rw - proc proc rw\n\
         27 26 0:63 /sys /proc/sys ro - proc proc rw\n"
    );
    let renumbered = format!(
        "{OWN_SYS_ROOT}24 26 0:62 / /proc rw - proc proc rw\n\
         26 20 0:24 / /proc rw - proc proc rw\n\
         27 24 0:62 /sys /proc/sys ro - proc proc rw\n"
    );
    let sourced = one.replace(" - proc proc ", " - proc none ");
    let one_instance = format!(
        "{OWN_SYS_ROOT}{OWN_SYS_PROC}24 22 0:24 / /proc rw - proc proc rw\n\
         25 24 0:24 /sys /proc/sys ro - proc proc rw\n"
    );
    let over_foreign = format!(
        "{OWN_SYS_ROOT}22 20 0:40 / /proc rw - tmpfs tmpfs rw\n\
         24 22 0:24 / /proc rw - proc proc rw\n\
         25 24 0:24 /sys /proc/sys ro - proc proc rw\n"
    );
    let writable = format!(
        "{OWN_SYS_ROOT}{OWN_SYS_PROC}23 22 0:24 /sys /proc/sys rw,nosuid,nodev,noexec,relatime - proc proc rw\n"
    );
    let defaults = format!(
        "{one}24 22 0:24 /bus /proc/bus ro,nosuid,nodev,noexec,relatime - proc proc rw\n\
         25 22 0:24 /sysrq-trigger /proc/sysrq-trigger ro,nosuid,nodev,noexec,relatime - proc proc rw\n\
         26 22 0:40 / /proc/acpi ro,relatime - tmpfs tmpfs ro\n\
         27 22 0:5 /null /proc/kcore rw,nosuid - devtmpfs devtmpfs rw\n\
         28 22 0:41 / /proc/sys/fs/binfmt_misc rw,relatime - binfmt_misc binfmt_misc rw\n\
         29 23 0:41 / /proc/sys/fs/binfmt_misc rw,relatime - binfmt_misc binfmt_misc rw\n"
    );
    for (table, layout) in [
        (&one, "one proc mount at the base"),
        (
            &stacked,
            "two proc mounts at the base, the bind on the one on top",
        ),
        (
            &moved,
            "two proc mounts at the base, the one on top listed first",
        ),
        (&hidden, "two proc mounts at the base, a bind on each"),
        (
            &third,
            "three proc mounts at the base, the bind on the one on top",
        ),
        (
            &renumbered,
            "two proc mounts at the base, the one on top with the smaller mount ID",
        ),
        (
            &sourced,
            "a proc instance mounted under another source name",
        ),
        (
            &one_instance,
            "two mounts of one proc instance at the base, the bind on the one on top",
        ),
        (
            &over_foreign,
            "a proc mount over a foreign mount at the base, the bind on the proc mount",
        ),
        (&writable, "the bind ahead of its read-only remount"),
        (
            &defaults,
            "the runtime's other default mounts below the base",
        ),
    ] {
        fixture.table(table);
        assert_eq!(
            host.shown_instance_and_boot(),
            Some((INSTANCE.to_owned(), BOOT.to_owned())),
            "{layout}"
        );
        for (entry, text) in [
            ("sys/kernel/osrelease", RELEASE),
            ("sys/net/ipv6/conf/default/disable_ipv6", "0"),
        ] {
            let read = host.kernel_text(&host.proc.join(entry));
            assert_eq!(read.as_deref(), Some(text), "{entry} under {layout}");
        }
    }
}

/// The bind of the `proc` instance's `sys` directory on itself is the one mount below a base that covers nothing.
/// Each table of the loop passes the table's check and holds a mount the admitted layout excludes, and under each
/// the binder's read of the instance and boot IDs gives no pair and the entry the mount stands over reads as
/// covered. The record's device and root are compared whole: the bind is refused on a device that shares only the
/// base mount's minor number, or whose text begins or extends the base mount's, and on a root that is another
/// directory whose path ends in `sys`, or whose escape does not decode. The mount the bind is attached to must be a
/// `proc` mount: the bind on a mount of another type at the base, with the root and the device of the whole
/// `proc`, is refused. A subtree of the instance stacked at
/// the base over the whole `proc` hides the bind, and the rule for a mount at the base judges the entry. The
/// whole `proc` mount the bind is attached to is on top at the base by parent links alone: where the
/// links leave another mount at the base unordered against it and the table lists the bind behind that mount, the
/// bind is refused whichever of the two base mounts the table lists first. Where `Mounts::on_top`, which takes the
/// last candidate in list order that is no parent-link ancestor of another, selects a mount
/// at the base and not the bind, the rule for a mount at the base judges the entry, and it takes no mount that
/// the order of the records alone places on top: under one table, a whole `proc`
/// at the base whose record names itself as its parent, listed behind the bind, the boot ID counts as covered. The
/// tables
/// behind the loop are read through the entries named with them. A mount on the IPv6 switch's lookup
/// that the bind hides changes no read; its copy attached to the bind covers the switch, and the pair, whose
/// lookup the copy stands off, still reads. Another directory of the instance bound on itself directly below the
/// base covers its entries, and so does the admitted record at `proc/sys` below the base, a place whose last names
/// are the admitted place's: the place is compared whole. The boot ID spelled through a `..`, below the base or in
/// the base's own spelling,
/// reads under the whole `proc` alone and counts as covered under the admitted bind, which answers for a descent
/// alone. The place is `sys` below the base wherever the base stands: under a host whose `proc` base is another
/// directory, the bind at `sys` below that base reads and the same record on another device covers. A `sysfs`
/// and a `debugfs`
/// record of the admitted shape below their own bases cover their entries, since the layout is the `proc` base's
/// alone. A mount over a directory whose link leads to the boot ID, listed ahead of the admitted bind, covers the
/// link: a link is the entry of the mount that holds it, so the bind on top of the listing does not speak for it.
/// The admitted record at that directory covers the link too, since its place is not `sys`. That link's text
/// steps up and stays below the base, and it reads under the admitted bind. A link whose text puts the lookup
/// outside the base on the way reads under the whole `proc` alone and counts as covered under the admitted bind,
/// for a text that climbs above the base and comes back and for the boot ID's absolute path: the bind answers
/// for a lookup that stays below `proc`. An absolute text that passes a link to the base outside the host's root
/// is judged the same way: the table names no place outside the root, so that link is left out of the places, as
/// a link on a fixture's own scratch path is. The report of such a step joins the guard of the admitted bind and no
/// other rule: under a mount on the thread's root directory, where a parent step of the entry's own path counts
/// as covered, the link whose text climbs above the base still reads, a limit the rule's documentation states.
#[test]
fn every_other_mount_below_a_base_covers_beside_the_proc_instance_s_own_sys_bind() {
    let fixture = Fixture::new(4096);
    let host = &fixture.host;
    let table = |rows: &str| {
        fixture.table(&format!("{OWN_SYS_ROOT}{rows}"));
        let text = host.mount_table().unwrap();
        let checked = super::identity::Mounts::of(&text, host).is_ok();
        assert!(checked, "premise: the table's check passes {rows:?}");
    };
    let admitted = format!("{OWN_SYS_PROC}{OWN_SYS_BIND}");
    table(&admitted);
    assert!(
        host.shown_instance_and_boot().is_some(),
        "premise: the admitted bind"
    );
    let boot = host.proc.join("sys/kernel/random/boot_id");
    let tag = host.sys.join("devices/virtual/dmi/id/board_asset_tag");
    let upper = "24 22 0:62 / /proc rw - proc proc rw\n";
    for (rows, entry, cover) in [
        (
            format!("{OWN_SYS_PROC}23 22 0:62 /sys /proc/sys ro - proc proc rw\n"),
            &boot,
            "the sys directory of another proc instance: the same record on another device",
        ),
        (
            format!("{OWN_SYS_PROC}23 22 1:24 /sys /proc/sys ro - proc proc rw\n"),
            &boot,
            "the same record on another device with the same minor number",
        ),
        (
            format!("{OWN_SYS_PROC}23 22 0:2 /sys /proc/sys ro - proc proc rw\n"),
            &boot,
            "the same record on a device whose text begins the base mount's",
        ),
        (
            format!("{OWN_SYS_PROC}23 22 0:240 /sys /proc/sys ro - proc proc rw\n"),
            &boot,
            "the same record on a device whose text the base mount's begins",
        ),
        (
            format!("{OWN_SYS_PROC}23 22 0:24 /sys/kernel /proc/sys ro - proc proc rw\n"),
            &boot,
            "another directory of the instance: another root on the same device",
        ),
        (
            format!("{OWN_SYS_PROC}23 22 0:24 / /proc/sys ro - proc proc rw\n"),
            &boot,
            "the whole instance at the same place",
        ),
        (
            format!("{OWN_SYS_PROC}23 22 0:24 /kernel/sys /proc/sys ro - proc proc rw\n"),
            &boot,
            "another directory of the instance whose path ends in sys",
        ),
        (
            format!("{OWN_SYS_PROC}23 22 0:24 /sys\\ /proc/sys ro - proc proc rw\n"),
            &boot,
            "the same record with a root whose escape does not decode",
        ),
        (
            format!("{OWN_SYS_PROC}23 22 0:40 / /proc/sys ro - tmpfs tmpfs rw\n"),
            &boot,
            "a foreign mount at the same place",
        ),
        (
            format!("{OWN_SYS_PROC}23 22 0:24 /sys /proc/sys ro - tmpfs proc rw\n"),
            &boot,
            "the same record under another type",
        ),
        (
            format!("{OWN_SYS_PROC}23 22 0:24 /sys /proc/sys/kernel ro - proc proc rw\n"),
            &boot,
            "the same record at a deeper place",
        ),
        (
            format!("{OWN_SYS_PROC}23 22 0:24 /sys/kernel /proc/sys/kernel ro - proc proc rw\n"),
            &boot,
            "a bind of a directory on itself farther down the lookup",
        ),
        (
            format!("{OWN_SYS_PROC}23 23 0:24 /sys /proc/sys ro - proc proc rw\n"),
            &boot,
            "the same record attached to no mount",
        ),
        (
            format!(
                "{OWN_SYS_PROC}24 24 0:24 / /proc rw - proc proc rw\n\
                 25 22 0:24 /sys /proc/sys ro - proc proc rw\n"
            ),
            &boot,
            "the same record attached to a mount at the base that is not the one on top",
        ),
        (
            format!(
                "24 24 0:24 / /proc rw - proc proc rw\n\
                 {OWN_SYS_PROC}25 22 0:24 /sys /proc/sys ro - proc proc rw\n"
            ),
            &boot,
            "the same record on a mount the links leave unordered at the base, that mount listed last of the two",
        ),
        (
            format!(
                "24 24 0:24 / /proc rw - proc proc rw\n\
                 25 22 0:24 /sys /proc/sys ro - proc proc rw\n{OWN_SYS_PROC}"
            ),
            &boot,
            "the same record on a mount the links leave unordered at the base, the bind listed ahead of it",
        ),
        (
            format!("{admitted}24 23 0:40 / /proc/sys rw - tmpfs tmpfs rw\n"),
            &boot,
            "a mount stacked over the admitted bind at the same place",
        ),
        (
            format!("{admitted}24 22 0:24 /self /proc rw - proc proc rw\n"),
            &boot,
            "a subtree of the instance stacked at the base over the whole proc, which hides the admitted bind",
        ),
        (
            format!("{admitted}24 23 0:24 /sys /proc/sys ro - proc proc rw\n"),
            &boot,
            "a second bind of the directory stacked over the admitted one",
        ),
        (
            format!("{admitted}24 23 0:24 /sys/kernel /proc/sys/kernel ro - proc proc rw\n"),
            &boot,
            "a mount stacked over the admitted bind between it and the entry",
        ),
        (
            format!(
                "{admitted}24 23 0:40 /boot_id /proc/sys/kernel/random/boot_id ro - tmpfs tmpfs rw\n"
            ),
            &boot,
            "a mount over the entry itself, on the admitted bind",
        ),
        (
            format!(
                "{admitted}24 21 0:40 /tag /sys/devices/virtual/dmi/id/board_asset_tag ro - tmpfs tmpfs rw\n"
            ),
            &tag,
            "a mount over the other identifier's entry, beside the admitted bind",
        ),
        (
            format!(
                "{OWN_SYS_PROC}23 22 0:40 / /proc/sys rw - tmpfs tmpfs rw\n\
                 24 23 0:24 /sys /proc/sys ro - proc proc rw\n"
            ),
            &boot,
            "the same record over a foreign mount at the same place",
        ),
        (
            format!("{OWN_SYS_PROC}{upper}25 24 0:24 /sys /proc/sys ro - proc proc rw\n"),
            &boot,
            "two proc mounts at the base, the bind on the device of the lower one",
        ),
        (
            "23 20 0:24 /sys /proc/sys ro - proc proc rw\n".to_owned(),
            &boot,
            "the same record where no proc mount stands at the base",
        ),
        (
            format!("22 20 0:24 /self /proc rw - proc proc rw\n{OWN_SYS_BIND}"),
            &boot,
            "the same record over a subtree of the instance at the base",
        ),
        (
            format!("22 20 0:24 / /proc rw - tmpfs tmpfs rw\n{OWN_SYS_BIND}"),
            &boot,
            "the same record on a mount of another type at the base, with the whole proc's root and device",
        ),
        (
            format!("{OWN_SYS_PROC}23 21 0:25 /devices /sys/devices ro - sysfs sysfs rw\n"),
            &tag,
            "the same form below the sysfs base: the sysfs instance's devices directory on itself",
        ),
    ] {
        table(&rows);
        assert_eq!(host.shown_instance_and_boot(), None, "{cover}");
        assert_eq!(host.kernel_text(entry), None, "the entry under {cover}");
    }
    let switch = host.proc.join("sys/net/ipv6/conf/default/disable_ipv6");
    let deeper = "/sys/net/ipv6/conf/default /proc/sys/net/ipv6/conf/default ro - proc proc rw\n";
    let under = format!("{admitted}24 22 0:24 {deeper}");
    table(&under);
    assert_eq!(
        host.kernel_text(&switch).as_deref(),
        Some("0"),
        "premise: a mount on the switch's lookup that the admitted bind hides"
    );
    table(&format!("{under}25 23 0:24 {deeper}"));
    assert_eq!(
        host.kernel_text(&switch),
        None,
        "the copy of that mount on the admitted bind"
    );
    assert_eq!(
        host.shown_instance_and_boot(),
        Some((INSTANCE.to_owned(), BOOT.to_owned())),
        "the pair, whose lookup the copy stands off"
    );
    fixture.file("proc/bus/state", "1\n");
    let bus = host.proc.join("bus/state");
    table(&admitted);
    assert_eq!(
        host.kernel_text(&bus).as_deref(),
        Some("1"),
        "premise: an entry of the whole proc beside the admitted bind"
    );
    table(&format!(
        "{admitted}24 22 0:24 /bus /proc/bus ro - proc proc rw\n"
    ));
    assert_eq!(
        host.kernel_text(&bus),
        None,
        "another directory of the instance bound on itself directly below the base"
    );
    fixture.file("proc/proc/sys/state", "1\n");
    let nested = host.proc.join("proc/sys/state");
    table(&admitted);
    assert_eq!(
        host.kernel_text(&nested).as_deref(),
        Some("1"),
        "premise: an entry of the whole proc below a directory named as the base is, beside the admitted bind"
    );
    table(&format!(
        "{OWN_SYS_PROC}24 22 0:24 /sys /proc/proc/sys ro - proc proc rw\n"
    ));
    assert_eq!(
        host.kernel_text(&nested),
        None,
        "the same record at a place whose last names are the admitted place's, below a directory of the base"
    );
    let stepped = host.proc.join("sys/kernel/../kernel/random/boot_id");
    let above = host.proc.join("sys/../sys/kernel/random/boot_id");
    table(OWN_SYS_PROC);
    assert_eq!(
        host.kernel_text(&stepped).as_deref(),
        Some(BOOT),
        "premise: the boot ID spelled through a parent step, under the whole proc alone"
    );
    assert_eq!(
        host.kernel_text(&above).as_deref(),
        Some(BOOT),
        "premise: the boot ID spelled through a parent step out of the sys directory and back, under the whole \
         proc alone"
    );
    table(&admitted);
    assert_eq!(
        host.kernel_text(&stepped),
        None,
        "the boot ID spelled through a parent step, under the admitted bind"
    );
    assert_eq!(
        host.kernel_text(&above),
        None,
        "the boot ID spelled through a parent step out of the bind and back, under the admitted bind"
    );
    table(&format!(
        "{OWN_SYS_PROC}25 22 0:24 /sys /proc/sys ro - proc proc rw\n24 24 0:24 / /proc rw - proc proc rw\n"
    ));
    assert_eq!(
        host.kernel_text(&boot),
        None,
        "a whole proc at the base whose record names itself as its parent, listed behind the bind: the last \
         candidate in list order that no parent link marks, which on_top selects and no parent link places above \
         the mount the bind is attached to"
    );
    let aliased = Host {
        proc: host.proc.join("../proc"),
        ..host.clone()
    };
    let through = aliased.proc.join("sys/kernel/random/boot_id");
    table(OWN_SYS_PROC);
    assert_eq!(
        aliased.kernel_text(&through).as_deref(),
        Some(BOOT),
        "premise: the boot ID below a base spelled through a parent step, under the whole proc alone"
    );
    table(&admitted);
    assert_eq!(
        aliased.kernel_text(&through),
        None,
        "the boot ID below a base spelled through a parent step, under the admitted bind"
    );
    let elsewhere = Host {
        proc: fixture.root.join("host/proc"),
        ..host.clone()
    };
    let moved = elsewhere.proc.join("sys/kernel/random/boot_id");
    fixture.file("host/proc/sys/kernel/random/boot_id", &format!("{BOOT}\n"));
    let planted = super::identity::PLANTED_ROOT;
    let root_id = fs::read_to_string(host.proc.join(planted)).unwrap();
    fixture.file(&format!("host/proc/{planted}"), &root_id);
    let relocated = |device: &str| {
        let rows = format!(
            "{OWN_SYS_ROOT}22 20 0:24 / /host/proc rw - proc proc rw\n\
             23 22 {device} /sys /host/proc/sys ro - proc proc rw\n"
        );
        fixture.file("host/proc/thread-self/mountinfo", &rows);
        let text = elsewhere.mount_table().unwrap();
        let checked = super::identity::Mounts::of(&text, &elsewhere).is_ok();
        assert!(checked, "premise: the table's check passes {rows:?}");
    };
    relocated("0:24");
    assert_eq!(
        elsewhere.kernel_text(&moved).as_deref(),
        Some(BOOT),
        "the admitted bind at sys below a proc base that stands at another place"
    );
    relocated("0:62");
    assert_eq!(
        elsewhere.kernel_text(&moved),
        None,
        "the same record on another device, below a proc base that stands at another place"
    );
    fixture.file("sys/sys/state", "1\n");
    let state = host.sys.join("sys/state");
    table(&admitted);
    assert_eq!(
        host.kernel_text(&state).as_deref(),
        Some("1"),
        "premise: an entry of the whole sysfs"
    );
    table(&format!(
        "{OWN_SYS_PROC}24 21 0:25 /sys /sys/sys ro - sysfs sysfs rw\n"
    ));
    assert_eq!(
        host.kernel_text(&state),
        None,
        "a sysfs record of the admitted shape below the sysfs base"
    );
    fixture.file("sys/kernel/debug/sys/state", "1\n");
    let traced = host.sys.join("kernel/debug/sys/state");
    let debugfs = format!("{OWN_SYS_PROC}24 21 0:7 / /sys/kernel/debug rw - debugfs debugfs rw\n");
    table(&debugfs);
    assert_eq!(
        host.kernel_text(&traced).as_deref(),
        Some("1"),
        "premise: an entry of the whole debugfs"
    );
    table(&format!(
        "{debugfs}25 24 0:7 /sys /sys/kernel/debug/sys ro - debugfs debugfs rw\n"
    ));
    assert_eq!(
        host.kernel_text(&traced),
        None,
        "a debugfs record of the admitted shape below the debugfs base"
    );
    let held = host.proc.join("held");
    fs::create_dir(&held).unwrap();
    symlink("../sys/kernel/random/boot_id", held.join("boot")).unwrap();
    table(&admitted);
    assert_eq!(
        host.kernel_text(&held.join("boot")).as_deref(),
        Some(BOOT),
        "premise: a link of the proc instance to the boot ID, under the admitted bind"
    );
    table(&format!(
        "{OWN_SYS_PROC}24 22 0:40 / /proc/held rw - tmpfs tmpfs rw\n{OWN_SYS_BIND}"
    ));
    assert_eq!(
        host.kernel_text(&held.join("boot")),
        None,
        "a mount over the link's directory, listed ahead of the admitted bind"
    );
    table(&format!(
        "{OWN_SYS_PROC}24 22 0:24 /sys /proc/held ro - proc proc rw\n"
    ));
    assert_eq!(
        host.kernel_text(&held.join("boot")),
        None,
        "the same record at another place directly below the base"
    );
    symlink("../../proc/sys/kernel/random/boot_id", held.join("above")).unwrap();
    symlink(&boot, held.join("absolute")).unwrap();
    let beside = Fixture::new(4096);
    symlink(&host.proc, beside.root.join("alias")).unwrap();
    let aliased = beside.root.join("alias/sys/kernel/random/boot_id");
    symlink(aliased, held.join("aliased")).unwrap();
    for (link, text) in [
        ("above", "climbs above the base and comes back"),
        ("absolute", "is the boot ID's absolute path"),
        (
            "aliased",
            "is an absolute path that passes a link to the base outside the host's root, a place the table \
             cannot name",
        ),
    ] {
        table(OWN_SYS_PROC);
        assert_eq!(
            host.kernel_text(&held.join(link)).as_deref(),
            Some(BOOT),
            "premise: a link of the proc instance whose text {text}, under the whole proc alone"
        );
        table(&admitted);
        assert_eq!(
            host.kernel_text(&held.join(link)),
            None,
            "a link of the proc instance whose text {text}, under the admitted bind"
        );
    }
    fixture.file("proc/bus/state", "1\n");
    let state = fs::canonicalize(host.proc.join("bus/state")).unwrap();
    let through_bind = host.proc.join("sys/state");
    symlink(&state, &through_bind).unwrap();
    symlink(&state, held.join("state")).unwrap();
    symlink("../../proc/sys/kernel/random", held.join("climb")).unwrap();
    let judged = |entry: &Path| host.kernel(entry).map(drop).map_err(|error| error.kind());
    let absent = held.join("climb/absent");
    table(OWN_SYS_PROC);
    assert_eq!(
        (
            host.kernel_text(&through_bind).as_deref(),
            host.kernel_text(&held.join("state")).as_deref(),
            judged(&absent)
        ),
        (Some("1"), Some("1"), Ok(())),
        "premise, under the whole proc alone: two links with one absolute text to a file outside proc/sys, \
         one held below proc/sys and one beside it, and an absent child behind a link whose text climbs above \
         the base"
    );
    table(&admitted);
    assert_eq!(
        (
            judged(&through_bind),
            judged(&held.join("state")),
            judged(&absent)
        ),
        (Err(io::ErrorKind::Other), Ok(()), Err(io::ErrorKind::Other)),
        "under the admitted bind: the link held below proc/sys, whose lookup the bind shows, is refused by \
         its step outside the base; the same text held beside proc/sys, whose lookup passes no name the bind \
         shows, is judged by the whole proc; and the absent child is refused by the step ahead of it"
    );
    table(&format!(
        "{OWN_SYS_PROC}30 20 0:50 / / rw - tmpfs tmpfs rw\n"
    ));
    assert_eq!(
        (
            host.kernel_text(&above),
            host.kernel_text(&held.join("above")).as_deref()
        ),
        (None, Some(BOOT)),
        "a stated limit: under a mount on the thread's root directory the rule refuses a parent step of the \
         entry's own path and reads a link whose text climbs above the base, since the walk's report joins the \
         guard of the admitted bind and no other rule"
    );
}

/// The order of a table's records places no mount on another: a mount at a base answers for an entry only where
/// parent links place it above every other mount the entry's lookup reaches at or below the base. A whole `proc`
/// whose record names itself as its parent has no link to the whole `proc` the table attaches to the root, so
/// with both at the base the links leave the two unordered and the boot ID counts as covered wherever the table
/// lists either record: with no other mount below the base, behind a mount over the `sys` directory of the
/// attached one, ahead of that mount, and behind the admitted bind with a mount over the boot ID on it. Each of
/// those covers refuses the boot ID without the second record too. A third whole `proc` stacked by its parent
/// link on the attached one is on top of that one alone, and the unlinked record beside them still refuses. The
/// rule holds for a mount below the base as for one at it: a mount over the `sys` directory that names itself as
/// its parent, listed ahead of the one whole `proc`, covers the boot ID. One whole `proc` at the base reads,
/// attached to the root or named as its own parent, and so do two that a parent link stacks.
#[test]
fn a_mount_at_the_base_that_only_the_order_of_the_records_places_on_top_answers_for_no_entry() {
    let fixture = Fixture::new(4096);
    let host = &fixture.host;
    let table = |rows: &str| {
        fixture.table(&format!("{OWN_SYS_ROOT}{rows}"));
        let text = host.mount_table().unwrap();
        let checked = super::identity::Mounts::of(&text, host).is_ok();
        assert!(checked, "premise: the table's check passes {rows:?}");
    };
    let boot = host.proc.join("sys/kernel/random/boot_id");
    let unlinked = "24 24 0:24 / /proc rw - proc proc rw\n";
    let upper = "27 22 0:62 / /proc rw - proc proc rw\n";
    let over_sys = "25 22 0:40 / /proc/sys rw - tmpfs tmpfs rw\n";
    let bind = "25 22 0:24 /sys /proc/sys ro - proc proc rw\n";
    let over_boot = "26 25 0:40 /boot_id /proc/sys/kernel/random/boot_id ro - tmpfs tmpfs rw\n";
    for (rows, layout) in [
        (
            format!("{OWN_SYS_PROC}{over_sys}"),
            "a mount over the sys directory of the whole proc",
        ),
        (
            format!("{OWN_SYS_PROC}{over_sys}{unlinked}"),
            "that mount, and a whole proc that names itself as its parent listed last",
        ),
        (
            format!("{OWN_SYS_PROC}{unlinked}{over_sys}"),
            "that mount, and a whole proc that names itself as its parent listed ahead of it",
        ),
        (
            format!("{OWN_SYS_PROC}{bind}{over_boot}"),
            "the admitted bind with a mount over the boot ID on it",
        ),
        (
            format!("{OWN_SYS_PROC}{bind}{over_boot}{unlinked}"),
            "that bind and that mount, and a whole proc that names itself as its parent listed last",
        ),
        (
            format!("{OWN_SYS_PROC}{unlinked}"),
            "two whole proc mounts at the base with no parent link between them",
        ),
        (
            format!("{unlinked}{OWN_SYS_PROC}"),
            "the same two, the one attached to the root listed last",
        ),
        (
            format!("{unlinked}{OWN_SYS_PROC}{upper}"),
            "a whole proc that names itself as its parent beside two that a parent link stacks",
        ),
        (
            format!("28 28 0:40 / /proc/sys rw - tmpfs tmpfs rw\n{OWN_SYS_PROC}"),
            "a mount over the sys directory that names itself as its parent, listed ahead of the whole proc",
        ),
    ] {
        table(&rows);
        assert_eq!(host.kernel_text(&boot), None, "the boot ID under {layout}");
        assert_eq!(
            host.shown_instance_and_boot(),
            None,
            "the pair under {layout}"
        );
    }
    for (rows, layout) in [
        (
            OWN_SYS_PROC.to_owned(),
            "one whole proc attached to the root",
        ),
        (
            unlinked.to_owned(),
            "one whole proc that names itself as its parent",
        ),
        (
            format!("{OWN_SYS_PROC}{upper}"),
            "two whole proc mounts, the upper attached to the lower",
        ),
    ] {
        table(&rows);
        assert_eq!(
            host.kernel_text(&boot).as_deref(),
            Some(BOOT),
            "the boot ID under {layout}"
        );
        assert_eq!(
            host.shown_instance_and_boot(),
            Some((INSTANCE.to_owned(), BOOT.to_owned())),
            "the pair under {layout}"
        );
    }
}

/// A whole `sysfs` at the `sys` base certifies a missing name only where parent links place it on top there. Two
/// whole `sysfs` records at the base with no parent link between them leave the mount that path lookup reaches
/// unknown, whichever the table lists last, and so does such a record beside two that a parent link stacks:
/// `Host::whole` names no mount there. `Host::shown` counts a controller listing that is missing below them
/// as covered, so the resolution answers that the controllers cannot be verified, and the board's asset tag
/// counts as covered. Where the second record names the first as its parent, `Host::whole` names the second,
/// the miss is the kernel's own and the tag reads. The links are held to ancestry, and a listed parent alone
/// does not pass: with a second root record that names itself as its parent, and each of two whole `sysfs` at
/// the base attached to another of the two roots, each names a listed parent, neither stands above the other,
/// and `Host::whole` names no mount. No kernel prints that table; the row holds the test of the links apart
/// from the question whether a record names a parent at all.
#[test]
fn two_whole_sysfs_mounts_at_the_base_with_no_parent_link_between_them_certify_no_miss() {
    let fixture = Fixture::new(4096);
    let host = &fixture.host;
    fs::remove_dir_all(host.sys.join("class/nvme")).unwrap();
    let tag = host.sys.join("devices/virtual/dmi/id/board_asset_tag");
    let root = "20 1 259:1 / / rw - xfs /dev/nvme0n1p1 rw\n";
    let attached = "21 20 0:25 / /sys rw - sysfs sysfs rw\n";
    let unlinked = "27 27 0:25 / /sys rw - sysfs sysfs rw\n";
    let unverifiable = IdentityError::Unverifiable("controllers");
    for (rows, on_top, miss, read, layout) in [
        (
            format!("{attached}{STACKED_SYS}"),
            Some(23),
            IdentityError::NotFound,
            Some(INSTANCE),
            "the second attached to the first",
        ),
        (
            format!("{attached}{unlinked}"),
            None,
            unverifiable.clone(),
            None,
            "the second named as its own parent",
        ),
        (
            format!("{unlinked}{attached}"),
            None,
            unverifiable.clone(),
            None,
            "the one named as its own parent listed first",
        ),
        (
            format!(
                "30 30 0:50 / / rw - tmpfs tmpfs rw\n{attached}31 30 0:25 / /sys rw - sysfs sysfs rw\n"
            ),
            None,
            unverifiable.clone(),
            None,
            "two that each name another root record as their parent",
        ),
        (
            format!("{unlinked}{attached}{STACKED_SYS}"),
            None,
            unverifiable,
            None,
            "one named as its own parent beside two that a parent link stacks",
        ),
    ] {
        fixture.table(&format!("{root}{rows}"));
        let text = host.mount_table().unwrap();
        let mounts = super::identity::Mounts::of(&text, host).unwrap_or_else(|refused| {
            panic!("premise: the table's check passes {rows:?}: {refused}")
        });
        assert_eq!(
            host.whole(&mounts, &host.sys, "sysfs"),
            on_top,
            "the whole sysfs on top at the base, {layout}"
        );
        assert_eq!(
            host.resolve(&DeviceRequest::ebs(VOLUME)),
            Err(miss),
            "a missing controller listing under whole sysfs mounts at the base, {layout}"
        );
        assert_eq!(
            host.kernel_text(&tag).as_deref(),
            read,
            "the asset tag under whole sysfs mounts at the base, {layout}"
        );
    }
}

/// An entry under both bases is refused. `Host::shown` takes the rule for an entry from the base its path lies
/// under, and where one base stands at or below the other an entry under both names no one rule. Read by the
/// `proc` rule, which passes the admitted bind and the whole `proc`, the IOMMU class under a `sys` base that is
/// the `proc` base's `sys` directory is an entry of the `proc` instance: absent there, it reads as a host with no
/// guest IOMMU unit. Under such a host the class gives no answer, with the admitted bind and with the whole
/// `proc` alone, and an entry a `proc` reader names under both bases does not read. The same holds where the two
/// bases are one directory, for a class that lists a unit, and where the `proc` base stands below `sys`. An entry
/// under one base alone reads under each host as it does under a host whose bases stand apart.
#[test]
fn an_entry_under_both_bases_is_refused_with_the_admitted_bind_and_without_it() {
    let fixture = Fixture::new(4096);
    let host = &fixture.host;
    let checked = |host: &Host, layout: &str| {
        let text = host.mount_table().unwrap();
        let checked = super::identity::Mounts::of(&text, host).is_ok();
        assert!(checked, "premise: the table's check passes, {layout}");
    };
    let boot = host.proc.join("sys/kernel/random/boot_id");
    fixture.file("proc/bus/state", "1\n");
    let bus = host.proc.join("bus/state");
    let nested = Host {
        sys: host.proc.join("sys"),
        ..host.clone()
    };
    let merged = Host {
        sys: host.proc.clone(),
        ..host.clone()
    };
    fs::create_dir_all(merged.sys.join("class/iommu/dmar0")).unwrap();
    for (rows, table) in [
        (format!("{OWN_SYS_PROC}{OWN_SYS_BIND}"), "the admitted bind"),
        (OWN_SYS_PROC.to_owned(), "the whole proc alone"),
    ] {
        fixture.table(&format!("{OWN_SYS_ROOT}{rows}"));
        checked(&nested, &format!("sys at proc/sys, with {table}"));
        checked(&merged, &format!("sys at proc, with {table}"));
        assert_eq!(
            (host.kernel_text(&boot).as_deref(), host.guest_iommu()),
            (Some(BOOT), Some(false)),
            "premise: the boot ID and the IOMMU class under bases that stand apart, with {table}"
        );
        assert_eq!(
            nested.kernel_text(&bus).as_deref(),
            Some("1"),
            "premise: an entry under proc alone, sys at proc/sys, with {table}"
        );
        assert_eq!(
            nested.guest_iommu(),
            None,
            "the IOMMU class, absent, sys at proc/sys, with {table}"
        );
        assert_eq!(
            nested.kernel_text(&boot),
            None,
            "the boot ID, sys at proc/sys, with {table}"
        );
        assert_eq!(
            merged.guest_iommu(),
            None,
            "the IOMMU class, listing a unit, sys at proc, with {table}"
        );
    }
    let inner = Host {
        proc: host.sys.join("proc"),
        ..host.clone()
    };
    let within = inner.proc.join("sys/kernel/random/boot_id");
    fixture.file("sys/proc/sys/kernel/random/boot_id", &format!("{BOOT}\n"));
    let planted = super::identity::PLANTED_ROOT;
    let root_id = fs::read_to_string(host.proc.join(planted)).unwrap();
    fixture.file(&format!("sys/proc/{planted}"), &root_id);
    for (bind, table) in [
        (
            "23 22 0:24 /sys /sys/proc/sys ro - proc proc rw\n",
            "the admitted bind",
        ),
        ("", "the whole proc alone"),
    ] {
        let rows = format!("{OWN_SYS_ROOT}22 21 0:24 / /sys/proc rw - proc proc rw\n{bind}");
        fixture.file("sys/proc/thread-self/mountinfo", &rows);
        checked(&inner, &format!("proc at sys/proc, with {table}"));
        assert_eq!(
            inner.guest_iommu(),
            Some(false),
            "premise: the IOMMU class under sys alone, proc at sys/proc, with {table}"
        );
        assert_eq!(
            inner.kernel_text(&within),
            None,
            "the boot ID, proc at sys/proc, with {table}"
        );
    }
}

/// A table that lists a mount on the thread's root directory answers for a descent alone. Path lookup starts below
/// such a mount, so the rule keeps the mount and every mount attached to it out of its candidates, and the
/// kernel's step up to the root directory enters it. The rule does not trace where a `..` leads, so under such a
/// table an entry that names one counts as covered, in the base's own spelling and below the base: under a whole
/// `proc` on the root below the stack, where the stack holds no further mount or a mount of its tree covers the
/// boot ID, and under a `sys`
/// that no record stands at or below. The stack is a mount at `/` whose parent the table lists, or one whose
/// parent the table omits while another record names that parent away from `/`. The same entries read with no
/// mount on the root directory, and an entry spelled as a descent reads under each table: the whole `proc` alone
/// admits a `..`, and the admitted bind refuses one with no stack. The asset tag reads here under tables with no
/// record at or below `sys` because the fixture plants no mount ID at that base: a fixture's base is a plain
/// directory and its table names no mount by an ID of the kernel's, so such a case states nothing of the mount the
/// base stands on, and a test host over a fixture shows the entry to it. With the root file system's ID planted
/// at the base, the rule refuses the tag under the same table: a plant states that the base is the root of the
/// mount it names, here a mount of another kind, and that mount's record is no whole `sysfs`. A base that is a
/// plain directory inside a mount is held on the real `statx` by
/// [`a_base_outside_a_fixture_with_no_record_at_its_name_shows_an_entry_only_as_a_mount_s_root`].
#[test]
fn an_entry_that_names_a_parent_step_is_covered_where_a_mount_stands_on_the_thread_s_root() {
    let fixture = Fixture::new(4096);
    let host = &fixture.host;
    let table = |rows: &str| {
        fixture.table(rows);
        let text = host.mount_table().unwrap();
        let checked = super::identity::Mounts::of(&text, host).is_ok();
        assert!(checked, "premise: the table's check passes {rows:?}");
    };
    let aliased = Host {
        proc: host.proc.join("../proc"),
        sys: host.sys.join("../sys"),
        ..host.clone()
    };
    let boot = host.proc.join("sys/kernel/random/boot_id");
    let through = aliased.proc.join("sys/kernel/random/boot_id");
    let stepped = host.proc.join("sys/kernel/../kernel/random/boot_id");
    let tag = host.sys.join("devices/virtual/dmi/id/board_asset_tag");
    let tag_through = aliased.sys.join("devices/virtual/dmi/id/board_asset_tag");
    let root = "20 1 259:1 / / rw - xfs /dev/nvme0n1p1 rw\n";
    let stack = "30 20 0:50 / / rw - tmpfs tmpfs rw\n\
                 31 30 0:62 / /proc rw - proc proc rw\n\
                 32 31 0:40 / /proc/sys rw - tmpfs tmpfs rw\n";
    table(&format!("{root}{OWN_SYS_PROC}"));
    for (reader, entry, spelling) in [
        (host, &boot, "a descent"),
        (&aliased, &through, "a parent step in the base"),
        (host, &stepped, "a parent step below the base"),
    ] {
        assert_eq!(
            reader.kernel_text(entry).as_deref(),
            Some(BOOT),
            "premise: the boot ID spelled through {spelling}, under the whole proc alone"
        );
    }
    for (reader, entry, spelling) in [
        (host, &tag, "a descent"),
        (&aliased, &tag_through, "a parent step in the base"),
    ] {
        assert_eq!(
            reader.kernel_text(entry).as_deref(),
            Some(INSTANCE),
            "premise: the asset tag spelled through {spelling}, with no record at or below sys and no mount ID \
             planted at the base, where the fixture states nothing of the mount the base stands on"
        );
        fs::write(host.sys.join(super::identity::PLANTED_BASE), "20\n").unwrap();
        assert_eq!(
            reader.kernel_text(entry),
            None,
            "the asset tag spelled through {spelling}, with no record at or below sys and the base on the root \
             file system"
        );
        fs::remove_file(host.sys.join(super::identity::PLANTED_BASE)).unwrap();
    }
    table(&format!("{OWN_SYS_ROOT}{OWN_SYS_PROC}{OWN_SYS_BIND}"));
    assert_eq!(
        (
            host.kernel_text(&boot).as_deref(),
            aliased.kernel_text(&through)
        ),
        (Some(BOOT), None),
        "premise: the admitted bind reads a descent and refuses a parent step, with no mount on the root"
    );
    let omitted = "22 1 0:24 / /proc rw - proc proc rw\n\
                   30 1 0:50 / / rw - tmpfs tmpfs rw\n\
                   31 30 0:62 / /proc rw - proc proc rw\n\
                   32 31 0:40 / /proc/sys rw - tmpfs tmpfs rw\n";
    for (rows, layout) in [
        (
            format!("{root}{OWN_SYS_PROC}30 20 0:50 / / rw - tmpfs tmpfs rw\n"),
            "a mount on the root directory with no mount attached to it",
        ),
        (
            format!("{root}{OWN_SYS_PROC}{stack}"),
            "a mount on the root directory whose parent the table lists",
        ),
        (
            omitted.to_owned(),
            "a mount on the root directory whose parent the table omits",
        ),
    ] {
        table(&rows);
        assert_eq!(
            (
                host.kernel_text(&boot).as_deref(),
                host.kernel_text(&tag).as_deref()
            ),
            (Some(BOOT), Some(INSTANCE)),
            "premise: the entries spelled as a descent, under {layout}"
        );
        for (reader, entry, spelling) in [
            (&aliased, &through, "the boot ID, a parent step in the base"),
            (host, &stepped, "the boot ID, a parent step below the base"),
            (
                &aliased,
                &tag_through,
                "the asset tag, a parent step in the base",
            ),
        ] {
            assert_eq!(
                reader.kernel_text(entry),
                None,
                "{spelling}, under {layout}"
            );
        }
    }
}

/// An entry that is not absolute is counted as one that names a `..`. The kernel looks it up from the working
/// directory, where the rule walks it from the canonical name of its base, so the lookup can start on a tree the
/// rule keeps out of its candidates. A host whose `proc` base is the relative name of the fixture's directory
/// reads through the working directory of the case's own thread. Under a table that lists a mount on the thread's
/// root directory, whose tree holds a cover over the boot ID, the boot ID below that base counts as covered, with
/// the admitted bind and with the whole `proc` alone, while the same entry spelled from the root reads. With no
/// mount on the root directory the entry below the relative base reads under the whole `proc` alone and is
/// refused under the admitted bind, as an entry that names a `..` is.
#[test]
fn an_entry_that_is_not_absolute_is_counted_as_one_that_names_a_parent_step() {
    super::fixture::in_own_working_directory(|| {
        let fixture = Fixture::new(4096);
        let host = &fixture.host;
        std::env::set_current_dir(&fixture.root).unwrap();
        let relative = Host {
            proc: PathBuf::from("proc"),
            ..host.clone()
        };
        let boot = host.proc.join("sys/kernel/random/boot_id");
        let below = relative.proc.join("sys/kernel/random/boot_id");
        let root = "20 1 259:1 / / rw - xfs /dev/nvme0n1p1 rw\n";
        let stack = "30 20 0:50 / / rw - tmpfs tmpfs rw\n\
                     31 30 0:24 / /proc rw - proc proc rw\n\
                     32 31 0:51 /boot_id /proc/sys/kernel/random/boot_id ro - tmpfs tmpfs rw\n";
        for (rows, read, layout) in [
            (
                format!("{root}{OWN_SYS_PROC}{OWN_SYS_BIND}{stack}"),
                None,
                "the admitted bind, a mount on the root directory",
            ),
            (
                format!("{root}{OWN_SYS_PROC}{stack}"),
                None,
                "the whole proc alone, a mount on the root directory",
            ),
            (
                format!("{root}{OWN_SYS_PROC}"),
                Some(BOOT),
                "the whole proc alone, no mount on the root directory",
            ),
            (
                format!("{root}{OWN_SYS_PROC}{OWN_SYS_BIND}"),
                None,
                "the admitted bind, no mount on the root directory",
            ),
        ] {
            fixture.table(&rows);
            let text = host.mount_table().unwrap();
            let checked = super::identity::Mounts::of(&text, host).is_ok();
            assert!(checked, "premise: the table's check passes {rows:?}");
            assert_eq!(
                host.kernel_text(&boot).as_deref(),
                Some(BOOT),
                "premise: the boot ID spelled from the root, {layout}"
            );
            assert_eq!(
                relative.kernel_text(&below).as_deref(),
                read,
                "the boot ID below a base that is not absolute, {layout}"
            );
        }
    });
}

/// A mount answers for an entry only where the base as spelled stands on it. The table names the mount on top at
/// the base's canonical name, and a base spelled through the working directory or a link can stand on another
/// mount under that name: the lower of two `proc` mounts stacked at the base, whose cover over the boot ID the
/// upper mount hides from the table's lookup. The fixture makes no mount, so the case plants at a base the ID of
/// the mount the base stands on; a base with no ID planted stands on the mount the table selects. Under two whole
/// `proc` mounts stacked at the base, the boot ID reads where the base stands on the upper mount, the one on top,
/// and counts as covered where it stands on the lower mount or on the root file system. Under the admitted bind
/// on the upper mount the base must stand on the mount the bind is attached to: the bind's own ID and the lower
/// mount's refuse, and the binder's read of the instance and boot IDs gives no pair. An ID that is no one number
/// refuses. The `sys` base is held to the whole `sysfs` on top in the same way, under one such mount and under two
/// stacked, and the `debugfs` base to the whole `debugfs`.
#[test]
fn a_mount_answers_for_an_entry_only_where_the_base_as_spelled_stands_on_it() {
    let fixture = Fixture::new(4096);
    let host = &fixture.host;
    let table = |rows: &str| {
        fixture.table(&format!("{OWN_SYS_ROOT}{rows}"));
        let text = host.mount_table().unwrap();
        let checked = super::identity::Mounts::of(&text, host).is_ok();
        assert!(checked, "premise: the table's check passes {rows:?}");
    };
    let planted = super::identity::PLANTED_BASE;
    let boot = host.proc.join("sys/kernel/random/boot_id");
    let tag = host.sys.join("devices/virtual/dmi/id/board_asset_tag");
    let debug = host.sys.join("kernel/debug");
    fixture.file("sys/kernel/debug/state", "1\n");
    let state = debug.join("state");
    let cover = "26 22 0:40 /boot_id /proc/sys/kernel/random/boot_id ro - tmpfs tmpfs rw\n";
    let upper = "24 22 0:62 / /proc rw - proc proc rw\n";
    let stacked = format!("{OWN_SYS_PROC}{cover}{upper}");
    let bound = format!("{stacked}25 24 0:62 /sys /proc/sys ro - proc proc rw\n");
    let two_sysfs = format!("{OWN_SYS_PROC}27 21 0:25 / /sys rw - sysfs sysfs rw\n");
    let traced = format!("{OWN_SYS_PROC}28 21 0:7 / /sys/kernel/debug rw - debugfs debugfs rw\n");
    let (stacked, bound) = (stacked.as_str(), bound.as_str());
    let (two_sysfs, traced) = (two_sysfs.as_str(), traced.as_str());
    table(stacked);
    assert_eq!(
        host.kernel_text(&boot).as_deref(),
        Some(BOOT),
        "premise: two proc mounts stacked at the base, a cover on the lower one, no ID planted"
    );
    for (rows, base, id, entry, read, layout) in [
        (
            stacked,
            &host.proc,
            "24",
            &boot,
            Some(BOOT),
            "two proc mounts stacked at the base, the base on the upper one",
        ),
        (
            stacked,
            &host.proc,
            "22",
            &boot,
            None,
            "two proc mounts stacked at the base, the base on the lower one",
        ),
        (
            stacked,
            &host.proc,
            "20",
            &boot,
            None,
            "two proc mounts stacked at the base, the base on the root file system",
        ),
        (
            bound,
            &host.proc,
            "24",
            &boot,
            Some(BOOT),
            "the admitted bind on the upper mount, the base on that mount",
        ),
        (
            bound,
            &host.proc,
            "25",
            &boot,
            None,
            "the admitted bind on the upper mount, the base on the bind",
        ),
        (
            bound,
            &host.proc,
            "22",
            &boot,
            None,
            "the admitted bind on the upper mount, the base on the lower mount",
        ),
        (
            bound,
            &host.proc,
            "",
            &boot,
            None,
            "the admitted bind, an empty ID",
        ),
        (
            bound,
            &host.proc,
            "24 24",
            &boot,
            None,
            "the admitted bind, an ID of two numbers",
        ),
        (
            bound,
            &host.proc,
            "upper",
            &boot,
            None,
            "the admitted bind, an ID that is no number",
        ),
        (
            OWN_SYS_PROC,
            &host.sys,
            "21",
            &tag,
            Some(INSTANCE),
            "one whole sysfs, the base on it",
        ),
        (
            OWN_SYS_PROC,
            &host.sys,
            "20",
            &tag,
            None,
            "one whole sysfs, the base on the root file system",
        ),
        (
            two_sysfs,
            &host.sys,
            "27",
            &tag,
            Some(INSTANCE),
            "two sysfs mounts stacked at the base, the base on the upper one",
        ),
        (
            two_sysfs,
            &host.sys,
            "21",
            &tag,
            None,
            "two sysfs mounts stacked at the base, the base on the lower one",
        ),
        (
            traced,
            &debug,
            "28",
            &state,
            Some("1"),
            "a whole debugfs, the base on it",
        ),
        (
            traced,
            &debug,
            "21",
            &state,
            None,
            "a whole debugfs, the base on the sysfs below it",
        ),
    ] {
        table(rows);
        fs::write(base.join(planted), format!("{id}\n")).unwrap();
        assert_eq!(host.kernel_text(entry).as_deref(), read, "{layout}");
        fs::remove_file(base.join(planted)).unwrap();
    }
    table(bound);
    for (id, pair, layout) in [
        ("22", None, "the base on the lower mount"),
        (
            "24",
            Some((INSTANCE.to_owned(), BOOT.to_owned())),
            "the base on the upper mount",
        ),
    ] {
        fs::write(host.proc.join(planted), format!("{id}\n")).unwrap();
        assert_eq!(
            host.shown_instance_and_boot(),
            pair,
            "the pair under the admitted bind on the upper mount, {layout}"
        );
    }
}

/// Outside a fixture the mount a base stands on is the one `statx` reports for the base as spelled. A host with
/// the running host's root and a plain directory as its `proc` base stands on the mount of the file system that
/// holds the directory. A table that lists a whole `proc` mount at the directory's name shows the boot ID below
/// it under the ID of that mount and covers it under any other ID: the table's mount and the base's are two
/// mounts under one canonical name.
#[test]
fn a_base_outside_a_fixture_is_held_to_the_mount_id_statx_reports_for_it() {
    let fixture = Fixture::new(4096);
    let live = Host {
        root: PathBuf::from("/"),
        file_nodes: false,
        ..fixture.host.clone()
    };
    let at = fs::canonicalize(&live.proc).unwrap();
    let at = at.to_str().expect("premise: a scratch path of plain text");
    assert!(
        !at.contains([' ', '\\', '\t', '\n']),
        "premise: the table names {at} with no escape"
    );
    let held = File::open(&live.proc).unwrap();
    let info = format!("/proc/thread-self/fdinfo/{}", held.as_raw_fd());
    let info = fs::read_to_string(info).unwrap();
    let on: u64 = (info.lines())
        .find_map(|line| line.strip_prefix("mnt_id:\t"))
        .expect("premise: procfs reports the descriptor's mount ID")
        .parse()
        .unwrap();
    let boot = live.proc.join("sys/kernel/random/boot_id");
    for (id, read, layout) in [
        (on, Some(BOOT), "the ID of the mount the base stands on"),
        (on + 1, None, "another mount ID"),
    ] {
        let rows = format!("{id} {} 0:24 / {at} rw - proc proc rw\n", on + 2);
        fixture.file("proc/thread-self/mountinfo", &rows);
        let text = live.mount_table().unwrap();
        let checked = super::identity::Mounts::of(&text, &live).is_ok();
        assert!(checked, "premise: the table's check passes {rows:?}");
        assert_eq!(
            live.kernel_text(&boot).as_deref(),
            read,
            "a whole proc at the base's name under {layout}"
        );
    }
}

/// A mount below the base's canonical name that holds a name looked up while the base resolves is a candidate
/// for every entry below the base, and the `tmpfs` of these rows covers the boot ID. The rule walks the lookups
/// of the base's own resolution beside the entry's: here a `tmpfs` stands over a directory of the whole `proc`
/// mount, and the base is a link whose text leads through that directory back to the mount's root, so the kernel
/// looks a name up inside the `tmpfs` on the way to each entry below the base. It does so where the `tmpfs`
/// holds a link on that way and where the text descends into it and steps back out with no link there. The base
/// as spelled stands on the whole `proc` mount, and the boot ID still counts as covered: under the admitted
/// bind, whose layout allows no second mount that the lookup reaches below the base, whichever of the two the
/// table lists last, and under the whole `proc` alone. The same links with no record for the `tmpfs` read under
/// both. A base spelled by a name that is not absolute is walked from the working directory: the same link read
/// through it is refused with the record and reads without it. A link on the way that stands beside the base,
/// in a directory of the root file system, is no place below the base and refuses nothing, also where a mount
/// below the base stands at the link's own name: a place of the base's walk under no name of the base joins no
/// judgment. A link below the base on that way that is a task's place link refuses every entry, as such a link
/// on an entry's own way does: a base that is a link to `cwd` in a process's directory of the whole `proc`,
/// itself a link back to the mount's root, is refused with no mount below the base, and the same text under a
/// name that is no task's link reads. Each judgment walks the base's names anew: on one table read once, the
/// base through the link beside it reads, and the base then pointed through the `tmpfs` at the same directory
/// is refused. Those two rows hold two judgments in a row and nothing of the time between a verdict and the
/// caller's open.
#[test]
fn a_mount_that_holds_a_name_looked_up_while_the_base_resolves_covers_every_entry_below_it() {
    super::fixture::in_own_working_directory(|| {
        let fixture = Fixture::new(4096);
        let host = &fixture.host;
        std::env::set_current_dir(&fixture.root).unwrap();
        let held = fixture.root.join("p");
        fs::rename(&host.proc, &held).unwrap();
        fs::create_dir_all(held.join("fs/sub")).unwrap();
        symlink(&held, held.join("fs/base")).unwrap();
        symlink(&held, fixture.root.join("via")).unwrap();
        fs::write(held.join(super::identity::PLANTED_BASE), "22\n").unwrap();
        let boot = host.proc.join("sys/kernel/random/boot_id");
        let whole = "22 20 0:24 / /p rw - proc proc rw\n";
        let bind = "23 22 0:24 /sys /p/sys ro - proc proc rw\n";
        let on_the_way = "24 22 0:40 / /p/fs rw - tmpfs tmpfs rw\n";
        let table = |rows: &str| {
            fixture.table(&format!("{OWN_SYS_ROOT}{rows}"));
            let text = host.mount_table().unwrap();
            let checked = super::identity::Mounts::of(&text, host).is_ok();
            assert!(checked, "premise: the table's check passes {rows:?}");
        };
        for (text, way) in [
            (held.join("fs/base"), "a link held inside the mount"),
            (
                held.join("fs/sub/../.."),
                "a descent into the mount and back out, with no link there",
            ),
        ] {
            symlink(&text, &host.proc).unwrap();
            for (rows, read, layout) in [
                (
                    format!("{whole}{bind}{on_the_way}"),
                    None,
                    "the admitted bind and the mount on the base's way",
                ),
                (
                    format!("{whole}{on_the_way}{bind}"),
                    None,
                    "the mount on the base's way and the admitted bind listed behind it",
                ),
                (
                    format!("{whole}{on_the_way}"),
                    None,
                    "the whole proc alone and the mount on the base's way",
                ),
                (
                    format!("{whole}{bind}"),
                    Some(BOOT),
                    "the admitted bind and no mount on the base's way",
                ),
                (
                    whole.to_owned(),
                    Some(BOOT),
                    "the whole proc alone and no mount on the base's way",
                ),
            ] {
                table(&rows);
                assert_eq!(
                    host.kernel_text(&boot).as_deref(),
                    read,
                    "a base that leads through a directory of the whole proc it ends at, by {way}, with {layout}"
                );
            }
            fs::remove_file(&host.proc).unwrap();
        }
        symlink(held.join("fs/base"), &host.proc).unwrap();
        let relative = Host {
            proc: PathBuf::from("proc"),
            ..host.clone()
        };
        let below = relative.proc.join("sys/kernel/random/boot_id");
        for (rows, read, layout) in [
            (
                format!("{whole}{on_the_way}"),
                None,
                "the mount on the base's way",
            ),
            (whole.to_owned(), Some(BOOT), "no mount on the base's way"),
        ] {
            table(&rows);
            assert_eq!(
                relative.kernel_text(&below).as_deref(),
                read,
                "the same link read through a base that is not absolute, with {layout}"
            );
        }
        fs::remove_file(&host.proc).unwrap();
        symlink(fixture.root.join("via"), &host.proc).unwrap();
        fs::create_dir(held.join("via")).unwrap();
        let named_alike = "25 22 0:41 / /p/via rw - tmpfs tmpfs rw\n";
        for rows in [
            format!("{whole}{on_the_way}"),
            format!("{whole}{bind}"),
            format!("{whole}{named_alike}"),
        ] {
            table(&rows);
            assert_eq!(
                host.kernel_text(&boot).as_deref(),
                Some(BOOT),
                "a base that is a link to a link beside it, under {rows:?}"
            );
        }
        let task = held.join("4242");
        fs::create_dir(&task).unwrap();
        for (name, read) in [("cwd", None), ("kept", Some(BOOT))] {
            symlink("..", task.join(name)).unwrap();
            fs::remove_file(&host.proc).unwrap();
            symlink(task.join(name), &host.proc).unwrap();
            table(whole);
            let judged = host.kernel(&boot).map(drop).map_err(|error| error.kind());
            assert_eq!(
                judged.err(),
                read.is_none().then_some(io::ErrorKind::Other),
                "the judgment of a base that is a link to the link {name} in a process's directory below it"
            );
            assert_eq!(
                host.kernel_text(&boot).as_deref(),
                read,
                "a base that is a link to the link {name} in a process's directory below it, under the whole \
                 proc alone"
            );
        }
        fs::remove_file(&host.proc).unwrap();
        symlink(fixture.root.join("via"), &host.proc).unwrap();
        table(&format!("{whole}{on_the_way}"));
        let text = host.mount_table().unwrap();
        let mounts = super::identity::Mounts::of(&text, host).unwrap();
        assert!(
            host.shown(&mounts, &boot).is_ok(),
            "premise: the base through the link beside it reads under the table"
        );
        fs::remove_file(&host.proc).unwrap();
        symlink(held.join("fs/base"), &host.proc).unwrap();
        let judged = host.shown(&mounts, &boot).map(drop);
        assert_eq!(
            judged.map_err(|error| error.kind()),
            Err(io::ErrorKind::Other),
            "the same table, read once, with the base now through the mount on its way"
        );
    });
}

/// The names of a base are walked for the second judgment as for the first. Under a table that names the base's
/// mount at another spelling than the base's canonical name, a `tmpfs` at that spelling that holds a link on the
/// way to the base covers the boot ID, and the same links read with no record for it. The link stands under the
/// base's canonical name in one layout and under the table's spelling in the other: the fixture folds no case,
/// so the two spellings are two directories, and the second judgment counts a place of the base's walk under
/// either. The first judgment counts such a place under the canonical name alone: a `tmpfs` over the directory
/// `fs` below the canonical name covers the boot ID where the link stands in that directory, and where the link
/// stands in the directory `fs` below the table's spelling that `tmpfs` is on no lookup and the boot ID reads.
/// A task's place link on the base's way refuses in the second judgment as in the first: with the base a link
/// to `cwd` in a process's directory under the table's spelling, the boot ID counts as covered with no mount
/// on the way, and the same text under a name that is no task's link reads.
#[test]
fn a_mount_on_a_base_s_way_covers_from_the_place_the_table_names_the_base_s_mount_at() {
    for (spelling, place) in [
        ("host/PROC", "under the canonical name"),
        ("host/proc", "under the table's spelling"),
    ] {
        let fixture = respelled();
        let host = &fixture.host;
        let held = fixture.root.join("host/PROC");
        let link = fixture.root.join(spelling).join("fs/base");
        fs::create_dir_all(link.parent().unwrap()).unwrap();
        fs::create_dir_all(held.join("fs")).unwrap();
        symlink(&held, &link).unwrap();
        fs::remove_file(&host.proc).unwrap();
        symlink(&link, &host.proc).unwrap();
        fs::write(held.join(super::identity::PLANTED_BASE), "22\n").unwrap();
        let boot = host.proc.join("sys/kernel/random/boot_id");
        for (rows, read, layout) in [
            (
                "24 22 0:40 / /host/proc/fs rw - tmpfs tmpfs rw\n",
                None,
                "a mount that holds a link of the base",
            ),
            (
                "24 20 0:40 / /host/PROC/fs rw - tmpfs tmpfs rw\n",
                (spelling == "host/proc").then_some(BOOT),
                "a mount over the directory fs below the canonical name",
            ),
            ("", Some(BOOT), "no mount on the base's way"),
        ] {
            fixture.table(&format!(
                "{RESPELLED_ROOT}{RESPELLED_SYS}{RESPELLED_PROC}{rows}"
            ));
            let text = host.mount_table().unwrap();
            let checked = super::identity::Mounts::of(&text, host).is_ok();
            assert!(checked, "premise: the table's check passes {rows:?}");
            assert_eq!(
                host.kernel_text(&boot).as_deref(),
                read,
                "the boot ID below a base whose mount the table names at another spelling, with {layout}, \
                 the link {place}"
            );
        }
    }
    let fixture = respelled();
    let host = &fixture.host;
    let held = fixture.root.join("host/PROC");
    let task = fixture.root.join("host/proc/4242");
    fs::create_dir_all(&task).unwrap();
    fs::write(held.join(super::identity::PLANTED_BASE), "22\n").unwrap();
    let boot = host.proc.join("sys/kernel/random/boot_id");
    fixture.table(&format!("{RESPELLED_ROOT}{RESPELLED_SYS}{RESPELLED_PROC}"));
    let text = host.mount_table().unwrap();
    let checked = super::identity::Mounts::of(&text, host).is_ok();
    assert!(
        checked,
        "premise: the table's check passes with no mount on the base's way"
    );
    for (name, read) in [("cwd", None), ("kept", Some(BOOT))] {
        symlink(&held, task.join(name)).unwrap();
        fs::remove_file(&host.proc).unwrap();
        symlink(task.join(name), &host.proc).unwrap();
        let judged = host.kernel(&boot).map(drop).map_err(|error| error.kind());
        assert_eq!(
            judged.err(),
            read.is_none().then_some(io::ErrorKind::Other),
            "the judgment of a base that is a link to the link {name} in a process's directory under the table's \
             spelling"
        );
        assert_eq!(
            host.kernel_text(&boot).as_deref(),
            read,
            "the boot ID below a base that is a link to the link {name} in a process's directory under the \
             table's spelling"
        );
    }
}

/// The walk of a base's own names hands on each place below the root, with what it saw there, and nothing where
/// it does not reach the base's end. A plain base gives its own place, and a base spelled through a directory
/// beside it gives that directory and then its own place: the rule leaves out a place under no name of the
/// base. A base that is a link below the canonical name gives the link and then the place it leads to. A base
/// whose spelling names an absent directory gives nothing. A base that is not absolute is walked from the working
/// directory: spelled from a directory beside the base it gives the base's place, and nothing once that
/// directory is gone or where the kernel reports no mount ID or no inode, by which the walk holds the
/// directory's printed name to the directory the thread holds. It gives nothing as well where the kernel reports
/// both of the held directory and withholds one from the record of the printed name alone: the rows spare the
/// walk's first `statx` record and read that it was taken. The walk follows 40 links, as the kernel does on
/// the fixture's own links, where a chain of 40 resolves and a chain of 41 fails as a loop: it gives the 40
/// links and the base's place behind them, and nothing behind 41. The rule counts an entry as covered where this
/// walk gives nothing. No case over a fixture reaches that arm through the rule, which ends earlier on the same
/// inputs: a base behind an absent name, behind 41 links or below a working directory that is gone leaves the
/// entry or the base's canonical name unresolved, and where the kernel reports no mount ID or no inode the read
/// of the base's own place gives nothing first.
#[test]
fn the_walk_of_a_base_s_names_gives_nothing_where_it_does_not_reach_the_base_s_end() {
    super::fixture::in_own_working_directory(|| {
        use super::identity::Seen;
        let fixture = Fixture::new(4096);
        let root = fs::canonicalize(&fixture.root).unwrap();
        let real = root.join("proc");
        let kept = |base: &Path| super::identity::base_lookups(&root, base);
        let own = Some(vec![(Seen::Name, PathBuf::from("proc"))]);
        assert_eq!(kept(&real), own, "a plain base");
        assert_eq!(
            kept(&root.join("sys/../proc")),
            Some(vec![
                (Seen::Name, PathBuf::from("sys")),
                (Seen::Name, PathBuf::from("proc")),
            ]),
            "a base spelled through a directory beside it"
        );
        assert_eq!(
            kept(&root.join("absent/../proc")),
            None,
            "a base spelled through an absent directory"
        );
        symlink(&real, real.join("alias")).unwrap();
        assert_eq!(
            kept(&real.join("alias")),
            Some(vec![
                (Seen::Link, PathBuf::from("proc/alias")),
                (Seen::Name, PathBuf::from("proc")),
            ]),
            "a base that is a link below its canonical name"
        );
        let beside = root.join("beside");
        fs::create_dir(&beside).unwrap();
        std::env::set_current_dir(&beside).unwrap();
        assert_eq!(
            kept(Path::new("../proc")),
            own,
            "a base that is not absolute, spelled from a working directory beside it"
        );
        for (withheld, what) in [(libc::STATX_MNT_ID, "mount ID"), (libc::STATX_INO, "inode")] {
            super::held_directory::UNREPORTED.set(withheld);
            let unreported = kept(Path::new("../proc"));
            super::held_directory::UNREPORTED.set(0);
            assert_eq!(
                unreported, None,
                "a base that is not absolute, where the kernel reports no {what} to hold the working \
                 directory's printed name to the held directory"
            );
            super::identity::SPARED.set(1);
            super::held_directory::UNREPORTED.set(withheld);
            let unreported = kept(Path::new("../proc"));
            super::held_directory::UNREPORTED.set(0);
            assert_eq!(
                super::identity::SPARED.replace(0),
                0,
                "premise: the walk read the held directory's record, the one spared, and went on"
            );
            assert_eq!(
                unreported, None,
                "a base that is not absolute, where the kernel reports the {what} of the held directory and \
                 not of the working directory's printed name"
            );
        }
        fs::remove_dir(&beside).unwrap();
        assert_eq!(
            kept(Path::new("../proc")),
            None,
            "a base that is not absolute, with no working directory to start at"
        );
        let link = |number: u32| root.join(format!("link{number}"));
        symlink(&real, link(40)).unwrap();
        for number in (0..40).rev() {
            symlink(link(number + 1), link(number)).unwrap();
        }
        assert!(
            fs::metadata(link(1)).is_ok(),
            "premise: the kernel resolves a chain of 40 links"
        );
        let looped = fs::metadata(link(0)).map_err(|error| error.raw_os_error());
        assert_eq!(
            looped.err(),
            Some(Some(libc::ELOOP)),
            "premise: the kernel refuses a chain of 41 links as a loop"
        );
        let behind_40: Vec<(Seen, PathBuf)> = (1..=40)
            .map(|number| (Seen::Link, PathBuf::from(format!("link{number}"))))
            .chain([(Seen::Name, PathBuf::from("proc"))])
            .collect();
        assert_eq!(kept(&link(1)), Some(behind_40), "a base behind 40 links");
        assert_eq!(kept(&link(0)), None, "a base behind 41 links");
    });
}

/// The kernel's answers that the probe of a passed entry rests on, read on the running host's `proc` and printed
/// with the kernel's release. An `openat2` that follows no magic link, for a path descriptor and with a last link
/// followed, answers `ELOOP` where the path passes a descriptor link, as its last name or on its way, and where
/// it passes a process's `cwd`, `root` or `exe` or a namespace file. It gives a descriptor for a file, for a
/// directory and through the text links `self` and `thread-self`, and it answers `ENOENT` for an absent name and
/// `ENOTDIR` for a name below a file. The call is the case's own, apart from the rule's: the case holds the
/// kernel's answers, the premise, and nothing of the probe. A probe that reads these answers wrongly passes it,
/// and the cases below hold the probe.
#[test]
fn an_open_that_follows_no_magic_link_answers_eloop_through_a_link_to_a_held_place() {
    #[repr(C)]
    struct How {
        flags: u64,
        mode: u64,
        resolve: u64,
    }
    let answer = |path: &str| -> Result<(), Option<i32>> {
        let path = std::ffi::CString::new(path).unwrap();
        let how = How {
            flags: u64::try_from(libc::O_PATH | libc::O_CLOEXEC).unwrap(),
            mode: 0,
            resolve: libc::RESOLVE_NO_MAGICLINKS,
        };
        let words = [
            Word::from(libc::AT_FDCWD),
            path.as_ptr().expose_provenance() as Word,
            (&raw const how).expose_provenance() as Word,
            size_of::<How>() as Word,
            0,
            0,
        ];
        // SAFETY: `openat2` reads the NUL-terminated path and one `open_how` record of the size given, both
        // alive and unchanged across the call, and writes through neither.
        let opened = unsafe { raw(libc::SYS_openat2, words) };
        match opened {
            // The call writes the error number for an answer of -1 alone.
            -1 => return Err(io::Error::last_os_error().raw_os_error()),
            // An answer of 0 and an answer below -1 are none of the kernel's for this call. Each reads as an
            // answer with no error number, which no row expects, and an answer of 0 is owned by nobody, so
            // descriptor 0 stays the file it was.
            ..=0 => return Err(None),
            _ => {}
        }
        let opened = i32::try_from(opened).unwrap();
        // A positive answer is owned only where a descriptor stands at its number, as the rule's own open
        // has it: a number at which none stands reads as an answer with no error number as well.
        // SAFETY: `fcntl` takes the number and `F_GETFD` by value.
        if unsafe { libc::fcntl(opened, libc::F_GETFD) } < 0 {
            return Err(None);
        }
        // SAFETY: the premise is that the kernel gave this positive answer. It is then a descriptor the kernel
        // opened for this call alone.
        drop(unsafe { File::from_raw_fd(opened) });
        Ok(())
    };
    let boot = File::open("/proc/sys/kernel/random/boot_id").unwrap();
    let random = File::open("/proc/sys/kernel/random").unwrap();
    let (file, directory) = (boot.as_raw_fd(), random.as_raw_fd());
    let held = Err(Some(libc::ELOOP));
    let release = fs::read_to_string("/proc/sys/kernel/osrelease").unwrap();
    println!("kernel release: {}", release.trim_end());
    for (path, expected) in [
        ("/proc/sys/kernel/random/boot_id".to_owned(), Ok(())),
        ("/proc/sys/kernel/random".to_owned(), Ok(())),
        (format!("/proc/thread-self/fd/{file}"), held),
        (format!("/proc/self/fd/{file}"), held),
        (format!("/proc/thread-self/fd/{directory}/boot_id"), held),
        ("/proc/self/cwd".to_owned(), held),
        ("/proc/self/root".to_owned(), held),
        ("/proc/self/exe".to_owned(), held),
        ("/proc/thread-self/ns/user".to_owned(), held),
        ("/proc/thread-self/ns".to_owned(), Ok(())),
        ("/proc/thread-self/net/dev".to_owned(), Ok(())),
        ("/proc/self/net/dev".to_owned(), Ok(())),
        (
            "/proc/thread-self/no-such-name".to_owned(),
            Err(Some(libc::ENOENT)),
        ),
        ("/proc/uptime/name".to_owned(), Err(Some(libc::ENOTDIR))),
    ] {
        let answered = answer(&path);
        println!("{path}: {answered:?}");
        assert_eq!(answered, expected, "{path}");
    }
}

/// A lookup through a descriptor link is refused. The cover rules walk a link by the path it prints, so a link
/// below the fixture's `proc` whose text names a descriptor of this process, one that holds the boot ID's file,
/// is judged as the boot ID's own path, while the kernel follows the descriptor to the file it holds. Under the
/// whole `proc` alone the cover rules pass the entry, and the rule's open of it with no magic link followed
/// refuses it on the kernel's word. Under the admitted bind the cover rules refuse it first: the link's absolute
/// text puts the lookup outside `proc`, which the bind does not answer for, and the entry is not opened, as the
/// count of the rule's calls shows in
/// `an_entry_under_proc_whose_lookup_the_kernel_does_not_vouch_for_counts_as_covered`. Each
/// layout holds its own refusal by the error's text. The boot ID by its own path and through an ordinary link
/// reads under both, an absent name and a name below a file pass as the kernel's own absence, and an entry
/// under `sys` is not opened: the asset tag reads through the same kind of link. That last row shows that the
/// rule makes no call for an entry under `sys`, and it is the fixture's: the link's text leads outside the
/// fixture's root, to a place the walk leaves out. On a host whose root is `/` the same place lies outside
/// `sys`, and the entry counts as covered, as `Host::shown` states.
///
/// A descriptor link on the way of an entry is refused as one at its end is. The link `held/directory` names a
/// descriptor held on the directory of the boot ID. The boot ID named below it reads by a plain read, which is
/// the premise that the refusal is no absence, and the rule refuses it by the same rule as the link at an
/// entry's end, in each layout. A name absent below the same link, which the plain lookup finds absent in the
/// held directory, is refused the same way: where the kernel answers, the rule's call meets the link ahead of
/// the absent name. The boot ID below an ordinary link to the same directory reads, so a rule that refuses
/// every link on the way fails the case.
#[test]
fn a_lookup_through_a_descriptor_link_is_refused_on_the_kernel_s_word() {
    const HELD: &str = "the entry's lookup, with no link to a held place followed, answered ELOOP";
    const COVERED: &str = "a mount covers the entry";
    let fixture = Fixture::new(4096);
    let host = &fixture.host;
    let boot = host.proc.join("sys/kernel/random/boot_id");
    let tag = host.sys.join("devices/virtual/dmi/id/board_asset_tag");
    let (held_boot, held_tag) = (File::open(&boot).unwrap(), File::open(&tag).unwrap());
    let descriptor = |held: &File| format!("/proc/self/fd/{}", held.as_raw_fd());
    fs::create_dir(host.proc.join("held")).unwrap();
    let link = host.proc.join("held/descriptor");
    symlink(descriptor(&held_boot), &link).unwrap();
    symlink("../sys/kernel/random/boot_id", host.proc.join("held/text")).unwrap();
    symlink(descriptor(&held_tag), host.sys.join("held")).unwrap();
    let held_random = File::open(boot.parent().unwrap()).unwrap();
    let directory = host.proc.join("held/directory");
    symlink(descriptor(&held_random), &directory).unwrap();
    symlink(
        "../sys/kernel/random",
        host.proc.join("held/text-directory"),
    )
    .unwrap();
    let (below, lacking) = (directory.join("boot_id"), directory.join("absent"));
    assert_eq!(
        fs::read_to_string(&below).ok(),
        Some(format!("{BOOT}\n")),
        "premise: the boot ID reads below the link of a descriptor held on its directory"
    );
    assert_eq!(
        fs::metadata(&lacking)
            .map(drop)
            .map_err(|absent| absent.kind()),
        Err(io::ErrorKind::NotFound),
        "premise: the plain lookup finds a name absent below that link"
    );
    assert_eq!(
        fs::read_to_string(&link).ok(),
        Some(format!("{BOOT}\n")),
        "premise: the descriptor link leads to the boot ID's file"
    );
    for (rows, why, layout) in [
        (OWN_SYS_PROC.to_owned(), HELD, "the whole proc alone"),
        (
            format!("{OWN_SYS_PROC}{OWN_SYS_BIND}"),
            COVERED,
            "the admitted bind",
        ),
    ] {
        fixture.table(&format!("{OWN_SYS_ROOT}{rows}"));
        let text = host.mount_table().unwrap();
        let mounts = super::identity::Mounts::of(&text, host).unwrap_or_else(|refused| {
            panic!("premise: the table's check passes {rows:?}: {refused}")
        });
        let refused = |entry: &Path| {
            let shown = host.shown(&mounts, entry).map(drop);
            shown.map_err(|refused| (refused.kind(), refused.to_string()))
        };
        for (entry, what) in [
            (&link, "the boot ID through a descriptor link"),
            (&below, "the boot ID below a directory's descriptor link"),
            (
                &lacking,
                "an absent name below a directory's descriptor link",
            ),
        ] {
            assert_eq!(
                refused(entry),
                Err((io::ErrorKind::Other, why.to_owned())),
                "{what}, under {layout}"
            );
        }
        for (entry, way) in [
            (&boot, "its own path"),
            (&host.proc.join("held/text"), "an ordinary link"),
            (
                &host.proc.join("held/text-directory/boot_id"),
                "an ordinary link to its directory",
            ),
        ] {
            assert_eq!(
                host.kernel_text(entry).as_deref(),
                Some(BOOT),
                "the boot ID by {way}, under {layout}"
            );
        }
        for absent in ["absent", "uptime/name"] {
            let entry = host.proc.join(absent);
            let shown = host
                .shown(&mounts, &entry)
                .map_err(|refused| refused.to_string());
            assert_eq!(shown, Ok(entry.as_path()), "{absent}, under {layout}");
        }
        assert_eq!(
            host.kernel_text(&host.sys.join("held")).as_deref(),
            Some(INSTANCE),
            "the asset tag through a descriptor link below sys, which is not opened and whose place the \
             fixture's walk leaves out, under {layout}"
        );
    }
}

/// The probe's answers are a closed table, held here with a listener that answers the rule's `openat2` in the
/// kernel's place, in a child of its own. With the call left to the kernel the boot ID reads, and an absent name
/// and a name below a file pass: the plain lookup finds each absent as well, and the rule's second call opens the
/// name above it. `ENOENT` and `ENOTDIR` from a party that answers every call pass nothing: the boot ID, which
/// stands, is refused under either answer, since its lookup was not checked, and an absent name and a name below
/// a file are refused as well, since the call opens no name above them. `ELOOP` refuses, and so does every other
/// answer: an error outside the table, as a
/// kernel or a system call policy with no `openat2` gives; an answer of 0, which is no descriptor of the call's
/// and leaves descriptor 0 as it was; a positive number at which no descriptor stands, which is no descriptor
/// of the call's either; and an answer below -1, for which the call writes no error number, so
/// the number an earlier call left, `ENOENT` or `ENOTDIR`, decides nothing, also for a name that the plain
/// lookup finds absent: that answer is given on the rule's first call alone, so a probe that read the stale
/// number as an absence would pass the name by a second call that the kernel answers, and the name is
/// refused behind one call. Each refusal is an error of a kind other than `NotFound`, so a caller that reads
/// `NotFound` as absence reads none. The rule makes one `openat2` call for an entry that stands under `proc`, a
/// second for one that both lookups find absent, and none for the asset tag, which reads under each answer: an
/// entry under `sys` is not opened, for the reason `Host::shown` states. A name of two components that is not
/// absolute and is absent with each name above it passes behind three calls, one for the name, one for the name
/// above it and the last for `.` from the working directory, where the probe's walk up such a name ends.
///
/// The rows of a refusing answer on the boot ID cannot tell that answer from an absence, since the plain lookup
/// finds the boot ID under either reading. So each such answer is also given for an absent name, on the rule's
/// first call alone: read as an absence it would pass, by a second call that the kernel answers, and it is
/// refused behind one call. `ENOENT` and `ENOTDIR` for a link to itself, whose plain lookup fails with `ELOOP`,
/// are refused the same way: an error of the plain lookup other than absence vouches for nothing.
///
/// An entry that the cover rules refuse is not opened. The boot ID under a mount over it, and a descriptor link
/// under the admitted bind, are each refused with the cover rules' text behind no call of `openat2`, with every
/// call left to the kernel: a probe made ahead of the cover rules would be counted. And the probe keeps no
/// descriptor: behind a verdict that passes the boot ID, no descriptor of the process is open on it.
#[test]
fn an_entry_under_proc_whose_lookup_the_kernel_does_not_vouch_for_counts_as_covered() {
    exact_child::run(
        "bind::identity_tests::an_entry_under_proc_whose_lookup_the_kernel_does_not_vouch_for_counts_as_covered",
        CHILD_DEADLINE,
        || {
            use std::os::unix::fs::{FileExt, MetadataExt};
            const COVERED: &str = "a mount covers the entry";
            type Answer = Option<Result<i64, libc::c_int>>;
            type Shown = Result<Option<String>, io::ErrorKind>;
            let fixture = Fixture::new(4096);
            let host = &fixture.host;
            fixture.table(&format!("{OWN_SYS_ROOT}{OWN_SYS_PROC}"));
            let boot = host.proc.join("sys/kernel/random/boot_id");
            let absent = host.proc.join("absent");
            let below_a_file = host.proc.join("uptime/name");
            let tag = host.sys.join("devices/virtual/dmi/id/board_asset_tag");
            let filter = crate::seccomp_tests::reporting(&[libc::SYS_openat2]);
            let read: Shown = Ok(Some(BOOT.to_owned()));
            let passed: Shown = Ok(None);
            let refused: Shown = Err(io::ErrorKind::Other);
            let standard_input = || {
                let held = fs::metadata("/proc/self/fd/0").ok()?;
                Some((held.dev(), held.ino()))
            };
            let before = standard_input();
            assert!(before.is_some(), "premise: descriptor 0 is open");
            assert!(
                fs::metadata(format!("/proc/self/fd/{}", std::os::fd::RawFd::MAX)).is_err(),
                "premise: no descriptor stands at the highest number"
            );
            let rows: [(Answer, &Path, &Shown, usize, &str); 15] = [
                (
                    None,
                    &boot,
                    &read,
                    1,
                    "the kernel's own answer, a descriptor",
                ),
                (None, &absent, &passed, 2, "the kernel's own answer, ENOENT"),
                (
                    None,
                    &below_a_file,
                    &passed,
                    2,
                    "the kernel's own answer, ENOTDIR",
                ),
                (
                    Some(Err(libc::ENOENT)),
                    &absent,
                    &refused,
                    2,
                    "ENOENT for an absent name",
                ),
                (
                    Some(Err(libc::ENOTDIR)),
                    &below_a_file,
                    &refused,
                    2,
                    "ENOTDIR for a name below a file",
                ),
                (
                    Some(Err(libc::ENOENT)),
                    &boot,
                    &refused,
                    1,
                    "ENOENT for an entry that stands",
                ),
                (
                    Some(Err(libc::ENOTDIR)),
                    &boot,
                    &refused,
                    1,
                    "ENOTDIR for an entry that stands",
                ),
                (Some(Err(libc::ELOOP)), &boot, &refused, 1, "ELOOP"),
                (Some(Err(libc::ENOSYS)), &boot, &refused, 1, "ENOSYS"),
                (Some(Err(libc::EACCES)), &boot, &refused, 1, "EACCES"),
                (Some(Err(libc::EPERM)), &boot, &refused, 1, "EPERM"),
                (Some(Err(libc::EMFILE)), &boot, &refused, 1, "EMFILE"),
                (
                    Some(Err(0)),
                    &boot,
                    &refused,
                    1,
                    "0, no descriptor of the call's",
                ),
                (Some(Ok(-4096)), &boot, &refused, 1, "a number below -1"),
                (
                    Some(Ok(i64::from(std::os::fd::RawFd::MAX))),
                    &boot,
                    &refused,
                    1,
                    "a positive number at which no descriptor stands",
                ),
            ];
            for (answer, entry, expected, calls, what) in rows {
                let mut asked = 0;
                let (shown, tagged) = super::fixture::answered(
                    &filter,
                    || {
                        let shown = host.kernel(entry).map(Host::read);
                        (
                            shown.map_err(|refused| refused.kind()),
                            host.kernel_text(&tag),
                        )
                    },
                    |_call| {
                        asked += 1;
                        answer
                    },
                );
                assert_eq!(
                    (&shown, tagged.as_deref(), asked),
                    (expected, Some(INSTANCE), calls),
                    "the entry, the asset tag and the rule's calls of openat2, answered {what}"
                );
            }
            assert_eq!(
                standard_input(),
                before,
                "descriptor 0 behind the answer of 0, which the rule owns no descriptor by"
            );
            for (stale, entry) in [(libc::ENOENT, &absent), (libc::ENOTDIR, &below_a_file)] {
                let mut asked = 0;
                let probed = super::fixture::answered(
                    &filter,
                    || {
                        // SAFETY: `__errno_location` gives the address of the calling thread's own error
                        // number, which this thread alone reads and writes.
                        unsafe { *libc::__errno_location() = stale };
                        Host::unheld(entry).map_err(|refused| refused.kind())
                    },
                    |_call| {
                        asked += 1;
                        (asked == 1).then_some(Ok(-4096))
                    },
                );
                assert_eq!(
                    (probed, asked),
                    (Err(io::ErrorKind::Other), 1),
                    "the probe of a name the plain lookup finds absent, and its calls of openat2, the first \
                     answered a number below -1 with error number {stale} left by an earlier call and a \
                     second left to the kernel"
                );
            }
            // A name that is not absolute, absent with each name above it: the probe ends at the working
            // directory, which the kernel opens.
            let nowhere = Path::new("no-such-directory-of-the-probe/no-such-name");
            assert!(
                fs::symlink_metadata(nowhere.parent().unwrap()).is_err(),
                "premise: the working directory holds no entry of the first name"
            );
            let memory = File::open("/proc/self/mem").expect("this process's memory");
            let here = (Word::from(libc::AT_FDCWD).cast_unsigned(), *b".\0");
            let (mut asked, mut last) = (0, (0, [0; 2]));
            let probed = super::fixture::answered(
                &filter,
                || Host::unheld(nowhere).map_err(|refused| refused.kind()),
                |call| {
                    asked += 1;
                    // The call's directory and the two bytes at its path, which hold a name of one byte whole.
                    last.0 = call.args[0];
                    memory.read_exact_at(&mut last.1, call.args[1]).unwrap();
                    None
                },
            );
            assert_eq!(
                (probed, asked, last),
                (Ok(()), 3, here),
                "the probe of a name that is not absolute and is absent with each name above it: its calls of \
                 openat2, each left to the kernel, and the directory and the path of the last, `.` from here"
            );
            for (answer, what) in [
                (Err(libc::ELOOP), "ELOOP"),
                (Err(libc::ENOSYS), "ENOSYS"),
                (Err(libc::EACCES), "EACCES"),
                (Err(libc::EPERM), "EPERM"),
                (Err(libc::EMFILE), "EMFILE"),
                (Err(0), "0, no descriptor of the call's"),
            ] {
                let mut asked = 0;
                let shown = super::fixture::answered(
                    &filter,
                    || {
                        let shown = host.kernel(&absent).map(Host::read);
                        shown.map_err(|refused| refused.kind())
                    },
                    |_call| {
                        asked += 1;
                        (asked == 1).then_some(answer)
                    },
                );
                assert_eq!(
                    (shown, asked),
                    (Err(io::ErrorKind::Other), 1),
                    "an absent name and the rule's calls of openat2, the first answered {what} and a \
                     second left to the kernel"
                );
            }
            let looped = host.proc.join("looped");
            symlink("looped", &looped).unwrap();
            assert_eq!(
                fs::metadata(&looped)
                    .map(drop)
                    .map_err(|refused| refused.raw_os_error()),
                Err(Some(libc::ELOOP)),
                "premise: the plain lookup of a link to itself fails with another error than absence"
            );
            for errno in [libc::ENOENT, libc::ENOTDIR] {
                let mut asked = 0;
                let probed = super::fixture::answered(
                    &filter,
                    || Host::unheld(&looped).map_err(|refused| refused.kind()),
                    |_call| {
                        asked += 1;
                        (asked == 1).then_some(Err(errno))
                    },
                );
                assert_eq!(
                    (probed, asked),
                    (Err(io::ErrorKind::Other), 1),
                    "the probe of a name whose plain lookup fails with ELOOP, and its calls of openat2, \
                     the first answered error number {errno} and a second left to the kernel"
                );
            }
            let seen = File::open(&boot).map(|_held| held_open(&boot));
            assert_eq!(
                seen.ok(),
                Some(true),
                "premise: a descriptor that is open on the boot ID is seen"
            );
            host.kernel(&boot)
                .expect("premise: the rule passes the boot ID, its call left to the kernel");
            assert!(
                !held_open(&boot),
                "a descriptor is open on the boot ID behind the rule's verdict, where the probe closes \
                 the one it opened"
            );
            let held_boot = File::open(&boot).unwrap();
            fs::create_dir(host.proc.join("held")).unwrap();
            let link = host.proc.join("held/descriptor");
            symlink(format!("/proc/self/fd/{}", held_boot.as_raw_fd()), &link).unwrap();
            let over_boot =
                "24 22 0:40 /boot_id /proc/sys/kernel/random/boot_id ro - tmpfs tmpfs rw\n";
            for (records, entry, what) in [
                (over_boot, &boot, "the boot ID under a mount over it"),
                (
                    OWN_SYS_BIND,
                    &link,
                    "a descriptor link under the admitted bind",
                ),
            ] {
                fixture.table(&format!("{OWN_SYS_ROOT}{OWN_SYS_PROC}{records}"));
                let mut asked = 0;
                let shown = super::fixture::answered(
                    &filter,
                    || {
                        let shown = host.kernel(entry).map(drop);
                        shown.map_err(|refused| (refused.kind(), refused.to_string()))
                    },
                    |_call| {
                        asked += 1;
                        None
                    },
                );
                assert_eq!(
                    (shown, asked),
                    (Err((io::ErrorKind::Other, COVERED.to_owned())), 0),
                    "{what}, and the rule's calls of openat2, each left to the kernel"
                );
            }
        },
    );
}

/// An absent name behind a descriptor link is refused, whoever answers the rule's `openat2`. It is the entry
/// that a plain lookup alone would pass as absent: that lookup follows the link and finds the name absent in the
/// directory the descriptor holds, or below the file it holds, which a mount the rules count as hidden can show.
/// Left to the kernel, the rule's call answers `ELOOP`, and the refusal's text shows that the cover rules passed
/// the entry and the probe refused it. Answered `ENOENT` or `ENOTDIR` on every call, as a system call policy
/// that makes no lookup answers, the entry is refused as unchecked: the plain lookup finds it absent, and the
/// rule's second call does not open the name above it, which stands. Answered so on the first call alone, it is
/// refused by the kernel's answer for that name. A listener answers in the kernel's place, in a child of its
/// own.
#[test]
fn an_absent_name_behind_a_descriptor_link_is_refused_whoever_answers_the_probe() {
    exact_child::run(
        "bind::identity_tests::an_absent_name_behind_a_descriptor_link_is_refused_whoever_answers_the_probe",
        CHILD_DEADLINE,
        || {
            const HELD: &str =
                "the entry's lookup, with no link to a held place followed, answered ELOOP";
            const UNCHECKED: &str =
                "the entry's lookup could not be checked for a link that leads to a held place";
            let fixture = Fixture::new(4096);
            let host = &fixture.host;
            fixture.table(&format!("{OWN_SYS_ROOT}{OWN_SYS_PROC}"));
            let boot = host.proc.join("sys/kernel/random/boot_id");
            let filter = crate::seccomp_tests::reporting(&[libc::SYS_openat2]);
            let (random, held_boot) = (
                File::open(boot.parent().unwrap()).unwrap(),
                File::open(&boot).unwrap(),
            );
            let descriptor = |held: &File| format!("/proc/self/fd/{}", held.as_raw_fd());
            fs::create_dir(host.proc.join("held")).unwrap();
            symlink(descriptor(&random), host.proc.join("held/directory")).unwrap();
            symlink(descriptor(&held_boot), host.proc.join("held/file")).unwrap();
            for (errno, entry, lacking) in [
                (
                    libc::ENOENT,
                    host.proc.join("held/directory/absent"),
                    io::ErrorKind::NotFound,
                ),
                (
                    libc::ENOTDIR,
                    host.proc.join("held/file/name"),
                    io::ErrorKind::NotADirectory,
                ),
            ] {
                assert_eq!(
                    fs::metadata(&entry)
                        .map(drop)
                        .map_err(|absent| absent.kind()),
                    Err(lacking),
                    "premise: the plain lookup follows the descriptor link and finds {entry:?} absent"
                );
                for (first, later, why, calls, what) in [
                    (None, None, HELD, 1, "left to the kernel"),
                    (
                        Some(Err(errno)),
                        Some(Err(errno)),
                        UNCHECKED,
                        2,
                        "answered on every call",
                    ),
                    (
                        Some(Err(errno)),
                        None,
                        HELD,
                        2,
                        "answered on the first call alone",
                    ),
                ] {
                    let mut asked = 0;
                    let shown = super::fixture::answered(
                        &filter,
                        || {
                            let shown = host.kernel(&entry).map(drop);
                            shown.map_err(|refused| (refused.kind(), refused.to_string()))
                        },
                        |_call| {
                            asked += 1;
                            if asked == 1 { first } else { later }
                        },
                    );
                    assert_eq!(
                        (shown, asked),
                        (Err((io::ErrorKind::Other, why.to_owned())), calls),
                        "{entry:?}, absent behind a descriptor link, with error number {errno} {what}"
                    );
                }
            }
        },
    );
}

/// The root file system, the first record of the tables of [`respelled`].
pub(super) const RESPELLED_ROOT: &str = "20 1 259:1 / / rw - xfs /dev/nvme0n1p1 rw\n";
/// A whole `sysfs` at `/views/SysFS`.
pub(super) const RESPELLED_SYS: &str = "21 20 0:25 / /views/SysFS rw - sysfs sysfs rw\n";
/// A whole `proc` at `/host/proc`.
pub(super) const RESPELLED_PROC: &str = "22 20 0:24 / /host/proc rw - proc proc rw\n";

/// The fixture of the cases on a base whose mount the table names under another spelling than the base's canonical
/// name. The layout they stand for is one where the canonical name keeps the spelling a lookup took and the table
/// prints another, as under a directory that folds case. That reading of the layout is derived, and no fixture
/// here holds such a directory, so the cases model it: each base is a link to a directory, `views/sysfs` and
/// `host/PROC`, and their tables name the mounts at `/views/SysFS` and `/host/proc`, where no record stands at or
/// below either base's canonical name. A fixture makes no mount, so a case plants at a base the ID of the mount
/// whose root the base is.
pub(super) fn respelled() -> Fixture {
    let fixture = Fixture::new(4096);
    fixture.file("sys/kernel/debug/state", "1\n");
    for (base, directory) in [
        (&fixture.host.sys, "views/sysfs"),
        (&fixture.host.proc, "host/PROC"),
    ] {
        let directory = fixture.root.join(directory);
        fs::create_dir(directory.parent().unwrap()).unwrap();
        fs::rename(base, &directory).unwrap();
        symlink(&directory, base).unwrap();
    }
    fixture
}

/// A base whose mount the table names under another spelling is judged from that mount's place. With no record at
/// or below the base's canonical name, the rule takes the record that carries the ID of the mount whose root the
/// base as spelled is, here the ID the case plants at the base, and holds the table's places against that record's
/// place. A `tmpfs` over the board's asset tag below the whole `sysfs` then covers the tag, which reads under the
/// same table without that mount. The `proc` base is judged the same way: a `tmpfs` over the `sys` directory of
/// the whole `proc` covers the boot ID, which reads without it and under the admitted bind at that place. The
/// binder's read of the instance and boot IDs gives the pair only where neither entry is covered.
#[test]
fn a_base_whose_mount_the_table_names_under_another_spelling_is_judged_from_that_mount_s_place() {
    let fixture = respelled();
    let host = &fixture.host;
    let table = |rows: &str| {
        fixture.table(&format!(
            "{RESPELLED_ROOT}{RESPELLED_SYS}{RESPELLED_PROC}{rows}"
        ));
        let text = host.mount_table().unwrap();
        let checked = super::identity::Mounts::of(&text, host).is_ok();
        assert!(checked, "premise: the table's check passes {rows:?}");
    };
    let planted = super::identity::PLANTED_BASE;
    fs::write(host.sys.join(planted), "21\n").unwrap();
    fs::write(host.proc.join(planted), "22\n").unwrap();
    let tag = host.sys.join("devices/virtual/dmi/id/board_asset_tag");
    let boot = host.proc.join("sys/kernel/random/boot_id");
    let over_tag =
        "24 21 0:40 /tag /views/SysFS/devices/virtual/dmi/id/board_asset_tag ro - tmpfs tmpfs rw\n";
    let over_sys = "26 22 0:41 / /host/proc/sys rw - tmpfs tmpfs rw\n";
    let bind = "23 22 0:24 /sys /host/proc/sys ro - proc proc rw\n";
    for (rows, entry, read, layout) in [
        (
            over_tag,
            &tag,
            None,
            "the asset tag, a mount over it below the whole sysfs",
        ),
        (
            "",
            &tag,
            Some(INSTANCE),
            "the asset tag, no mount below the whole sysfs",
        ),
        (
            over_sys,
            &boot,
            None,
            "the boot ID, a mount over the sys directory of the whole proc",
        ),
        (
            "",
            &boot,
            Some(BOOT),
            "the boot ID, no mount below the whole proc",
        ),
        (
            bind,
            &boot,
            Some(BOOT),
            "the boot ID, the admitted bind below the whole proc",
        ),
    ] {
        table(rows);
        assert_eq!(
            host.kernel_text(entry).as_deref(),
            read,
            "{layout}, each base's mount named in another case than the base's canonical name"
        );
    }
    for (rows, pair, layout) in [
        (over_tag, None, "a mount over the asset tag"),
        (over_sys, None, "a mount over the sys directory of proc"),
        (
            bind,
            Some((INSTANCE.to_owned(), BOOT.to_owned())),
            "the admitted bind",
        ),
    ] {
        table(rows);
        assert_eq!(
            host.shown_instance_and_boot(),
            pair,
            "the pair with {layout}, each base's mount named in another case than the base's canonical name"
        );
    }
}

/// With no record at or below a base's canonical name, an entry below the base shows only through the one record
/// that carries the ID of the mount whose root the base is, only where that record is the whole mount of the
/// base's kind, and only where the rule passes the entry from that record's place. Each refusal stands beside a
/// row that reads: an ID that is no one number, an ID no record carries, the root file system's ID with the whole
/// `sysfs` in the table and with none, a bind of a subtree and a mount of another kind under the base's ID, the
/// identified mount hidden under a mount over the directory above it, a mount of another kind on top at the
/// identified place, and the lower of two whole `sysfs` mounts stacked there. The `debugfs` base is held to the
/// whole `debugfs` in the same way, so a base that the table names as the whole `sysfs` shows no entry as the
/// debug file system's.
#[test]
fn a_base_with_no_record_at_its_name_shows_entries_only_as_the_root_of_a_whole_mount_of_its_kind() {
    let fixture = respelled();
    let host = &fixture.host;
    let table = |rows: &str| {
        fixture.table(&format!("{RESPELLED_ROOT}{rows}"));
        let text = host.mount_table().unwrap();
        let checked = super::identity::Mounts::of(&text, host).is_ok();
        assert!(checked, "premise: the table's check passes {rows:?}");
    };
    let planted = super::identity::PLANTED_BASE;
    let sys = &host.sys;
    let debug = &host.sys.join("kernel/debug");
    let tag = &host.sys.join("devices/virtual/dmi/id/board_asset_tag");
    let state = &debug.join("state");
    let whole = RESPELLED_SYS;
    let subtree = "21 20 0:25 /devices /views/SysFS rw - sysfs sysfs rw\n";
    let foreign = "21 20 0:40 / /views/SysFS rw - tmpfs tmpfs rw\n";
    let hidden = &format!("{whole}25 20 0:41 / /views rw - tmpfs tmpfs rw\n");
    let topped = &format!("{whole}27 21 0:40 / /views/SysFS rw - tmpfs tmpfs rw\n");
    let stacked = &format!("{whole}27 21 0:25 / /views/SysFS rw - sysfs sysfs rw\n");
    let traced = &format!("{whole}28 21 0:7 / /views/SysFS/kernel/debug rw - debugfs debugfs rw\n");
    for (rows, plants, entry, read, layout) in [
        (
            whole,
            &[(sys, "21")][..],
            tag,
            Some(INSTANCE),
            "the base on the whole sysfs",
        ),
        (whole, &[(sys, "")], tag, None, "an empty ID"),
        (whole, &[(sys, "21 21")], tag, None, "an ID of two numbers"),
        (
            whole,
            &[(sys, "sysfs")],
            tag,
            None,
            "an ID that is no number",
        ),
        (whole, &[(sys, "99")], tag, None, "an ID no record carries"),
        (
            whole,
            &[(sys, "20")],
            tag,
            None,
            "the root file system's ID beside the whole sysfs",
        ),
        (
            "",
            &[(sys, "20")],
            tag,
            None,
            "the root file system's ID with no sysfs in the table",
        ),
        (
            subtree,
            &[(sys, "21")],
            tag,
            None,
            "a bind of a subtree of sysfs under the base's ID",
        ),
        (
            foreign,
            &[(sys, "21")],
            tag,
            None,
            "a mount of another kind under the base's ID",
        ),
        (
            hidden,
            &[(sys, "21")],
            tag,
            None,
            "the whole sysfs hidden under a mount over the directory above it",
        ),
        (
            topped,
            &[(sys, "21")],
            tag,
            None,
            "a mount of another kind on top of the whole sysfs at its place",
        ),
        (
            stacked,
            &[(sys, "27")],
            tag,
            Some(INSTANCE),
            "two whole sysfs mounts stacked at one place, the base on the upper one",
        ),
        (
            stacked,
            &[(sys, "21")],
            tag,
            None,
            "two whole sysfs mounts stacked at one place, the base on the lower one",
        ),
        (
            traced,
            &[(sys, "21"), (debug, "28")],
            state,
            Some("1"),
            "a whole debugfs below the whole sysfs, the debugfs base on it",
        ),
        (
            traced,
            &[(sys, "21"), (debug, "21")],
            state,
            None,
            "a whole debugfs below the whole sysfs, the debugfs base's ID naming the sysfs",
        ),
        (
            whole,
            &[(sys, "21"), (debug, "21")],
            state,
            None,
            "no debugfs in the table, the debugfs base's ID naming the whole sysfs",
        ),
    ] {
        table(rows);
        for (base, id) in plants {
            fs::write(base.join(planted), format!("{id}\n")).unwrap();
        }
        assert_eq!(
            host.kernel_text(entry).as_deref(),
            read,
            "{layout}, no record at or below the base's canonical name"
        );
        for (base, _) in plants {
            fs::remove_file(base.join(planted)).unwrap();
        }
    }
}

/// A mount in a process's directory covers the process under either text for the place of `proc`. The table names
/// a mount below `proc` from the place it prints for the `proc` mount, so where that place is spelled otherwise
/// than the base's canonical name, the record of a mount at `proc/<pid>` or inside it lies below the mount's place
/// and not below the name. `process_covered` holds each record against both. The check refuses on it ahead of the
/// process walk, so these rows judge on a host where the walk cannot run as well. Beside the rows that cover stand
/// the same table with no mount below `proc`, a mount outside every process's directory, and a mount in a
/// process's directory that path lookup does not reach, on the lower of two whole `proc` mounts stacked at the
/// place.
#[test]
fn a_mount_in_a_process_directory_covers_from_the_place_the_table_names_the_proc_mount_at() {
    let fixture = respelled();
    let host = &fixture.host;
    let covered = |id: &str, rows: &str| {
        fs::write(
            host.proc.join(super::identity::PLANTED_BASE),
            format!("{id}\n"),
        )
        .unwrap();
        fixture.table(&format!(
            "{RESPELLED_ROOT}{RESPELLED_SYS}{RESPELLED_PROC}{rows}"
        ));
        let text = host.mount_table().unwrap();
        let mounts = super::identity::Mounts::of(&text, host);
        host.process_covered(&mounts.expect("premise: the table's check passes"))
    };
    let upper = "23 22 0:24 / /host/proc rw - proc proc rw\n";
    let table = |on: u64| format!("24 {on} 0:40 / /host/proc/4242/fd rw - tmpfs tmpfs rw\n");
    for (id, rows, expected, layout) in [
        ("22", String::new(), false, "no mount below proc"),
        ("22", table(22), true, "a mount at a descriptor table"),
        (
            "22",
            "24 22 0:40 / /host/proc/4242 rw - tmpfs tmpfs rw\n".to_owned(),
            true,
            "a mount at a process's directory",
        ),
        (
            "22",
            "24 22 0:41 / /host/proc/sys/fs/binfmt_misc rw - binfmt_misc binfmt_misc rw\n"
                .to_owned(),
            false,
            "a mount outside every process's directory",
        ),
        (
            "23",
            format!("{upper}{}", table(23)),
            true,
            "a mount at a descriptor table on the upper of two whole proc mounts",
        ),
        (
            "23",
            format!("{upper}{}", table(22)),
            false,
            "a mount at a descriptor table on the lower of two whole proc mounts",
        ),
    ] {
        assert_eq!(
            covered(id, &rows),
            expected,
            "{layout}, the proc mount named in another case than the base's canonical name"
        );
    }
}

/// A `statx` record that reports the mount ID and the root attribute and no inode still names the mount whose root
/// a base is, and gives no place for the base's directory. The scan of the process directories takes its second
/// place from that mount alone, so under such a record it still sees a mount in a process's directory that the
/// table names from the mount's place. The cover rule holds the directory it walks from to the base as spelled by
/// mount ID and inode, so under the same record it counts an entry as covered. The case withholds the inode on its
/// own thread; with every field reported the entry reads and the scan answers the same.
#[test]
fn a_record_with_no_inode_keeps_the_mount_s_place_for_the_process_scan_and_covers_an_entry() {
    let fixture = respelled();
    let host = &fixture.host;
    let planted = super::identity::PLANTED_BASE;
    fs::write(host.sys.join(planted), "21\n").unwrap();
    fs::write(host.proc.join(planted), "22\n").unwrap();
    let boot = host.proc.join("sys/kernel/random/boot_id");
    let read = |rows: &str| {
        fixture.table(&format!(
            "{RESPELLED_ROOT}{RESPELLED_SYS}{RESPELLED_PROC}{rows}"
        ));
        let text = host.mount_table().unwrap();
        let mounts = super::identity::Mounts::of(&text, host);
        let mounts = mounts.expect("premise: the table's check passes");
        let shown = host.shown(&mounts, &boot).map(drop);
        (
            host.process_covered(&mounts),
            shown.map_err(|error| error.kind()),
        )
    };
    let inside = "24 22 0:40 / /host/proc/4242/fd rw - tmpfs tmpfs rw\n";
    assert_eq!(
        (read(""), read(inside)),
        ((false, Ok(())), (true, Ok(()))),
        "control: every field reported, no mount below proc and a mount at a descriptor table"
    );
    super::held_directory::UNREPORTED.set(libc::STATX_INO);
    let unreported = (read(""), read(inside));
    super::held_directory::UNREPORTED.set(0);
    let covered = Err(io::ErrorKind::Other);
    assert_eq!(
        unreported,
        ((false, covered), (true, covered)),
        "the inode not reported, no mount below proc and a mount at a descriptor table"
    );
}

/// The in-use check refuses a controller where a mount covers a process's directory below a `proc` mount the table
/// names under another spelling than the base's canonical name: the cover test refuses it under its own label,
/// ahead of the process readings. The control row is the same table without that mount, which the check passes.
/// The control reads the result of the process walk, which runs only in the initial user namespace and with the
/// capability to trace every process. On a host without them the check refuses the control under the capability's
/// label, so the case judges only on a host where the walk runs.
#[test]
fn the_in_use_check_refuses_a_mount_in_a_process_directory_below_a_respelled_proc_mount() {
    let fixture = respelled();
    let host = &fixture.host;
    let planted = super::identity::PLANTED_BASE;
    fs::write(host.sys.join(planted), "21\n").unwrap();
    fs::write(host.proc.join(planted), "22\n").unwrap();
    let check = |rows: &str| {
        fixture.table(&format!(
            "{RESPELLED_ROOT}{RESPELLED_SYS}{RESPELLED_PROC}{rows}"
        ));
        host.check_unused("nvme1n1").map(drop)
    };
    assert_eq!(
        check(""),
        Ok(()),
        "control: no mount below proc, each base's mount named in another case than its canonical name"
    );
    assert_eq!(
        check("24 22 0:40 / /host/proc/4242/fd rw - tmpfs tmpfs rw\n"),
        Err(IdentityError::Unverifiable("processes-covered")),
        "a mount at a descriptor table, named from the place of the proc mount"
    );
}

/// The places outside `base` that the name walk reports on the way of `below`, an entry's path below `base`, with
/// the walk's own answer.
fn reported_outside(base: &Path, below: &str) -> (Option<bool>, Vec<PathBuf>) {
    use super::identity::{Seen, walk_names};
    let mut outside = Vec::new();
    let mut report = |seen, place: &Path| {
        if matches!(seen, Seen::Outside) {
            outside.push(place.to_path_buf());
        }
    };
    let ended = walk_names(Path::new(below), base, &mut report);
    (ended, outside)
}

/// The name walk reports the place where a parent step puts it outside its base. A link below `proc` whose text
/// climbs above the base and comes back is walked to its end, and the walk reports the directory above the base
/// on the way: the name `proc` is looked up there. A parent step of the entry's own path that leaves the base is
/// reported the same way. A link whose text steps up and stays below the base is walked with no report, and so
/// is a descent.
#[test]
fn the_name_walk_reports_a_parent_step_that_puts_it_outside_the_base() {
    let fixture = Fixture::new(4096);
    let base = fs::canonicalize(&fixture.host.proc).unwrap();
    let above = base.parent().unwrap().to_path_buf();
    let held = base.join("held");
    fs::create_dir(&held).unwrap();
    symlink("../../proc/sys/kernel/random/boot_id", held.join("above")).unwrap();
    symlink("../sys/kernel/random/boot_id", held.join("inside")).unwrap();
    assert_eq!(
        reported_outside(&base, "held/above"),
        (Some(true), vec![above.clone()]),
        "a link whose text climbs above the base and comes back"
    );
    assert_eq!(
        reported_outside(&base, "../proc/sys/kernel/random/boot_id"),
        (Some(true), vec![above]),
        "a parent step of the entry's own path that leaves the base"
    );
    for below in [
        "held/inside",
        "sys/kernel/../kernel/random/boot_id",
        "sys/kernel/random/boot_id",
    ] {
        assert_eq!(
            reported_outside(&base, below),
            (Some(true), Vec::new()),
            "{below}, whose lookup stays below the base"
        );
    }
}

/// The name walk reports the root as the place where the absolute text of a followed link puts it: every name of
/// such a text is looked up from the root down, outside the base until the text comes below it. A link below
/// `proc` whose text is the boot ID's absolute path is walked to its end and reported once, at the root.
#[test]
fn the_name_walk_reports_the_root_for_an_absolute_link_text() {
    let fixture = Fixture::new(4096);
    let base = fs::canonicalize(&fixture.host.proc).unwrap();
    let held = base.join("held");
    fs::create_dir(&held).unwrap();
    symlink(
        base.join("sys/kernel/random/boot_id"),
        held.join("absolute"),
    )
    .unwrap();
    assert_eq!(
        reported_outside(&base, "held/absolute"),
        (Some(true), vec![PathBuf::from("/")]),
        "a link whose text is the boot ID's absolute path"
    );
}

/// The second judgment counts a name looked up at a place the table spells its own way. Under a base whose mount
/// the table names under another spelling, an entry's lookup can leave the base's canonical name and pass a link at
/// a place spelled as the table spells the base. Here `held/out` below the base is a link whose text climbs to the
/// directory above the base and descends through the table's spelling to `supplied/back`, a link that leads back
/// to the boot ID. A `tmpfs` that the table lists at `supplied` below the mount's place supplies that link, so the
/// entry counts as covered: a link is the entry of the mount that holds it, wherever it leads. Under the same table
/// without that mount the entry reads, since each place the walk hands on, each link and the end of its last
/// descent, stands below one name of the
/// base and no record covers either. The boot ID spelled as a descent below the base reads under both tables: the
/// mount stands off its lookup. A mount at a place of the same name below the canonical name covers nothing of
/// the entry, whose lookup passes the table's spelling: the first judgment counts no place spelled the table's
/// way. Under the admitted bind and no other mount the entry counts as covered, by the step that left the
/// canonical name, which refuses the bind in the second judgment as in the first. A link whose text names the
/// boot ID through the base as spelled reads: the base is a link here, and its own place is no place outside the
/// base, also on a host whose root is itself a link, with the bases spelled below the directory that link
/// leads to or through the link. A link beside the base that leads to the base's directory is no such place: an
/// entry through it counts as covered. The fixture folds no case, so
/// the table's spelling is a directory of its own beside the base's canonical name.
#[test]
fn a_mount_that_supplies_a_link_at_the_table_s_spelling_of_a_base_covers_in_the_second_judgment() {
    let fixture = respelled();
    let host = &fixture.host;
    let table = |rows: &str| {
        fixture.table(&format!(
            "{RESPELLED_ROOT}{RESPELLED_SYS}{RESPELLED_PROC}{rows}"
        ));
        let text = host.mount_table().unwrap();
        let checked = super::identity::Mounts::of(&text, host).is_ok();
        assert!(checked, "premise: the table's check passes {rows:?}");
    };
    let planted = super::identity::PLANTED_BASE;
    fs::write(host.sys.join(planted), "21\n").unwrap();
    fs::write(host.proc.join(planted), "22\n").unwrap();
    let boot = host.proc.join("sys/kernel/random/boot_id");
    let supplied = fixture.root.join("host/proc/supplied");
    fs::create_dir_all(&supplied).unwrap();
    symlink(
        "../../PROC/sys/kernel/random/boot_id",
        supplied.join("back"),
    )
    .unwrap();
    fs::create_dir(host.proc.join("held")).unwrap();
    let entry = host.proc.join("held/out");
    symlink("../../proc/supplied/back", &entry).unwrap();
    assert_eq!(
        fs::canonicalize(&entry).ok(),
        fs::canonicalize(&boot).ok(),
        "premise: the entry leads to the boot ID"
    );
    let supplying = "24 22 0:40 / /host/proc/supplied rw - tmpfs tmpfs rw\n";
    table(supplying);
    let refused = host.kernel(&entry).map(drop).map_err(|error| error.kind());
    assert_eq!(
        refused,
        Err(io::ErrorKind::Other),
        "the entry whose lookup leaves the canonical name, a mount at the table's spelling supplying the link back"
    );
    table("");
    assert_eq!(
        host.kernel_text(&entry).as_deref(),
        Some(BOOT),
        "the same entry under the same table without that mount"
    );
    for (rows, layout) in [(supplying, "with"), ("", "without")] {
        table(rows);
        assert_eq!(
            host.kernel_text(&boot).as_deref(),
            Some(BOOT),
            "control: the boot ID spelled as a descent below the aliased base, {layout} the supplying mount"
        );
    }
    table("24 20 0:40 / /host/PROC/supplied rw - tmpfs tmpfs rw\n");
    assert_eq!(
        host.kernel_text(&entry).as_deref(),
        Some(BOOT),
        "the same entry under a mount at a place of that name below the canonical name, which its lookup does \
         not pass: the first judgment counts no place spelled the table's way"
    );
    symlink(&boot, host.proc.join("held/spelled")).unwrap();
    table("");
    assert_eq!(
        host.kernel_text(&host.proc.join("held/spelled")).as_deref(),
        Some(BOOT),
        "a link whose text names the boot ID through the base as spelled, a link to the directory the rule \
         walks from: the base's own link is no place outside the base"
    );
    let canonical = fs::canonicalize(&fixture.root).unwrap();
    let beside = Fixture::new(4096);
    symlink(&canonical, beside.root.join("root")).unwrap();
    let rooted = Host {
        root: beside.root.join("root"),
        sys: canonical.join("sys"),
        proc: canonical.join("proc"),
        ..host.clone()
    };
    assert_eq!(
        (
            rooted
                .kernel_text(&rooted.proc.join("sys/kernel/random/boot_id"))
                .as_deref(),
            rooted
                .kernel_text(&rooted.proc.join("held/spelled"))
                .as_deref()
        ),
        (Some(BOOT), Some(BOOT)),
        "under a host whose root is a link and whose bases are spelled below the directory it leads to: the \
         boot ID by its own path, and through the link that names it through the base as spelled"
    );
    let both = Host {
        root: beside.root.join("root"),
        sys: beside.root.join("root/sys"),
        proc: beside.root.join("root/proc"),
        ..host.clone()
    };
    assert_eq!(
        (both.kernel_text(&both.proc.join("held/spelled"))).as_deref(),
        Some(BOOT),
        "the same link under a host whose root is that link and whose bases are spelled through it"
    );
    symlink("host/PROC", fixture.root.join("other")).unwrap();
    let through = host.proc.join("held/through");
    let text = canonical.join("other/sys/kernel/random/boot_id");
    symlink(text, &through).unwrap();
    assert_eq!(
        fs::canonicalize(&through).ok(),
        fs::canonicalize(&boot).ok(),
        "premise: a link beside the base that leads to the base's directory leads the entry to the boot ID"
    );
    assert_eq!(
        host.kernel(&through)
            .map(drop)
            .map_err(|error| error.kind()),
        Err(io::ErrorKind::Other),
        "an entry through a link beside the base that leads to the base's directory: that link is a place \
         outside the base as any other, and the link at the base's own spelling alone is none"
    );
    let bind = "23 22 0:24 /sys /host/proc/sys ro - proc proc rw\n";
    table(bind);
    assert_eq!(
        host.kernel_text(&boot).as_deref(),
        Some(BOOT),
        "premise: the boot ID spelled as a descent, under the admitted bind at the table's spelling"
    );
    let refused = host.kernel(&entry).map(drop).map_err(|error| error.kind());
    assert_eq!(
        refused,
        Err(io::ErrorKind::Other),
        "the same entry under the admitted bind and no other mount: each of its places lies below one name of \
         the base, and the step that left the canonical name refuses the bind in the second judgment"
    );
}

/// An entry whose lookup passes a task's `root`, `cwd` or `exe` link counts as covered: the rule takes such a
/// link to lead to the place the task holds and not along the path it prints, as `place_link` states. The three
/// names count directly in a process's directory and in a thread's, `task/<tid>` below it. The fixture here prints
/// `self` and `thread-self` as procfs does, as links whose texts name the reader's process directory and its
/// thread's, so an entry spelled through either comes to the same links and is refused the same way, and so is
/// one spelled through another link whose text leads to a task's link: the names are judged at the place the walk
/// reaches, where a test of the entry's own spelling would pass each of them. The entry's own names are judged
/// too: an entry that spells a task's link is refused where the link, or the task's directory, is absent, since
/// the task can stand there at the read; so is an entry that comes to such an absent link behind another link,
/// through `self` or through a link to a process's directory, by the names of the place its path resolves to. An
/// absent entry of another name is shown, and so is an absent child
/// spelled directly, which the same child through a link to a task's `cwd` is not.
/// Each of the three links is a fixture's link whose text stays below the base, so no step of the walk leaves the
/// base and the refusal is the names' alone: it holds under the whole `proc` alone as under the admitted bind. The
/// link named `exe` is a fixture's link too, and the case exercises no link of a live `proc`.
/// Beside the refusals, the boot ID by its own path reads, and so does
/// a link of one of the three names outside a task's directory: directly in a directory with another name, in a
/// numbered directory below such a directory, in a directory of a process's directory that is not a thread's,
/// in a numbered directory below a process's directory that is not `task`, in `task` and a numbered directory
/// below a directory that is no process's, in a directory below a process's `task` that is not numbered, and in a
/// directory named in digits and a letter.
/// Entries through `self`,
/// `thread-self` and `net` that pass none of the three read, and
/// `Host::shown_link` passes such a link as a final name, which it judges by the link's parent directory.
/// Under a base whose mount the table names under another spelling, a task's link is refused in the second
/// judgment below the canonical name and at the table's spelling alike, also where the entry reaches it through
/// a link and does not spell it, and the rule shows a link of another name
/// at the table's spelling.
#[test]
fn an_entry_whose_lookup_passes_a_task_s_root_cwd_or_exe_link_is_covered() {
    let fixture = Fixture::new(4096);
    let host = &fixture.host;
    let table = |rows: &str| {
        fixture.table(&format!("{OWN_SYS_ROOT}{rows}"));
        let text = host.mount_table().unwrap();
        let checked = super::identity::Mounts::of(&text, host).is_ok();
        assert!(checked, "premise: the table's check passes {rows:?}");
    };
    let admitted = format!("{OWN_SYS_PROC}{OWN_SYS_BIND}");
    let boot = host.proc.join("sys/kernel/random/boot_id");
    let process = host.proc.join("4242");
    let thread = process.join("task/4243");
    let held = host.proc.join("held");
    fs::rename(host.proc.join("self"), &process).unwrap();
    symlink("4242", host.proc.join("self")).unwrap();
    fs::create_dir_all(&thread).unwrap();
    fs::remove_file(host.proc.join("thread-self")).unwrap();
    symlink("4242/task/4243", host.proc.join("thread-self")).unwrap();
    fixture.root_mount(Some(20));
    let nested = held.join("4242");
    let beside_tasks = process.join("other/4243");
    let beside = process.join("other");
    let no_process = held.join("task/4243");
    let no_thread = process.join("task/other");
    let mixed = host.proc.join("4x2");
    for directory in [&nested, &beside_tasks, &no_process, &no_thread, &mixed] {
        fs::create_dir_all(directory).unwrap();
    }
    for (directory, up) in [
        (&process, ".."),
        (&thread, "../../.."),
        (&held, ".."),
        (&nested, "../.."),
        (&beside, "../.."),
        (&beside_tasks, "../../.."),
        (&no_process, "../../.."),
        (&no_thread, "../../.."),
        (&mixed, ".."),
    ] {
        symlink(format!("{up}/sys"), directory.join("root")).unwrap();
        symlink(format!("{up}/sys/kernel"), directory.join("cwd")).unwrap();
        let executable = format!("{up}/sys/kernel/random/boot_id");
        symlink(executable, directory.join("exe")).unwrap();
    }
    symlink("../4242/cwd", held.join("via")).unwrap();
    fs::create_dir(host.proc.join("4244")).unwrap();
    symlink("../4244", held.join("own")).unwrap();
    let own = host.proc.join("self");
    let own_thread = host.proc.join("thread-self");
    let through = |directory: &Path, spelled: &str| {
        [
            ("root", "root/kernel/random/boot_id"),
            ("cwd", "cwd/random/boot_id"),
            ("exe", "exe"),
        ]
        .map(|(link, below)| (directory.join(below), format!("{link}, {spelled}")))
    };
    let mut passing: Vec<(PathBuf, String)> = [
        (&process, "spelled through a process's directory"),
        (&thread, "spelled through a thread's directory"),
        (&own, "spelled through self"),
        (&own_thread, "spelled through thread-self"),
    ]
    .into_iter()
    .flat_map(|(directory, spelled)| through(directory, spelled))
    .collect();
    passing.push((
        held.join("via/random/boot_id"),
        "cwd, reached through a link whose text leads to it".to_owned(),
    ));
    let outside_a_task: Vec<(PathBuf, String)> = [
        (&held, "directly in a directory with another name"),
        (&nested, "in a numbered directory below such a directory"),
        (
            &beside,
            "in a directory of a process's directory that is not a thread's",
        ),
        (
            &beside_tasks,
            "in a numbered directory below a process's directory that is not task",
        ),
        (
            &no_process,
            "in task and a numbered directory below a directory that is no process's",
        ),
        (
            &no_thread,
            "in a directory below a process's task that is not numbered",
        ),
        (&mixed, "in a directory named in digits and a letter"),
    ]
    .into_iter()
    .flat_map(|(directory, spelled)| through(directory, spelled))
    .collect();
    for (rows, layout) in [
        (OWN_SYS_PROC, "the whole proc alone"),
        (admitted.as_str(), "the admitted bind"),
    ] {
        table(rows);
        for (entry, link) in &passing {
            assert_eq!(
                fs::canonicalize(entry).ok(),
                fs::canonicalize(&boot).ok(),
                "premise: the entry through a task's {link} leads to the boot ID"
            );
            let refused = host.kernel(entry).map(drop).map_err(|error| error.kind());
            assert_eq!(
                refused,
                Err(io::ErrorKind::Other),
                "the boot ID through a task's {link}, under {layout}"
            );
        }
        assert_eq!(
            host.kernel_text(&boot).as_deref(),
            Some(BOOT),
            "the boot ID by its own path, under {layout}"
        );
        for (entry, name) in &outside_a_task {
            assert_eq!(
                host.kernel_text(entry).as_deref(),
                Some(BOOT),
                "the boot ID through a link named {name}, under {layout}"
            );
        }
        for entry in ["self/status", "thread-self/mountinfo", "net/dev"] {
            assert!(
                host.kernel_text(&host.proc.join(entry)).is_some(),
                "{entry}, whose lookup passes a link the kernel follows by its text, under {layout}"
            );
        }
        let judged = |entry: &str| {
            let entry = host.proc.join(entry);
            host.kernel(&entry).map(drop).map_err(|error| error.kind())
        };
        let covered = Err(io::ErrorKind::Other);
        assert_eq!(
            (
                judged("4244/cwd"),
                judged("4244/cwd/random/boot_id"),
                judged("4245/cwd"),
                judged("4244/task/7/exe")
            ),
            (covered, covered, covered, covered),
            "an entry whose own path spells a task's link that is absent: in a process's directory, with a \
             suffix behind it, in a directory that is absent too, and in an absent thread's, under {layout}"
        );
        assert_eq!(
            (judged("4244/status"), judged("sys/kernel/absent")),
            (Ok(()), Ok(())),
            "an absent entry of another name in a process's directory, and an absent child spelled directly: \
             the rule shows each, under {layout}"
        );
        assert_eq!(
            judged("held/via/absent"),
            covered,
            "the same absent child through a link whose text leads to a task's cwd, under {layout}"
        );
        assert_eq!(
            (judged("self/task/7/exe"), judged("held/own/cwd")),
            (covered, covered),
            "an entry that comes to a task's absent link behind another link, which its own path does not \
             spell: through self to an absent thread's exe, and through a link to a process's directory \
             whose cwd is absent, under {layout}"
        );
        let text = host.mount_table().unwrap();
        let mounts = super::identity::Mounts::of(&text, host).unwrap();
        assert_eq!(
            host.shown_link(&mounts, &process.join("root")).ok(),
            Some(process.join("root")),
            "a process's root as a final name, judged by its parent directory, under {layout}"
        );
    }
    let aliased = respelled();
    let host = &aliased.host;
    let planted = super::identity::PLANTED_BASE;
    fs::write(host.sys.join(planted), "21\n").unwrap();
    fs::write(host.proc.join(planted), "22\n").unwrap();
    aliased.table(&format!("{RESPELLED_ROOT}{RESPELLED_SYS}{RESPELLED_PROC}"));
    let spelled = aliased.root.join("host/proc/4242");
    fs::create_dir_all(&spelled).unwrap();
    fs::create_dir(host.proc.join("held")).unwrap();
    for name in ["cwd", "kept"] {
        symlink("../../PROC/sys/kernel", spelled.join(name)).unwrap();
        let text = format!("../../proc/4242/{name}/random/boot_id");
        symlink(text, host.proc.join("held").join(format!("to-{name}"))).unwrap();
    }
    fs::create_dir(host.proc.join("4343")).unwrap();
    symlink("../sys/kernel", host.proc.join("4343/cwd")).unwrap();
    let lower = "../4343/cwd/random/boot_id";
    symlink(lower, host.proc.join("held/to-4343")).unwrap();
    let judged = |entry: &str| {
        let entry = host.proc.join(entry);
        assert_eq!(
            fs::canonicalize(&entry).ok(),
            fs::canonicalize(host.proc.join("sys/kernel/random/boot_id")).ok(),
            "premise: {entry:?} leads to the boot ID"
        );
        host.kernel(&entry).map(drop).map_err(|error| error.kind())
    };
    let covered = Err(io::ErrorKind::Other);
    assert_eq!(
        (
            judged("4343/cwd/random/boot_id"),
            judged("held/to-4343"),
            judged("held/to-cwd"),
            judged("held/to-kept")
        ),
        (covered, covered, covered, Ok(())),
        "under a base whose mount the table names under another spelling: a process's cwd below the canonical \
         name, spelled by the entry and reached through a link that does not spell it; a process's cwd reached \
         at the table's spelling; and a link of another name beside that one"
    );
}

/// An entry whose lookup passes a link held outside its base counts as covered, in both judgments. The rule counts
/// the places where a name is looked up below a base, so a mount outside the base that holds a link on the way is
/// no candidate, and a link there can lead back to a file below the base that no mount covers. Here `held/out`
/// below `proc` is a link with an absolute text to a directory outside both bases, and two links of that directory
/// lead back: `state` to a file of the whole `proc`, `boot` to the boot ID below `proc/sys`. Each entry through
/// them gets an error of a kind other than `NotFound`: the file of the whole
/// `proc` and the boot ID under the admitted bind in the first judgment, and both under a base whose mount the
/// table names under another spelling, where the second judgment answers. Under the admitted bind the step that
/// left the base refuses those rows as well. Under the whole `proc` alone two places of such an entry lie under
/// neither name of the base, the directory and its link, so the case isolates each: `held/across` is a link whose
/// text names the outside link itself, and its one place outside the base is that link; `held/around` is a link
/// whose text descends into the outside directory and comes back by a parent step, and its one place outside the
/// base is that directory's name. Each is refused under the whole `proc`, in the first judgment and in the second.
/// The refusal holds for `sys` as for `proc`: an asset tag through a link held outside `sys` is refused under the
/// whole `sysfs`. The refusal reads the place and no record of it: it holds where the table lists a `tmpfs` at
/// that directory and where the directory stands on the root file system. The rule shows the same files spelled
/// directly under each table, and a link whose text stays below the base. Below `sys` a link named as a task's
/// `cwd` reads as any other link does: the three names count below `proc` alone.
#[test]
fn an_entry_whose_lookup_passes_a_link_held_outside_its_base_is_covered_in_both_judgments() {
    let planted = super::identity::PLANTED_BASE;
    let plant = |fixture: &Fixture| {
        let outside = fixture.root.join("outside");
        fs::create_dir(&outside).unwrap();
        fixture.file("proc/bus/state", "1\n");
        let proc = fs::canonicalize(&fixture.host.proc).unwrap();
        symlink(proc.join("bus/state"), outside.join("state")).unwrap();
        let boot = proc.join("sys/kernel/random/boot_id");
        symlink(boot, outside.join("boot")).unwrap();
        let held = fixture.host.proc.join("held");
        fs::create_dir(&held).unwrap();
        symlink(&outside, held.join("out")).unwrap();
        symlink("../bus/state", held.join("in")).unwrap();
        symlink(outside.join("state"), held.join("across")).unwrap();
        let root = fs::canonicalize(&fixture.root).unwrap();
        let back = outside.join("..").join(proc.strip_prefix(&root).unwrap());
        symlink(back.join("bus/state"), held.join("around")).unwrap();
        fs::write(fixture.host.proc.join(planted), "22\n").unwrap();
    };
    let judged = |fixture: &Fixture, rows: &str, entry: &str| {
        let host = &fixture.host;
        fixture.table(rows);
        let text = host.mount_table().unwrap();
        let mounts = super::identity::Mounts::of(&text, host);
        let mounts = mounts.expect("premise: the table's check passes");
        let entry = host.proc.join(entry);
        assert!(
            fs::symlink_metadata(fs::canonicalize(&entry).unwrap())
                .is_ok_and(|file| file.is_file()),
            "premise: {entry:?} leads to a file"
        );
        let shown = host.shown(&mounts, &entry).map(drop);
        shown.map_err(|error| error.kind())
    };
    let own = Fixture::new(4096);
    plant(&own);
    let aliased = respelled();
    plant(&aliased);
    fs::write(aliased.host.sys.join(planted), "21\n").unwrap();
    let respelled_bind = "23 22 0:24 /sys /host/proc/sys ro - proc proc rw\n";
    let respelled = format!("{RESPELLED_ROOT}{RESPELLED_SYS}{RESPELLED_PROC}");
    let covered = Err(io::ErrorKind::Other);
    for (listed, holder) in [
        (
            "24 20 0:40 / /outside rw - tmpfs tmpfs rw\n",
            "a tmpfs the table lists",
        ),
        ("", "the root file system"),
    ] {
        for (fixture, rows, file, layout) in [
            (
                &own,
                format!("{OWN_SYS_ROOT}{OWN_SYS_PROC}{listed}"),
                "state",
                "a file of the whole proc",
            ),
            (
                &own,
                format!("{OWN_SYS_ROOT}{OWN_SYS_PROC}{OWN_SYS_BIND}{listed}"),
                "boot",
                "a file below proc/sys under the admitted bind",
            ),
            (
                &aliased,
                format!("{respelled}{respelled_bind}{listed}"),
                "boot",
                "a file below proc/sys under the admitted bind, below a base the table names under another \
                 spelling",
            ),
            (
                &aliased,
                format!("{respelled}{listed}"),
                "state",
                "a file of the whole proc, below a base the table names under another spelling",
            ),
        ] {
            let direct = match file {
                "state" => "bus/state",
                _ => "sys/kernel/random/boot_id",
            };
            assert_eq!(
                judged(fixture, &rows, &format!("held/out/{file}")),
                covered,
                "{layout}, through a link with an absolute text to a directory outside both bases, on {holder}, \
                 and a link back"
            );
            assert_eq!(
                judged(fixture, &rows, direct),
                Ok(()),
                "control: {layout}, spelled directly"
            );
            assert_eq!(
                judged(fixture, &rows, "held/in"),
                Ok(()),
                "control: a link whose text stays below the base, under the table of {layout}"
            );
        }
    }
    for (fixture, rows, judgment) in [
        (&own, format!("{OWN_SYS_ROOT}{OWN_SYS_PROC}"), "the first"),
        (&aliased, respelled.clone(), "the second"),
    ] {
        assert_eq!(
            (
                judged(fixture, &rows, "held/across"),
                judged(fixture, &rows, "held/around")
            ),
            (covered, covered),
            "a file of the whole proc under the whole proc alone, in {judgment} judgment: through a link whose \
             one place outside the base is a link there, and through one whose one such place is a \
             directory's name"
        );
    }
    let tag = own.host.sys.join("devices/virtual/dmi/id/board_asset_tag");
    symlink(
        fs::canonicalize(&tag).unwrap(),
        own.root.join("outside/tag"),
    )
    .unwrap();
    fs::create_dir_all(own.host.sys.join("held")).unwrap();
    symlink(own.root.join("outside"), own.host.sys.join("held/out")).unwrap();
    fs::create_dir_all(own.host.sys.join("4242")).unwrap();
    symlink("../devices/virtual/dmi/id", own.host.sys.join("4242/cwd")).unwrap();
    own.table(&format!("{OWN_SYS_ROOT}{OWN_SYS_PROC}"));
    let shown = |entry: &Path| {
        own.host
            .kernel(entry)
            .map(drop)
            .map_err(|error| error.kind())
    };
    assert_eq!(
        (shown(&own.host.sys.join("held/out/tag")), shown(&tag)),
        (covered, Ok(())),
        "the asset tag through a link held outside sys, and the tag spelled directly, under the whole sysfs"
    );
    assert_eq!(
        (own.host)
            .kernel_text(&own.host.sys.join("4242/cwd/board_asset_tag"))
            .as_deref(),
        Some(INSTANCE),
        "below sys a link named as a task's cwd is a link as any other: the names count below proc alone"
    );
}

/// The ID of the mount `directory` stands on, as procfs reports it for a descriptor opened on the directory.
fn mount_of(directory: &Path) -> u64 {
    let held = File::open(directory).unwrap();
    let info = format!("/proc/thread-self/fdinfo/{}", held.as_raw_fd());
    let info = fs::read_to_string(info).unwrap();
    (info.lines())
        .find_map(|line| line.strip_prefix("mnt_id:\t"))
        .expect("premise: procfs reports the descriptor's mount ID")
        .parse()
        .unwrap()
}

/// Outside a fixture the record that answers for a base with none at its name is the one that carries the ID of the
/// mount whose root `statx` reports the base as spelled to be. The running host's `/sys` is the root of its `sysfs`
/// mount, so a host with that base and a stand-in table shows an entry below it where the table names that mount
/// by its ID as a whole `sysfs` at a place spelled otherwise, here `/SYS`. The entry counts as covered with a
/// mount over it below that place, with a mount of another kind under that ID, and with no record of that ID. A
/// plain directory is no mount's root. A `proc` base that is one reads the boot ID where the table names the mount
/// that holds the directory as a whole `proc` at the directory's own name, the standing rule for a mount at the
/// base, and counts it as covered where the table names that mount at a place spelled otherwise: the record's
/// place is then no origin for the entry. The assertions on `/sys` read the rule's verdict and no file's text.
#[test]
fn a_base_outside_a_fixture_with_no_record_at_its_name_shows_an_entry_only_as_a_mount_s_root() {
    let fixture = Fixture::new(4096);
    let checked = |host: &Host, rows: &str| {
        fixture.file("proc/thread-self/mountinfo", rows);
        let text = host.mount_table().unwrap();
        let checked = super::identity::Mounts::of(&text, host).is_ok();
        assert!(checked, "premise: the table's check passes {rows:?}");
    };
    let live = Host {
        root: PathBuf::from("/"),
        sys: PathBuf::from("/sys"),
        file_nodes: false,
        ..fixture.host.clone()
    };
    let on = mount_of(&live.sys);
    let running = fs::read_to_string("/proc/thread-self/mountinfo").unwrap();
    let rooted = super::identity::records(&running).flatten().any(|mount| {
        mount.id == on && mount.at == "/sys" && mount.kind == "sysfs" && mount.root == "/"
    });
    assert!(
        rooted,
        "premise: the running host's table names the mount of /sys, {on}, as a whole sysfs at /sys"
    );
    let (other, omitted) = (on + 1, on + 2);
    let entry = live.sys.join("devices");
    let whole = format!("{on} {omitted} 0:25 / /SYS rw - sysfs sysfs rw\n");
    for (rows, shown, layout) in [
        (
            whole.clone(),
            true,
            "a whole sysfs under the base's mount ID",
        ),
        (
            format!("{whole}{other} {on} 0:40 / /SYS/devices rw - tmpfs tmpfs rw\n"),
            false,
            "a whole sysfs under the base's mount ID, a mount over the entry",
        ),
        (
            format!("{on} {omitted} 0:40 / /SYS rw - tmpfs tmpfs rw\n"),
            false,
            "a mount of another kind under the base's mount ID",
        ),
        (
            format!("{other} {omitted} 0:25 / /SYS rw - sysfs sysfs rw\n"),
            false,
            "a whole sysfs under another mount ID, no record of the base's",
        ),
    ] {
        checked(&live, &rows);
        assert_eq!(
            live.kernel(&entry).is_ok(),
            shown,
            "{layout}, at a place spelled otherwise than the base's name"
        );
    }
    let plain = Host {
        root: PathBuf::from("/"),
        file_nodes: false,
        ..fixture.host.clone()
    };
    let named = fs::canonicalize(&plain.proc).unwrap();
    let named = named
        .to_str()
        .expect("premise: a scratch path of plain text");
    assert!(
        !named.contains([' ', '\\', '\t', '\n']),
        "premise: the table names {named} with no escape"
    );
    let otherwise = format!("{}/PROC", named.strip_suffix("/proc").expect("premise"));
    let held = mount_of(&plain.proc);
    let boot = plain.proc.join("sys/kernel/random/boot_id");
    for (at, read, layout) in [
        (named, Some(BOOT), "at the directory's own name"),
        (otherwise.as_str(), None, "at a place spelled otherwise"),
    ] {
        checked(
            &plain,
            &format!("{held} {} 0:24 / {at} rw - proc proc rw\n", held + 2),
        );
        assert_eq!(
            plain.kernel_text(&boot).as_deref(),
            read,
            "a plain directory, the mount that holds it named as a whole proc {layout}"
        );
    }
}

/// The rule walks an entry from the directory its table first resolved the base to and keeps that name for the
/// table's life, and the read starts at the base as spelled. A verdict answers for the read only where the two are
/// one directory, by mount ID and inode. A base link that names the whole `sysfs` for one call and a directory
/// inside that mount for the next stands on the same mount under both, so the mount's ID ties nothing: the second
/// call on the same table counts its entry as covered, as the same call does on a table read afresh, where the
/// base is no mount's root. The entry exists at both, so the refusal is the rule's and no absent file's. The
/// control makes both calls with the link unchanged. The host has the running host's root and no fixture seam, so
/// each mount ID and each inode is the kernel's.
#[test]
fn a_base_link_that_leaves_the_directory_its_table_walks_from_is_covered() {
    let fixture = Fixture::new(4096);
    let link = fixture.root.join("base");
    let live = Host {
        root: PathBuf::from("/"),
        sys: link.clone(),
        file_nodes: false,
        ..fixture.host.clone()
    };
    let on = mount_of(Path::new("/sys"));
    let running = fs::read_to_string("/proc/thread-self/mountinfo").unwrap();
    let rooted = super::identity::records(&running).flatten().any(|mount| {
        mount.id == on && mount.at == "/sys" && mount.kind == "sysfs" && mount.root == "/"
    });
    assert!(
        rooted,
        "premise: the running host's table names the mount of /sys, {on}, as a whole sysfs at /sys"
    );
    let rows = format!("{on} {} 0:25 / /sys rw - sysfs sysfs rw\n", on + 2);
    let table =
        || super::identity::Mounts::of(&rows, &live).expect("premise: the table's check passes");
    let names = |target: &str| {
        if fs::symlink_metadata(&link).is_ok() {
            fs::remove_file(&link).unwrap();
        }
        symlink(target, &link).unwrap();
    };
    let refused = |shown: io::Result<&Path>| {
        shown.is_err_and(|error| error.kind() != io::ErrorKind::NotFound)
    };
    let (first, kept, moved) = (
        link.join("devices"),
        link.join("kernel/mm"),
        link.join("mm"),
    );
    names("/sys");
    let mounts = table();
    assert!(
        live.shown(&mounts, &first).is_ok(),
        "premise: the first call, the link on the whole sysfs"
    );
    assert!(
        live.shown(&mounts, &kept).is_ok(),
        "control: the second call on the same table, the link unchanged"
    );
    let mounts = table();
    assert!(
        live.shown(&mounts, &first).is_ok(),
        "premise: the first call, the link on the whole sysfs"
    );
    names("/sys/kernel");
    assert!(
        fs::symlink_metadata(&moved).is_ok(),
        "premise: the entry exists below the directory the link now names"
    );
    assert!(
        refused(live.shown(&mounts, &moved)),
        "the second call on the same table, the link on a directory inside the mount"
    );
    assert!(
        refused(live.shown(&table(), &moved)),
        "the same call on a table read afresh"
    );
}

/// The mount-root attribute counts only where the kernel reports it. A `statx` record whose attribute mask lacks
/// the bit gives no mount, whether the bit itself reads set or clear: an unreported attribute is read neither as a
/// root nor as no root, and the rule that asks refuses. A reported bit that is clear gives no mount either, and a
/// reported bit that is set gives the record's mount ID. The mount ID counts only where the kernel reports it as
/// well: a record whose mask lacks the mount ID gives no mount under a reported and set attribute, since the field
/// then holds no ID of the kernel's.
#[test]
fn a_mount_root_attribute_the_kernel_does_not_report_names_no_mount() {
    let root = u64::try_from(libc::STATX_ATTR_MOUNT_ROOT).unwrap();
    let mount_root = |identified: bool, mask: u64, attributes: u64| {
        // SAFETY: `statx` holds integers alone, so the zeroed record is initialized.
        let mut found = unsafe { std::mem::MaybeUninit::<libc::statx>::zeroed().assume_init() };
        if identified {
            found.stx_mask = libc::STATX_MNT_ID;
        }
        found.stx_mnt_id = 41;
        found.stx_attributes_mask = mask;
        found.stx_attributes = attributes;
        super::identity::mount_root(&found)
    };
    for (identified, mask, attributes, mount, layout) in [
        (true, root, root, Some(41), "reported and set"),
        (true, root, 0, None, "reported and clear"),
        (true, 0, root, None, "not reported, the bit set"),
        (true, 0, 0, None, "not reported, the bit clear"),
        (
            true,
            !root,
            u64::MAX,
            None,
            "every other attribute reported, every bit set",
        ),
        (
            false,
            root,
            root,
            None,
            "reported and set, the mount ID not reported",
        ),
    ] {
        assert_eq!(
            mount_root(identified, mask, attributes),
            mount,
            "the mount-root attribute {layout}"
        );
    }
}

/// The path of a listing whose directory moves away, or whose place another directory takes, no longer names the
/// directory that was opened.
#[test]
fn a_listing_s_path_names_the_opened_directory_until_it_moves() {
    let fixture = Fixture::new(4096);
    let listing = fixture.host.sys.join("class/nvme");
    let path = std::ffi::CString::new(listing.as_os_str().as_bytes()).unwrap();
    let opened = Directory::open(libc::AT_FDCWD, &path).unwrap();
    let at_open = opened.status().unwrap();
    assert!(Host::names_opened(&listing, &at_open), "premise");
    let away = fixture.host.sys.join("class/nvme-away");
    fs::rename(&listing, &away).unwrap();
    assert!(!Host::names_opened(&listing, &at_open), "a moved listing");
    fs::create_dir(&listing).unwrap();
    assert!(!Host::names_opened(&listing, &at_open), "another directory");
}

/// The FIFO lets the writer rename the listing after the scan opens the final serial but before it reads the
/// mismatching value.
#[test]
fn a_listing_moved_away_during_its_scan_is_unverifiable() {
    for moved in [false, true] {
        let fixture = Fixture::new(4096);
        let listing = fixture.host.sys.join("class/nvme");
        fs::remove_dir_all(listing.join("nvme0")).unwrap();
        let serial = listing.join("nvme1/serial");
        make_fifo(&serial);
        let away = fixture.host.sys.join("class/nvme-away");
        let unblock = serial.clone();
        let writer = thread::spawn(move || {
            for _ in 0..500 {
                let mut open = OpenOptions::new();
                open.write(true).custom_flags(libc::O_NONBLOCK);
                if let Ok(mut sink) = open.open(&serial) {
                    if moved {
                        fs::rename(&listing, &away).unwrap();
                    }
                    return io::Write::write_all(&mut sink, b"vol0cccccccccccccccc\n").is_ok();
                }
                thread::sleep(Duration::from_millis(10));
            }
            false
        });
        let host = fixture.host.clone();
        let found = within_five_seconds(&unblock, move || {
            host.resolve(&DeviceRequest::ebs("vol-0bbbbbbbbbbbbbbbb"))
        });
        assert!(writer.join().unwrap(), "the scan opened the serial");
        let expected = match moved {
            true => IdentityError::Unverifiable("controllers"),
            false => IdentityError::NotFound,
        };
        assert_eq!(found, Err(expected), "moved: {moved}");
    }
}

/// When mode `0o400` permits listing `class/nvme` but denies entry lookup, `Host::resolve` returns
/// `IdentityError::NotFound` for an empty listing and `IdentityError::Attribute("serial")` for a listed controller.
#[test]
fn a_listing_that_reads_and_denies_a_search_inside_it_answers_by_its_entries() {
    use std::os::unix::fs::PermissionsExt;
    // Root can bypass the directory search permission that the test relies on.
    // SAFETY: `geteuid` has no caller-side preconditions.
    if unsafe { libc::geteuid() } == 0 {
        return;
    }
    let fixture = Fixture::new(4096);
    let listing = fixture.host.sys.join("class/nvme");
    let mode = |bits: u32| fs::set_permissions(&listing, fs::Permissions::from_mode(bits)).unwrap();
    mode(0o400);
    let path = std::ffi::CString::new(listing.as_os_str().as_bytes()).unwrap();
    let opened = Directory::open(libc::AT_FDCWD, &path);
    assert!(opened.is_ok(), "premise: the listing opens");
    let mut names = 0;
    let read = opened.unwrap().rest(&mut vec![0; 4096], |_| names += 1);
    assert!(
        read.is_ok() && names > 0,
        "premise: the listing lists its entries"
    );
    assert!(
        fs::metadata(&listing).is_ok(),
        "premise: the listing's path reads"
    );
    assert_eq!(
        fs::metadata(listing.join("."))
            .map_err(|error| error.kind())
            .err(),
        Some(io::ErrorKind::PermissionDenied),
        "premise: a search inside the listing is denied"
    );
    let found = fixture.host.resolve(&DeviceRequest::ebs(VOLUME));
    mode(0o755);
    assert_eq!(found.err(), Some(IdentityError::Attribute("serial")));
    fs::remove_dir_all(&listing).unwrap();
    fs::create_dir(&listing).unwrap();
    mode(0o400);
    let found = fixture.host.resolve(&DeviceRequest::ebs(VOLUME));
    mode(0o755);
    assert_eq!(found, Err(IdentityError::NotFound), "an empty listing");
}

/// The scan answers a match or not found only behind a read of every entry: an entry that fails to read, behind a
/// controller that holds the serial or behind one that does not, leaves unknown whether another controller holds
/// it, and the scan answers `Unverifiable("controllers")`.
#[test]
fn the_controller_scan_refuses_an_entry_that_fails_to_read_behind_a_good_one() {
    let serial = "vol0123456789abcdef0";
    let (good, other) = (Path::new("/c/nvme1"), Path::new("/c/nvme2"));
    let unreadable = Path::new("/c/nvme3");
    let twin = Path::new("/c/nvme4");
    let identity = |path: &Path| {
        let controller = path.parent()?;
        if controller == unreadable {
            return None;
        }
        Some(
            if controller == good || controller == twin {
                serial
            } else {
                "vol0aaaaaaaaaaaaaaaaa"
            }
            .to_owned(),
        )
    };
    let failed = || Err(io::Error::other("the listing's read failed"));
    let scan =
        |listed: Vec<io::Result<std::path::PathBuf>>| Host::serial_match(listed, serial, identity);
    assert_eq!(
        scan(vec![Ok(good.into()), Ok(other.into())]),
        Ok(good.into()),
        "premise: a whole scan finds the controller"
    );
    assert_eq!(
        scan(vec![Ok(other.into())]),
        Err(IdentityError::NotFound),
        "premise: a whole scan with no match is not found"
    );
    assert_eq!(
        scan(vec![Ok(good.into()), failed()]),
        Err(IdentityError::Unverifiable("controllers")),
        "a failed entry behind the matching controller"
    );
    assert_eq!(
        scan(vec![Ok(other.into()), failed()]),
        Err(IdentityError::Unverifiable("controllers")),
        "a failed entry behind a controller of another serial"
    );
    assert_eq!(
        scan(vec![Ok(unreadable.into()), failed()]),
        Err(IdentityError::Attribute("serial")),
        "an unreadable serial ahead of a failed entry: the first refusal in listing order"
    );
    assert_eq!(
        scan(vec![Ok(good.into()), Ok(unreadable.into())]),
        Err(IdentityError::Attribute("serial")),
        "an unreadable serial behind the matching controller"
    );
    assert_eq!(
        scan(vec![Ok(good.into()), Ok(twin.into()), failed()]),
        Err(IdentityError::Duplicate),
        "a second match ahead of a failed entry: the first refusal in listing order"
    );
}

/// `resolve` returns `Err(IdentityError::Unverifiable("controllers"))` when the controller listing opens and its
/// first read fails. A fresh child runs this case alone, so a host that refuses the filter ends that child.
#[test]
fn a_controller_listing_that_opens_and_whose_read_fails_is_unverifiable() {
    exact_child::run(
        "bind::identity_tests::a_controller_listing_that_opens_and_whose_read_fails_is_unverifiable",
        CHILD_DEADLINE,
        a_listing_read_under_the_filter_is_unverifiable,
    );
}

fn a_listing_read_under_the_filter_is_unverifiable() {
    let fixture = Fixture::new(4096);
    let request = DeviceRequest::ebs(VOLUME);
    assert!(
        fixture.host.resolve(&request).is_ok(),
        "premise: the stock fixture resolves"
    );
    let listing = fixture.host.sys.join("class/nvme");
    let (first, resolved) = thread::scope(|scope| {
        let filtered = scope.spawn(|| {
            super::tool_tests::refuse(libc::SYS_getdents64, libc::EIO);
            let first = fs::read_dir(&listing).map(|mut entries| {
                let first = entries.next().map(|entry| entry.map(|entry| entry.path()));
                first.map(|entry| entry.map_err(|error| error.raw_os_error()))
            });
            (first.ok(), fixture.host.resolve(&request))
        });
        filtered.join().expect("the filtered thread returns")
    });
    assert_eq!(
        first,
        Some(Some(Err(Some(libc::EIO)))),
        "premise: under the filter the listing opens and its first read fails"
    );
    assert_eq!(
        resolved,
        Err(IdentityError::Unverifiable("controllers")),
        "a listing that opens and whose read fails"
    );
}

#[test]
fn a_configfs_mount_point_outside_the_root_makes_the_table_unverifiable() {
    const ROOT: &str = "/dev/nvme0n1p1 / xfs rw 0 0\n";
    const VALID: &str = "configfs /config configfs rw,relatime 0 0\n";
    let unused = Fixture::new(4096);
    assert_ne!(unused.host.root, Path::new("/"), "premise: a fixture root");
    unused.mounts(&format!("{ROOT}{VALID}"));
    assert_eq!(
        unused.host.check_unused("nvme1n1").map(drop),
        Ok(()),
        "premise: the valid mount alone leaves the namespace unused"
    );
    let exported = Fixture::new(4096);
    let namespace = "config/nvmet/subsystems/nqn.2026-12.test:export/namespaces/1";
    exported.file(&format!("{namespace}/device_path"), "/dev/nvme1n1\n");
    exported.file(&format!("{namespace}/enable"), "1\n");
    exported.mounts(&format!("{ROOT}{VALID}"));
    assert_eq!(
        exported.host.check_unused("nvme1n1").map(drop),
        Err(IdentityError::InUse("nvme1n1".into())),
        "the valid mount at /config is scanned"
    );
    for point in ["/../outside", "relative/config", "/mnt\\000/config"] {
        let fixture = Fixture::new(4096);
        let unusable = format!("configfs {point} configfs rw,relatime 0 0\n");
        fixture.mounts(&format!("{ROOT}{VALID}{unusable}"));
        assert_eq!(
            fixture.host.check_unused("nvme1n1").map(drop),
            Err(IdentityError::Unverifiable("mounts")),
            "a configfs mount at {point}"
        );
    }
}

#[test]
fn a_miss_in_the_calling_thread_s_one_whole_view_is_not_found() {
    let fixture = Fixture::new(4096);
    own_thread_status(&fixture);
    fixture.mounts("/dev/nvme0n1p1 / xfs rw 0 0\nsysfs /sys sysfs rw 0 0\n");
    fs::remove_file(fixture.host.proc.join("self/mountinfo")).unwrap();
    assert_eq!(
        (fixture.host)
            .resolve(&DeviceRequest::ebs("vol-0123456789abcdef1"))
            .map(drop),
        Err(IdentityError::NotFound),
        "the thread's own table, a whole sysfs, admits the miss"
    );
}

#[test]
fn a_mount_in_a_process_directory_covers_where_path_lookup_reaches_it() {
    let fixture = Fixture::new(4096);
    let base = concat!(
        "20 1 259:1 / / rw - xfs /dev/nvme0n1p1 rw\n",
        "21 20 0:25 / /sys rw - sysfs sysfs rw\n",
        "22 20 0:24 / /proc rw - proc proc rw\n",
        "23 22 0:24 / /proc rw - proc proc rw\n",
    );
    let check = |rows: &str| {
        fixture.file("proc/thread-self/mountinfo", &format!("{base}{rows}"));
        fixture.host.check_unused("nvme1n1").map(drop)
    };
    assert_eq!(
        check(""),
        Ok(()),
        "premise: two whole procfs mounts at /proc"
    );
    let covered = Err(IdentityError::Unverifiable("processes-covered"));
    for (parent, expected) in [(23, covered.clone()), (22, Ok(()))] {
        let tmpfs = format!("24 {parent} 0:40 / /proc/4242/fd rw - tmpfs tmpfs rw\n");
        assert_eq!(check(&tmpfs), expected, "a tmpfs on procfs {parent}");
    }
    let parent_step = "24 20 0:40 / /x/../proc/4242/fd rw - tmpfs tmpfs rw\n";
    let sibling = "25 20 0:41 / /x rw - tmpfs tmpfs rw\n";
    let escaped = "24 20 0:40 / /x/\\056\\056/proc/4242/fd rw - tmpfs tmpfs rw\n";
    let nul = "24 20 0:40 / /proc/4242\\000/fd rw - tmpfs tmpfs rw\n";
    for rows in [
        parent_step,
        &format!("{parent_step}{sibling}"),
        escaped,
        nul,
    ] {
        assert_eq!(
            check(rows),
            Err(IdentityError::Unverifiable("mounts")),
            "a mount point with a parent step or a NUL: {rows:?}"
        );
    }
    fixture.file(
        "proc/thread-self/mountinfo",
        &format!("{base}24 20 0:41 / /../outside rw - proc proc rw\n"),
    );
    assert_eq!(
        fixture.host.proc_mounts().map_err(|error| error.kind()),
        Err(io::ErrorKind::InvalidData)
    );
}

#[test]
fn mounts_that_share_an_omitted_parent_shadow_each_other() {
    let fixture = Fixture::new(4096);
    fixture.file("sys/kernel/debug/state", "1\n");
    fs::remove_dir_all(fixture.host.sys.join("class/nvme")).unwrap();
    let root = "20 5 259:1 / / rw - xfs /dev/nvme0n1p1 rw\n";
    let read = |rows: [&str; 2]| {
        let [first, second] = rows;
        fixture.file(
            "proc/thread-self/mountinfo",
            &format!("{root}{first}{second}"),
        );
        fixture.host.resolve(&DeviceRequest::ebs(VOLUME))
    };
    let sysfs = "21 5 0:25 / /sys rw - sysfs sysfs rw\n";
    let listing = "22 5 0:40 / /sys/class/nvme rw - tmpfs tmpfs rw\n";
    for rows in [[sysfs, listing], [listing, sysfs]] {
        assert_eq!(
            read(rows),
            Err(IdentityError::NotFound),
            "a listing mount the sysfs on the same omitted parent hides: {rows:?}"
        );
    }
    let apart = "22 6 0:40 / /sys/class/nvme rw - tmpfs tmpfs rw\n";
    for rows in [[sysfs, apart], [apart, sysfs]] {
        assert_eq!(
            read(rows),
            Err(IdentityError::Unverifiable("mounts")),
            "a listing mount on another omitted parent: {rows:?}"
        );
    }
    let state = fixture.host.sys.join("kernel/debug/state");
    let kernel = "22 5 0:41 / /sys/kernel rw - tmpfs tmpfs rw\n";
    let debugfs = "23 5 0:7 / /sys/kernel/debug rw - debugfs debugfs rw\n";
    for rows in [[kernel, debugfs], [debugfs, kernel]] {
        fixture.file(
            "proc/thread-self/mountinfo",
            &format!("{root}{sysfs}{}{}", rows[0], rows[1]),
        );
        assert_eq!(
            fixture.host.kernel_text(&state),
            None,
            "a debugfs the tmpfs at /sys/kernel on the same omitted parent hides: {rows:?}"
        );
    }
}

/// When a thread's root directory lies inside a mount, `mountinfo` omits that containing mount, and its child
/// mounts keep its ID as their parent ID. Path lookup from the thread's root starts in the containing mount, so a
/// mount attached at `/` is hidden from an absolute path the binder reads. A record at `/` whose omitted parent
/// also holds a record at another mount point is hidden, and so is each mount attached below it.
#[test]
fn a_mount_on_the_root_directory_of_an_omitted_mount_is_hidden_with_the_mounts_below_it() {
    let fixture = Fixture::new(4096);
    let seen = concat!(
        "20 5 0:24 / /proc rw - proc proc rw\n",
        "21 5 0:25 / /sys rw - sysfs sysfs rw\n",
        "22 5 0:40 / / rw - tmpfs tmpfs rw\n",
    );
    let check = |rows: &str| {
        fixture.table(&format!("{seen}{rows}"));
        fixture.host.check_unused("nvme1n1").map(drop)
    };
    assert_eq!(
        check("30 5 0:30 / /config rw - configfs configfs rw\n"),
        Ok(()),
        "premise: a whole configfs on the omitted parent is reached"
    );
    assert_eq!(
        check("30 22 0:30 / /config rw - configfs configfs rw\n"),
        Err(IdentityError::Unverifiable("configfs")),
        "the one configfs mount stands on the mount over the root directory"
    );
    fs::remove_dir_all(fixture.host.sys.join("class/nvme")).unwrap();
    fixture.file(
        "proc/thread-self/mountinfo",
        &format!("{seen}23 22 0:25 /devices /sys rw - sysfs sysfs rw\n"),
    );
    assert_eq!(
        fixture.host.resolve(&DeviceRequest::ebs(VOLUME)),
        Err(IdentityError::NotFound),
        "a subtree of sysfs at /sys on the mount over the root directory, beside a whole sysfs"
    );
}

/// A record at `/` that alone names its omitted parent reads the same for the namespace's root mount and for a mount
/// on the root directory of the omitted mount, so the thread's root mount ID decides: the record's own ID reaches
/// the whole sysfs at `/sys`, the omitted parent's ID hides that sysfs, and an unrelated or missing ID leaves the
/// mount table unverifiable.
#[test]
fn a_lone_record_at_the_root_on_an_omitted_parent_is_judged_by_the_thread_s_root_mount() {
    let fixture = Fixture::new(4096);
    fs::remove_dir_all(fixture.host.sys.join("class/nvme")).unwrap();
    fixture.table("22 5 0:40 / / rw - tmpfs tmpfs rw\n23 22 0:25 / /sys rw - sysfs sysfs rw\n");
    let resolve = |root: Option<u64>| {
        fixture.root_mount(root);
        fixture.host.resolve(&DeviceRequest::ebs(VOLUME))
    };
    assert_eq!(
        resolve(Some(22)),
        Err(IdentityError::NotFound),
        "the root mount"
    );
    assert_eq!(
        resolve(Some(5)),
        Err(IdentityError::Unverifiable("controllers")),
        "a mount over the root directory of the omitted mount"
    );
    assert_eq!(
        resolve(Some(7)),
        Err(IdentityError::Unverifiable("mounts")),
        "an unrelated root mount"
    );
    assert_eq!(
        resolve(None),
        Err(IdentityError::Unverifiable("mounts")),
        "no root mount ID"
    );
}

#[test]
fn a_mount_point_spelled_with_an_octal_escape_is_placed_as_its_plain_spelling() {
    let fixture = Fixture::new(4096);
    fs::remove_dir_all(fixture.host.sys.join("class/nvme")).unwrap();
    let root = "20 1 259:1 / / rw - xfs /dev/nvme0n1p1 rw\n";
    for sys in ["/sys", "/\\163ys"] {
        let sysfs = format!("21 20 0:25 / {sys} rw - sysfs sysfs rw\n");
        let listing = "22 20 0:40 / /sys/class/nvme rw - tmpfs tmpfs rw\n";
        for rows in [[sysfs.as_str(), listing], [listing, sysfs.as_str()]] {
            let table = format!("{root}{}{}", rows[0], rows[1]);
            fixture.file("proc/thread-self/mountinfo", &table);
            assert_eq!(
                fixture.host.resolve(&DeviceRequest::ebs(VOLUME)),
                Err(IdentityError::NotFound),
                "a listing mount the sysfs at {sys} hides: {rows:?}"
            );
        }
    }
    for config in ["/config", "/\\143onfig"] {
        let table = format!(
            "{root}21 20 0:25 / /sys rw - sysfs sysfs rw\n\
             22 20 0:30 / /config rw - configfs configfs rw\n\
             23 22 0:40 / {config} rw - tmpfs tmpfs rw\n"
        );
        fixture.table(&table);
        assert_eq!(
            fixture.host.check_unused("nvme1n1").map(drop),
            Err(IdentityError::Unverifiable("configfs")),
            "a tmpfs at {config} over the configfs mount at /config"
        );
    }
}

#[test]
fn a_parent_link_to_a_mount_point_below_the_child_makes_the_table_unreadable() {
    let fixture = Fixture::new(4096);
    fs::remove_dir_all(fixture.host.sys.join("class/nvme")).unwrap();
    let root = "20 1 259:1 / / rw - xfs /dev/nvme0n1p1 rw\n";
    let resolve = |rows: &str| {
        fixture.table(&format!("{root}{rows}"));
        fixture.host.resolve(&DeviceRequest::ebs(VOLUME))
    };
    let inverted =
        "21 22 0:25 / /sys rw - sysfs sysfs rw\n22 20 0:40 / /sys/class/nvme rw - tmpfs tmpfs rw\n";
    assert_eq!(
        resolve(inverted),
        Err(IdentityError::Unverifiable("mounts")),
        "a sysfs at /sys whose parent is a tmpfs at /sys/class/nvme"
    );
    let below =
        "21 20 0:25 / /sys rw - sysfs sysfs rw\n22 21 0:40 / /sys/class/nvme rw - tmpfs tmpfs rw\n";
    assert_eq!(
        resolve(below),
        Err(IdentityError::Unverifiable("controllers")),
        "a tmpfs on the listing below the sysfs"
    );
    let stack = "21 20 0:25 / /sys rw - sysfs sysfs rw\n22 21 0:25 / /sys rw - sysfs sysfs rw\n";
    assert_eq!(
        resolve(stack),
        Err(IdentityError::NotFound),
        "two whole sysfs mounts stacked at /sys"
    );
    let bridged = concat!(
        "21 23 0:25 / /sys rw - sysfs sysfs rw\n",
        "22 20 0:40 / /sys/class/nvme rw - tmpfs tmpfs rw\n",
        "23 22 0:41 / /x\\04 rw - tmpfs tmpfs rw\n",
    );
    assert_eq!(
        resolve(bridged),
        Err(IdentityError::Unverifiable("mounts")),
        "a sysfs at /sys below a tmpfs at /sys/class/nvme through an undecodable point"
    );
    let consistent =
        "21 23 0:25 / /sys rw - sysfs sysfs rw\n23 20 0:41 / /x\\04 rw - tmpfs tmpfs rw\n";
    assert_eq!(
        resolve(consistent),
        Err(IdentityError::Unverifiable("mounts")),
        "a sysfs at /sys on an undecodable point on the root"
    );
}

#[test]
fn the_conventional_configfs_directory_is_scanned_only_where_the_table_lists_no_mount_there() {
    const ROOT: &str = "/dev/nvme0n1p1 / xfs rw 0 0\n";
    const WHOLE: &str = "configfs /config configfs rw,relatime 0 0\n";
    const FOREIGN: &str = "tmpfs /sys/kernel/config tmpfs rw 0 0\n";
    let check = |under: &str, table: &str| {
        let fixture = Fixture::new(4096);
        let namespace = format!("{under}/nvmet/subsystems/nqn.2026-12.test:export/namespaces/1");
        fixture.file(&format!("{namespace}/device_path"), "/dev/nvme1n1\n");
        fixture.file(&format!("{namespace}/enable"), "1\n");
        fixture.mounts(&format!("{ROOT}{table}"));
        fixture.host.check_unused("nvme1n1").map(drop)
    };
    let in_use = Err(IdentityError::InUse("nvme1n1".into()));
    assert_eq!(
        check("sys/kernel/config", &format!("{FOREIGN}{WHOLE}")),
        Ok(()),
        "entries under a foreign mount at the conventional path, beside a whole configfs"
    );
    assert_eq!(
        check("config", &format!("{FOREIGN}{WHOLE}")),
        in_use,
        "the same entries under the whole configfs"
    );
    assert_eq!(
        check("sys/kernel/config", ""),
        in_use,
        "entries at the conventional path with no record there"
    );
    let stacked = "configfs /sys/kernel/config configfs rw 0 0\n".repeat(2);
    assert_eq!(
        check("sys/kernel/config", &stacked),
        in_use,
        "entries under a whole configfs on top of a covered one at the conventional path"
    );
    let raw = |parent: u32| {
        let fixture = Fixture::new(4096);
        let namespace = "sys/kernel/config/nvmet/subsystems/nqn.2026-12.test:export/namespaces/1";
        fixture.file(&format!("{namespace}/device_path"), "/dev/nvme1n1\n");
        fixture.file(&format!("{namespace}/enable"), "1\n");
        let table = format!(
            "20 1 259:1 / / rw - xfs /dev/nvme0n1p1 rw\n21 20 0:25 / /sys rw - sysfs sysfs rw\n\
             22 20 0:40 / / rw - tmpfs tmpfs rw\n23 {parent} 0:41 / /sys/kernel/config rw - tmpfs tmpfs rw\n\
             24 20 0:30 / /config rw - configfs configfs rw\n"
        );
        fixture.table(&table);
        fixture.host.check_unused("nvme1n1").map(drop)
    };
    assert_eq!(
        raw(22),
        in_use,
        "entries at the conventional path under a tmpfs on the mount over the root directory"
    );
    assert_eq!(
        raw(21),
        Ok(()),
        "the same tmpfs on the sysfs, which path lookup reaches"
    );
}

fn aliased(fixture: &mut Fixture, base: &str, alias: &str) {
    symlink(base, fixture.root.join(alias)).unwrap();
    let place = fixture.root.join(alias);
    match base {
        "sys" => fixture.host.sys = place,
        _ => fixture.host.proc = place,
    }
}

#[test]
fn a_sys_base_named_by_a_link_chooses_the_conventional_configfs_directory_as_its_own_path_does() {
    const ROOT: &str = "/dev/nvme0n1p1 / xfs rw 0 0\nsysfs /sys sysfs rw 0 0\n";
    const WHOLE: &str = "configfs /config configfs rw,relatime 0 0\n";
    const FOREIGN: &str = "tmpfs /sys/kernel/config tmpfs rw 0 0\n";
    let check = |linked: bool, under: &str| {
        let mut fixture = Fixture::new(4096);
        if linked {
            aliased(&mut fixture, "sys", "sysalias");
        }
        let namespace = format!("{under}/nvmet/subsystems/nqn.2026-12.test:export/namespaces/1");
        fixture.file(&format!("{namespace}/device_path"), "/dev/nvme1n1\n");
        fixture.file(&format!("{namespace}/enable"), "1\n");
        fixture.mounts(&format!("{ROOT}{FOREIGN}{WHOLE}"));
        fixture.host.check_unused("nvme1n1").map(drop)
    };
    let in_use = Err(IdentityError::InUse("nvme1n1".into()));
    for linked in [false, true] {
        assert_eq!(
            check(linked, "sys/kernel/config"),
            Ok(()),
            "entries under the foreign mount at the conventional path, sys linked: {linked}"
        );
        assert_eq!(
            check(linked, "config"),
            in_use,
            "an export under the whole configfs, sys linked: {linked}"
        );
    }
}

#[test]
fn a_miss_under_a_sys_base_named_by_a_link_is_judged_by_the_mount_at_its_resolved_path() {
    const ROOT: &str = "/dev/nvme0n1p1 / xfs rw 0 0\n";
    let resolve = |linked: bool, sys: &str| {
        let mut fixture = Fixture::new(4096);
        if linked {
            aliased(&mut fixture, "sys", "sysalias");
        }
        fs::remove_dir_all(fixture.root.join("sys/class/nvme")).unwrap();
        fixture.mounts(&format!("{ROOT}{sys}"));
        fixture.host.resolve(&DeviceRequest::ebs(VOLUME))
    };
    for linked in [false, true] {
        assert_eq!(
            resolve(linked, "sysfs /sys sysfs rw 0 0\n"),
            Err(IdentityError::NotFound),
            "a whole sysfs at /sys, sys linked: {linked}"
        );
        assert_eq!(
            resolve(linked, ""),
            Err(IdentityError::Unverifiable("controllers")),
            "no mount at /sys, sys linked: {linked}"
        );
        assert_eq!(
            resolve(linked, "sysfs /sysalias sysfs rw 0 0\n"),
            Err(IdentityError::Unverifiable("controllers")),
            "a whole sysfs recorded at the link's own path, sys linked: {linked}"
        );
    }
}

#[test]
fn a_cover_recorded_at_the_resolved_path_of_a_linked_proc_base_is_seen() {
    const ROOT: &str = "/dev/nvme0n1p1 / xfs rw 0 0\nsysfs /sys sysfs rw 0 0\n";
    let check = |linked: bool, cover: &str| {
        let mut fixture = Fixture::new(4096);
        if linked {
            aliased(&mut fixture, "proc", "procalias");
        }
        fixture.mounts(&format!("{ROOT}{cover}"));
        fixture.host.check_unused("nvme1n1").map(drop)
    };
    for linked in [false, true] {
        assert_eq!(
            check(linked, ""),
            Ok(()),
            "premise: no cover, proc linked: {linked}"
        );
        assert_eq!(
            check(linked, "tmpfs /proc/swaps tmpfs rw 0 0\n"),
            Err(IdentityError::Unverifiable("swaps")),
            "a mount over the swap table, proc linked: {linked}"
        );
        assert_eq!(
            check(linked, "tmpfs /proc/4242/fd tmpfs rw 0 0\n"),
            Err(IdentityError::Unverifiable("processes-covered")),
            "a mount inside a process's directory, proc linked: {linked}"
        );
    }
}

#[test]
fn a_sys_base_whose_link_leaves_the_root_is_refused() {
    let mut fixture = Fixture::new(4096);
    assert_eq!(
        fixture.host.check_unused("nvme1n1").map(drop),
        Ok(()),
        "premise: the same tree with sys inside the root"
    );
    let outside = Fixture::new(4096);
    let link = fixture.root.join("sysout");
    symlink(outside.host.sys.clone(), &link).unwrap();
    fixture.host.sys = link;
    assert_eq!(
        fixture.host.check_unused("nvme1n1").map(drop),
        Err(IdentityError::Unverifiable("dev")),
        "sys links to a tree outside the root"
    );
}

#[test]
fn a_configfs_mount_whose_ancestor_is_renamed_behind_the_table_read_is_not_read_as_no_export() {
    const TABLE: &str = "/dev/nvme0n1p1 / xfs rw 0 0\nsysfs /sys sysfs rw 0 0\n\
        configfs /mnt/config configfs rw 0 0\n";
    let check = |exported: bool, renamed: bool, replaced: bool| {
        let fixture = Fixture::new(4096);
        fixture.mounts(TABLE);
        if exported {
            let namespace = "mnt/config/nvmet/subsystems/nqn.2026-12.test:export/namespaces/1";
            fixture.file(&format!("{namespace}/device_path"), "/dev/nvme1n1\n");
            fixture.file(&format!("{namespace}/enable"), "1\n");
        }
        if renamed {
            fs::rename(fixture.root.join("mnt"), fixture.root.join("moved")).unwrap();
        }
        if replaced {
            fs::create_dir_all(fixture.root.join("mnt/config")).unwrap();
        }
        fixture.host.check_unused("nvme1n1").map(drop)
    };
    assert_eq!(
        check(false, false, false),
        Ok(()),
        "premise: an idle host with its one whole configfs at /mnt/config"
    );
    assert_eq!(
        check(true, false, false),
        Err(IdentityError::InUse("nvme1n1".into())),
        "premise: a live export under that configfs"
    );
    let refused = Err(IdentityError::Unverifiable("configfs"));
    assert_eq!(
        check(true, true, false),
        refused,
        "/mnt renamed after the table read, the listed path absent"
    );
    assert_eq!(
        check(true, true, true),
        refused,
        "/mnt renamed after the table read and an empty directory at the listed path"
    );
}

#[test]
fn a_held_configfs_directory_counts_only_as_the_root_of_its_listed_mount() {
    let fixture = Fixture::new(4096);
    fixture.mounts(
        "/dev/nvme0n1p1 / xfs rw 0 0\nsysfs /sys sysfs rw 0 0\nconfigfs /config configfs rw 0 0\n",
    );
    assert_eq!(
        fixture.host.check_unused("nvme1n1").map(drop),
        Ok(()),
        "premise: the fixture's planted mount ID matches the record"
    );
    let live = Host {
        file_nodes: false,
        ..fixture.host.clone()
    };
    assert_eq!(
        live.check_unused("nvme1n1").map(drop),
        Err(IdentityError::Unverifiable("configfs")),
        "statx reads the planted directory as no mount's root"
    );
    fixture.file("config/.mount-id", "99\n");
    assert_eq!(
        fixture.host.check_unused("nvme1n1").map(drop),
        Err(IdentityError::Unverifiable("configfs")),
        "a held directory of another mount ID"
    );
}

#[test]
fn a_table_case_s_body_outside_a_one_case_child_panics_ahead_of_its_threads() {
    const ID: &str = "bind::identity_tests::a_table_case_s_body_outside_a_one_case_child_panics_ahead_of_its_threads";
    const UNMARKED: &str = "KESTRIKE_IDENTITY_TESTS_UNMARKED";
    const BOUND: Duration = Duration::from_secs(20);
    static OUTLASTED: kept_threads::Kept<()> = kept_threads::Kept::new();
    if std::env::var_os(UNMARKED).is_none() {
        let env = [(UNMARKED, OsStr::new("1"))];
        let child = exact_child::ExactChild::spawn_under("env", &["-u", "EXACT_CHILD"], ID, &env);
        let child = child.expect("the unmarked process starts");
        let outcome = child.finish(std::time::Instant::now() + CHILD_DEADLINE);
        assert!(exact_child::credited(ID, &outcome), "{outcome:?}");
        return;
    }
    exact_child::report(&exact_child::entered(ID));
    let bodies: [(&str, fn()); 2] = [
        (
            "the shared table",
            a_thread_sharing_the_leader_s_table_is_read_through_the_leader,
        ),
        (
            "the kept share",
            a_share_is_kept_only_while_the_thread_uses_the_leader_s_table,
        ),
    ];
    for (named, body) in bodies {
        let (told, ended) = mpsc::channel();
        let worker = thread::spawn(move || {
            refuse_new_threads();
            let refused = std::panic::catch_unwind(body).err();
            let text = refused.and_then(|refused| {
                let text = refused
                    .downcast_ref::<&str>()
                    .map(|text| (*text).to_owned());
                text.or_else(|| refused.downcast_ref::<String>().cloned())
            });
            let _ = told.send(text);
        });
        let text = match ended.recv_timeout(BOUND) {
            Err(mpsc::RecvTimeoutError::Timeout) => {
                OUTLASTED.keep([worker]);
                panic!("{named}: the body stayed past {BOUND:?}");
            }
            // A message means the worker reached its final send; a disconnect means the worker dropped the
            // sole sender.
            told => {
                let ended = worker.join();
                ended.unwrap_or_else(|panic| std::panic::resume_unwind(panic));
                told.unwrap_or_else(|_| panic!("{named}: the worker ended with no report"))
            }
        };
        let refused = text.is_some_and(|text| text.contains("belongs in a one-case child"));
        assert!(refused, "{named}");
    }
}
