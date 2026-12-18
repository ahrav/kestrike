//! These tests exercise bind and release against a mappings record after an attachment changes within one
//! host boot.
//!
//! A mappings record identifies the controller by PCI address.

use std::collections::BTreeMap;
use std::fs;
use std::path::PathBuf;

use super::binder::{BindError, BindRequest, Binder, mappings_path};
use super::binder_tests::{ALLOWLISTED, bind_eni};
use super::fixture::{BDF, ENI_BDF, FakeKernel, FakeMetadata, Fixture, VOLUME, group_of};
use super::kind::DeviceRequest;
use super::mappings::Mappings;

const V1: &str = VOLUME;
const V2: &str = "vol-0fedcba9876543210";
const X: &str = BDF;
const Y: &str = "0000:00:1e.0";
const Z: &str = "0000:00:1d.0";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Owner {
    A,
    B,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Op {
    Bind(Owner),
    Release(Owner),
}

const OPS: [Op; 4] = [
    Op::Bind(Owner::A),
    Op::Release(Owner::A),
    Op::Bind(Owner::B),
    Op::Release(Owner::B),
];

#[derive(Debug, Clone, PartialEq, Eq)]
struct Outcome {
    answer: String,
    writes: Vec<(String, String)>,
}

impl Outcome {
    fn refused(&self, answer: &str) -> bool {
        self.answer == answer && self.writes.is_empty()
    }
}

struct World {
    fixture: Fixture,
    /// The attached volume's controller name, by address.
    at: BTreeMap<&'static str, String>,
    next: u32,
}

impl World {
    /// Owner A's volume [`V1`] stands at [`X`] on `nvme`, as [`Fixture::new`] lays it out.
    fn new() -> Self {
        let fixture = Fixture::new(4096);
        fs::create_dir_all(fixture.root.join("owner-b")).unwrap();
        Self {
            fixture,
            at: BTreeMap::from([(X, "nvme1".to_owned())]),
            next: 2,
        }
    }

    fn dir(&self, owner: Owner) -> PathBuf {
        match owner {
            Owner::A => self.fixture.state_dir(),
            Owner::B => self.fixture.root.join("owner-b"),
        }
    }

    fn tool(&self, owner: Owner) -> Binder<FakeKernel> {
        Binder {
            host: self.fixture.host.clone(),
            kernel: FakeKernel::new(&self.fixture.host),
            state_dir: self.dir(owner),
        }
    }

    /// The controller of `volume` appears at `bdf` on `nvme` under the next controller name.
    fn attach(&mut self, volume: &str, bdf: &'static str) {
        let name = format!("nvme{}", self.next);
        self.next += 1;
        self.fixture
            .controller(&name, bdf, &volume.replacen('-', "", 1), 4096);
        self.at.insert(bdf, name);
    }

    fn group_node(&self, bdf: &str) -> PathBuf {
        let group = format!("noiommu-{}", group_of(bdf));
        self.fixture.host.dev.join("vfio").join(group)
    }

    /// The function at `bdf` leaves the host with its controller, its namespace and its VFIO group device.
    fn leave(&mut self, bdf: &'static str) {
        let name = self.at.remove(bdf).unwrap();
        let host = &self.fixture.host;
        let on_vfio = host.driver(bdf).as_deref() == Some("vfio-pci");
        let group = group_of(bdf);
        fs::remove_dir_all(host.pci(bdf)).unwrap();
        fs::remove_file(
            host.sys
                .join(format!("kernel/iommu_groups/{group}/devices/{bdf}")),
        )
        .unwrap();
        fs::remove_dir_all(host.sys.join("class/nvme").join(&name)).unwrap();
        fs::remove_dir_all(host.sys.join("block").join(format!("{name}n1"))).unwrap();
        fs::remove_dir_all(host.sys.join("class/block").join(format!("{name}n1"))).unwrap();
        fs::remove_file(host.dev.join(format!("{name}n1"))).unwrap();
        fs::remove_file(host.dev.join(&name)).unwrap();
        if on_vfio {
            fs::remove_file(self.group_node(bdf)).unwrap();
            fs::remove_dir_all(host.sys.join(format!("class/vfio/noiommu-{group}"))).unwrap();
        }
    }

    fn call(&self, op: Op, listed: bool) -> Outcome {
        let (owner, other, volume) = match op {
            Op::Bind(Owner::A) | Op::Release(Owner::A) => (Owner::A, Owner::B, V1),
            Op::Bind(Owner::B) | Op::Release(Owner::B) => (Owner::B, Owner::A, V2),
        };
        let others: Vec<PathBuf> = listed.then(|| self.dir(other)).into_iter().collect();
        let binder = self.tool(owner);
        let result: Result<(), BindError> = match op {
            Op::Bind(_) => {
                let manifest = Fixture::manifest_of(&binder.host);
                let request = BindRequest {
                    device: Some(DeviceRequest::ebs(volume)),
                    eni: None,
                    posture: ALLOWLISTED,
                    wc: &manifest,
                    others: &others,
                };
                binder.bind(&request).map(drop)
            }
            Op::Release(_) => binder.release(&others),
        };
        let answer = match &result {
            Ok(()) => "ok".to_owned(),
            Err(error) => {
                let text = format!("{error:?}");
                let name = text.split(|c: char| !c.is_alphanumeric()).next();
                name.unwrap().to_owned()
            }
        };
        Outcome {
            answer,
            writes: binder.kernel.writes.take(),
        }
    }

    fn bound(&self, owner: Owner, listed: bool) {
        let outcome = self.call(Op::Bind(owner), listed);
        assert_eq!(outcome.answer, "ok", "premise: {owner:?} binds");
    }

    /// The volume and address `owner`'s record names, or `None` where its directory holds no record.
    fn record(&self, owner: Owner) -> Option<(String, String)> {
        let path = mappings_path(&self.dir(owner));
        if fs::symlink_metadata(&path).is_err() {
            return None;
        }
        let nvme = Mappings::read(&path).unwrap().nvme.unwrap();
        Some((nvme.volume, nvme.bdf))
    }

    fn driver(&self, bdf: &str) -> Option<String> {
        self.fixture.host.driver(bdf)
    }

    fn state(&self) -> impl PartialEq + std::fmt::Debug {
        let records = [Owner::A, Owner::B].map(|owner| self.record(owner));
        let devices = [X, Y, Z, ENI_BDF].map(|bdf| {
            (
                self.driver(bdf),
                self.fixture.host.driver_override(bdf).flatten(),
            )
        });
        (records, devices)
    }
}

fn names(volume: &str, bdf: &str) -> Option<(String, String)> {
    Some((volume.to_owned(), bdf.to_owned()))
}

fn override_of(bdf: &str) -> String {
    format!("bus/pci/devices/{bdf}/driver_override")
}

fn released(writes: &[(String, String)]) -> Outcome {
    Outcome {
        answer: "ok".to_owned(),
        writes: writes.to_vec(),
    }
}

#[test]
fn a_release_removes_the_record_of_a_controller_that_left_the_host() {
    for listed in [true, false] {
        let mut world = World::new();
        world.bound(Owner::A, listed);
        world.leave(X);
        assert!(
            world
                .call(Op::Bind(Owner::A), listed)
                .refused("AlreadyBound")
        );
        assert_eq!(world.call(Op::Release(Owner::A), listed), released(&[]));
        assert_eq!(world.record(Owner::A), None, "listed {listed}");
    }
}

#[test]
fn a_volume_that_returns_at_another_address_binds_behind_the_release() {
    for listed in [true, false] {
        let mut world = World::new();
        world.bound(Owner::A, listed);
        world.leave(X);
        world.attach(V1, Z);
        assert!(
            world
                .call(Op::Bind(Owner::A), listed)
                .refused("AlreadyBound")
        );
        assert_eq!(world.record(Owner::A), names(V1, X));
        assert_eq!(world.call(Op::Release(Owner::A), listed), released(&[]));
        world.bound(Owner::A, listed);
        assert_eq!(
            (world.record(Owner::A), world.driver(Z)),
            (names(V1, Z), Some("vfio-pci".to_owned())),
            "listed {listed}"
        );
    }
}

#[test]
fn a_release_behind_a_left_controller_restores_the_recorded_eni() {
    let mut world = World::new();
    bind_eni(&world.tool(Owner::A), Some(V1), &FakeMetadata::new()).unwrap();
    world.leave(X);
    let outcome = world.call(Op::Release(Owner::A), true);
    assert_eq!(outcome.answer, "ok");
    let on_eni = |(path, value): &(String, String)| path.contains(ENI_BDF) || value == ENI_BDF;
    assert!(outcome.writes.iter().all(on_eni), "{:?}", outcome.writes);
    assert_eq!(
        (world.driver(ENI_BDF), world.record(Owner::A)),
        (Some("ena".to_owned()), None)
    );
}

#[test]
fn a_release_keeps_the_record_where_a_mount_covers_the_listing_of_pci_functions() {
    let mut world = World::new();
    world.bound(Owner::A, true);
    world.leave(X);
    world.fixture.mounts(
        "/dev/nvme0n1p1 / xfs rw 0 0\nsysfs /sys sysfs rw 0 0\ntmpfs /sys/bus/pci/devices tmpfs rw 0 0\n",
    );
    assert!(
        world
            .call(Op::Release(Owner::A), true)
            .refused("NotRecorded")
    );
    assert_eq!(world.record(Owner::A), names(V1, X));
}

#[test]
fn a_stale_record_refuses_the_bind_of_the_volume_at_its_address_until_its_release() {
    let mut world = World::new();
    world.bound(Owner::A, true);
    world.leave(X);
    world.attach(V2, X);
    assert!(world.call(Op::Bind(Owner::B), true).refused("OtherOwner"));
    let stale = world.call(Op::Release(Owner::A), true);
    assert_eq!(stale, released(&[(override_of(X), "\n".to_owned())]));
    world.bound(Owner::B, true);
    assert_eq!(
        (
            world.record(Owner::A),
            world.record(Owner::B),
            world.driver(X)
        ),
        (None, names(V2, X), Some("vfio-pci".to_owned()))
    );
}

#[test]
fn two_volumes_that_return_with_their_addresses_exchanged_bind_behind_both_releases() {
    let mut world = World::new();
    world.attach(V2, Y);
    world.bound(Owner::A, true);
    world.bound(Owner::B, true);
    world.leave(X);
    world.leave(Y);
    world.attach(V2, X);
    world.attach(V1, Y);
    for (owner, bdf) in [(Owner::A, X), (Owner::B, Y)] {
        let stale = world.call(Op::Release(owner), true);
        assert_eq!(stale, released(&[(override_of(bdf), "\n".to_owned())]));
    }
    world.bound(Owner::A, true);
    world.bound(Owner::B, true);
    assert_eq!(
        (world.record(Owner::A), world.record(Owner::B)),
        (names(V1, Y), names(V2, X))
    );
    let on_vfio = Some("vfio-pci".to_owned());
    assert_eq!(
        [X, Y].map(|bdf| world.driver(bdf)),
        [on_vfio.clone(), on_vfio]
    );
}

/// A's record names [`X`], A's volume has left, and B bound its volume at [`X`] without A's directory.
fn two_records_of_one_address() -> World {
    let mut world = World::new();
    world.bound(Owner::A, true);
    world.leave(X);
    world.attach(V2, X);
    world.bound(Owner::B, false);
    world
}

#[test]
fn listed_calls_refuse_while_two_records_name_one_address() {
    let world = two_records_of_one_address();
    let before = world.state();
    let expected = ["AlreadyBound", "OtherOwner", "AlreadyBound", "OtherOwner"];
    for (op, answer) in OPS.into_iter().zip(expected) {
        let outcome = world.call(op, true);
        assert!(outcome.refused(answer), "{op:?}: {outcome:?}");
    }
    assert!(world.state() == before, "{:?}", world.state());
    assert_eq!(world.call(Op::Release(Owner::B), false).answer, "ok");
    let stale = world.call(Op::Release(Owner::A), true);
    assert_eq!(stale, released(&[(override_of(X), "\n".to_owned())]));
    world.bound(Owner::B, true);
    assert_eq!(
        (world.record(Owner::A), world.record(Owner::B)),
        (None, names(V2, X))
    );
}

#[test]
fn an_unlisted_stale_release_moves_another_owner_s_controller_unless_its_group_is_held() {
    let world = two_records_of_one_address();
    world.fixture.hold(&world.group_node(X));
    assert!(
        world
            .call(Op::Release(Owner::A), false)
            .refused("VfioInUse")
    );
    world.fixture.unhold(&world.group_node(X));
    let outcome = world.call(Op::Release(Owner::A), false);
    assert_eq!(outcome.answer, "ok");
    let unbind = ("bus/pci/drivers/vfio-pci/unbind".to_owned(), X.to_owned());
    assert!(outcome.writes.contains(&unbind), "{:?}", outcome.writes);
    assert_eq!(
        (
            world.record(Owner::A),
            world.record(Owner::B),
            world.driver(X)
        ),
        (None, names(V2, X), Some("nvme".to_owned()))
    );
}

#[test]
fn a_function_has_left_only_under_a_whole_sysfs_whose_listing_no_mount_covers() {
    const ROOT: &str = "/dev/nvme0n1p1 / xfs rw 0 0\n";
    const SYSFS: &str = "sysfs /sys sysfs rw 0 0\n";
    let mut world = World::new();
    let host = world.fixture.host.clone();
    assert!(!host.function_left(X), "a listed function");
    world.leave(X);
    assert!(host.function_left(X), "premise: the whole sysfs lists no X");
    for cover in ["/sys/bus/pci/devices", "/sys/bus/pci", "/sys/bus"] {
        world
            .fixture
            .mounts(&format!("{ROOT}{SYSFS}tmpfs {cover} tmpfs rw 0 0\n"));
        assert!(!host.function_left(X), "a mount at {cover}");
    }
    world.fixture.mounts(ROOT);
    assert!(!host.function_left(X), "no sysfs at the base");
    for root in ["/bus", "/devices"] {
        world.fixture.rooted_mounts(&[(ROOT, "/"), (SYSFS, root)]);
        assert!(!host.function_left(X), "a sysfs subtree {root} at the base");
    }
    world.fixture.mounts(&format!("{ROOT}{SYSFS}"));
    assert!(host.function_left(X), "the whole sysfs again");
}
