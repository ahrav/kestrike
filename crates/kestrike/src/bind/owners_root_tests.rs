//! Bind and release tests use the drive's state directory as the root, with one directory `owner.<k>` below it
//! for each owner's network function.

use std::fs;
use std::io;
use std::net::Ipv4Addr;
use std::os::unix::fs::symlink;
use std::panic::{AssertUnwindSafe, catch_unwind, panic_any};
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
use super::mappings::{Mappings, MappingsError};
use super::replay_control::{Ahead, ahead_of};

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

/// The volume of [`Root::second`]'s controller, and its address.
const SECOND: &str = "vol-0bbbbbbbbbbbbbbbbb";
const SECOND_BDF: &str = "0000:00:1e.0";

type Devices = (Option<&'static str>, Option<usize>);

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

    fn second(&self) {
        let serial = "vol0bbbbbbbbbbbbbbbbb";
        (self.fixture).controller("nvme2", SECOND_BDF, serial, 4096);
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

    fn rebind(
        &self,
        state_dir: &Path,
        devices: (Option<&str>, Option<usize>),
        others: &[PathBuf],
    ) -> Result<(String, Mappings), BindError> {
        let binder = self.binder(state_dir.to_owned());
        self.requested(devices, others, |request| binder.bind_earlier(request).0)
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
        self.reboot_over(directories);
    }

    fn reboot_over(&self, directories: Vec<PathBuf>) {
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

fn refused<T>(result: Result<T, BindError>) -> String {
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
    let root = Root::bound(0);
    root.second();
    for function in [Some(1), None] {
        let below = root.bind(root.owner(0), (Some(SECOND), function), &[root.drive()]);
        assert_eq!(refused(below), broken("FunctionAlone", &root.owner(0)));
    }
    assert_eq!(root.driver(SECOND_BDF), "nvme");

    let root = Root::new();
    root.second();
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

/// The later bind names no other directory, so nothing tells it of the record below its own. The one that binds
/// again second goes beside a record of the running boot.
#[test]
fn behind_a_reboot_a_record_below_a_later_bind_s_directory_and_the_later_one_each_bind_again() {
    let volumes: (Devices, &str) = ((Some(SECOND), None), SECOND_BDF);
    let interface: (Devices, &str) = ((None, Some(0)), ENI_BDF);
    for ((claimed, at), below_first, named) in [
        (volumes, true, false),
        (volumes, false, false),
        (volumes, true, true),
        (interface, true, false),
        (interface, false, true),
    ] {
        let case = format!("{claimed:?}, the lower one first: {below_first}, named: {named}");
        let root = Root::new();
        root.second();
        let below = root.drive().join("shard7");
        root.bind(below.clone(), claimed, &[]).unwrap();
        root.bind(root.drive(), (Some(VOLUME), None), &[])
            .expect("premise: a bind that names no directory below its own");
        let both = [root.drive(), below.clone()];
        root.reboot_over(both.to_vec());
        let first = root.bind(root.drive().join("shard8"), (None, Some(1)), &[]);
        assert_eq!(
            refused(first),
            broken("Inside", &root.drive()),
            "{case}: a first bind below a record"
        );
        let others: &[PathBuf] = if named { &both } else { &[] };
        let mut order = [
            (below, claimed, at),
            (root.drive(), (Some(VOLUME), None), BDF),
        ];
        if !below_first {
            order.reverse();
        }
        for (directory, devices, bdf) in order {
            let bound = root.rebind(&directory, devices, others);
            let (boot, mappings) =
                bound.unwrap_or_else(|refusal| panic!("{case}, {directory:?}: {refusal}"));
            assert_eq!((boot.as_str(), mappings.boot.as_str()), (BOOT, LATER_BOOT));
            assert_eq!(root.driver(bdf), "vfio-pci", "{case}, {directory:?}");
        }
    }
}

/// A directory whose record names `devices` in the earlier boot, inside one that holds no record yet.
struct Nested {
    root: Root,
    below: PathBuf,
    devices: Devices,
    stale: Vec<u8>,
}

impl Nested {
    fn rebooted(devices: Devices) -> Self {
        let root = Root::new();
        let below = root.drive().join("shard7");
        root.bind(below.clone(), devices, &[]).unwrap();
        root.reboot_over(vec![below.clone()]);
        let stale = fs::read(mappings_path(&below)).unwrap();
        Self {
            root,
            below,
            devices,
            stale,
        }
    }

    /// The bytes of the lower record behind `change`.
    fn changed(&self, change: impl FnOnce(&mut Mappings)) -> Vec<u8> {
        let mut record = Mappings::read(&mappings_path(&self.below)).unwrap();
        change(&mut record);
        let aside = self.root.fixture.root.join("changed");
        record.write(&aside).unwrap();
        fs::read(aside).unwrap()
    }

    /// A record of the running boot that names the lower record's devices at an address of no device.
    fn at_another_address(&self) -> Vec<u8> {
        self.changed(|record| {
            record.boot = LATER_BOOT.to_owned();
            let nvme = record.nvme.iter_mut().map(|nvme| &mut nvme.bdf);
            let eni = record.eni.iter_mut().map(|eni| &mut eni.eni.bdf);
            for bdf in nvme.chain(eni) {
                *bdf = "0000:00:1d.0".to_owned();
            }
        })
    }

    fn record_above(&self, bytes: impl AsRef<[u8]>) {
        record_at(mappings_path(&self.root.drive()), bytes).unwrap();
    }
}

/// The state that a run which ends between its record and its first driver write leaves in `state_dir`.
fn cut_behind_its_record(root: &Root, state_dir: PathBuf, devices: Devices) {
    struct Cut;
    let ahead = ahead_of("secondCapture", || panic_any(Cut));
    let ended = catch_unwind(AssertUnwindSafe(|| root.bind(state_dir, devices, &[])));
    drop(ahead);
    let cut = ended.is_err_and(|payload| payload.is::<Cut>());
    assert!(cut, "premise: the run ends behind its record");
}

/// Two records of one boot that claim one device leave it two owners. No rebind here names the directory above its
/// own, so each refusal rests on the rebind's own read of the record there.
#[test]
fn a_rebind_below_a_record_that_claims_its_device_or_does_not_read_is_refused_and_keeps_its_own() {
    type Above = fn(&Nested) -> Option<Ahead>;
    let rows: [(&str, Above); 8] = [
        (
            "a run of this boot that ended behind its record",
            |nested| {
                cut_behind_its_record(&nested.root, nested.root.drive(), nested.devices);
                None
            },
        ),
        ("a bind of this boot", |nested| {
            let root = &nested.root;
            root.bind(root.drive(), nested.devices, &[])
                .expect("premise: a bind that names no directory below its own");
            None
        }),
        ("a record of the earlier boot", |nested| {
            nested.record_above(&nested.stale);
            None
        }),
        ("a record of another instance", |nested| {
            let other = "i-0fedcba9876543210".to_owned();
            nested.record_above(nested.changed(|record| record.instance = other));
            None
        }),
        (
            "a record of this boot that names another address",
            |nested| {
                nested.record_above(nested.at_another_address());
                None
            },
        ),
        (
            "a record of this boot that names another device at the address",
            |nested| {
                nested.record_above(nested.changed(|record| {
                    record.boot = LATER_BOOT.to_owned();
                    if let Some(nvme) = &mut record.nvme {
                        nvme.volume = SECOND.to_owned();
                        nvme.serial = "vol0bbbbbbbbbbbbbbbbb".to_owned();
                    }
                    if let Some(eni) = &mut record.eni {
                        eni.eni.id = FUNCTIONS[1].id.to_owned();
                    }
                }));
                None
            },
        ),
        ("a record that does not read", |nested| {
            nested.record_above("format=5\n");
            None
        }),
        (
            "a record that names another address and takes its name ahead of the rebind's device lock",
            |nested| {
                let above = mappings_path(&nested.root.drive());
                let bytes = nested.at_another_address();
                Some(ahead_of("deviceLock", move || {
                    record_at(above, bytes).unwrap()
                }))
            },
        ),
    ];
    let mut passed = Vec::new();
    for devices in [(Some(VOLUME), None), (None, Some(0))] {
        for (case, above) in rows {
            let nested = Nested::rebooted(devices);
            let ahead = above(&nested);
            let root = &nested.root;
            let answer = refused(root.rebind(&nested.below, devices, &[]));
            drop(ahead);
            let kept = fs::read(mappings_path(&nested.below)).unwrap() == nested.stale;
            if (&answer, kept) != (&broken("Inside", &root.drive()), true) {
                passed.push(format!(
                    "{case}, {devices:?}: {answer}, its record kept: {kept}"
                ));
            }
        }
    }
    assert!(
        passed.is_empty(),
        "no refusal by the record above: {passed:#?}"
    );
}

/// A name can lead to no directory, or elsewhere, when the bind begins, and below the bind's own directory by the
/// time that the bind reads the record there.
#[test]
fn a_first_bind_holds_the_directory_that_it_consults_to_the_rule_whatever_its_name_led_to_before() {
    type Arranged = fn(&Root, &Path, &Path) -> Option<Ahead>;
    type Answer = fn(&Path) -> String;
    let above: Answer = |named| broken("Above", named);
    let no_directory: Answer = |_| "Mappings(Format(\"state directory\"))".to_owned();
    let absent: Answer = |_| {
        let error = io::Error::from_raw_os_error(libc::ENOENT);
        BindError::Mappings(MappingsError::Io(error)).to_string()
    };
    let bound: Answer = |_| "bound".to_owned();
    let rows: [(&str, Arranged, Answer); 7] = [
        (
            "the directory below",
            |_, below, named| {
                symlink(below, named).unwrap();
                None
            },
            above,
        ),
        (
            "no entry, then the directory below",
            |_, below, named| {
                let (below, named) = (below.to_owned(), named.to_owned());
                Some(ahead_of("consultRecords", move || {
                    symlink(below, named).unwrap()
                }))
            },
            above,
        ),
        (
            "another directory, then the one below",
            |root, below, named| {
                let beside = root.fixture.root.join("beside");
                owner_dir(&beside).unwrap();
                symlink(beside, named).unwrap();
                let (below, named) = (below.to_owned(), named.to_owned());
                Some(ahead_of("consultRecords", move || {
                    fs::remove_file(&named).unwrap();
                    symlink(below, named).unwrap();
                }))
            },
            above,
        ),
        (
            "a directory two levels below",
            |_, below, named| {
                let deeper = below.join("owner.0");
                owner_dir(&deeper).unwrap();
                symlink(deeper, named).unwrap();
                None
            },
            above,
        ),
        (
            "a regular file below",
            |root, _, named| {
                let file = root.drive().join("notes");
                fs::write(&file, "").unwrap();
                symlink(file, named).unwrap();
                None
            },
            no_directory,
        ),
        ("no entry", |_, _, _| None, absent),
        (
            "the bind's own directory, by a link inside it",
            |root, _, named| {
                let own = root.drive().join("own");
                symlink(root.drive(), &own).unwrap();
                symlink(own, named).unwrap();
                None
            },
            bound,
        ),
    ];
    let mut seen = Vec::new();
    let mut expected = Vec::new();
    for (case, arranged, answer) in rows {
        let root = Root::new();
        let below = root.drive().join("shard7");
        root.bind(below.clone(), (None, Some(0)), &[]).unwrap();
        let named = root.fixture.root.join("named");
        let ahead = arranged(&root, &below, &named);
        let first = root.bind(
            root.drive(),
            (Some(VOLUME), None),
            std::slice::from_ref(&named),
        );
        drop(ahead);
        let bound = first.is_ok();
        seen.push((
            case,
            refused(first),
            mappings_path(&root.drive()).exists() == bound,
        ));
        expected.push((case, answer(&named), true));
    }
    assert_eq!(
        seen, expected,
        "(the name's directory, the answer, a record of a bind alone)"
    );
}

#[test]
fn a_first_bind_above_a_directory_that_its_command_names_is_refused_but_above_an_owner_s() {
    let root = Root::new();
    let below = root.drive().join("shard7");
    root.bind(below.clone(), (None, Some(0)), &[]).unwrap();
    owner_dir(root.owner(0)).unwrap();
    let link = root.fixture.root.join("shard7-by-a-link");
    std::os::unix::fs::symlink(&below, &link).unwrap();
    for named in [&below, &link] {
        let later = root.bind(
            root.drive(),
            (Some(VOLUME), None),
            &[root.owner(0), named.clone()],
        );
        assert_eq!(refused(later), broken("Above", named), "{named:?}");
        assert!(!mappings_path(&root.drive()).exists());
        assert_eq!(root.driver(BDF), "nvme");
    }
    let own = [root.drive(), root.owner(0)];
    root.bind(root.drive(), (Some(VOLUME), None), &own)
        .expect("its own directory and an owner's of its drive");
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
