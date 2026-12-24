//! These tests exercise release and bind after the recorded controller's attachment changes within the same
//! boot.
//!
//! A mappings record names its controller by PCI address for one boot. A detach removes the function's
//! directory, its IOMMU group entry, its controller and namespace entries and, on `vfio-pci`, its group device
//! from the fixture's tree. Each tool call runs a new [`Binder`] over a new fake kernel, as each run of
//! `kestrike-bind` is a process of its own.

use std::collections::BTreeMap;
use std::fs;
use std::path::PathBuf;
use std::time::Duration;

use super::binder::{BindError, BindRequest, Binder, mappings_path};
use super::binder_tests::{ALLOWLISTED, bind_eni};
use super::fixture::{BDF, ENI_BDF, FakeKernel, FakeMetadata, Fixture, VOLUME, group_of, listened};
use super::identity_tests::directory_reads;
use super::kind::DeviceRequest;
use super::mappings::Mappings;
use crate::exact_child;

const V1: &str = VOLUME;
pub(super) const V2: &str = "vol-0fedcba9876543210";
pub(super) const X: &str = BDF;
const Z: &str = "0000:00:1d.0";

pub(super) const ROOT: &str = "/dev/nvme0n1p1 / xfs rw 0 0\n";
pub(super) const SYSFS: &str = "sysfs /sys sysfs rw 0 0\n";
const LATER_BOOT: &str = "6f2a9a1c-0000-4000-8000-000000000002";
const CHILD_DEADLINE: Duration = Duration::from_secs(60);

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

/// `answer` is `ok` or the name of the call's [`BindError`] variant, and `writes` holds the driver writes the
/// call made.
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

pub(super) struct World {
    pub(super) fixture: Fixture,
    /// The attached volume's controller name, by address.
    at: BTreeMap<&'static str, String>,
    next: u32,
}

impl World {
    /// `new` leaves owner A's volume [`V1`] at [`X`] on `nvme`, as [`Fixture::new`] lays it out.
    pub(super) fn new() -> Self {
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

    /// `attach` places the controller for `volume` at `bdf` on the `nvme` driver.
    pub(super) fn attach(&mut self, volume: &str, bdf: &'static str) {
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

    /// `leave` removes the function at `bdf`, its controller, and its namespace. If `vfio-pci` drives the
    /// function, `leave` also removes its VFIO group device.
    pub(super) fn leave(&mut self, bdf: &'static str) {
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

    fn release(&self, owner: Owner, listed: bool) -> Outcome {
        self.call(Op::Release(owner), listed)
    }

    fn bound(&self, owner: Owner, listed: bool) {
        let outcome = self.call(Op::Bind(owner), listed);
        assert_eq!(outcome.answer, "ok", "premise: {owner:?} binds");
    }

    /// `record` returns the NVMe `(volume, bdf)` pair, or `None` if `symlink_metadata` fails for the owner's
    /// mappings path.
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
        let devices = [X, Z, ENI_BDF].map(|bdf| {
            (
                self.driver(bdf),
                self.fixture.host.driver_override(bdf).flatten(),
            )
        });
        (records, devices)
    }

    fn detached(listed: bool) -> Self {
        let mut world = Self::new();
        world.bound(Owner::A, listed);
        world.leave(X);
        world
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

fn kept(world: &World, outcome: &Outcome, listing: &str) {
    assert!(outcome.refused("NotRecorded"), "{listing}: {outcome:?}");
    assert_eq!(world.record(Owner::A), names(V1, X), "{listing}");
}

/// When the recorded address is empty, release returns `ok` and removes only the record for either value of
/// `listed`.
#[test]
fn a_release_removes_the_record_of_a_controller_that_left_the_host() {
    for listed in [true, false] {
        let world = World::detached(listed);
        let stale = world.call(Op::Bind(Owner::A), listed);
        assert!(stale.refused("AlreadyBound"), "listed {listed}: {stale:?}");
        assert_eq!(world.release(Owner::A, listed), released(&[]));
        assert_eq!(world.record(Owner::A), None, "listed {listed}");
    }
}

/// The stale record naming `X` blocks `V1` from binding at `Z` until release clears the record.
#[test]
fn a_volume_that_returns_at_another_address_binds_behind_the_release() {
    for listed in [true, false] {
        let mut world = World::detached(listed);
        world.attach(V1, Z);
        let stale = world.call(Op::Bind(Owner::A), listed);
        assert!(stale.refused("AlreadyBound"), "listed {listed}: {stale:?}");
        assert_eq!(world.record(Owner::A), names(V1, X));
        assert_eq!(world.release(Owner::A, listed), released(&[]));
        world.bound(Owner::A, listed);
        assert_eq!(
            (world.record(Owner::A), world.driver(Z)),
            (names(V1, Z), Some("vfio-pci".to_owned())),
            "listed {listed}"
        );
    }
}

/// The release restores the ENI that the record names beside the departed controller: each write targets the
/// ENI, which returns to `ena`.
#[test]
fn a_release_behind_a_left_controller_restores_the_recorded_eni_and_the_volume_binds_again() {
    let mut world = World::new();
    bind_eni(&world.tool(Owner::A), Some(V1), &FakeMetadata::new()).unwrap();
    assert_eq!(
        world.driver(ENI_BDF).as_deref(),
        Some("vfio-pci"),
        "premise: the bind moved the ENI"
    );
    world.leave(X);
    let outcome = world.release(Owner::A, true);
    assert_eq!(outcome.answer, "ok");
    let on_eni = |(path, value): &(String, String)| path.contains(ENI_BDF) || value == ENI_BDF;
    assert!(!outcome.writes.is_empty(), "the release wrote for the ENI");
    assert!(outcome.writes.iter().all(on_eni), "{:?}", outcome.writes);
    assert_eq!(
        (world.driver(ENI_BDF), world.record(Owner::A)),
        (Some("ena".to_owned()), None)
    );
    world.attach(V1, Z);
    world.bound(Owner::A, true);
    assert_eq!(
        (world.record(Owner::A), world.driver(Z)),
        (names(V1, Z), Some("vfio-pci".to_owned()))
    );
}

fn covered_listing_keeps_the_record(release: impl Fn(&World) -> Outcome) {
    let world = World::detached(true);
    world.fixture.mounts(&format!(
        "{ROOT}{SYSFS}tmpfs /sys/bus/pci/devices tmpfs rw 0 0\n"
    ));
    kept(&world, &release(&world), "a covered listing");
}

/// A mount over the listing of PCI functions hides the kernel's entries, so the release answers `NotRecorded`
/// and keeps the record.
#[test]
fn a_release_keeps_the_record_where_a_mount_covers_the_listing_of_pci_functions() {
    covered_listing_keeps_the_record(|world| world.release(Owner::A, true));
}

/// The planted release treats `pci_id` returning `None` for the recorded address as sufficient evidence to
/// discard the record.
fn release_with_no_listing(world: &World) -> Outcome {
    let record = mappings_path(&world.dir(Owner::A));
    let nvme = Mappings::read(&record).unwrap().nvme.unwrap();
    if world.fixture.host.pci_id(&nvme.bdf).is_some() {
        return world.release(Owner::A, true);
    }
    Mappings::discard(&record).unwrap();
    released(&[])
}

/// When a mount covers the listing, the planted release answers `ok`; the check expects `NotRecorded`.
#[test]
#[should_panic(expected = "a covered listing: Outcome { answer: \"ok\"")]
fn negative_control_a_release_that_reads_no_listing_fails_the_covered_listing_check() {
    covered_listing_keeps_the_record(release_with_no_listing);
}

/// A failed read of the listing of PCI functions leaves the function's status uncertain, so the release
/// answers `NotRecorded` and keeps the record.
#[test]
fn a_release_keeps_the_record_where_the_listing_of_pci_functions_cannot_be_read_to_its_end() {
    exact_child::run(
        "bind::attachment_change_tests::a_release_keeps_the_record_where_the_listing_of_pci_functions_cannot_be_read_to_its_end",
        CHILD_DEADLINE,
        unread_listing_keeps_the_record,
    );
}

fn unread_listing_keeps_the_record() {
    let world = World::detached(true);
    let listing = fs::canonicalize(world.fixture.host.sys.join("bus/pci/devices")).unwrap();
    let mut reads = 0;
    let outcome = listened(
        &directory_reads(libc::SECCOMP_RET_USER_NOTIF),
        || world.release(Owner::A, true),
        |call| {
            let opened = fs::read_link(format!("/proc/self/fd/{}", call.args[0])).ok();
            if opened.as_deref() != Some(listing.as_path()) {
                return None;
            }
            reads += 1;
            (reads > 1).then_some(libc::EIO)
        },
    );
    assert_eq!(
        reads, 2,
        "premise: the listing's first read returned its entries and its second failed"
    );
    kept(&world, &outcome, "a listing whose read fails");
    assert_eq!(
        world.release(Owner::A, true),
        released(&[]),
        "the same release on a thread that reads the listing to its end"
    );
}

fn two_records_of_one_address() -> World {
    let mut world = World::detached(true);
    world.attach(V2, X);
    world.bound(Owner::B, false);
    world
}

/// Two records name [`X`], and a function stands there. Each listed call refuses. The final state matches the
/// state before the first call.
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
}

/// A held VFIO group at [`X`] refuses the unlisted stale release with `VfioInUse`. With the group free, that
/// release unbinds the controller at [`X`] from `vfio-pci`.
#[test]
fn an_unlisted_stale_release_moves_another_owner_s_controller_unless_its_group_is_held() {
    let world = two_records_of_one_address();
    world.fixture.hold(&world.group_node(X));
    let held = world.release(Owner::A, false);
    assert!(held.refused("VfioInUse"), "{held:?}");
    world.fixture.unhold(&world.group_node(X));
    let outcome = world.release(Owner::A, false);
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

/// The PCI listing includes [`X`] because another volume's `nvme` controller occupies that address. The stale
/// release clears that controller's override and removes `Owner::A`'s record.
#[test]
fn a_stale_release_at_an_address_another_volume_took_writes_that_controller_s_override() {
    let mut world = World::detached(true);
    world.attach(V2, X);
    let stale = world.release(Owner::A, true);
    assert_eq!(stale, released(&[(override_of(X), "\n".to_owned())]));
    assert_eq!(world.record(Owner::A), None);
}

/// When the boot ID changes after the controller at [`X`] leaves, `release` returns `EarlierBoot` and retains
/// `Owner::A`'s record.
#[test]
fn a_release_of_an_earlier_boot_s_record_keeps_it_where_the_controller_left() {
    let world = World::detached(true);
    let boot = "proc/sys/kernel/random/boot_id";
    world.fixture.file(boot, &format!("{LATER_BOOT}\n"));
    let outcome = world.release(Owner::A, true);
    assert!(outcome.refused("EarlierBoot"), "{outcome:?}");
    assert_eq!(world.record(Owner::A), names(V1, X));
}

/// When the recorded ENI's PCI function leaves and the controller remains on the host, `release` retains
/// `Owner::A`'s record.
#[test]
fn a_release_keeps_the_record_where_the_recorded_eni_left() {
    let world = World::new();
    bind_eni(&world.tool(Owner::A), Some(V1), &FakeMetadata::new()).unwrap();
    fs::remove_dir_all(world.fixture.host.pci(ENI_BDF)).unwrap();
    let outcome = world.release(Owner::A, true);
    kept(&world, &outcome, "an ENI that left");
}
