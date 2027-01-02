//! Bind and release tests use the drive's state directory as the root, with one directory `owner.<k>` below it
//! for each owner's network function.

use std::fs;
use std::net::Ipv4Addr;
use std::path::{Path, PathBuf};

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
    record_at,
};
use super::kind::DeviceRequest;
use super::lock::OwnerLock;
use super::mappings::Mappings;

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

/// INSIDE-NO-OTHER holds each directory above a state directory to both names of a record. The check of a bind
/// refuses a state directory below an entry at the record's name, and below an entry at the removal's own name,
/// where a removal that ended between its move and its unlink leaves the record. An entry at the record's
/// displaced name is no record and refuses nothing.
///
/// A check that looks at the record's name alone admits a state directory inside one whose record an ended
/// removal set aside.
#[test]
fn a_state_directory_below_a_record_that_an_ended_removal_set_aside_is_refused() {
    let root = Root::new();
    let (mut seen, mut expected) = (Vec::new(), Vec::new());
    for (entry, inside) in [
        ("mappings", true),
        ("mappings.removing", true),
        ("mappings.displaced", false),
    ] {
        let above = root.drive().join(format!("above-{entry}"));
        let state = above.join("state");
        owner_dir(&state).unwrap();
        record_at(above.join(entry), "a record").unwrap();
        let lock = OwnerLock::acquire(&state).unwrap();
        let checked = root.requested((Some(VOLUME), None), &[], |request| {
            super::owners_root::check(&root.fixture.host, &lock, request)
        });
        seen.push((entry, checked.map_err(|refusal| refusal.to_string())));
        expected.push((
            entry,
            match inside {
                true => Err(broken("Inside", &above)),
                false => Ok(()),
            },
        ));
    }
    assert_eq!(
        seen, expected,
        "(the entry of the directory above, the check of a state directory below it)"
    );
}

/// The listing of a root's recorded owners takes each `owner.<k>` that holds a record: an entry at the record's
/// name, or at the removal's own name alone, where a removal that ended between its move and its unlink leaves
/// the record. An `owner.<k>` that holds no entry, and one that holds an entry at the record's displaced name
/// alone, is not listed.
///
/// A listing that looks at the record's name alone passes over the owner whose record an ended removal set aside.
#[test]
fn an_owner_whose_record_an_ended_removal_set_aside_is_listed_among_the_recorded_owners() {
    let root = Root::new();
    let entries = [
        Some("mappings"),
        Some("mappings.removing"),
        None,
        Some("mappings.displaced"),
    ];
    for (owner, entry) in entries.into_iter().enumerate() {
        owner_dir(root.owner(owner)).unwrap();
        if let Some(entry) = entry {
            record_at(root.owner(owner).join(entry), "a record").unwrap();
        }
    }
    let lock = OwnerLock::acquire(&root.drive()).unwrap();
    let listed = super::owners_root::recorded_owners(&lock).map_err(|error| error.to_string());
    assert_eq!(
        listed,
        Ok(vec![0, 1]),
        "the owners whose directory holds a record"
    );
}
