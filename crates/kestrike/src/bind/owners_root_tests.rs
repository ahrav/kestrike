//! Bind and release tests use the drive's state directory as the root, with one directory `owner.<k>` below it
//! for each owner's network function.

use std::fs;
use std::io;
use std::net::Ipv4Addr;
use std::path::{Path, PathBuf};

use super::behind_open::STAND_IN_READ;
use super::binder::{
    BindError, BindRequest, Binder, EniRequest, OtherRecord, Released, mappings_path,
};
use super::binder_tests::{
    ALLOWLISTED, LATER_BOOT, SECONDARY_BDF, new_binder, observed, put_back, with_secondary,
};
use super::boot_mark::{BOOT_MARK_NAME, BootMarkRefusal};
use super::fake_links::{Address, Link, address_listing, addressed};
use super::fixture::{
    BDF, BOOT, ENI, ENI_BDF, FakeKernel, FakeMetadata, Fixture, VOLUME, neighbor_entry, owner_dir,
    record_at, temp_base,
};
use super::held_directory::{HeldDirectory, MOUNTED, UNPLACED, UNREPORTED};
use super::kind::DeviceRequest;
use super::lock::OwnerLock;
use super::mappings::{MAPPINGS_NAME, Mappings};
use super::owners_root::{own_directory, recorded_owners};

struct Function {
    id: &'static str,
    bdf: &'static str,
    netdev: &'static str,
}

const FUNCTIONS: [Function; 4] = [
    Function {
        id: ENI,
        bdf: ENI_BDF,
        netdev: "ens6",
    },
    Function {
        id: "eni-0bbbbbbbbbbbbbbbb",
        bdf: SECONDARY_BDF,
        netdev: "ens7",
    },
    Function {
        id: "eni-0cccccccccccccccc",
        bdf: "0000:00:08.0",
        netdev: "ens8",
    },
    Function {
        id: "eni-0dddddddddddddddd",
        bdf: "0000:00:09.0",
        netdev: "ens9",
    },
];

/// The MAC, device number and address of the last two entries of [`FUNCTIONS`].
const ADDED: [(&str, u32, &str); 2] = [
    ("0a:88:88:88:88:88", 8, "10.0.1.8"),
    ("0a:99:99:99:99:99", 9, "10.0.1.10"),
];

const PEER: [Ipv4Addr; 1] = [Ipv4Addr::new(10, 0, 1, 9)];

struct Root {
    fixture: Fixture,
    metadata: FakeMetadata,
}

impl Root {
    fn new() -> Self {
        let (fixture, metadata) = with_secondary();
        for (function, (mac, number, address)) in FUNCTIONS[2..].iter().zip(ADDED) {
            fixture.netdev(function.netdev, function.bdf, mac, 0x1003);
            let base = "network/interfaces/macs/";
            let mut paths = metadata.0.lock().unwrap();
            let listing = paths[base].clone();
            paths.insert(base.to_owned(), format!("{listing}{mac}/\n"));
            for (field, value) in [
                ("interface-id", function.id.to_owned()),
                ("device-number", number.to_string()),
                ("network-card", "0".to_owned()),
                ("local-ipv4s", address.to_owned()),
                ("subnet-id", "subnet-0123".to_owned()),
                ("subnet-ipv4-cidr-block", "10.0.1.0/24".to_owned()),
            ] {
                paths.insert(format!("{base}{mac}/{field}"), value);
            }
        }
        let root = Self { fixture, metadata };
        root.neighbors();
        root
    }

    fn neighbors(&self) {
        for Function { netdev, .. } in &FUNCTIONS[1..] {
            for (address, mac) in [
                ("10.0.1.9", "0a:00:00:00:01:09"),
                ("10.0.1.1", "0a:00:00:00:01:01"),
            ] {
                let entry = neighbor_entry(address, Some(mac), "REACHABLE");
                self.fixture.neighbor(netdev, &entry);
            }
        }
    }

    fn drive(&self) -> PathBuf {
        self.fixture.state_dir()
    }

    fn owner(&self, index: usize) -> PathBuf {
        self.drive().join(format!("owner.{index}"))
    }

    fn binder(&self, state_dir: PathBuf) -> Binder<FakeKernel> {
        let binder = Binder {
            state_dir,
            ..new_binder(&self.fixture)
        };
        for (function, (mac, number, address)) in FUNCTIONS[2..].iter().zip(ADDED) {
            let link = Link::ether(number, function.netdev, mac);
            let held = Address::inet(address, 24, function.netdev).broadcast("10.0.1.255");
            binder.kernel.outputs.borrow_mut().insert(
                address_listing(function.netdev),
                Some(addressed(&link, &[held])),
            );
        }
        binder
    }

    fn requested<T>(
        &self,
        (volume, function): (Option<&str>, Option<usize>),
        others: &[PathBuf],
        run: impl FnOnce(&BindRequest<'_>) -> T,
    ) -> T {
        let manifest = Fixture::manifest_of(&self.fixture.host);
        run(&BindRequest {
            device: volume.map(DeviceRequest::ebs),
            eni: function.map(|index| EniRequest {
                id: FUNCTIONS[index].id,
                peers: &PEER,
                metadata: &self.metadata,
            }),
            posture: ALLOWLISTED,
            wc: &manifest,
            others,
        })
    }

    fn bind(
        &self,
        state_dir: PathBuf,
        devices: (Option<&str>, Option<usize>),
        others: &[PathBuf],
    ) -> Result<Mappings, BindError> {
        if !state_dir.exists() {
            owner_dir(&state_dir).unwrap();
        }
        let binder = self.binder(state_dir);
        self.requested(devices, others, |request| binder.bind(request))
    }

    fn release(&self, state_dir: PathBuf, others: &[PathBuf]) -> Result<Released, BindError> {
        self.binder(state_dir).release_kept(others).0
    }

    fn bound(owners: usize) -> Self {
        let root = Self::new();
        root.bind(root.drive(), (Some(VOLUME), None), &[]).unwrap();
        for index in 0..owners {
            let mut standing = vec![root.drive()];
            standing.extend((0..index).map(|below| root.owner(below)));
            root.bind(root.owner(index), (None, Some(index)), &standing)
                .unwrap();
        }
        root
    }

    fn reboot(&self, owners: usize) {
        let mut directories = vec![self.drive()];
        directories.extend((0..owners).map(|index| self.owner(index)));
        for directory in directories {
            let record = fs::read(mappings_path(&directory)).unwrap();
            self.release(directory.clone(), &[]).unwrap();
            put_back(&self.binder(directory), &record);
        }
        let boot = format!("{LATER_BOOT}\n");
        self.fixture.file("proc/sys/kernel/random/boot_id", &boot);
    }

    fn driver(&self, bdf: &str) -> String {
        observed(&self.fixture, bdf)
            .0
            .unwrap_or_else(|| "none".to_owned())
    }

    fn record(&self, directory: PathBuf) -> (Option<String>, Option<String>) {
        let record = Mappings::read(&mappings_path(&directory)).unwrap();
        (
            record.nvme.map(|nvme| nvme.bdf),
            record.eni.map(|eni| eni.eni.id),
        )
    }
}

fn refused(result: Result<Mappings, BindError>) -> String {
    result.map_or_else(|refusal| refusal.to_string(), |_| "bound".to_owned())
}

fn broken(rule: &str, state_dir: &Path) -> String {
    format!("Root({rule}) {{ state_dir: {state_dir:?} }}")
}

#[test]
fn a_drive_and_four_functions_bind_in_five_directories_of_one_root() {
    let root = Root::bound(4);
    assert_eq!(root.record(root.drive()), (Some(BDF.to_owned()), None));
    assert_eq!(root.driver(BDF), "vfio-pci");
    for (index, function) in FUNCTIONS.iter().enumerate() {
        let recorded = (None, Some(function.id.to_owned()));
        assert_eq!(root.record(root.owner(index)), recorded);
        assert_eq!(root.driver(function.bdf), "vfio-pci");
    }
}

#[test]
fn a_release_of_one_owner_s_function_leaves_the_drive_and_the_other_owners_bound() {
    let root = Root::bound(3);
    let others = [root.drive(), root.owner(0), root.owner(2)];
    let released = root.release(root.owner(1), &others).unwrap();
    assert_eq!(released, Released::Restored);
    assert_eq!(root.driver(SECONDARY_BDF), "ena");
    assert!(!mappings_path(&root.owner(1)).exists());
    for (directory, bdf) in [
        (root.drive(), BDF),
        (root.owner(0), ENI_BDF),
        (root.owner(2), FUNCTIONS[2].bdf),
    ] {
        assert!(mappings_path(&directory).exists(), "{directory:?}");
        assert_eq!(root.driver(bdf), "vfio-pci");
    }
    root.bind(root.owner(1), (None, Some(1)), &others).unwrap();
    assert_eq!(root.driver(SECONDARY_BDF), "vfio-pci");
}

#[test]
fn a_mark_of_the_boot_in_one_owner_s_directory_bars_that_directory_alone() {
    let root = Root::bound(2);
    let mark = root.owner(1).join(BOOT_MARK_NAME);
    fs::write(&mark, BOOT).unwrap();
    let writes = |binder: &Binder<FakeKernel>| binder.kernel.writes.borrow().len();
    let held = root.binder(root.owner(1));
    assert!(matches!(held.release(&[]), Err(BindError::Marked(_))));
    assert_eq!(writes(&held), 0);
    assert_eq!(root.driver(SECONDARY_BDF), "vfio-pci");
    let rest = [root.drive(), root.owner(1)];
    root.release(root.owner(0), &rest).unwrap();
    root.release(root.drive(), &rest[1..]).unwrap();
    assert_eq!(root.driver(ENI_BDF), "ena");
    assert_eq!(root.driver(BDF), "nvme");
    assert!(mark.exists());
}

#[test]
fn behind_a_reboot_each_directory_of_the_root_binds_again_over_its_own_record() {
    let root = Root::bound(2);
    root.reboot(2);
    for (directory, devices, bdf) in [
        (root.drive(), (Some(VOLUME), None), BDF),
        (root.owner(0), (None, Some(0)), ENI_BDF),
        (root.owner(1), (None, Some(1)), SECONDARY_BDF),
    ] {
        let binder = root.binder(directory.clone());
        let others = [root.drive(), root.owner(0), root.owner(1)];
        let (bound, ..) = root.requested(devices, &others, |request| binder.bind_earlier(request));
        let (boot, mappings) = bound.unwrap();
        assert_eq!((boot.as_str(), mappings.boot.as_str()), (BOOT, LATER_BOOT));
        assert_eq!(root.driver(bdf), "vfio-pci", "{directory:?}");
    }
}

/// The command names no other state directory, so the refusal rests on the bind's own read of the root.
#[test]
fn one_eni_in_two_owners_directories_of_a_root_refuses_and_names_the_first() {
    let root = Root::bound(1);
    let bind = || root.bind(root.owner(1), (None, Some(0)), &[]);
    let named = |record: OtherRecord| {
        let refusal = bind().unwrap_err();
        let expected = (ENI_BDF.to_owned(), root.owner(0), record);
        match refusal {
            BindError::OtherOwner {
                bdf,
                state_dir,
                record,
            } => assert_eq!((bdf, state_dir, record), expected),
            other => panic!("{other}"),
        }
        assert!(!mappings_path(&root.owner(1)).exists());
    };
    named(OtherRecord::Running);
    root.reboot(1);
    named(OtherRecord::Named {
        boot: BOOT.to_owned(),
        at: ENI_BDF.to_owned(),
    });
    assert_eq!(root.driver(ENI_BDF), "ena");
}

#[test]
fn a_drive_s_record_beside_owners_names_the_controller_alone() {
    let root = Root::new();
    root.bind(root.drive(), (Some(VOLUME), Some(0)), &[])
        .unwrap();
    let below = root.bind(root.owner(0), (None, Some(1)), &[root.drive()]);
    assert_eq!(refused(below), broken("DriveAlone", &root.drive()));
    assert_eq!(root.driver(SECONDARY_BDF), "ena");

    let root = Root::bound(1);
    root.release(root.drive(), &[]).unwrap();
    for volume in [Some(VOLUME), None] {
        let above = root.bind(root.drive(), (volume, Some(1)), &[root.owner(0)]);
        assert_eq!(refused(above), broken("DriveAlone", &root.drive()));
    }
    assert_eq!(root.driver(BDF), "nvme");
    root.bind(root.drive(), (Some(VOLUME), None), &[root.owner(0)])
        .unwrap();
}

#[test]
fn an_owner_s_directory_below_a_drive_s_record_names_one_function_alone() {
    const SECOND: &str = "vol-0bbbbbbbbbbbbbbbbb";
    let second = |root: &Root| {
        let serial = "vol0bbbbbbbbbbbbbbbbb";
        (root.fixture).controller("nvme2", "0000:00:1e.0", serial, 4096);
    };
    let root = Root::bound(0);
    second(&root);
    for function in [Some(1), None] {
        let below = root.bind(root.owner(0), (Some(SECOND), function), &[root.drive()]);
        assert_eq!(refused(below), broken("FunctionAlone", &root.owner(0)));
    }
    assert_eq!(root.driver("0000:00:1e.0"), "nvme");

    let root = Root::new();
    second(&root);
    root.bind(root.owner(0), (Some(SECOND), Some(1)), &[])
        .expect("a parent with no record leaves `owner.0` one owner's own directory");
    let above = root.bind(root.drive(), (Some(VOLUME), None), &[]);
    assert_eq!(refused(above), broken("FunctionAlone", &root.owner(0)));
}

#[test]
fn a_state_directory_inside_another_record_s_directory_is_refused() {
    let root = Root::bound(1);
    for (state_dir, above) in [
        (root.drive().join("spare"), root.drive()),
        (root.drive().join("owner.8"), root.drive()),
        (root.drive().join("owner.01"), root.drive()),
        (root.owner(0).join("owner.0"), root.owner(0)),
    ] {
        let inside = root.bind(state_dir.clone(), (None, Some(1)), &[]);
        assert_eq!(refused(inside), broken("Inside", &above), "{state_dir:?}");
        assert!(!mappings_path(&state_dir).exists());
    }
    assert_eq!(root.driver(SECONDARY_BDF), "ena");
}

#[test]
fn a_record_of_the_root_that_does_not_read_refuses_the_bind() {
    let root = Root::bound(1);
    owner_dir(root.owner(2)).unwrap();
    record_at(mappings_path(&root.owner(2)), "format=5\n").unwrap();
    let beside = root.bind(root.owner(1), (None, Some(1)), &[]);
    assert!(matches!(beside, Err(BindError::Mappings(_))), "{beside:?}");
    assert_eq!(root.driver(SECONDARY_BDF), "ena");
}

/// The mark stands in the drive's directory alone: the process of a root's owners lays no other.
#[test]
fn a_mark_in_the_drive_s_directory_bars_each_bind_and_release_below_it_and_leaves_each_record_as_it_stood()
 {
    let root = Root::bound(1);
    let mark = root.drive().join(BOOT_MARK_NAME);
    let served = mappings_path(&root.owner(0));
    let record = fs::read(&served).unwrap();
    let (above, both) = ([root.drive()], [root.drive(), root.owner(0)]);
    let next = || root.bind(root.owner(1), (None, Some(1)), &both);
    let barred = |standing: &str| {
        let binder = root.binder(root.owner(0));
        let over = |request: &BindRequest<'_>| binder.bind_earlier(request).0;
        let refusals = [
            next().err(),
            root.requested((None, Some(1)), &above, over).err(),
            root.release(root.owner(0), &above).err(),
        ];
        let marked = |refusal: &Option<BindError>| {
            let Some(BindError::Marked(BootMarkRefusal::Above(above, _))) = refusal else {
                return false;
            };
            *above == root.drive()
        };
        assert!(
            refusals.iter().all(marked),
            "{standing} refuses a bind, a bind over an earlier boot's record and a release, and each refusal \
             names the drive's directory: {refusals:?}"
        );
        assert_eq!(
            (fs::read(&served).unwrap(), root.driver(ENI_BDF)),
            (record.clone(), "vfio-pci".to_owned()),
            "{standing}: the record names the function that was served"
        );
        assert_eq!(
            (
                mappings_path(&root.owner(1)).exists(),
                root.driver(SECONDARY_BDF)
            ),
            (false, "ena".to_owned()),
            "{standing}: no other function is recorded"
        );
    };
    fs::write(&mark, BOOT).unwrap();
    barred("a mark of the running boot");
    let (drive, gone) = (mappings_path(&root.drive()), root.drive().join("gone"));
    fs::rename(&drive, &gone).unwrap();
    barred("a mark of the running boot beside no record of the drive");
    fs::rename(&gone, &drive).unwrap();
    fs::write(&mark, "no boot's id").unwrap();
    barred("a mark that holds no boot's id");
    fs::remove_file(&mark).unwrap();
    fs::create_dir(&mark).unwrap();
    barred("a mark that does not read");
    fs::remove_dir(&mark).unwrap();
    let aside = root.drive().join(format!("{BOOT_MARK_NAME}.7.aside"));
    fs::write(&aside, BOOT).unwrap();
    barred("a mark that a removal set aside");
    fs::remove_file(&aside).unwrap();

    fs::write(&mark, LATER_BOOT).unwrap();
    next().expect("a mark of another boot bars no bind");
    root.release(root.owner(0), &[root.drive(), root.owner(1)])
        .expect("a mark of another boot bars no release");
    assert!(mark.exists(), "neither removes the drive's mark");
}

/// OWN-DIRECTORY: the opener holds the directory at an owner's name to the root's mount. Asked below the host's root
/// for `proc`, a mount point of its own on the hosts that run the cases, it refuses with both mount IDs, by the
/// kernel's own answer and with nothing scripted. A directory of the root's mount opens, and one whose mount ID the
/// kernel does not report is refused. Rejects an opener that compares no mount, and one that takes a directory
/// whose mount it could not read.
#[test]
fn the_opener_of_an_owner_s_directory_refuses_a_directory_of_another_mount_than_the_root_s() {
    let root = HeldDirectory::open(Path::new("/")).unwrap();
    let proc = HeldDirectory::open(Path::new("/proc")).unwrap();
    let (above, below) = (root.place().unwrap().mount, proc.place().unwrap().mount);
    assert_ne!(above, below, "premise: `/proc` is a mount point of its own");
    let mounted = own_directory(&root, Path::new("/proc"));
    let mounted = mounted
        .map(drop)
        .map_err(|error| (error.kind(), error.to_string()));
    let other = format!(
        "a directory of another mount (mount ID {below}) than the root's (mount ID {above}) stands at its name"
    );
    assert_eq!(mounted, Err((io::ErrorKind::InvalidData, other)));

    let dir = crate::scratch::own_dir(&temp_base(), "own-directory-mount", 0o700);
    let own = dir.join("owner.0");
    fs::create_dir(&own).unwrap();
    let root = HeldDirectory::open(&dir).unwrap();
    let same = own_directory(&root, &own)
        .map(drop)
        .map_err(|error| error.kind());
    UNREPORTED.set(libc::STATX_MNT_ID);
    let unread = own_directory(&root, &own);
    UNREPORTED.set(0);
    let unread = unread
        .map(drop)
        .map_err(|error| (error.kind(), error.to_string()));
    fs::remove_dir_all(&dir).unwrap();
    assert_eq!(same, Ok(()), "a directory of the root's mount");
    let refused = unread.expect_err("a directory whose mount ID the kernel does not report");
    assert_eq!(refused.0, io::ErrorKind::Unsupported, "{refused:?}");
    let words = "its mount cannot be compared with the root's: ";
    assert!(refused.1.starts_with(words), "{refused:?}");
}

/// OWN-DIRECTORY: the list of the owners that hold a record skips a name that is absent at the lookup and no
/// other. The read of the two mounts that fails behind the open of `owner.0` with `ENOENT`, which `statx` can
/// answer on a held descriptor, is a named error and leaves no shorter list; where it fails with `EAGAIN` the
/// error is no `WouldBlock`, which a caller reads as a held lock. Rejects a list that takes every `NotFound` for an
/// absent owner, and an opener that hands on the kind of a read behind its open as a lookup's or a lock's.
#[test]
fn the_list_of_recorded_owners_names_a_read_that_fails_behind_an_owner_s_open() {
    let dir = crate::scratch::own_dir(&temp_base(), "recorded-owners", 0o700);
    fs::create_dir(dir.join("owner.0")).unwrap();
    fs::write(dir.join("owner.0").join(MAPPINGS_NAME), b"").unwrap();
    let root = OwnerLock::acquire(&dir);
    let listed = |errno: Option<i32>| {
        let root = root.as_ref().ok()?;
        UNPLACED.set(errno.map(|errno| (true, errno)));
        let listed = recorded_owners(root);
        let unspent = UNPLACED.take().is_some();
        Some((
            listed.map_err(|error| (error.kind(), error.to_string())),
            unspent,
        ))
    };
    let plain = listed(None);
    let unread = listed(Some(libc::ENOENT));
    let busy = listed(Some(libc::EAGAIN));
    let locked = root.map(drop).map_err(|error| error.to_string());
    fs::remove_dir_all(&dir).unwrap();
    assert_eq!(locked, Ok(()), "premise: the root's lock");
    let absent = "owner.0 holds a record, and the seven names behind it are absent";
    assert_eq!(plain, Some((Ok(vec![0]), false)), "{absent}");
    let (unread, unspent) = unread.expect("the root's lock");
    let unread =
        unread.expect_err("a read that fails behind the open of owner.0 is no absent name");
    assert_eq!(
        (unread.0, unspent),
        (io::ErrorKind::Other, false),
        "{unread:?}"
    );
    let behind = "/owner.0: its mount cannot be compared with the root's: statx of owner.0 behind its open: ";
    assert!(unread.1.contains(behind), "{unread:?}");
    let (busy, unspent) = busy.expect("the root's lock");
    let busy = busy.expect_err("a read that would block behind the open of owner.0");
    assert_eq!((busy.0, unspent), (io::ErrorKind::Other, false), "{busy:?}");
    let compared = "/owner.0: its mount cannot be compared with the root's: ";
    assert!(busy.1.contains(compared), "{busy:?}");
}

/// OWN-DIRECTORY: the binder's look at the owners below a state directory takes each `owner.<k>` through the
/// checked opener. The directory at `owner.2` shows no record, as the empty view of a mount over a recorded
/// owner's directory does: where it reads another mount than the state directory's the placement is refused, and
/// where it reads the state directory's own mount the placement passes. Rejects a look that reads each owner's
/// record by its path and takes the lack of one under a mount for an owner that records nothing.
#[test]
fn the_binder_s_look_refuses_a_placement_over_an_owner_s_directory_of_another_mount() {
    let dir = crate::scratch::own_dir(&temp_base(), "placement-mount", 0o700);
    fs::create_dir(dir.join("owner.2")).unwrap();
    let root = Root::new();
    let lock = OwnerLock::acquire(&dir);
    let placed = |mounted: bool| {
        let lock = lock.as_ref().ok()?;
        STAND_IN_READ.set(Some(Box::new(move |read, opened| {
            if mounted && read == "statx" && opened.to_string() == "owner.2" {
                MOUNTED.set(Some((7, 3)));
            }
            None
        })));
        let placed = root.requested((Some(VOLUME), None), &[], |asked| {
            super::owners_root::check(&root.fixture.host, lock, asked)
        });
        STAND_IN_READ.set(None);
        let unspent = MOUNTED.take().is_some();
        Some((placed.map_err(|error| format!("{error:?}")), unspent))
    };
    let (plain, covered) = (placed(false), placed(true));
    let locked = lock.map(drop).map_err(|error| error.to_string());
    fs::remove_dir_all(&dir).unwrap();
    assert_eq!(locked, Ok(()), "premise: the state directory's lock");
    assert_eq!(
        plain,
        Some((Ok(()), false)),
        "an empty directory of the state directory's mount"
    );
    let (covered, unspent) = covered.expect("the state directory's lock");
    let refused = covered.expect_err("an owner's directory of another mount");
    let words =
        "a directory of another mount (mount ID 7) than the root's (mount ID 3) stands at its name";
    assert!(refused.contains(words) && !unspent, "{refused}");
}
