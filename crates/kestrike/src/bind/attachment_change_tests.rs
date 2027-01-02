//! These tests exercise release and bind after the recorded controller's attachment changes within the same
//! boot.
//!
//! A mappings record names its controller by PCI address for one boot. A detach removes the function's
//! directory, its IOMMU group entry, its controller and namespace entries and, on `vfio-pci`, its group device
//! from the fixture's tree. Each tool call runs a new [`Binder`] over a new fake kernel, as each run of
//! `kestrike-bind` is a process of its own.

use std::cell::Cell;
use std::collections::{BTreeMap, VecDeque};
use std::ffi::OsStr;
use std::fs;
use std::io;
use std::net::Ipv4Addr;
use std::os::unix::fs::symlink;
use std::panic::{AssertUnwindSafe, catch_unwind, panic_any};
use std::path::PathBuf;
use std::rc::Rc;
use std::time::Duration;

use super::binder::{
    BindError, BindRequest, Binder, EarlierBoot, Left, OtherRecord, RELEASE_SCOPE, Released,
    mappings_path,
};
use super::binder_tests::{ALLOWLISTED, ENI_REPLAY, bind_eni, observed, stale_gateway};
use super::fake_routes4;
use super::fixture::{
    BDF, BOOT, ENI_BDF, ENI_MAC, ENI_NETDEV, FakeKernel, FakeMetadata, Fixture, VOLUME, answered,
    group_of, listened, make_fifo, owner_dir, record_at, release as reader_of,
};
use super::held_directory::HeldDirectory;
use super::host::{INSTANCE_MARK, InstanceMark, Kernel};
use super::identity::{ControllerIdentity, IdentityError};
use super::kind::DeviceRequest;
use super::mappings::{Mappings, Marks};
use super::record_reads::{Asked, Sysfs, record_reads};
use super::replay_control::ahead_of;
use super::unused_again_tests::{NEXT_TRY, ROUNDS, SECOND_READING, Step, WALK_ROUND, under};
use crate::exact_child;
use crate::seccomp_tests::reporting;

const V1: &str = VOLUME;
pub(super) const V2: &str = "vol-0fedcba9876543210";
pub(super) const X: &str = BDF;
const Z: &str = "0000:00:1d.0";
const OTHER_MAC: &str = "0a:11:22:33:44:66";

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
    Earlier(Owner),
    Release(Owner),
    Detached(Owner),
}

const OPS: [Op; 4] = [
    Op::Bind(Owner::A),
    Op::Release(Owner::A),
    Op::Bind(Owner::B),
    Op::Release(Owner::B),
];

/// `answer` is `ok` or the name of the call's [`BindError`] variant, `writes` holds the driver writes the call
/// made, and `commands` the command lines it ran.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Outcome {
    answer: String,
    named: Option<String>,
    end: Option<Released>,
    writes: Vec<(String, String)>,
    commands: Vec<String>,
}

impl Outcome {
    fn refused(&self, answer: &str) -> bool {
        self.answer == answer && self.writes.is_empty() && self.commands.is_empty()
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
        owner_dir(fixture.root.join("owner-b")).unwrap();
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
            kernel: fake_routes4::kernel(&self.fixture.host),
            state_dir: self.dir(owner),
        }
    }

    /// `attach` places the controller for `volume` at `bdf` on the `nvme` driver.
    pub(super) fn attach(&mut self, volume: &str, bdf: &'static str) {
        let name = format!("nvme{}", self.next);
        self.next += 1;
        self.fixture
            .controller(&name, bdf, &volume.replacen('-', "", 1), 4096);
        self.mark(bdf, u64::MAX - u64::from(self.next));
        self.at.insert(bdf, name);
    }

    fn mark(&self, bdf: &str, mark: u64) {
        let file = self.fixture.host.pci(bdf).join(INSTANCE_MARK);
        fs::write(file, format!("{mark}\n")).unwrap();
    }

    fn unmark(&self, owner: Owner) {
        let path = mappings_path(&self.dir(owner));
        let text = fs::read_to_string(&path).unwrap();
        let (format, fields) = text.split_once('\n').unwrap();
        assert_eq!(format, "format=5", "premise: a bind writes format 5");
        let kept: String = (fields.split_inclusive('\n'))
            .filter(|line| !line.starts_with("nvme.mark=") && !line.starts_with("eni.mark="))
            .collect();
        fs::write(&path, format!("format=4\n{kept}")).unwrap();
        let read = Mappings::read(&path).unwrap();
        assert_eq!(
            read.marks,
            Marks::default(),
            "premise: a record of format 4"
        );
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
        let owner = match op {
            Op::Bind(owner) | Op::Earlier(owner) | Op::Release(owner) | Op::Detached(owner) => {
                owner
            }
        };
        self.run(&self.tool(owner), op, listed)
    }

    fn run(&self, binder: &Binder<FakeKernel>, op: Op, listed: bool) -> Outcome {
        let (other, volume) = match op {
            Op::Bind(Owner::A)
            | Op::Earlier(Owner::A)
            | Op::Release(Owner::A)
            | Op::Detached(Owner::A) => (Owner::B, V1),
            Op::Bind(Owner::B)
            | Op::Earlier(Owner::B)
            | Op::Release(Owner::B)
            | Op::Detached(Owner::B) => (Owner::A, V2),
        };
        let others: Vec<PathBuf> = listed.then(|| self.dir(other)).into_iter().collect();
        let result: Result<Option<Released>, BindError> = match op {
            Op::Bind(_) | Op::Earlier(_) => {
                let manifest = Fixture::manifest_of(&binder.host);
                let request = BindRequest {
                    device: Some(DeviceRequest::ebs(volume)),
                    eni: None,
                    posture: ALLOWLISTED,
                    wc: &manifest,
                    others: &others,
                };
                match op {
                    Op::Earlier(_) => binder.bind_earlier(&request).0.map(|_| None),
                    _ => binder.bind(&request).map(|_| None),
                }
            }
            Op::Release(_) => binder.release_kept(&others).0.map(Some),
            Op::Detached(_) => binder.release_expecting(&others, volume, true).0.map(Some),
        };
        let answer = match &result {
            Ok(_) => "ok".to_owned(),
            Err(error) => {
                let text = format!("{error:?}");
                let name = text.split(|c: char| !c.is_alphanumeric()).next();
                name.unwrap().to_owned()
            }
        };
        let named = match &result {
            Err(BindError::NotRecorded(state)) => Some(state.bdf.clone()),
            Err(BindError::OtherOwner { bdf, record, .. }) => Some(format!("{bdf} {record:?}")),
            _ => None,
        };
        Outcome {
            answer,
            named,
            end: result.ok().flatten(),
            writes: binder.kernel.writes.take(),
            commands: binder.kernel.runs.take(),
        }
    }

    fn bytes(&self, owner: Owner) -> Vec<u8> {
        fs::read(mappings_path(&self.dir(owner))).unwrap()
    }

    fn gone(&self, owner: Owner) -> bool {
        let found = fs::symlink_metadata(mappings_path(&self.dir(owner)));
        found.is_err_and(|error| error.kind() == io::ErrorKind::NotFound)
    }

    fn records(&self) -> [Option<Vec<u8>>; 2] {
        [Owner::A, Owner::B].map(|owner| (!self.gone(owner)).then(|| self.bytes(owner)))
    }

    /// `refuses` asserts that `op` answers `answer`, writes no driver file, runs no command and leaves each
    /// owner's record bytes unchanged.
    fn refuses(&self, op: Op, listed: bool, answer: &str) {
        let before = self.records();
        let outcome = self.call(op, listed);
        assert!(
            outcome.refused(answer),
            "{op:?}, listed {listed}: {outcome:?}"
        );
        assert!(
            self.records() == before,
            "{op:?}, listed {listed}: each record's bytes"
        );
    }

    fn release(&self, owner: Owner, listed: bool) -> Outcome {
        self.call(Op::Release(owner), listed)
    }

    fn bound(&self, owner: Owner, listed: bool) {
        let outcome = self.call(Op::Bind(owner), listed);
        assert_eq!(outcome.answer, "ok", "premise: {owner:?} binds");
    }

    fn record(&self, owner: Owner) -> Option<(String, String)> {
        if self.gone(owner) {
            return None;
        }
        let path = mappings_path(&self.dir(owner));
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

    /// `Owner::A`'s record belongs to the boot preceding [`LATER_BOOT`], and [`X`] is empty.
    fn rebooted() -> Self {
        let world = Self::detached(true);
        let boot = "proc/sys/kernel/random/boot_id";
        world.fixture.file(boot, &format!("{LATER_BOOT}\n"));
        world
    }

    fn with_eni() -> Self {
        let world = Self::new();
        bind_eni(&world.tool(Owner::A), Some(V1), &FakeMetadata::new()).unwrap();
        world
    }

    fn detached_with_eni() -> Self {
        let mut world = Self::with_eni();
        world.leave(X);
        world
    }

    fn interface_on_ena(&self, mac: &str) {
        let driver = self.fixture.host.pci(ENI_BDF).join("driver");
        fs::remove_file(&driver).unwrap();
        symlink(self.fixture.host.sys.join("bus/pci/drivers/ena"), driver).unwrap();
        let function = format!("sys/bus/pci/devices/{ENI_BDF}");
        (self.fixture).file(&format!("{function}/driver_override"), "(null)\n");
        let address = format!("sys/class/net/{ENI_NETDEV}/address");
        self.fixture.file(&address, &format!("{mac}\n"));
    }
}

fn names(volume: &str, bdf: &str) -> Option<(String, String)> {
    Some((volume.to_owned(), bdf.to_owned()))
}

fn override_of(bdf: &str) -> String {
    format!("bus/pci/devices/{bdf}/driver_override")
}

fn on_eni((path, value): &(String, String)) -> bool {
    path.contains(ENI_BDF) || value == ENI_BDF
}

pub(super) fn opened_on(call: &libc::seccomp_data) -> Option<PathBuf> {
    fs::read_link(format!("/proc/self/fd/{}", call.args[0])).ok()
}

fn released(writes: &[(String, String)]) -> Outcome {
    Outcome {
        answer: "ok".to_owned(),
        named: None,
        end: Some(Released::Restored),
        writes: writes.to_vec(),
        commands: Vec::new(),
    }
}

fn left(bdf: &str, eni: bool, taken: bool) -> Left {
    let bdf = bdf.to_owned();
    Left { bdf, eni, taken }
}

fn skipped() -> Outcome {
    let left = vec![left(X, false, false)];
    Outcome {
        end: Some(Released::Skipped { left }),
        ..released(&[])
    }
}

fn taken(bdf: &str, eni: bool) -> Outcome {
    let left = vec![left(bdf, eni, true)];
    Outcome {
        end: Some(Released::Skipped { left }),
        ..released(&[])
    }
}

/// `kept` asserts a `NotRecorded` refusal that names `bdf`, with no write, no command and owner A's record
/// bytes equal to `before`.
fn kept(world: &World, before: &[u8], outcome: &Outcome, bdf: &str, what: &str) {
    assert!(outcome.refused("NotRecorded"), "{what}: {outcome:?}");
    assert_eq!(
        outcome.named.as_deref(),
        Some(bdf),
        "{what}: the address the refusal names"
    );
    assert!(
        world.bytes(Owner::A) == before,
        "{what}: the record's bytes"
    );
}

/// When the recorded address is empty, release returns `ok` and removes only the record for either value of
/// `listed`.
#[test]
fn a_release_removes_the_record_of_a_controller_that_left_the_host() {
    for listed in [true, false] {
        let world = World::detached(listed);
        world.refuses(Op::Bind(Owner::A), listed, "AlreadyBound");
        assert_eq!(world.release(Owner::A, listed), skipped());
        assert_eq!(world.record(Owner::A), None, "listed {listed}");
    }
}

#[test]
fn a_release_judges_its_record_s_mode_ahead_of_the_skip_of_a_controller_that_left() {
    use std::os::unix::fs::PermissionsExt;
    let world = World::detached(false);
    let record = mappings_path(&world.dir(Owner::A));
    fs::set_permissions(&record, fs::Permissions::from_mode(0o666)).unwrap();
    world.refuses(Op::Release(Owner::A), false, "Mappings");
    fs::set_permissions(&record, fs::Permissions::from_mode(0o600)).unwrap();
    assert_eq!(world.release(Owner::A, false), skipped());
}

/// The stale record naming `X` blocks `V1` from binding at `Z` until release clears the record.
#[test]
fn a_volume_that_returns_at_another_address_binds_behind_the_release() {
    for listed in [true, false] {
        let mut world = World::detached(listed);
        world.attach(V1, Z);
        world.refuses(Op::Bind(Owner::A), listed, "AlreadyBound");
        assert_eq!(world.record(Owner::A), names(V1, X));
        assert_eq!(world.release(Owner::A, listed), skipped());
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
    let recorded = format!("sys/bus/pci/devices/{ENI_BDF}/driver_override");
    world.fixture.file(&recorded, "recorded\n");
    bind_eni(&world.tool(Owner::A), Some(V1), &FakeMetadata::new()).unwrap();
    assert_eq!(
        world.driver(ENI_BDF).as_deref(),
        Some("vfio-pci"),
        "premise: the bind moved the ENI"
    );
    world.leave(X);
    let outcome = world.release(Owner::A, true);
    assert_eq!(outcome.answer, "ok");
    let left = vec![left(X, false, false)];
    assert_eq!(outcome.end, Some(Released::Skipped { left }));
    assert!(!outcome.writes.is_empty(), "the release wrote for the ENI");
    assert!(outcome.writes.iter().all(on_eni), "{:?}", outcome.writes);
    assert_eq!(
        observed(&world.fixture, ENI_BDF),
        (Some("ena".to_owned()), Some("recorded".to_owned())),
        "the ENI's driver, and its recorded override in the place of the `ena` that the restore binds under"
    );
    assert_eq!(
        outcome.commands, ENI_REPLAY,
        "the release's replay of the ENI's network state"
    );
    assert!(world.gone(Owner::A), "the record is removed");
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
    let before = world.bytes(Owner::A);
    kept(&world, &before, &release(&world), X, "a covered listing");
}

/// A mount over the listing of PCI functions hides the kernel's entries, so the release answers `NotRecorded`
/// and keeps the record.
#[test]
fn a_release_keeps_the_record_where_a_mount_covers_the_listing_of_pci_functions() {
    covered_listing_keeps_the_record(|world| world.release(Owner::A, true));
}

/// The planted release treats `pci_id` returning `None` for the recorded address as sufficient evidence to
/// discard the record.
fn release_with_no_listing(world: &World, owner: Owner) -> Outcome {
    let record = mappings_path(&world.dir(owner));
    let nvme = Mappings::read(&record).unwrap().nvme.unwrap();
    if world.fixture.host.pci_id(&nvme.bdf).is_some() {
        return world.release(owner, true);
    }
    Mappings::discard(&record).unwrap();
    skipped()
}

/// When a mount covers the listing, the planted release answers `ok`; the check expects `NotRecorded`.
#[test]
#[should_panic(expected = "a covered listing: Outcome { answer: \"ok\"")]
fn negative_control_a_release_that_reads_no_listing_fails_the_covered_listing_check() {
    covered_listing_keeps_the_record(|world| release_with_no_listing(world, Owner::A));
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
    let before = world.bytes(Owner::A);
    let mut reads = 0;
    let outcome = listened(
        &reporting(&[libc::SYS_getdents64]),
        || world.release(Owner::A, true),
        |call| {
            if opened_on(call).as_deref() != Some(listing.as_path()) {
                return None;
            }
            reads += 1;
            (reads > 1).then_some(libc::EIO)
        },
    );
    assert_eq!(
        reads, 3,
        "premise: the listing's first read returned its entries, and each read behind it failed"
    );
    kept(&world, &before, &outcome, X, "a listing whose read fails");
    assert_eq!(
        world.release(Owner::A, true),
        skipped(),
        "the same release on a thread that reads the listing to its end"
    );
    assert!(world.gone(Owner::A), "the record is removed");
}

#[test]
fn a_release_keeps_the_record_where_the_listing_omits_a_function_that_stands() {
    exact_child::run(
        "bind::attachment_change_tests::a_release_keeps_the_record_where_the_listing_omits_a_function_that_stands",
        CHILD_DEADLINE,
        omitted_function_keeps_the_record,
    );
}

fn omitted_function_keeps_the_record() {
    let world = World::new();
    world.bound(Owner::A, true);
    let changed = format!("sys/bus/pci/devices/{X}/device");
    world.fixture.file(&changed, "0x0011\n");
    let listing = fs::canonicalize(world.fixture.host.sys.join("bus/pci/devices")).unwrap();
    let before = world.bytes(Owner::A);
    let mut reads = 0;
    let outcome = answered(
        &reporting(&[libc::SYS_getdents64]),
        || world.release(Owner::A, true),
        |call| {
            if opened_on(call).as_deref() != Some(listing.as_path()) {
                return None;
            }
            reads += 1;
            Some(Ok(0))
        },
    );
    assert_eq!(
        reads, 1,
        "premise: the listing's one read ended it with no entry and no error"
    );
    kept(&world, &before, &outcome, X, "a listing that omits X");
}

#[test]
fn a_release_keeps_the_record_of_a_left_controller_whose_pair_the_host_admits_no_row_for() {
    let world = World::detached_with_eni();
    let before = world.bytes(Owner::A);
    let other = ControllerIdentity {
        pci: (0x1d0f, 0x0011),
        ..ControllerIdentity::EBS
    };
    let mut refusing = world.tool(Owner::A);
    refusing.host = refusing.host.expecting(other);
    let outcome = world.run(&refusing, Op::Release(Owner::A), true);
    kept(&world, &before, &outcome, X, "a pair with no identity row");
    assert_eq!(
        world.release(Owner::A, true).answer,
        "ok",
        "the same release by a host that admits the recorded pair"
    );
    assert!(world.gone(Owner::A), "the record is removed");
}

#[test]
fn a_release_behind_a_left_controller_refuses_while_the_eni_s_group_is_held() {
    let world = World::detached_with_eni();
    world.fixture.hold(&world.group_node(ENI_BDF));
    world.refuses(Op::Release(Owner::A), true, "VfioInUse");
}

#[test]
fn a_release_skips_the_controller_and_the_recorded_eni_that_both_left_and_removes_the_record() {
    for marked in [true, false] {
        let world = World::detached_with_eni();
        fs::remove_dir_all(world.fixture.host.pci(ENI_BDF)).unwrap();
        if !marked {
            world.unmark(Owner::A);
        }
        let outcome = world.release(Owner::A, true);
        let left = vec![left(X, false, false), left(ENI_BDF, true, false)];
        let expected = Outcome {
            end: Some(Released::Skipped { left }),
            ..released(&[])
        };
        assert_eq!(outcome, expected, "marked {marked}");
        assert!(
            world.gone(Owner::A),
            "marked {marked}: the record is removed"
        );
    }
}

#[test]
fn a_failed_eni_restore_behind_a_left_controller_keeps_the_record_for_the_next_release() {
    let world = World::detached_with_eni();
    let before = world.bytes(Owner::A);
    let failing = world.tool(Owner::A);
    failing.kernel.fail.replace(Some("ena/bind"));
    let failed = world.run(&failing, Op::Release(Owner::A), true);
    assert_eq!(failed.answer, "Step", "{failed:?}");
    assert!(world.bytes(Owner::A) == before, "the record's bytes");
    assert_eq!(world.driver(ENI_BDF), None, "behind the failed bind");
    assert_eq!(failed.commands, ENI_REPLAY[..1], "the version read alone");
    let retried = world.release(Owner::A, true);
    assert_eq!(retried.answer, "ok", "{retried:?}");
    assert!(retried.writes.iter().all(on_eni), "{:?}", retried.writes);
    assert_eq!(retried.commands, ENI_REPLAY, "the second release's replay");
    assert_eq!(world.driver(ENI_BDF).as_deref(), Some("ena"));
    assert!(world.gone(Owner::A), "the record is removed");
}

fn a_bind_s_tries_keep_each_record_of_its_address(release: fn(&World, Owner) -> Outcome) {
    let mut world = World::new();
    world.leave(X);
    world.attach(V2, X);
    world.bound(Owner::B, false);
    world.unmark(Owner::B);
    world.leave(X);
    world.attach(V1, X);
    let namespace = format!("{}n1", world.at[X]);
    let node = world.fixture.host.dev.join(&namespace);
    let world = Rc::new(world);
    let (started, tried) = (Rc::new(Cell::new(5000)), Rc::new(Cell::new(0)));
    let releases = |at: &'static str| {
        let (world, tried) = (Rc::clone(&world), Rc::clone(&tried));
        move || {
            assert_eq!(world.fixture.host.pci_id(X), None, "premise: {at}");
            for owner in [Owner::A, Owner::B] {
                let before = world.bytes(owner);
                let outcome = release(&world, owner);
                assert!(outcome.refused("Lock"), "{at}, {owner:?}: {outcome:?}");
                assert!(world.bytes(owner) == before, "{at}, {owner:?}: the bytes");
                tried.set(tried.get() + 1);
            }
        }
    };
    let (between, inside) = (releases("between two tries"), releases("inside a try"));
    let starts = || {
        let (world, started) = (Rc::clone(&world), Rc::clone(&started));
        let act = move || {
            started.set(started.get() + 1);
            let held = world.fixture.root.join("var/held");
            world.fixture.open(started.get(), &held);
        };
        (WALK_ROUND, Box::new(act) as Box<dyn FnOnce()>)
    };
    let detached = Rc::clone(&world);
    let mut steps: VecDeque<Step> = VecDeque::new();
    steps.push_back(("secondCapture", Box::new(|| ())));
    steps.extend((0..ROUNDS).map(|_| starts()));
    steps.push_back((
        NEXT_TRY,
        Box::new(move || {
            fs::remove_dir_all(detached.fixture.host.pci(X)).unwrap();
            between();
            detached.fixture.open(4242, &node);
        }),
    ));
    steps.extend((0..ROUNDS).map(|_| starts()));
    steps.push_back((SECOND_READING, Box::new(inside)));
    let binder = world.tool(Owner::A);
    let manifest = Fixture::manifest_of(&binder.host);
    let request = BindRequest {
        device: Some(DeviceRequest::ebs(V1)),
        eni: None,
        posture: ALLOWLISTED,
        wc: &manifest,
        others: &[],
    };
    let (answer, _, _, asked) = under(steps, || binder.bind_listed(&request));
    let in_use = BindError::Identity(IdentityError::InUse(namespace));
    assert_eq!(
        (format!("{:?}", answer.map(drop)), asked, tried.get()),
        (
            format!("{:?}", Err::<(), _>(in_use)),
            vec!["processes-listing"],
            4
        ),
        "(the bind, its retries, the releases its tries refused)"
    );
    assert_eq!(binder.kernel.writes.take(), [], "the bind's driver writes");
    assert!(world.gone(Owner::A), "the refused bind removes its record");
    assert_eq!(world.release(Owner::B, false), skipped());
    assert!(world.gone(Owner::B), "the release behind the bind");
}

/// The bind's second check holds the owner lock of its directory and the device lock of [`X`] through every
/// try. Until the bind returns, a release of either record that names [`X`] answers `Lock` and keeps the
/// record even when `pci_id(X)` returns `None`.
#[test]
fn a_release_keeps_the_record_of_a_left_controller_until_a_bind_s_last_try_has_ended() {
    a_bind_s_tries_keep_each_record_of_its_address(|world, owner| world.release(owner, false));
}

/// Between bind tries, the planted release discards the record when `pci_id(X)` returns `None`, even while the
/// bind holds the owner lock and the device lock.
#[test]
#[should_panic(expected = "between two tries, A: Outcome { answer: \"ok\"")]
fn negative_control_a_release_that_takes_no_lock_fails_the_check_beside_a_bind_s_tries() {
    a_bind_s_tries_keep_each_record_of_its_address(release_with_no_listing);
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
    world.unmark(Owner::A);
    let before = world.state();
    let expected = ["AlreadyBound", "OtherOwner", "AlreadyBound", "OtherOwner"];
    for (op, answer) in OPS.into_iter().zip(expected) {
        world.refuses(op, true, answer);
    }
    assert!(world.state() == before, "{:?}", world.state());
}

/// A held VFIO group at [`X`] refuses the unlisted stale release with `VfioInUse`. With the group free, that
/// release unbinds the controller at [`X`] from `vfio-pci`.
#[test]
fn an_unlisted_stale_release_moves_another_owner_s_controller_unless_its_group_is_held() {
    let world = two_records_of_one_address();
    world.unmark(Owner::A);
    world.fixture.hold(&world.group_node(X));
    world.refuses(Op::Release(Owner::A), false, "VfioInUse");
    world.fixture.unhold(&world.group_node(X));
    let outcome = world.release(Owner::A, false);
    assert_eq!(outcome.answer, "ok");
    assert_eq!(outcome.end, Some(Released::Restored));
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
    world.unmark(Owner::A);
    let stale = world.release(Owner::A, true);
    assert_eq!(stale, released(&[(override_of(X), "\n".to_owned())]));
    assert_eq!(world.record(Owner::A), None);
}

#[test]
fn a_stale_release_writes_nothing_where_the_function_at_the_recorded_address_shows_another_mark() {
    for unlisted_owner in [false, true] {
        let world = match unlisted_owner {
            true => two_records_of_one_address(),
            false => {
                let mut world = World::detached(true);
                world.attach(V2, X);
                world
            }
        };
        if unlisted_owner {
            world.fixture.hold(&world.group_node(X));
        }
        let before = (world.record(Owner::B), world.driver(X));
        let stale = world.release(Owner::A, !unlisted_owner);
        assert_eq!(stale, taken(X, false), "unlisted owner {unlisted_owner}");
        assert_eq!(world.record(Owner::A), None);
        assert_eq!((world.record(Owner::B), world.driver(X)), before);
    }
    assert!(
        RELEASE_SCOPE
            .contains("with none there or with a function of another mark, is passed over"),
        "the printed scope names the address that this release passed over: {RELEASE_SCOPE}"
    );
    assert!(
        RELEASE_SCOPE.contains("leaves a device whose function has left its address"),
        "the printed scope names what this release left: {RELEASE_SCOPE}"
    );
}

#[test]
fn a_release_keeps_the_record_where_the_function_at_the_recorded_address_shows_no_mark() {
    let world = World::new();
    world.bound(Owner::A, true);
    let before = world.bytes(Owner::A);
    fs::write(world.fixture.host.pci(X).join(INSTANCE_MARK), "none\n").unwrap();
    let outcome = world.release(Owner::A, true);
    kept(
        &world,
        &before,
        &outcome,
        X,
        "a function that shows no mark",
    );
    assert_eq!(world.driver(X), on_vfio());
}

#[test]
fn a_detached_release_writes_nothing_where_another_volume_s_controller_stands_on_nvme_at_the_address()
 {
    for on_nvme in [true, false] {
        let mut world = World::detached(true);
        world.attach(V2, X);
        if !on_nvme {
            fs::remove_file(world.fixture.host.pci(X).join("driver")).unwrap();
        }
        let driver = world.driver(X);
        let outcome = world.call(Op::Detached(Owner::A), true);
        assert_eq!(outcome, taken(X, false), "on nvme {on_nvme}");
        assert_eq!(world.record(Owner::A), None, "on nvme {on_nvme}");
        assert_eq!(world.driver(X), driver, "on nvme {on_nvme}");
    }
    let mut world = World::detached(true);
    world.attach(V2, X);
    world.unmark(Owner::A);
    let before = world.bytes(Owner::A);
    let outcome = world.call(Op::Detached(Owner::A), true);
    kept(&world, &before, &outcome, X, "a record of format 4");
}

/// `Owner::B`'s idle [`V2`] controller occupies [`X`] on `vfio-pci`. When the release omits `Owner::B`'s
/// directory, reporting [`V1`] detached preserves the `vfio-pci` driver at [`X`] and both records.
#[test]
fn a_detached_release_writes_nothing_where_an_unlisted_owner_s_idle_controller_stands_at_the_address()
 {
    let world = two_records_of_one_address();
    let devices = |world: &World| (world.record(Owner::B), world.driver(X));
    let stood = devices(&world);
    let outcome = world.call(Op::Detached(Owner::A), false);
    assert_eq!(outcome, taken(X, false));
    assert_eq!(world.record(Owner::A), None);
    assert_eq!(devices(&world), stood);
    let world = two_records_of_one_address();
    world.unmark(Owner::A);
    let (before, state) = (world.bytes(Owner::A), world.state());
    let outcome = world.call(Op::Detached(Owner::A), false);
    kept(&world, &before, &outcome, X, "a record of format 4");
    assert!(world.state() == state, "{:?}", world.state());
}

/// When [`X`] is empty, a release reporting [`V1`] detached skips [`X`] and removes `Owner::A`'s record for
/// either value of `listed`.
#[test]
fn a_detached_release_skips_the_controller_that_left_and_removes_the_record() {
    for listed in [true, false] {
        let world = World::detached(listed);
        assert_eq!(world.call(Op::Detached(Owner::A), listed), skipped());
        assert_eq!(world.record(Owner::A), None, "listed {listed}");
    }
}

/// When the boot ID changes after the controller at [`X`] leaves, `release` returns `EarlierBoot` and retains
/// `Owner::A`'s record.
#[test]
fn a_release_of_an_earlier_boot_s_record_keeps_it_where_the_controller_left() {
    let world = World::rebooted();
    let before = world.bytes(Owner::A);
    let outcome = world.release(Owner::A, true);
    assert!(outcome.refused("EarlierBoot"), "{outcome:?}");
    let binder = world.tool(Owner::A);
    let named = binder.release_expecting(&[], V1, false).0;
    let kept =
        matches!(&named, Err(BindError::EarlierBoot(EarlierBoot::Device { bdf, .. })) if bdf == X);
    assert!(kept, "a release that names the volume alone: {named:?}");
    assert!(world.bytes(Owner::A) == before, "the record's bytes");
}

#[test]
fn a_detached_release_clears_an_earlier_boot_s_record_where_the_controller_left_and_no_controller_carries_its_serial()
 {
    for listed in [true, false] {
        let mut world = World::rebooted();
        world.attach(V2, Z);
        let outcome = world.call(Op::Detached(Owner::A), listed);
        let boot = BOOT.to_owned();
        let cleared = Outcome {
            end: Some(Released::Cleared { boot }),
            ..released(&[])
        };
        assert_eq!(outcome, cleared, "listed {listed}");
        assert_eq!(world.record(Owner::A), None, "listed {listed}");
        world.attach(V1, X);
        world.bound(Owner::A, listed);
        assert_eq!(world.record(Owner::A), names(V1, X), "listed {listed}");
    }
}

fn unmet(world: &World, what: &str) -> EarlierBoot {
    let before = world.bytes(Owner::A);
    let binder = world.tool(Owner::A);
    let ended = binder.release_expecting(&[], V1, true).0;
    assert_eq!(binder.kernel.writes.take(), [], "{what}: driver writes");
    assert_eq!(binder.kernel.runs.take(), [] as [String; 0], "{what}");
    assert!(world.bytes(Owner::A) == before, "{what}: the record");
    match ended {
        Err(BindError::EarlierBoot(unmet)) => unmet,
        ended => panic!("{what}: {ended:?}"),
    }
}

#[test]
fn a_detached_release_keeps_an_earlier_boot_s_record_where_its_volume_stands_at_another_address() {
    let mut world = World::rebooted();
    world.attach(V1, Z);
    let serial = |found| EarlierBoot::Serial {
        bdf: X.to_owned(),
        found,
    };
    assert_eq!(unmet(&world, "V1 at Z"), serial(Ok(Z.to_owned())));
    world.leave(Z);
    world.attach(V2, Z);
    world.fixture.mounts(&format!(
        "{ROOT}{SYSFS}tmpfs /sys/class/nvme tmpfs rw 0 0\n"
    ));
    let covered = IdentityError::Unverifiable("controllers");
    assert_eq!(unmet(&world, "a covered listing"), serial(Err(covered)));
}

#[test]
fn a_detached_release_admits_no_function_that_the_clear_refuses_at_the_recorded_address() {
    let mut world = World::rebooted();
    world.attach(V2, X);
    let device = format!("sys/bus/pci/devices/{X}/device");
    world.fixture.file(&device, "0x0065\n");
    let read = |unmet| match unmet {
        EarlierBoot::Device { bdf, pci, .. } => (bdf, pci),
        unmet => panic!("{unmet:?}"),
    };
    assert_eq!(
        read(unmet(&world, "another PCI pair")),
        (X.to_owned(), Some((0x1d0f, 0x0065)))
    );
    world.fixture.file(&device, "0x8061\n");
    let outcome = world.call(Op::Detached(Owner::A), true);
    let boot = BOOT.to_owned();
    assert_eq!(outcome.end, Some(Released::Cleared { boot }));
    assert_eq!((outcome.writes, outcome.commands), (vec![], vec![]));
    assert_eq!(world.driver(X).as_deref(), Some("nvme"));
}

#[test]
fn a_detached_release_holds_the_recorded_eni_of_an_earlier_boot_s_record_to_its_own_check() {
    let world = World::detached_with_eni();
    let boot = "proc/sys/kernel/random/boot_id";
    world.fixture.file(boot, &format!("{LATER_BOOT}\n"));
    let read = |unmet| match unmet {
        EarlierBoot::Device {
            bdf,
            kernel,
            driver,
            ..
        } => (bdf, kernel, driver),
        unmet => panic!("{unmet:?}"),
    };
    assert_eq!(
        read(unmet(&world, "the recorded ENI on vfio-pci")),
        (ENI_BDF.to_owned(), "ena", Some(Some("vfio-pci".to_owned())))
    );
    world.interface_on_ena(ENI_MAC);
    let outcome = world.call(Op::Detached(Owner::A), true);
    let boot = BOOT.to_owned();
    let cleared = Outcome {
        end: Some(Released::Cleared { boot }),
        ..released(&[])
    };
    assert_eq!(outcome, cleared, "the recorded ENI on ena");
    assert!(world.gone(Owner::A), "the record is removed");
}

#[test]
fn a_release_skips_the_recorded_eni_that_left_and_removes_the_record() {
    for marked in [true, false] {
        let world = World::with_eni();
        fs::remove_dir_all(world.fixture.host.pci(ENI_BDF)).unwrap();
        if !marked {
            world.unmark(Owner::A);
        }
        let outcome = world.release(Owner::A, true);
        let left = vec![left(ENI_BDF, true, false)];
        assert_eq!(outcome.end, Some(Released::Skipped { left }), "{outcome:?}");
        assert!(!outcome.writes.iter().any(on_eni), "{:?}", outcome.writes);
        assert_eq!(outcome.commands, [""; 0], "marked {marked}");
        assert_eq!(world.driver(X).as_deref(), Some("nvme"), "marked {marked}");
        assert!(
            world.gone(Owner::A),
            "marked {marked}: the record is removed"
        );
    }
}

#[test]
fn a_release_writes_nothing_where_another_interface_stands_on_vfio_pci_at_the_recorded_eni_s_address()
 {
    for held in [false, true] {
        let world = World::with_eni();
        world.mark(ENI_BDF, u64::MAX);
        if held {
            world.fixture.hold(&world.group_node(ENI_BDF));
        }
        let outcome = world.release(Owner::A, true);
        let left = vec![left(ENI_BDF, true, true)];
        assert_eq!(outcome.end, Some(Released::Skipped { left }), "{outcome:?}");
        assert!(!outcome.writes.iter().any(on_eni), "{:?}", outcome.writes);
        assert_eq!(outcome.commands, [""; 0], "held {held}");
        assert_eq!(world.driver(ENI_BDF), on_vfio(), "held {held}");
        assert_eq!(world.driver(X).as_deref(), Some("nvme"), "held {held}");
        assert!(world.gone(Owner::A), "held {held}: the record is removed");
    }
}

#[test]
fn a_bind_records_the_mark_that_each_function_shows_and_writes_format_5() {
    let world = World::new();
    world.mark(X, 41);
    world.mark(ENI_BDF, 42);
    let bound = bind_eni(&world.tool(Owner::A), Some(V1), &FakeMetadata::new()).unwrap();
    let marks = Marks {
        nvme: Some(InstanceMark::of(41)),
        eni: Some(InstanceMark::of(42)),
    };
    assert_eq!(bound.marks, marks);
    let text = String::from_utf8(world.bytes(Owner::A)).unwrap();
    assert!(text.starts_with("format=5\n"), "{text}");
    for line in ["\nnvme.mark=41\n", "\neni.mark=42\n"] {
        assert_eq!(text.matches(line).count(), 1, "{line:?} in {text}");
    }
}

#[test]
fn a_bind_writes_nothing_where_a_function_shows_no_mark() {
    let world = World::new();
    fs::write(world.fixture.host.pci(X).join(INSTANCE_MARK), "none\n").unwrap();
    let outcome = world.call(Op::Bind(Owner::A), true);
    assert!(outcome.refused("Unmarked"), "{outcome:?}");
    assert!(world.gone(Owner::A), "no record is written");
    assert_eq!(world.driver(X).as_deref(), Some("nvme"));
}

#[test]
fn a_bind_restores_its_device_where_the_function_shows_another_mark_behind_the_move() {
    let world = World::new();
    let binder = world.tool(Owner::A);
    let mark = world.fixture.host.pci(X).join(INSTANCE_MARK);
    let exchange = Box::new(move || fs::write(mark, "7\n").unwrap());
    (binder.kernel.after_write).replace(Some(("vfio-pci/bind", exchange)));
    let outcome = world.run(&binder, Op::Bind(Owner::A), true);
    assert_eq!(outcome.answer, "Exchanged", "{outcome:?}");
    let unbind = ("bus/pci/drivers/vfio-pci/unbind".to_owned(), X.to_owned());
    assert!(outcome.writes.contains(&unbind), "{:?}", outcome.writes);
    assert_eq!(world.driver(X).as_deref(), Some("nvme"));
    assert!(world.gone(Owner::A), "the record is removed");
}

/// `release` checks the recorded MAC when `ena` owns the function at the recorded PCI address. A different
/// MAC yields `Network` and leaves the driver state, command log, and `Owner::A`'s record unchanged.
#[test]
fn a_release_writes_nothing_where_another_interface_stands_on_ena_at_the_recorded_eni_s_address() {
    let world = World::with_eni();
    world.interface_on_ena(OTHER_MAC);
    let before = world.state();
    world.refuses(Op::Release(Owner::A), true, "Network");
    assert!(world.state() == before, "{:?}", world.state());
    world.interface_on_ena(ENI_MAC);
    let outcome = world.release(Owner::A, true);
    assert_eq!(
        (
            outcome.answer.as_str(),
            outcome.commands,
            world.gone(Owner::A)
        ),
        ("ok", ENI_REPLAY.map(str::to_owned).to_vec(), true),
        "the same release over the interface of the recorded MAC"
    );
    assert_eq!(world.driver(X).as_deref(), Some("nvme"));
}

/// Opening the `driver_override` FIFO for writing blocks until a reader opens it, so a reader controls when the
/// writer can restore the `driver` link. `release` answers `NotRecorded` for the ENI and leaves the driver
/// files, the command log and `Owner::A`'s record unchanged.
#[test]
fn a_release_writes_nothing_where_the_first_read_of_the_recorded_eni_s_driver_fails_under_another_mac()
 {
    use std::io::Write;
    let world = World::with_eni();
    world.interface_on_ena(OTHER_MAC);
    let function = world.fixture.host.pci(ENI_BDF);
    let (driver, recorded) = (function.join("driver"), function.join("driver_override"));
    let ena = fs::read_link(&driver).unwrap();
    fs::remove_file(&driver).unwrap();
    fs::write(&driver, "").unwrap();
    let unread = world.fixture.host.driver_link(ENI_BDF);
    assert_eq!(unread, None, "premise: the entry reads as no link");
    make_fifo(&recorded);
    let before = world.bytes(Owner::A);
    let outcome = std::thread::scope(|scope| {
        let writer = scope.spawn(|| {
            let sink = fs::OpenOptions::new().write(true).open(&recorded);
            fs::remove_file(&driver).unwrap();
            symlink(&ena, &driver).unwrap();
            fs::remove_file(&recorded).unwrap();
            fs::write(&recorded, "(null)\n").unwrap();
            drop(sink.map(|mut sink| sink.write_all(b"(null)\n")));
        });
        let outcome = world.release(Owner::A, true);
        let _reader = reader_of(&recorded);
        writer.join().unwrap();
        outcome
    });
    assert_eq!(
        world.driver(ENI_BDF).as_deref(),
        Some("ena"),
        "premise: a read behind the first names `ena`"
    );
    kept(
        &world,
        &before,
        &outcome,
        ENI_BDF,
        "a first driver read that fails",
    );
    world.refuses(Op::Release(Owner::A), true, "Network");
}

/// The name [`ENI_NETDEV`] passes from an interface of the recorded MAC on [`Z`] to the interface of
/// [`OTHER_MAC`] at the recorded address when the release ends its second listing of `class/net`. `release`
/// answers `Network` and preserves `Owner::A`'s record byte for byte.
#[test]
fn a_release_writes_nothing_where_the_listed_name_passes_to_another_mac_at_the_recorded_address() {
    exact_child::run(
        "bind::attachment_change_tests::a_release_writes_nothing_where_the_listed_name_passes_to_another_mac_at_the_recorded_address",
        CHILD_DEADLINE,
        a_name_passed_behind_its_listing_keeps_the_record,
    );
}

fn a_name_passed_behind_its_listing_keeps_the_record() {
    const ASIDE: &str = "eth7";
    let world = World::with_eni();
    world.interface_on_ena(OTHER_MAC);
    world.fixture.netdev(ASIDE, Z, ENI_MAC, 0x1003);
    let net = fs::canonicalize(world.fixture.host.sys.join("class/net")).unwrap();
    let class = HeldDirectory::open(&net).unwrap();
    let pass = || {
        class
            .exchange(OsStr::new(ENI_NETDEV), OsStr::new(ASIDE))
            .unwrap();
    };
    pass();
    let before = world.bytes(Owner::A);
    let mut reads = 0;
    let outcome = listened(
        &reporting(&[libc::SYS_getdents64]),
        || world.release(Owner::A, true),
        |call| {
            if opened_on(call).as_deref() == Some(net.as_path()) {
                reads += 1;
                if reads == 4 {
                    pass();
                }
            }
            None
        },
    );
    assert!(outcome.refused("Network"), "{outcome:?}");
    assert!(world.bytes(Owner::A) == before, "the record's bytes");
    assert_eq!(
        reads, 200,
        "premise: each of the release's 50 lookups listed the class twice, in two reads a listing, so the \
         first lookup read the recorded MAC under the name in both listings before the name passed"
    );
}

/// The ENI's network device becomes visible in `class/net` after `release` binds the ENI to `ena`. `release`
/// then finds the device and replays its network state.
#[test]
fn a_release_finds_the_network_device_of_an_eni_on_vfio_pci_behind_its_bind_to_ena() {
    let world = World::with_eni();
    let device = world.fixture.host.sys.join("class/net").join(ENI_NETDEV);
    let aside = world.fixture.root.join("unregistered");
    fs::rename(&device, &aside).unwrap();
    let binder = world.tool(Owner::A);
    let registers = Box::new(move || fs::rename(&aside, &device).unwrap());
    (binder.kernel.after_write).replace(Some(("ena/bind", registers)));
    let outcome = world.run(&binder, Op::Release(Owner::A), true);
    assert_eq!(
        (
            outcome.answer.as_str(),
            outcome.commands,
            world.gone(Owner::A)
        ),
        ("ok", ENI_REPLAY.map(str::to_owned).to_vec(), true),
        "{:?}",
        outcome.writes
    );
}

/// The action models PCI address reuse: a different function occupies [`ENI_BDF`] while the driver name
/// remains `ena`.
fn another_function_takes_the_eni_s_address(world: &World) -> impl FnOnce() + 'static {
    let (root, host) = (world.fixture.root.clone(), world.fixture.host.clone());
    move || {
        let address = host.pci(ENI_BDF);
        fs::rename(&address, root.join("left")).unwrap();
        fs::create_dir(&address).unwrap();
        fs::write(address.join("vendor"), "0x1d0f\n").unwrap();
        fs::write(address.join("device"), "0xec20\n").unwrap();
        fs::write(address.join("driver_override"), "(null)\n").unwrap();
        symlink(host.sys.join("bus/pci/drivers/ena"), address.join("driver")).unwrap();
    }
}

#[test]
fn a_release_writes_no_override_to_a_function_exchanged_at_the_recorded_eni_s_address_behind_its_checks()
 {
    let world = World::with_eni();
    world.interface_on_ena(ENI_MAC);
    let binder = world.tool(Owner::A);
    let exchange = Box::new(another_function_takes_the_eni_s_address(&world));
    (binder.kernel.during_run).replace(Some(("ip -V".into(), exchange)));
    let before = world.bytes(Owner::A);
    let outcome = world.run(&binder, Op::Release(Owner::A), true);
    assert!(
        !outcome.writes.iter().any(on_eni),
        "the writes at the ENI's address: {outcome:?}"
    );
    assert_eq!(outcome.answer, "Changed", "{outcome:?}");
    assert!(world.bytes(Owner::A) == before, "the record's bytes");
}

#[test]
fn a_release_writes_nothing_where_a_function_takes_the_recorded_eni_s_address_behind_its_driver_read()
 {
    let world = World::with_eni();
    world.interface_on_ena(OTHER_MAC);
    let binder = world.tool(Owner::A);
    let exchange = another_function_takes_the_eni_s_address(&world);
    let mac = (world.fixture.host.sys).join(format!("class/net/{ENI_NETDEV}/address"));
    binder.kernel.on_settle.borrow_mut().push(Box::new(move || {
        exchange();
        fs::write(mac, format!("{ENI_MAC}\n")).unwrap();
    }));
    let before = world.bytes(Owner::A);
    let outcome = world.run(&binder, Op::Release(Owner::A), true);
    assert!(outcome.refused("Changed"), "{outcome:?}");
    assert!(world.bytes(Owner::A) == before, "the record's bytes");
    assert!(
        binder.kernel.on_settle.borrow().is_empty(),
        "premise: the exchange ran at the release's first settle"
    );
}

impl World {
    fn restarted(&mut self, places: &[(&str, &'static str)]) {
        let stood: Vec<&'static str> = self.at.keys().copied().collect();
        for bdf in stood {
            self.leave(bdf);
        }
        for &(volume, bdf) in places {
            self.attach(volume, bdf);
        }
        let boot = "proc/sys/kernel/random/boot_id";
        self.fixture.file(boot, &format!("{LATER_BOOT}\n"));
    }

    fn two_owners() -> Self {
        let mut world = Self::new();
        world.attach(V2, Z);
        world.bound(Owner::A, true);
        world.bound(Owner::B, true);
        world
    }
}

fn on_vfio() -> Option<String> {
    Some("vfio-pci".to_owned())
}

fn blocked(record: &OtherRecord, bdf: &str) -> Option<String> {
    Some(format!("{bdf} {record:?}"))
}

fn earlier(at: &str) -> OtherRecord {
    let (boot, at) = (BOOT.to_owned(), at.to_owned());
    OtherRecord::Named { boot, at }
}

#[test]
fn two_owners_whose_volumes_exchanged_their_addresses_behind_a_stop_both_bind_over_their_records() {
    let mut world = World::two_owners();
    world.restarted(&[(V1, Z), (V2, X)]);
    assert_eq!(
        (world.record(Owner::A), world.record(Owner::B)),
        (names(V1, X), names(V2, Z)),
        "premise: each record of the earlier boot names the address the other's volume stands at"
    );
    for owner in [Owner::A, Owner::B] {
        let outcome = world.call(Op::Earlier(owner), true);
        assert_eq!(outcome.answer, "ok", "{owner:?}: {outcome:?}");
    }
    assert_eq!(
        (world.record(Owner::A), world.record(Owner::B)),
        (names(V1, Z), names(V2, X))
    );
    assert_eq!((world.driver(Z), world.driver(X)), (on_vfio(), on_vfio()));
}

#[test]
fn a_bind_over_an_earlier_boot_s_record_of_format_5_records_the_mark_the_running_boot_shows() {
    let mut world = World::new();
    world.mark(X, 41);
    world.bound(Owner::A, true);
    let path = mappings_path(&world.dir(Owner::A));
    let earlier = Mappings::read(&path).unwrap();
    assert_eq!(earlier.marks.nvme, Some(InstanceMark::of(41)));
    world.restarted(&[(V1, X)]);
    let shown = world.fixture.host.instance_mark(X);
    assert!(shown.is_some() && shown != earlier.marks.nvme, "{shown:?}");
    let failing = world.tool(Owner::A);
    failing.kernel.fail.replace(Some("vfio-pci/bind"));
    let refused = world.run(&failing, Op::Earlier(Owner::A), true);
    assert_eq!(refused.answer, "Step", "{refused:?}");
    let kept = Mappings::read(&path).unwrap();
    assert_eq!(
        kept.boot, earlier.boot,
        "a record of the earlier boot stands"
    );
    assert_eq!(world.driver(X).as_deref(), Some("nvme"));
    let bound = world.call(Op::Earlier(Owner::A), true);
    assert_eq!(bound.answer, "ok", "{bound:?}");
    let now = Mappings::read(&path).unwrap();
    assert_eq!((now.boot.as_str(), now.marks.nvme), (LATER_BOOT, shown));
    assert_eq!(world.driver(X), on_vfio());
}

#[test]
fn the_boot_s_run_binds_the_owner_who_stays_behind_a_reboot_at_each_act_of_a_planned_leaving() {
    let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR"));
    let page = root.join("../../docs/runbooks/failover/RB-retirement.md");
    let page = fs::read_to_string(page).unwrap();
    let page: Vec<&str> = page.split_whitespace().collect();
    let page = page.join(" ");
    let (_, planned) = page.split_once("A leaving that is planned").unwrap();
    let (planned, _) = (planned.split_once("Behind a detach that the listing confirms")).unwrap();
    let mut acts = [
        "is passed to an owner who stays, or taken off",
        "make the release",
        "then detach",
    ];
    acts.sort_by_key(|act| planned.find(act).expect(act));
    for made in 0..=acts.len() {
        let mut world = World::two_owners();
        let mut served = Owner::A;
        let mut attached = vec![(V2, Z), (V1, X)];
        for act in &acts[..made] {
            match *act {
                "make the release" => {
                    let outcome = world.release(Owner::A, true);
                    assert_eq!(
                        outcome.end,
                        Some(Released::Restored),
                        "premise: {outcome:?}"
                    );
                }
                "then detach" => {
                    world.leave(X);
                    attached.truncate(1);
                }
                _ => served = Owner::B,
            }
        }
        world.restarted(&attached);
        let run = world.call(Op::Earlier(served), true);
        let last = acts[..made].last();
        assert_eq!(
            run.answer, "ok",
            "the run for {served:?} behind {last:?}: {run:?}"
        );
        if served == Owner::B {
            assert_eq!(world.driver(Z), on_vfio(), "behind {last:?}");
        }
    }
}

#[test]
fn a_volume_at_the_address_of_another_owner_s_departed_volume_binds_and_releases_beside_that_record()
 {
    let mut world = World::two_owners();
    world.restarted(&[(V1, Z)]);
    let stale = world.bytes(Owner::B);
    let bound = world.call(Op::Earlier(Owner::A), true);
    assert_eq!(bound.answer, "ok", "{bound:?}");
    assert_eq!(
        (world.record(Owner::A), world.driver(Z)),
        (names(V1, Z), on_vfio())
    );
    let outcome = world.release(Owner::A, true);
    assert_eq!(outcome.end, Some(Released::Restored), "{outcome:?}");
    assert_eq!(world.driver(Z).as_deref(), Some("nvme"));
    assert!(world.gone(Owner::A), "the released record");
    assert!(world.bytes(Owner::B) == stale, "the other owner's record");
    world.refuses(Op::Earlier(Owner::B), true, "Identity");
}

#[test]
fn a_bind_refuses_a_volume_that_another_owner_s_record_of_an_earlier_boot_names_at_another_address()
{
    let mut world = World::new();
    world.bound(Owner::A, true);
    let record = world.bytes(Owner::A);
    assert_eq!(world.release(Owner::A, true).answer, "ok");
    record_at(mappings_path(&world.dir(Owner::B)), &record).unwrap();
    world.restarted(&[(V1, Z)]);
    let before = world.records();
    let outcome = world.call(Op::Bind(Owner::A), true);
    assert!(outcome.refused("OtherOwner"), "{outcome:?}");
    assert_eq!(outcome.named, blocked(&earlier(X), Z));
    assert!(world.records() == before, "each record's bytes");
    assert_eq!(world.driver(Z).as_deref(), Some("nvme"));
    fs::remove_file(mappings_path(&world.dir(Owner::B))).unwrap();
    world.bound(Owner::A, true);
    assert_eq!(
        world.record(Owner::A),
        names(V1, Z),
        "control: the same bind beside a directory with no record"
    );
}

#[test]
fn a_bind_refuses_at_an_address_that_another_owner_s_record_of_the_running_boot_names_for_another_volume()
 {
    let mut world = World::new();
    world.leave(X);
    world.attach(V2, X);
    world.bound(Owner::B, false);
    world.leave(X);
    world.attach(V1, X);
    assert_eq!(world.record(Owner::B), names(V2, X), "premise");
    let before = world.records();
    let outcome = world.call(Op::Bind(Owner::A), true);
    assert!(outcome.refused("OtherOwner"), "{outcome:?}");
    assert_eq!(outcome.named, blocked(&OtherRecord::Running, X));
    assert!(world.records() == before, "each record's bytes");
    fs::remove_file(world.fixture.root.join("proc/sys/kernel/random/boot_id")).unwrap();
    world.refuses(Op::Bind(Owner::A), true, "Host");
}

#[test]
fn a_release_keeps_its_record_where_the_volume_of_another_owner_s_earlier_record_stands_on_nvme_at_the_address()
 {
    let mut world = World::new();
    world.leave(X);
    world.attach(V2, X);
    world.bound(Owner::B, false);
    world.restarted(&[(V1, X)]);
    world.bound(Owner::A, true);
    world.leave(X);
    world.attach(V2, X);
    world.unmark(Owner::A);
    let before = world.records();
    let outcome = world.release(Owner::A, true);
    assert!(outcome.refused("OtherOwner"), "{outcome:?}");
    let boot = BOOT.to_owned();
    assert_eq!(outcome.named, blocked(&OtherRecord::Unheld { boot }, X));
    assert!(world.records() == before, "each record's bytes");
    assert_eq!(world.driver(X).as_deref(), Some("nvme"));
    world.attach(V1, Z);
    let outcome = world.release(Owner::A, true);
    let boot = BOOT.to_owned();
    assert_eq!(
        outcome.named,
        blocked(&OtherRecord::Unheld { boot }, X),
        "the recorded volume stands on nvme at another address: {outcome:?}"
    );
}

const OTHER_ENI: &str = "eni-0fedcba9876543210";

impl World {
    fn bound_at_a_departed_volume_s_address() -> Self {
        let mut world = Self::new();
        world.leave(X);
        world.attach(V2, X);
        world.bound(Owner::B, false);
        world.restarted(&[(V1, X)]);
        world.bound(Owner::A, true);
        world
    }

    fn copied(&self, owner: Owner, change: impl FnOnce(&mut Mappings)) -> Vec<u8> {
        use std::os::unix::fs::PermissionsExt;
        let from = match owner {
            Owner::A => Owner::B,
            Owner::B => Owner::A,
        };
        let mut record = Mappings::read(&mappings_path(&self.dir(from))).unwrap();
        change(&mut record);
        let path = mappings_path(&self.dir(owner));
        record.write(&path).unwrap();
        fs::set_permissions(&path, fs::Permissions::from_mode(0o644)).unwrap();
        self.bytes(owner)
    }
}

fn cleared() -> Option<Released> {
    let boot = BOOT.to_owned();
    Some(Released::Cleared { boot })
}

fn another_volume_and_eni_of_an_earlier_boot(record: &mut Mappings) {
    record.boot = LATER_BOOT.to_owned();
    let nvme = record.nvme.as_mut().unwrap();
    (nvme.volume, nvme.serial) = (V2.to_owned(), V2.replacen('-', "", 1));
    record.eni.as_mut().unwrap().eni.id = OTHER_ENI.to_owned();
}

#[test]
fn a_release_that_failed_behind_its_driver_restores_runs_again_beside_an_earlier_record_of_its_addresses()
 {
    let world = World::with_eni();
    let dead = world.copied(Owner::B, another_volume_and_eni_of_an_earlier_boot);
    let before = world.bytes(Owner::A);
    let failing = world.tool(Owner::A);
    let batch = [None].into();
    (failing.kernel.queued.borrow_mut()).insert(ENI_REPLAY[2].into(), batch);
    let failed = world.run(&failing, Op::Release(Owner::A), true);
    assert_eq!(failed.answer, "Step", "{failed:?}");
    assert_eq!(
        [X, ENI_BDF].map(|bdf| world.driver(bdf)),
        [Some("nvme".to_owned()), Some("ena".to_owned())],
        "premise: the failed release returned each device to its kernel driver"
    );
    assert!(world.bytes(Owner::A) == before, "the kept record's bytes");
    let retried = world.release(Owner::A, true);
    assert_eq!(retried.end, Some(Released::Restored), "{retried:?}");
    assert_eq!(retried.commands, ENI_REPLAY, "the second release's replay");
    assert!(world.gone(Owner::A), "the released record");
    assert!(world.bytes(Owner::B) == dead, "the other owner's record");
}

#[test]
fn a_release_of_a_marked_record_restores_its_eni_from_no_driver_beside_another_owner_s_earlier_record()
 {
    let world = World::with_eni();
    world.copied(Owner::B, another_volume_and_eni_of_an_earlier_boot);
    let failing = world.tool(Owner::A);
    failing.kernel.fail.replace(Some("ena/bind"));
    let failed = world.run(&failing, Op::Release(Owner::A), true);
    assert_eq!(failed.answer, "Step", "{failed:?}");
    assert_eq!(
        [X, ENI_BDF].map(|bdf| world.driver(bdf)),
        [Some("nvme".to_owned()), None],
        "premise: the failed release left the ENI on no driver"
    );
    let dead = world.bytes(Owner::B);
    let retried = world.release(Owner::A, true);
    assert_eq!(retried.end, Some(Released::Restored), "{retried:?}");
    assert_eq!(world.driver(ENI_BDF).as_deref(), Some("ena"));
    assert!(world.gone(Owner::A), "the released record");
    assert!(world.bytes(Owner::B) == dead, "the other owner's record");
}

#[test]
fn a_release_keeps_its_record_where_its_eni_stands_on_no_driver_at_an_address_of_another_owner_s_earlier_record()
 {
    let world = World::with_eni();
    world.unmark(Owner::A);
    world.copied(Owner::B, another_volume_and_eni_of_an_earlier_boot);
    let failing = world.tool(Owner::A);
    failing.kernel.fail.replace(Some("ena/bind"));
    let failed = world.run(&failing, Op::Release(Owner::A), true);
    assert_eq!(failed.answer, "Step", "{failed:?}");
    assert_eq!(
        [X, ENI_BDF].map(|bdf| world.driver(bdf)),
        [Some("nvme".to_owned()), None],
        "premise: the failed release left the ENI on no driver"
    );
    assert_eq!(
        world.fixture.host.driver_override(ENI_BDF).flatten(),
        Some("ena".to_owned()),
        "premise: under the override its restore wrote ahead of the refused bind"
    );
    let before = world.records();
    let outcome = world.release(Owner::A, true);
    assert!(outcome.refused("OtherOwner"), "{outcome:?}");
    let boot = LATER_BOOT.to_owned();
    assert_eq!(
        outcome.named,
        blocked(&OtherRecord::Unheld { boot }, ENI_BDF),
        "the controller on nvme carries the recorded serial, and the ENI is read on no driver"
    );
    assert!(world.records() == before, "each record's bytes");
    world.copied(Owner::B, |record| {
        record.boot = LATER_BOOT.to_owned();
        record.eni.as_mut().unwrap().eni.id = OTHER_ENI.to_owned();
    });
    let mixed = world.release(Owner::A, true);
    let boot = LATER_BOOT.to_owned();
    assert_eq!(
        mixed.named,
        blocked(&OtherRecord::Unheld { boot }, ENI_BDF),
        "an earlier record of the release's own volume and of another ENI: {mixed:?}"
    );
    let told = world.call(Op::Detached(Owner::A), true);
    let boot = LATER_BOOT.to_owned();
    assert_eq!(
        told.named,
        blocked(&OtherRecord::Unheld { boot }, ENI_BDF),
        "--detached speaks for the controller alone: {told:?}"
    );
    let own = format!("sys/bus/pci/devices/{ENI_BDF}/driver_override");
    world.fixture.file(&own, "vfio-pci\n");
    let killed = world.release(Owner::A, true);
    assert_eq!(
        killed.end,
        Some(Released::Restored),
        "the ENI on no driver under its bind's override: {killed:?}"
    );
}

#[test]
fn a_detached_release_skips_a_controller_that_left_an_address_of_another_owner_s_earlier_record() {
    let mut world = World::bound_at_a_departed_volume_s_address();
    world.leave(X);
    world.unmark(Owner::A);
    let before = world.records();
    let outcome = world.release(Owner::A, true);
    assert!(outcome.refused("OtherOwner"), "{outcome:?}");
    let boot = BOOT.to_owned();
    assert_eq!(
        outcome.named,
        blocked(&OtherRecord::Unheld { boot }, X),
        "a release that is not told of the detach"
    );
    assert!(world.records() == before, "each record's bytes");
    let dead = world.bytes(Owner::B);
    let outcome = world.call(Op::Detached(Owner::A), true);
    assert_eq!(outcome, skipped());
    assert!(world.gone(Owner::A), "the released record");
    assert!(world.bytes(Owner::B) == dead, "the other owner's record");
}

#[test]
fn a_clear_passes_a_record_of_the_running_boot_that_names_its_address_for_another_volume() {
    let mut world = World::bound_at_a_departed_volume_s_address();
    assert_eq!(world.driver(X), on_vfio(), "premise");
    world.refuses(Op::Release(Owner::B), true, "EarlierBoot");
    world.leave(X);
    world.attach(V1, X);
    let serving = world.bytes(Owner::A);
    let outcome = world.release(Owner::B, true);
    assert_eq!(outcome.end, cleared(), "{outcome:?}");
    assert!(outcome.writes.is_empty() && outcome.commands.is_empty());
    assert!(world.gone(Owner::B), "the cleared record");
    assert!(world.bytes(Owner::A) == serving, "the other owner's record");
    assert_eq!(world.release(Owner::A, true).answer, "ok");
}

impl World {
    fn named_by_two_records(places: &[(&str, &'static str)]) -> Self {
        let mut world = Self::new();
        world.bound(Owner::A, true);
        world.copied(Owner::B, |_| ());
        assert_eq!(world.release(Owner::A, false).answer, "ok");
        world.restarted(places);
        world.bound(Owner::A, false);
        world
    }
}

#[test]
fn a_release_passes_another_owner_s_earlier_record_that_names_its_volume_at_another_address() {
    let world = World::named_by_two_records(&[(V1, Z), (V2, X)]);
    assert_eq!(
        (world.record(Owner::A), world.record(Owner::B)),
        (names(V1, Z), names(V1, X)),
        "premise: the record of the earlier boot names the released record's volume at another address"
    );
    let old = world.bytes(Owner::B);
    let outcome = world.release(Owner::A, true);
    assert_eq!(outcome.end, Some(Released::Restored), "{outcome:?}");
    assert_eq!(world.driver(Z).as_deref(), Some("nvme"));
    assert!(world.gone(Owner::A), "the released record");
    assert!(world.bytes(Owner::B) == old, "the other owner's record");
    let outcome = world.release(Owner::B, true);
    assert_eq!(outcome.end, cleared(), "behind that release: {outcome:?}");
    assert!(
        RELEASE_SCOPE.contains(
            "unless that record is of an earlier boot and either names the release's own device"
        ),
        "the printed scope says what this release passed: {RELEASE_SCOPE}"
    );
}

#[test]
fn a_clear_passes_a_record_of_the_running_boot_that_names_its_volume_at_another_address() {
    let world = World::named_by_two_records(&[(V1, Z), (V2, X)]);
    let serving = world.bytes(Owner::A);
    let outcome = world.release(Owner::B, true);
    assert_eq!(outcome.end, cleared(), "{outcome:?}");
    assert!(outcome.writes.is_empty() && outcome.commands.is_empty());
    assert!(
        RELEASE_SCOPE.contains("over a record of an earlier boot it restores no device"),
        "the printed scope names what this clear left: {RELEASE_SCOPE}"
    );
    assert!(world.gone(Owner::B), "the cleared record");
    assert!(world.bytes(Owner::A) == serving, "the other owner's record");
    assert_eq!(world.driver(Z), on_vfio());
    let outcome = world.release(Owner::A, true);
    assert_eq!(outcome.end, Some(Released::Restored), "{outcome:?}");
}

#[test]
fn a_release_passes_another_owner_s_earlier_record_of_its_volume_at_its_address_where_the_controller_left()
 {
    let mut world = World::named_by_two_records(&[(V1, X)]);
    assert_eq!(
        (world.record(Owner::A), world.record(Owner::B)),
        (names(V1, X), names(V1, X)),
        "premise: both records name one volume at one address"
    );
    world.leave(X);
    let old = world.bytes(Owner::B);
    assert_eq!(world.release(Owner::A, true), skipped());
    assert!(world.gone(Owner::A), "the released record");
    assert!(world.bytes(Owner::B) == old, "the other owner's record");
}

#[test]
fn a_clear_passes_another_owner_s_earlier_record_that_names_its_address_for_another_volume() {
    let mut world = World::new();
    world.leave(X);
    world.attach(V2, X);
    world.bound(Owner::B, false);
    world.leave(X);
    world.attach(V1, X);
    world.bound(Owner::A, false);
    world.restarted(&[(V1, X)]);
    assert_eq!(
        (world.record(Owner::A), world.record(Owner::B)),
        (names(V1, X), names(V2, X)),
        "premise: two records of the earlier boot name one address"
    );
    for owner in [Owner::B, Owner::A] {
        let outcome = world.release(owner, true);
        assert_eq!(outcome.end, cleared(), "{owner:?}: {outcome:?}");
        assert!(outcome.writes.is_empty(), "{owner:?}: {outcome:?}");
    }
    assert_eq!(world.driver(X).as_deref(), Some("nvme"));
}

#[test]
fn a_release_restores_a_controller_on_no_driver_under_its_bind_s_override_beside_an_earlier_record_of_its_address()
 {
    let world = World::bound_at_a_departed_volume_s_address();
    let dead = world.bytes(Owner::B);
    let host = &world.fixture.host;
    fs::remove_file(host.pci(X).join("driver")).unwrap();
    fs::remove_dir_all(host.sys.join("class/nvme").join(&world.at[X])).unwrap();
    assert_eq!(
        (world.driver(X), host.driver_override(X).flatten()),
        (None, on_vfio()),
        "premise: the state behind a bind that was killed between its unbind and its bind"
    );
    let outcome = world.release(Owner::A, true);
    assert_eq!(outcome.end, Some(Released::Restored), "{outcome:?}");
    assert_eq!(world.driver(X).as_deref(), Some("nvme"));
    assert!(world.gone(Owner::A), "the released record");
    assert!(world.bytes(Owner::B) == dead, "the other owner's record");
}

#[test]
fn a_release_passes_over_a_function_that_left_an_address_another_owner_s_earlier_record_names() {
    let mut world = World::new();
    world.leave(X);
    world.attach(V2, X);
    world.bound(Owner::B, false);
    world.restarted(&[(V1, X)]);
    world.bound(Owner::A, true);
    world.leave(X);
    world.attach(V2, X);
    let dead = world.bytes(Owner::B);
    assert_eq!(world.release(Owner::A, true), taken(X, false));
    assert!(world.gone(Owner::A), "another volume at the address");
    assert!(world.bytes(Owner::B) == dead, "the other owner's record");
    assert_eq!(world.driver(X).as_deref(), Some("nvme"));

    let mut world = World::bound_at_a_departed_volume_s_address();
    world.leave(X);
    let dead = world.bytes(Owner::B);
    assert_eq!(world.release(Owner::A, true), skipped());
    assert!(world.gone(Owner::A), "an empty address");
    assert!(world.bytes(Owner::B) == dead, "the other owner's record");
}

#[test]
fn a_release_skips_its_eni_that_left_an_address_another_owner_s_earlier_record_names() {
    for marked in [true, false] {
        let world = World::with_eni();
        let dead = world.copied(Owner::B, another_volume_and_eni_of_an_earlier_boot);
        fs::remove_dir_all(world.fixture.host.pci(ENI_BDF)).unwrap();
        if !marked {
            world.unmark(Owner::A);
            let before = world.records();
            let outcome = world.release(Owner::A, true);
            assert!(outcome.refused("OtherOwner"), "{outcome:?}");
            let boot = LATER_BOOT.to_owned();
            let unheld = blocked(&OtherRecord::Unheld { boot }, ENI_BDF);
            assert_eq!(outcome.named, unheld, "a record of format 4");
            assert!(world.records() == before, "each record's bytes");
            continue;
        }
        let outcome = world.release(Owner::A, true);
        let left = vec![left(ENI_BDF, true, false)];
        assert_eq!(outcome.end, Some(Released::Skipped { left }), "{outcome:?}");
        assert!(!outcome.writes.iter().any(on_eni), "{:?}", outcome.writes);
        assert_eq!(outcome.commands, [""; 0]);
        assert_eq!(world.driver(X).as_deref(), Some("nvme"));
        assert!(world.gone(Owner::A), "the released record");
        assert!(world.bytes(Owner::B) == dead, "the other owner's record");
    }
}

#[test]
fn a_listed_release_passes_over_the_function_of_another_owner_s_record_of_the_running_boot() {
    let world = two_records_of_one_address();
    world.refuses(Op::Bind(Owner::A), true, "AlreadyBound");
    let stood = (world.record(Owner::B), world.driver(X));
    assert_eq!(world.release(Owner::A, true), taken(X, false));
    assert_eq!(world.record(Owner::A), None);
    assert_eq!((world.record(Owner::B), world.driver(X)), stood);
    let outcome = world.release(Owner::B, true);
    assert_eq!(outcome.end, Some(Released::Restored), "{outcome:?}");
    assert_eq!(world.driver(X).as_deref(), Some("nvme"));
}

#[test]
fn a_release_passes_over_a_function_that_left_while_another_process_holds_the_address_s_device_lock()
 {
    let world = two_records_of_one_address();
    let serving = world.fixture.lock_device(X);
    world.refuses(Op::Release(Owner::B), true, "Lock");
    assert_eq!(world.release(Owner::A, true), taken(X, false));
    assert_eq!(world.record(Owner::A), None);
    assert_eq!(world.driver(X), on_vfio());
    drop(serving);

    let world = World::with_eni();
    world.mark(ENI_BDF, u64::MAX);
    let serving = world.fixture.lock_device(ENI_BDF);
    let outcome = world.release(Owner::A, true);
    let left = vec![left(ENI_BDF, true, true)];
    assert_eq!(outcome.end, Some(Released::Skipped { left }), "{outcome:?}");
    assert!(!outcome.writes.iter().any(on_eni), "{:?}", outcome.writes);
    assert_eq!(world.driver(X).as_deref(), Some("nvme"));
    assert!(world.gone(Owner::A), "the released record");
    drop(serving);
}

#[test]
fn a_release_of_an_earlier_boot_s_record_compares_no_mark_with_the_function_at_its_address() {
    for shown in [41, 42] {
        let mut world = World::new();
        world.mark(X, 41);
        world.bound(Owner::A, true);
        world.restarted(&[(V2, X)]);
        world.mark(X, shown);
        let serving = world.fixture.lock_device(X);
        world.refuses(Op::Release(Owner::A), true, "Lock");
        drop(serving);
        let outcome = world.release(Owner::A, true);
        let ended = Outcome {
            end: cleared(),
            ..released(&[])
        };
        assert_eq!(outcome, ended, "the host shows {shown}");
        assert!(world.gone(Owner::A), "the host shows {shown}");
        assert_eq!(world.driver(X).as_deref(), Some("nvme"));
    }
    let world = World::new();
    world.mark(X, 41);
    world.bound(Owner::A, true);
    let boot = "proc/sys/kernel/random/boot_id";
    world.fixture.file(boot, &format!("{LATER_BOOT}\n"));
    world.mark(X, 42);
    world.refuses(Op::Release(Owner::A), true, "EarlierBoot");
    assert_eq!(world.driver(X), on_vfio());
}

fn another_controller_takes(world: &World, bdf: &'static str) -> impl FnOnce() + 'static {
    let (root, host) = (world.fixture.root.clone(), world.fixture.host.clone());
    move || {
        let address = host.pci(bdf);
        fs::rename(&address, root.join("left")).unwrap();
        fs::create_dir(&address).unwrap();
        fs::write(address.join("vendor"), "0x1d0f\n").unwrap();
        fs::write(address.join("device"), "0x8061\n").unwrap();
        fs::write(address.join("driver_override"), "(null)\n").unwrap();
        fs::write(address.join(INSTANCE_MARK), "7\n").unwrap();
        symlink(
            host.sys.join("bus/pci/drivers/nvme"),
            address.join("driver"),
        )
        .unwrap();
    }
}

#[test]
fn a_bind_writes_nothing_to_a_function_that_takes_the_address_between_its_driver_writes() {
    for (behind, sent) in [("driver_override", 1), ("nvme/unbind", 2)] {
        let world = World::new();
        let binder = world.tool(Owner::A);
        let exchange = Box::new(another_controller_takes(&world, X));
        (binder.kernel.after_write).replace(Some((behind, exchange)));
        let outcome = world.run(&binder, Op::Bind(Owner::A), true);
        assert_eq!(outcome.answer, "Unrestored", "behind {behind}: {outcome:?}");
        assert_eq!(outcome.writes.len(), sent, "behind {behind}: {outcome:?}");
        let host = &world.fixture.host;
        assert_eq!(
            (world.driver(X), host.driver_override(X).flatten()),
            (Some("nvme".to_owned()), None),
            "behind {behind}: the function that took the address"
        );
        assert_eq!(world.release(Owner::A, true), taken(X, false));
        assert!(world.gone(Owner::A), "behind {behind}");
    }
}

#[test]
fn a_bind_moves_nothing_where_a_function_shows_another_mark_behind_its_second_capture() {
    let world = World::new();
    let mark = world.fixture.host.pci(X).join(INSTANCE_MARK);
    let exchange = ahead_of("secondCapture", move || fs::write(mark, "7\n").unwrap());
    let outcome = world.call(Op::Bind(Owner::A), true);
    drop(exchange);
    assert!(outcome.refused("Exchanged"), "{outcome:?}");
    assert!(world.gone(Owner::A), "the record is removed");
    assert_eq!(world.driver(X).as_deref(), Some("nvme"));

    let world = World::new();
    let binder = world.tool(Owner::A);
    let mark = world.fixture.host.pci(ENI_BDF).join(INSTANCE_MARK);
    let exchange = ahead_of("secondCapture", move || fs::write(mark, "7\n").unwrap());
    let refused = bind_eni(&binder, None, &FakeMetadata::new());
    drop(exchange);
    let at = ENI_BDF.to_owned();
    assert!(
        matches!(&refused, Err(BindError::Exchanged { bdf }) if *bdf == at),
        "{refused:?}"
    );
    assert_eq!(binder.kernel.writes.take(), []);
    assert!(world.gone(Owner::A), "the record is removed");
    assert_eq!(world.driver(ENI_BDF).as_deref(), Some("ena"));
}

#[test]
fn a_bind_holds_the_interface_to_its_mark_as_it_holds_the_controller() {
    let world = World::new();
    let binder = world.tool(Owner::A);
    let mark = world.fixture.host.pci(ENI_BDF).join(INSTANCE_MARK);
    let exchange = Box::new(move || fs::write(mark, "7\n").unwrap());
    (binder.kernel.after_write).replace(Some(("vfio-pci/bind", exchange)));
    let refused = bind_eni(&binder, None, &FakeMetadata::new());
    let at = ENI_BDF.to_owned();
    assert!(
        matches!(&refused, Err(BindError::Exchanged { bdf }) if *bdf == at),
        "{refused:?}"
    );
    let unbind = ("bus/pci/drivers/vfio-pci/unbind".to_owned(), at);
    let writes = binder.kernel.writes.take();
    assert!(writes.contains(&unbind), "{writes:?}");
    assert_eq!(world.driver(ENI_BDF).as_deref(), Some("ena"));
    assert!(world.gone(Owner::A), "the record is removed");

    let world = World::new();
    let binder = world.tool(Owner::A);
    fs::write(
        world.fixture.host.pci(ENI_BDF).join(INSTANCE_MARK),
        "none\n",
    )
    .unwrap();
    let refused = bind_eni(&binder, Some(V1), &FakeMetadata::new());
    let at = ENI_BDF.to_owned();
    assert!(
        matches!(&refused, Err(BindError::Unmarked { bdf }) if *bdf == at),
        "{refused:?}"
    );
    assert_eq!(binder.kernel.writes.take(), []);
    assert!(world.gone(Owner::A), "no record is written");
}

#[test]
fn a_release_reads_the_mark_behind_its_open_of_the_function_s_directory() {
    let world = World::new();
    world.bound(Owner::A, true);
    let exchange = ahead_of("markRead", another_controller_takes(&world, X));
    let outcome = world.release(Owner::A, true);
    drop(exchange);
    assert_eq!(outcome, taken(X, false));
    assert!(world.gone(Owner::A), "the record is removed");
    assert_eq!(world.driver(X).as_deref(), Some("nvme"));
}

#[test]
fn a_release_restores_a_controller_on_no_driver_under_the_override_nvme_beside_an_earlier_record() {
    let world = World::bound_at_a_departed_volume_s_address();
    let dead = world.bytes(Owner::B);
    let failing = world.tool(Owner::A);
    failing.kernel.fail.replace(Some("nvme/bind"));
    let failed = world.run(&failing, Op::Release(Owner::A), true);
    assert_eq!(failed.answer, "Step", "{failed:?}");
    let host = &world.fixture.host;
    assert_eq!(
        (world.driver(X), host.driver_override(X).flatten()),
        (None, Some("nvme".to_owned())),
        "premise: the failed release left the controller on no driver under the override it wrote"
    );
    let retried = world.release(Owner::A, true);
    assert_eq!(retried.end, Some(Released::Restored), "{retried:?}");
    assert_eq!(world.driver(X).as_deref(), Some("nvme"));
    assert!(world.gone(Owner::A), "the released record");
    assert!(world.bytes(Owner::B) == dead, "the other owner's record");
}

#[test]
fn a_release_keeps_the_record_where_another_mark_stands_and_the_host_admits_no_row_for_the_pair() {
    let mut world = World::detached(true);
    world.attach(V2, X);
    let before = world.bytes(Owner::A);
    let other = ControllerIdentity {
        pci: (0x1d0f, 0x0011),
        ..ControllerIdentity::EBS
    };
    let mut refusing = world.tool(Owner::A);
    refusing.host = refusing.host.expecting(other);
    let outcome = world.run(&refusing, Op::Release(Owner::A), true);
    kept(&world, &before, &outcome, X, "a pair with no identity row");
    assert_eq!(world.release(Owner::A, true), taken(X, false));
}

fn inspected(world: &World) -> Vec<String> {
    let asked = Asked::new(world.dir(Owner::A), Some(V1), X, None).unwrap();
    let read = |read: Sysfs<'_>| match read {
        Sysfs::Link(path) => fs::read_link(path).map(|to| to.to_str().unwrap().to_owned()),
        Sysfs::Text(path) => fs::read_to_string(path),
    };
    let mut out = Vec::new();
    record_reads(&world.fixture.host, &asked, read, &mut out).unwrap();
    let text = String::from_utf8(out).unwrap();
    text.lines().map(str::to_owned).collect()
}

#[test]
fn the_inspector_s_read_tells_another_function_at_the_address_from_the_one_the_bind_moved() {
    let mut world = World::new();
    world.bound(Owner::A, false);
    let own = inspected(&world);
    assert_eq!(inspected(&world), own, "control: the unchanged function");
    world.leave(X);
    world.attach(V2, X);
    let kernel = fake_routes4::kernel(&world.fixture.host);
    let host = &world.fixture.host;
    for (path, value) in [
        (host.pci(X).join("driver_override"), "vfio-pci"),
        (host.unbind_file("nvme"), X),
        (host.bind_file("vfio-pci"), X),
    ] {
        Kernel::write(&kernel, &path, value).unwrap();
    }
    let other = inspected(&world);
    assert_ne!(
        own, other,
        "another volume's function on vfio-pci reads as the bound one"
    );
    assert_eq!(other[..4], own[..4], "the four lines of the good bind");
    let moved = format!("{X} function: the one that the bind moved");
    let another = format!("{X} function: another one than the bind moved");
    assert_eq!((&own[4..], &other[4..]), (&[moved][..], &[another][..]));
    world.unmark(Owner::A);
    let unstated = format!("{X} function: unstated: the record states no mark");
    assert_eq!(inspected(&world)[4..], [unstated], "a record of format 4");
}

fn a_like_function_takes(world: &World, bdf: &'static str) -> impl FnOnce() + 'static {
    let (root, host) = (world.fixture.root.clone(), world.fixture.host.clone());
    move || {
        let (address, left) = (host.pci(bdf), root.join("left"));
        fs::rename(&address, &left).unwrap();
        fs::create_dir(&address).unwrap();
        for entry in fs::read_dir(&left).unwrap() {
            let (from, to) = {
                let entry = entry.unwrap();
                (entry.path(), address.join(entry.file_name()))
            };
            match fs::read_link(&from) {
                Ok(target) => symlink(target, to).unwrap(),
                Err(_) => drop(fs::copy(from, to).unwrap()),
            }
        }
        fs::write(address.join(INSTANCE_MARK), "7\n").unwrap();
    }
}

#[derive(Debug, PartialEq, Eq)]
struct Killed;

fn killed_behind_its_record<T>(
    world: &World,
    bdf: &'static str,
    exchanged: Option<&'static str>,
    bind: impl FnOnce() -> T,
) {
    let takes = a_like_function_takes(world, bdf);
    let kill = Rc::new(Cell::new(None));
    let slot = Rc::clone(&kill);
    let exchange = ahead_of(exchanged.unwrap_or("consultRecords"), move || {
        if exchanged.is_some() {
            takes();
        }
        slot.set(Some(ahead_of("secondCapture", || panic_any(Killed))));
    });
    let ended = catch_unwind(AssertUnwindSafe(bind));
    drop((exchange, kill.take()));
    let payload = ended.err().expect("premise: the bind ends by an unwind");
    assert_eq!(payload.downcast_ref::<Killed>(), Some(&Killed));
    assert!(
        !world.gone(Owner::A),
        "premise: the record stands behind the kill"
    );
}

#[test]
fn a_bind_moves_nothing_where_a_like_function_took_the_address_behind_its_first_capture() {
    let world = World::new();
    let exchange = ahead_of("consultRecords", a_like_function_takes(&world, X));
    let outcome = world.call(Op::Bind(Owner::A), true);
    drop(exchange);
    assert!(outcome.refused("Exchanged"), "{outcome:?}");
    assert!(world.gone(Owner::A), "the record is removed");
    assert_eq!(world.driver(X).as_deref(), Some("nvme"));

    let world = World::new();
    let binder = world.tool(Owner::A);
    let exchange = ahead_of("consultRecords", a_like_function_takes(&world, ENI_BDF));
    let refused = bind_eni(&binder, None, &FakeMetadata::new());
    drop(exchange);
    let at = ENI_BDF.to_owned();
    assert!(
        matches!(&refused, Err(BindError::Exchanged { bdf }) if *bdf == at),
        "{refused:?}"
    );
    assert_eq!(binder.kernel.writes.take(), []);
    assert!(world.gone(Owner::A), "the record is removed");
    assert_eq!(world.driver(ENI_BDF).as_deref(), Some("ena"));
}

#[test]
fn a_bind_counts_no_volume_that_took_the_address_ahead_of_its_second_capture() {
    let counted = |exchanged: bool| {
        let world = World::new();
        let binder = world.tool(Owner::A);
        let exchange =
            exchanged.then(|| ahead_of("secondCapture", a_like_function_takes(&world, X)));
        let outcome = world.run(&binder, Op::Bind(Owner::A), true);
        drop(exchange);
        let calls = binder.kernel.disk.calls.take();
        let made = |call: &str| calls.iter().filter(|made| made.starts_with(call)).count();
        (outcome.answer, made("set "), made("sync "))
    };
    assert_eq!(
        counted(false),
        ("ok".to_owned(), 1, 1),
        "premise: the kernel's log shows a count's set and its sync"
    );
    assert_eq!(counted(true), ("Exchanged".to_owned(), 0, 0));
}

#[test]
fn a_bind_resolves_no_hop_on_an_interface_that_took_the_address_ahead_of_the_resolution() {
    let resolved = |exchanged: bool| {
        let world = World::new();
        stale_gateway(&world.fixture);
        let binder = world.tool(Owner::A);
        let gateway = Ipv4Addr::new(10, 0, 1, 1);
        (binder.kernel.answers.borrow_mut()).insert(gateway, "0a:00:00:00:01:01");
        let exchange =
            exchanged.then(|| ahead_of("resolveHops", a_like_function_takes(&world, ENI_BDF)));
        let bound = bind_eni(&binder, None, &FakeMetadata::new());
        drop(exchange);
        let answer = match bound {
            Ok(_) => "ok".to_owned(),
            Err(BindError::Exchanged { bdf }) => format!("Exchanged {bdf}"),
            Err(other) => format!("{other:?}"),
        };
        let runs = binder.kernel.runs.borrow();
        let flushes = runs.iter().filter(|run| run.contains("neigh flush"));
        (
            answer,
            flushes.count(),
            binder.kernel.solicits.borrow().len(),
        )
    };
    assert_eq!(
        resolved(false),
        ("ok".to_owned(), 1, 1),
        "premise: the kernel's log shows a resolution's flush and its solicitation"
    );
    assert_eq!(resolved(true), (format!("Exchanged {ENI_BDF}"), 0, 0));
}

#[test]
fn a_release_passes_over_a_like_function_that_took_the_address_ahead_of_a_killed_bind_s_record() {
    for exchanged in [true, false] {
        let behind = exchanged.then_some("publish");
        let world = World::new();
        let binder = world.tool(Owner::A);
        killed_behind_its_record(&world, X, behind, || {
            world.run(&binder, Op::Bind(Owner::A), true)
        });
        assert_eq!(binder.kernel.writes.take(), [], "premise: nothing moved");
        let outcome = world.release(Owner::A, true);
        let restored = released(&[(override_of(X), "\n".to_owned())]);
        let expected = if exchanged { taken(X, false) } else { restored };
        assert_eq!(outcome, expected, "exchanged {exchanged}");
        assert!(world.gone(Owner::A), "exchanged {exchanged}: the record");
        assert_eq!(world.driver(X).as_deref(), Some("nvme"));

        let world = World::new();
        let binder = world.tool(Owner::A);
        let metadata = FakeMetadata::new();
        killed_behind_its_record(&world, ENI_BDF, behind, || {
            bind_eni(&binder, None, &metadata)
        });
        assert_eq!(binder.kernel.writes.take(), [], "premise: nothing moved");
        let outcome = world.release(Owner::A, true);
        let wrote = outcome.writes.iter().any(on_eni);
        let end = match exchanged {
            true => Released::Skipped {
                left: vec![left(ENI_BDF, true, true)],
            },
            false => Released::Restored,
        };
        assert_eq!(outcome.end, Some(end), "exchanged {exchanged}: {outcome:?}");
        assert_eq!(wrote, !exchanged, "exchanged {exchanged}: {outcome:?}");
        assert!(world.gone(Owner::A), "exchanged {exchanged}: the record");
        assert_eq!(world.driver(ENI_BDF).as_deref(), Some("ena"));
    }
}

#[test]
fn a_bind_records_the_mark_of_the_function_that_its_first_capture_opened() {
    let world = World::new();
    world.mark(X, 41);
    let binder = world.tool(Owner::A);
    killed_behind_its_record(&world, X, Some("functionHeld"), || {
        world.run(&binder, Op::Bind(Owner::A), true)
    });
    assert_eq!(binder.kernel.writes.take(), [], "premise: nothing moved");
    let shown = world.fixture.host.instance_mark(X);
    assert_eq!(shown, Some(InstanceMark::of(7)), "premise: the exchange");
    let record = Mappings::read(&mappings_path(&world.dir(Owner::A))).unwrap();
    let opened = Some(InstanceMark::of(41));
    assert_eq!(record.marks.nvme, opened, "the record's mark");
}

#[test]
fn a_bind_refuses_an_interface_whose_function_is_exchanged_behind_its_first_check_s_open() {
    let world = World::new();
    world.mark(ENI_BDF, 42);
    let binder = world.tool(Owner::A);
    let exchange = ahead_of("functionHeld", a_like_function_takes(&world, ENI_BDF));
    let refused = bind_eni(&binder, None, &FakeMetadata::new());
    drop(exchange);
    let shown = world.fixture.host.instance_mark(ENI_BDF);
    assert_eq!(shown, Some(InstanceMark::of(7)), "premise: the exchange");
    assert!(matches!(refused, Err(BindError::Changed)), "{refused:?}");
    assert_eq!(binder.kernel.writes.take(), []);
    assert!(world.gone(Owner::A), "no record is written");
    assert_eq!(world.driver(ENI_BDF).as_deref(), Some("ena"));
}
